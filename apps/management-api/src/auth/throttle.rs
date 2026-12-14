use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    net::IpAddr,
    sync::Mutex,
    time::{Duration, Instant},
};

const MAX_BUCKETS: usize = 8_192;

#[derive(Clone, Debug)]
struct Bucket {
    failures: u32,
    window_started: Instant,
    locked_until: Option<Instant>,
    updated_at: Instant,
}

#[derive(Debug)]
struct State {
    email_buckets: HashMap<[u8; 32], Bucket>,
    ip_buckets: HashMap<[u8; 32], Bucket>,
}

pub struct LoginThrottle {
    max_email_attempts: u32,
    max_ip_attempts: u32,
    window: Duration,
    lockout: Duration,
    state: Mutex<State>,
}

impl LoginThrottle {
    pub fn new(max_attempts: u32, window_secs: u64, lockout_secs: u64) -> Self {
        Self {
            max_email_attempts: max_attempts,
            max_ip_attempts: max_attempts.saturating_mul(4).max(max_attempts),
            window: Duration::from_secs(window_secs),
            lockout: Duration::from_secs(lockout_secs),
            state: Mutex::new(State {
                email_buckets: HashMap::new(),
                ip_buckets: HashMap::new(),
            }),
        }
    }

    pub fn hash_email(normalized_email: &str) -> [u8; 32] {
        hash_key(b"email:", normalized_email.as_bytes())
    }

    pub fn hash_ip(ip: IpAddr) -> [u8; 32] {
        hash_key(b"ip:", ip.to_string().as_bytes())
    }

    pub fn check(&self, email_hash: &[u8; 32], ip_hash: Option<[u8; 32]>) -> Result<(), u64> {
        self.check_at(email_hash, ip_hash, Instant::now())
    }

    pub fn record_failure(&self, email_hash: [u8; 32], ip_hash: Option<[u8; 32]>) {
        self.record_failure_at(email_hash, ip_hash, Instant::now());
    }

    pub fn clear_email(&self, email_hash: &[u8; 32]) {
        let mut guard = self.state.lock().expect("throttle mutex poisoned");
        guard.email_buckets.remove(email_hash);
    }

    fn check_at(
        &self,
        email_hash: &[u8; 32],
        ip_hash: Option<[u8; 32]>,
        now: Instant,
    ) -> Result<(), u64> {
        let mut guard = self.state.lock().expect("throttle mutex poisoned");
        let email_wait = remaining_lockout(&mut guard.email_buckets, email_hash, self.window, now);
        let ip_wait = ip_hash
            .and_then(|hash| remaining_lockout(&mut guard.ip_buckets, &hash, self.window, now));
        match (email_wait, ip_wait) {
            (Some(a), Some(b)) => Err(a.max(b)),
            (Some(a), None) | (None, Some(a)) => Err(a),
            (None, None) => Ok(()),
        }
    }

    fn record_failure_at(&self, email_hash: [u8; 32], ip_hash: Option<[u8; 32]>, now: Instant) {
        let mut guard = self.state.lock().expect("throttle mutex poisoned");
        increment_bucket(
            &mut guard.email_buckets,
            email_hash,
            self.max_email_attempts,
            self.window,
            self.lockout,
            now,
        );
        if let Some(ip_hash) = ip_hash {
            increment_bucket(
                &mut guard.ip_buckets,
                ip_hash,
                self.max_ip_attempts,
                self.window,
                self.lockout,
                now,
            );
        }
    }
}

fn hash_key(prefix: &[u8], value: &[u8]) -> [u8; 32] {
    let mut hasher = Sha256::new();
    hasher.update(prefix);
    hasher.update(value);
    let digest = hasher.finalize();
    let mut out = [0u8; 32];
    out.copy_from_slice(&digest);
    out
}

fn remaining_lockout(
    buckets: &mut HashMap<[u8; 32], Bucket>,
    key: &[u8; 32],
    window: Duration,
    now: Instant,
) -> Option<u64> {
    let bucket = buckets.get(key)?;
    if let Some(until) = bucket.locked_until {
        if until > now {
            let secs = until.duration_since(now).as_secs().max(1);
            return Some(secs);
        }
    }
    if bucket.window_started + window <= now {
        buckets.remove(key);
    }
    None
}

fn increment_bucket(
    buckets: &mut HashMap<[u8; 32], Bucket>,
    key: [u8; 32],
    max_attempts: u32,
    window: Duration,
    lockout: Duration,
    now: Instant,
) {
    if !buckets.contains_key(&key) && buckets.len() >= MAX_BUCKETS {
        evict_stale_or_oldest(buckets, window, now);
    }
    let entry = buckets.entry(key).or_insert_with(|| Bucket {
        failures: 0,
        window_started: now,
        locked_until: None,
        updated_at: now,
    });
    if let Some(until) = entry.locked_until {
        if until <= now {
            entry.failures = 0;
            entry.window_started = now;
            entry.locked_until = None;
        }
    } else if entry.window_started + window <= now {
        entry.failures = 0;
        entry.window_started = now;
    }

    entry.failures = entry.failures.saturating_add(1);
    entry.updated_at = now;
    if entry.failures >= max_attempts {
        entry.locked_until = Some(now + lockout);
    }
}

fn evict_stale_or_oldest(buckets: &mut HashMap<[u8; 32], Bucket>, window: Duration, now: Instant) {
    buckets.retain(|_, bucket| match bucket.locked_until {
        Some(until) => until > now,
        None => bucket.window_started + window > now,
    });
    if buckets.len() >= MAX_BUCKETS {
        if let Some(oldest_key) = buckets
            .iter()
            .min_by_key(|(_, bucket)| bucket.updated_at)
            .map(|(key, _)| *key)
        {
            buckets.remove(&oldest_key);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::Ipv4Addr;

    #[test]
    fn locks_out_after_max_attempts_and_recovers_after_expiry() {
        let throttle = LoginThrottle::new(3, 60, 30);
        let email = LoginThrottle::hash_email("user@example.com");
        let ip = Some(LoginThrottle::hash_ip(IpAddr::V4(Ipv4Addr::LOCALHOST)));
        let t0 = Instant::now();

        assert!(throttle.check_at(&email, ip, t0).is_ok());
        throttle.record_failure_at(email, ip, t0);
        throttle.record_failure_at(email, ip, t0 + Duration::from_secs(1));
        assert!(
            throttle
                .check_at(&email, ip, t0 + Duration::from_secs(1))
                .is_ok()
        );

        throttle.record_failure_at(email, ip, t0 + Duration::from_secs(2));
        let wait = throttle
            .check_at(&email, ip, t0 + Duration::from_secs(3))
            .unwrap_err();
        assert!((1..=30).contains(&wait));

        assert!(
            throttle
                .check_at(&email, ip, t0 + Duration::from_secs(33))
                .is_ok()
        );
    }

    #[test]
    fn clears_email_bucket_without_exceeding_capacity() {
        let throttle = LoginThrottle::new(2, 60, 30);
        let t0 = Instant::now();
        for i in 0..(MAX_BUCKETS + 50) {
            let key = LoginThrottle::hash_email(&format!("user-{i}@example.com"));
            throttle.record_failure_at(key, None, t0);
        }
        let guard = throttle.state.lock().unwrap();
        assert!(guard.email_buckets.len() <= MAX_BUCKETS);
    }
}
