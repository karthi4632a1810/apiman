use anyhow::{Result, anyhow, bail, ensure};
use std::{fmt, sync::Arc, time::Duration};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::TcpStream,
    sync::{Mutex, Semaphore},
    time::timeout,
};
use url::Url;
use zeroize::Zeroizing;

const MAX_CONCURRENT_OPS: usize = 32;
const MAX_IDLE_STREAMS: usize = 16;
const MAX_BULK_BYTES: usize = 64 * 1024;
const READY_PING_TIMEOUT: Duration = Duration::from_secs(2);

const RATE_QUOTA_LUA: &str = r#"
local n = #KEYS
for i = 1, n do
  local limit = tonumber(ARGV[i])
  local cur = tonumber(redis.call('GET', KEYS[i]) or '0')
  if cur + 1 > limit then
    local ttl = redis.call('TTL', KEYS[i])
    if ttl < 1 then
      ttl = tonumber(ARGV[2 * n + i])
    end
    return {0, tonumber(ARGV[n + i]), ttl}
  end
end
for i = 1, n do
  local next_val = redis.call('INCR', KEYS[i])
  if next_val == 1 then
    redis.call('EXPIRE', KEYS[i], tonumber(ARGV[2 * n + i]))
  end
end
return {1, 0, 0}
"#;

#[derive(Clone)]
pub struct DragonflyConfig {
    pub host: String,
    pub port: u16,
    pub username: Option<String>,
    pub password: Option<Zeroizing<String>>,
    pub db: Option<u8>,
    pub timeout: Duration,
}

// Never expose password or URL credentials in Debug output.
impl fmt::Debug for DragonflyConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DragonflyConfig")
            .field("host", &self.host)
            .field("port", &self.port)
            .field("username", &self.username)
            .field("password", &self.password.as_ref().map(|_| "<redacted>"))
            .field("db", &self.db)
            .field("timeout", &self.timeout)
            .finish()
    }
}

