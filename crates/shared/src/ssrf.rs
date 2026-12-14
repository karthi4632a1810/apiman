//! SSRF validation, DNS pinning helpers, and trusted upstream URL construction.
use std::{
    net::{IpAddr, SocketAddr},
    time::Duration,
};
use tokio::time::timeout;
use url::Url;

const DNS_TIMEOUT: Duration = Duration::from_secs(3);
const MAX_SUFFIX_PATH_LEN: usize = 1024;
const MAX_QUERY_LEN: usize = 4096;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SsrfError;

pub fn is_loopback_host(host: &str) -> bool {
    let normalized = host
        .strip_prefix('[')
        .and_then(|s| s.strip_suffix(']'))
        .unwrap_or(host);
    normalized.eq_ignore_ascii_case("localhost")
        || normalized
            .parse::<IpAddr>()
            .is_ok_and(|ip| ip.is_loopback())
}

pub fn validate_base_url(raw: &str, allow_loopback: bool) -> Result<Url, SsrfError> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.len() > 512
        || trimmed.chars().any(|c| c.is_control() || c.is_whitespace())
    {
        return Err(SsrfError);
    }
    let url = Url::parse(trimmed).map_err(|_| SsrfError)?;
    if !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return Err(SsrfError);
    }
    let Some(host) = url.host_str() else {
        return Err(SsrfError);
    };
    let scheme_ok = match url.scheme() {
        "https" => true,
        "http" => allow_loopback && is_loopback_host(host),
        _ => false,
    };
    if !scheme_ok {
        return Err(SsrfError);
    }
    if !allow_loopback && is_loopback_host(host) {
        return Err(SsrfError);
    }
    if let Ok(ip) = host
        .strip_prefix('[')
        .and_then(|s| s.strip_suffix(']'))
        .unwrap_or(host)
        .parse::<IpAddr>()
    {
        if is_blocked_ip(ip, allow_loopback) {
            return Err(SsrfError);
        }
    }
    Ok(url)
}

pub fn is_blocked_ip(ip: IpAddr, allow_loopback: bool) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            if v4.is_loopback() {
                return !allow_loopback;
            }
            let octets = v4.octets();
            let cgnat = octets[0] == 100 && (octets[1] & 0xc0) == 64;
            v4.is_private()
                || v4.is_link_local()
                || v4.is_broadcast()
                || v4.is_documentation()
                || v4.is_multicast()
                || v4.is_unspecified()
                || cgnat
                || octets[0] == 0
                || octets[0] >= 240
        }
        IpAddr::V6(v6) => {
            if let Some(mapped) = v6.to_ipv4_mapped() {
                return is_blocked_ip(IpAddr::V4(mapped), allow_loopback);
            }
            if v6.is_loopback() {
                return !allow_loopback;
            }
            let link_local = (v6.segments()[0] & 0xffc0) == 0xfe80;
            let unique_local = (v6.segments()[0] & 0xfe00) == 0xfc00;
            v6.is_unspecified() || v6.is_multicast() || unique_local || link_local
        }
    }
}

pub async fn resolve_and_check_ssrf(
    url: &Url,
    allow_loopback: bool,
) -> Result<Vec<SocketAddr>, SsrfError> {
    let host = url.host_str().ok_or(SsrfError)?;
    let port = url.port_or_known_default().ok_or(SsrfError)?;
    let normalized_host = host
        .strip_prefix('[')
        .and_then(|s| s.strip_suffix(']'))
        .unwrap_or(host);

    if let Ok(ip) = normalized_host.parse::<IpAddr>() {
        if is_blocked_ip(ip, allow_loopback) {
            return Err(SsrfError);
        }
        return Ok(vec![SocketAddr::new(ip, port)]);
    }

    let addrs = timeout(
        DNS_TIMEOUT,
        tokio::net::lookup_host((normalized_host, port)),
    )
    .await
    .map_err(|_| SsrfError)?
    .map_err(|_| SsrfError)?
    .collect::<Vec<_>>();
    if addrs.is_empty()
        || addrs
            .iter()
            .any(|addr| is_blocked_ip(addr.ip(), allow_loopback))
    {
        return Err(SsrfError);
    }
    Ok(addrs)
}