impl DragonflyConfig {
    pub fn parse(raw_url: &str, timeout_ms_raw: &str) -> Result<Self> {
        let timeout_ms = timeout_ms_raw
            .trim()
            .parse::<u64>()
            .ok()
            .filter(|ms| (50..=10_000).contains(ms))
            .ok_or_else(|| anyhow!("DRAGONFLY_TIMEOUT_MS must be between 50 and 10000"))?;

        let invalid = || anyhow!("DRAGONFLY_URL must be a valid redis:// host[:port] URL");
        ensure!(
            !raw_url.chars().any(|c| c.is_control() || c.is_whitespace()),
            invalid()
        );
        let url = Url::parse(raw_url).map_err(|_| invalid())?;
        ensure!(
            url.scheme() == "redis" && url.query().is_none() && url.fragment().is_none(),
            invalid()
        );
        let host = url.host_str().ok_or_else(invalid)?;
        let normalized_host = host
            .strip_prefix('[')
            .and_then(|s| s.strip_suffix(']'))
            .unwrap_or(host)
            .to_owned();
        ensure!(!normalized_host.is_empty(), invalid());
        let port = url.port().unwrap_or(6379);
        ensure!(port != 0, invalid());

        let username = if url.username().is_empty() {
            None
        } else {
            Some(url.username().to_owned())
        };
        let password = url.password().map(|p| Zeroizing::new(p.to_owned()));
        if username.is_some() && password.is_none() {
            bail!("DRAGONFLY_URL username requires a password");
        }

        let db = match url.path().trim_matches('/') {
            "" => None,
            raw_db => {
                let idx = raw_db
                    .parse::<u8>()
                    .map_err(|_| anyhow!("DRAGONFLY_URL database index must be 0..=15"))?;
                ensure!(idx <= 15, "DRAGONFLY_URL database index must be 0..=15");
                Some(idx)
            }
        };

        Ok(Self {
            host: normalized_host,
            port,
            username,
            password,
            db,
            timeout: Duration::from_millis(timeout_ms),
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LimitKind {
    RateLimit = 1,
    Quota = 2,
}

#[derive(Clone, Debug)]
pub struct RateQuotaCheck {
    pub key: String,
    pub limit: i64,
    pub kind: LimitKind,
    pub ttl_secs: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LimitDecision {
    Allowed,
    Rejected {
        kind: LimitKind,
        retry_after_secs: u64,
    },
}

#[derive(Debug)]
pub struct DragonflyError;

#[derive(Clone)]
pub struct DragonflyClient {
    config: DragonflyConfig,
    permits: Arc<Semaphore>,
    pool: Arc<Mutex<Vec<TcpStream>>>,
}

impl DragonflyClient {
    pub fn new(config: DragonflyConfig) -> Self {
        Self {
            config,
            permits: Arc::new(Semaphore::new(MAX_CONCURRENT_OPS)),
            pool: Arc::new(Mutex::new(Vec::new())),
        }
    }

    pub async fn ping(&self) -> bool {
        let Ok(_permit) = self.permits.try_acquire() else {
            return false;
        };
        let deadline = self.config.timeout.min(READY_PING_TIMEOUT);
        matches!(timeout(deadline, self.exec_ping()).await, Ok(Ok(())))
    }

    async fn exec_ping(&self) -> Result<(), DragonflyError> {
        let mut stream = self.checkout_stream().await?;
        let res = match Self::send_command(&mut stream, &[b"PING"]).await {
            Ok(RespValue::SimpleString(s)) if s.eq_ignore_ascii_case("PONG") => Ok(()),
            _ => Err(DragonflyError),
        };
        if res.is_ok() {
            self.return_stream(stream).await;
        }
        res
    }

    pub async fn check_and_increment_limits(
        &self,
        checks: &[RateQuotaCheck],
    ) -> Result<LimitDecision, DragonflyError> {
        if checks.is_empty() {
            return Ok(LimitDecision::Allowed);
        }
        let _permit = timeout(self.config.timeout, self.permits.acquire())
            .await
            .map_err(|_| DragonflyError)?
            .map_err(|_| DragonflyError)?;

        timeout(
            self.config.timeout,
            self.exec_check_and_increment_limits(checks),
        )
        .await
        .map_err(|_| DragonflyError)?
    }

    async fn exec_check_and_increment_limits(
        &self,
        checks: &[RateQuotaCheck],
    ) -> Result<LimitDecision, DragonflyError> {
        let mut stream = self.checkout_stream().await?;

        let n_str = checks.len().to_string();
        let limits: Vec<String> = checks.iter().map(|c| c.limit.to_string()).collect();
        let kinds: Vec<String> = checks.iter().map(|c| (c.kind as u8).to_string()).collect();
        let ttls: Vec<String> = checks
            .iter()
            .map(|c| c.ttl_secs.max(1).to_string())
            .collect();

        let mut args: Vec<&[u8]> = Vec::with_capacity(3 + checks.len() * 4);
        args.push(b"EVAL");
        args.push(RATE_QUOTA_LUA.as_bytes());
        args.push(n_str.as_bytes());
        for check in checks {
            args.push(check.key.as_bytes());
        }
        for limit in &limits {
            args.push(limit.as_bytes());
        }
        for kind in &kinds {
            args.push(kind.as_bytes());
        }
        for ttl in &ttls {
            args.push(ttl.as_bytes());
        }

        let res = match Self::send_command(&mut stream, &args).await {
            Ok(RespValue::Array(items)) if items.len() == 3 => {
                match (&items[0], &items[1], &items[2]) {
                    (RespValue::Integer(1), _, _) => Ok(LimitDecision::Allowed),
                    (
                        RespValue::Integer(0),
                        RespValue::Integer(kind_num),
                        RespValue::Integer(ttl),
                    ) => {
                        let kind = if *kind_num == LimitKind::Quota as i64 {
                            LimitKind::Quota
                        } else {
                            LimitKind::RateLimit
                        };
                        Ok(LimitDecision::Rejected {
                            kind,
                            retry_after_secs: (*ttl).max(1) as u64,
                        })
                    }
                    _ => Err(DragonflyError),
                }
            }
            _ => Err(DragonflyError),
        };

        if res.is_ok() {
            self.return_stream(stream).await;
        }
        res
    }

    async fn checkout_stream(&self) -> Result<TcpStream, DragonflyError> {
        let existing = {
            let mut guard = self.pool.lock().await;
            guard.pop()
        };
        if let Some(stream) = existing {
            return Ok(stream);
        }

        let mut stream = TcpStream::connect((self.config.host.as_str(), self.config.port))
            .await
            .map_err(|_| DragonflyError)?;
        let _ = stream.set_nodelay(true);

        if let Some(password) = &self.config.password {
            let res = if let Some(username) = &self.config.username {
                Self::send_command(
                    &mut stream,
                    &[b"AUTH", username.as_bytes(), password.as_bytes()],
                )
                .await?
            } else {
                Self::send_command(&mut stream, &[b"AUTH", password.as_bytes()]).await?
            };
            match res {
                RespValue::SimpleString(s) if s.eq_ignore_ascii_case("OK") => {}
                _ => return Err(DragonflyError),
            }
        }

        if let Some(db) = self.config.db {
            if db != 0 {
                let db_str = db.to_string();
                match Self::send_command(&mut stream, &[b"SELECT", db_str.as_bytes()]).await? {
                    RespValue::SimpleString(s) if s.eq_ignore_ascii_case("OK") => {}
                    _ => return Err(DragonflyError),
                }
            }
        }

        Ok(stream)
    }

    async fn return_stream(&self, stream: TcpStream) {
        let mut guard = self.pool.lock().await;
        if guard.len() < MAX_IDLE_STREAMS {
            guard.push(stream);
        }
    }

    async fn send_command(
        stream: &mut TcpStream,
        args: &[&[u8]],
    ) -> Result<RespValue, DragonflyError> {
        let encoded = encode_resp_command(args);
        stream
            .write_all(&encoded)
            .await
            .map_err(|_| DragonflyError)?;
        stream.flush().await.map_err(|_| DragonflyError)?;
        let mut reader = BufReader::new(stream);
        read_resp_value(&mut reader, 0).await
    }
}

#[derive(Debug, PartialEq, Eq)]
enum RespValue {
    SimpleString(String),
    Integer(i64),
    BulkString(Option<Vec<u8>>),
    Array(Vec<RespValue>),
}

fn encode_resp_command(args: &[&[u8]]) -> Vec<u8> {
    let mut buf = Vec::with_capacity(64 + args.len() * 16);
    buf.extend_from_slice(format!("*{}\r\n", args.len()).as_bytes());
    for arg in args {
        buf.extend_from_slice(format!("${}\r\n", arg.len()).as_bytes());
        buf.extend_from_slice(arg);
        buf.extend_from_slice(b"\r\n");
    }
    buf
}

fn read_resp_value<'a, 'b>(
    reader: &'a mut BufReader<&'b mut TcpStream>,
    depth: usize,
) -> std::pin::Pin<
    Box<dyn std::future::Future<Output = Result<RespValue, DragonflyError>> + Send + 'a>,
> {
    Box::pin(async move {
        if depth > 4 {
            return Err(DragonflyError);
        }
        let line = read_crlf_line(reader).await?;
        let Some((prefix, rest)) = line.split_first() else {
            return Err(DragonflyError);
        };
        let rest_str = std::str::from_utf8(rest).map_err(|_| DragonflyError)?;
        match *prefix {
            b'+' => Ok(RespValue::SimpleString(rest_str.to_owned())),
            b'-' => Err(DragonflyError),
            b':' => {
                let n = rest_str.parse::<i64>().map_err(|_| DragonflyError)?;
                Ok(RespValue::Integer(n))
            }
            b'$' => {
                let len = rest_str.parse::<isize>().map_err(|_| DragonflyError)?;
                if len < 0 {
                    return Ok(RespValue::BulkString(None));
                }
                let len = len as usize;
                if len > MAX_BULK_BYTES {
                    return Err(DragonflyError);
                }
                let mut data = vec![0u8; len + 2];
                reader
                    .read_exact(&mut data)
                    .await
                    .map_err(|_| DragonflyError)?;
                if &data[len..] != b"\r\n" {
                    return Err(DragonflyError);
                }
                data.truncate(len);
                Ok(RespValue::BulkString(Some(data)))
            }
            b'*' => {
                let count = rest_str.parse::<isize>().map_err(|_| DragonflyError)?;
                if count <= 0 || count > 64 {
                    return Ok(RespValue::Array(Vec::new()));
                }
                let mut items = Vec::with_capacity(count as usize);
                for _ in 0..count {
                    items.push(read_resp_value(reader, depth + 1).await?);
                }
                Ok(RespValue::Array(items))
            }
            _ => Err(DragonflyError),
        }
    })
}

async fn read_crlf_line<R: AsyncBufReadExt + Unpin>(
    reader: &mut R,
) -> Result<Vec<u8>, DragonflyError> {
    let mut line = Vec::with_capacity(64);
    let n = reader
        .read_until(b'\n', &mut line)
        .await
        .map_err(|_| DragonflyError)?;
    if n < 2 || !line.ends_with(b"\r\n") || line.len() > MAX_BULK_BYTES {
        return Err(DragonflyError);
    }
    line.truncate(line.len() - 2);
    Ok(line)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_dragonfly_url_and_redacts_secrets() {
        let cfg =
            DragonflyConfig::parse("redis://user:supersecret@dragonfly:6379/2", "500").unwrap();
        assert_eq!(cfg.host, "dragonfly");
        assert_eq!(cfg.port, 6379);
        assert_eq!(cfg.db, Some(2));
        assert!(!format!("{cfg:?}").contains("supersecret"));

        assert!(DragonflyConfig::parse("http://dragonfly:6379", "500").is_err());
        assert!(DragonflyConfig::parse("redis://dragonfly:6379/16", "500").is_err());
        assert!(DragonflyConfig::parse("redis://dragonfly:6379", "10").is_err());
    }

    #[test]
    fn encodes_resp2_commands_cleanly() {
        let encoded = encode_resp_command(&[b"PING"]);
        assert_eq!(encoded, b"*1\r\n$4\r\nPING\r\n");

        let incr = encode_resp_command(&[b"GET", b"k1"]);
        assert_eq!(incr, b"*2\r\n$3\r\nGET\r\n$2\r\nk1\r\n");
    }
}