/// Join a caller-supplied relative path suffix and optional raw query onto a validated
/// provider `base_url` without allowing traversal, authority override, or scheme switching.
pub fn join_upstream_url(
    base_url: &Url,
    suffix_path: &str,
    raw_query: Option<&str>,
) -> Result<Url, SsrfError> {
    if suffix_path.len() > MAX_SUFFIX_PATH_LEN
        || suffix_path.contains('\\')
        || suffix_path.contains('@')
        || suffix_path.contains('#')
        || suffix_path.contains('?')
        || suffix_path.contains("//")
        || suffix_path.contains("://")
        || suffix_path
            .chars()
            .any(|c| c.is_control() || c.is_whitespace())
    {
        return Err(SsrfError);
    }

    let lowered = suffix_path.to_ascii_lowercase();
    if lowered.contains("%2e") || lowered.contains("%2f") || lowered.contains("%5c") {
        return Err(SsrfError);
    }
    if suffix_path
        .split('/')
        .any(|segment| segment == ".." || segment == ".")
    {
        return Err(SsrfError);
    }
    // Reject any percent-encoded control bytes as well.
    let decoded = decode_percent_ascii(suffix_path)?;
    if decoded
        .chars()
        .any(|c| c.is_control() || c.is_whitespace() || c == '\\')
        || decoded.split('/').any(|seg| seg == ".." || seg == ".")
    {
        return Err(SsrfError);
    }

    let trimmed_suffix = suffix_path.trim_start_matches('/');
    let mut joined = base_url.clone();
    let base_path = base_url.path().trim_end_matches('/');
    if trimmed_suffix.is_empty() {
        if base_path.is_empty() {
            joined.set_path("/");
        } else {
            joined.set_path(base_path);
        }
    } else if base_path.is_empty() {
        joined.set_path(&format!("/{trimmed_suffix}"));
    } else {
        joined.set_path(&format!("{base_path}/{trimmed_suffix}"));
    }

    if let Some(query) = raw_query {
        if !query.is_empty() {
            if query.len() > MAX_QUERY_LEN
                || query.contains('#')
                || query.chars().any(|c| c.is_control() || c.is_whitespace())
            {
                return Err(SsrfError);
            }
            joined.set_query(Some(query));
        } else {
            joined.set_query(None);
        }
    } else {
        joined.set_query(None);
    }

    if joined.scheme() != base_url.scheme()
        || joined.host_str() != base_url.host_str()
        || joined.port_or_known_default() != base_url.port_or_known_default()
        || !joined.username().is_empty()
        || joined.password().is_some()
        || joined.fragment().is_some()
    {
        return Err(SsrfError);
    }

    Ok(joined)
}

fn decode_percent_ascii(input: &str) -> Result<String, SsrfError> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut idx = 0;
    while idx < bytes.len() {
        if bytes[idx] == b'%' {
            if idx + 2 >= bytes.len() {
                return Err(SsrfError);
            }
            let hi = (bytes[idx + 1] as char).to_digit(16).ok_or(SsrfError)?;
            let lo = (bytes[idx + 2] as char).to_digit(16).ok_or(SsrfError)?;
            out.push(((hi << 4) | lo) as u8);
            idx += 3;
        } else {
            out.push(bytes[idx]);
            idx += 1;
        }
    }
    String::from_utf8(out).map_err(|_| SsrfError)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ssrf_validator_blocks_metadata_private_and_loopback_unless_enabled() {
        for blocked in [
            "http://openrouter.ai/api",
            "https://user:pass@openrouter.ai/api",
            "https://169.254.169.254/latest/meta-data",
            "https://10.0.0.1/v1",
            "https://172.16.0.5/v1",
            "https://192.168.1.10/v1",
            "https://[::ffff:169.254.169.254]/",
            "https://127.0.0.1:8080",
            "http://127.0.0.1:8080",
            "https://localhost:8080",
        ] {
            assert!(validate_base_url(blocked, false).is_err(), "{blocked}");
        }

        assert!(validate_base_url("https://openrouter.ai/api", false).is_ok());
        assert!(validate_base_url("http://127.0.0.1:9001", true).is_ok());
        assert!(validate_base_url("http://localhost:9001", true).is_ok());
        assert!(validate_base_url("http://10.0.0.1:9001", true).is_err());
        assert!(validate_base_url("http://openrouter.ai/api", true).is_err());
    }

    #[test]
    fn join_upstream_url_preserves_authority_and_rejects_traversal() {
        let base = Url::parse("https://openrouter.ai/api").unwrap();

        let joined =
            join_upstream_url(&base, "v1/chat/completions", Some("foo=bar%20baz&x=1")).unwrap();
        assert_eq!(
            joined.as_str(),
            "https://openrouter.ai/api/v1/chat/completions?foo=bar%20baz&x=1"
        );

        let root = join_upstream_url(&base, "", None).unwrap();
        assert_eq!(root.as_str(), "https://openrouter.ai/api");

        for bad_path in [
            "../secret",
            "v1/../secret",
            "%2e%2e/secret",
            "v1/%2E%2E/secret",
            "v1%2fsecret",
            "v1%5csecret",
            "v1\\secret",
            "v1//secret",
            "https://evil.test/x",
            "@evil.test/x",
            "v1/models#frag",
            "v1/models?extra=1",
            "v1/models%00",
        ] {
            assert!(
                join_upstream_url(&base, bad_path, None).is_err(),
                "{bad_path}"
            );
        }

        assert!(join_upstream_url(&base, "v1/models", Some("ok=1#frag")).is_err());
        assert!(join_upstream_url(&base, "v1/models", Some("bad value")).is_err());
    }
}
