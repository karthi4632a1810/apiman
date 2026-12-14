use anyhow::{Result, anyhow, ensure};
use argon2::{
    Algorithm, Argon2, Params, PasswordHash, PasswordHasher as _, PasswordVerifier as _, Version,
    password_hash::{SaltString, rand_core::OsRng},
};
use std::{sync::Arc, time::Duration};
use tokio::{sync::Semaphore, time::timeout};
use zeroize::Zeroizing;

pub const ARGON2_MEMORY_KIB: u32 = 19_456;
pub const ARGON2_ITERATIONS: u32 = 2;
pub const ARGON2_PARALLELISM: u32 = 1;
pub const ARGON2_OUTPUT_LEN: usize = 32;
pub const MAX_PASSWORD_BYTES: usize = 1024;
pub const MIN_PASSWORD_CHARS: usize = 12;
pub const MAX_PASSWORD_CHARS: usize = 128;

const MIN_VERIFY_MEMORY_KIB: u32 = 19_456;
const MAX_VERIFY_MEMORY_KIB: u32 = 131_072;
const MIN_VERIFY_ITERATIONS: u32 = 2;
const MAX_VERIFY_ITERATIONS: u32 = 10;
const MIN_VERIFY_PARALLELISM: u32 = 1;
const MAX_VERIFY_PARALLELISM: u32 = 4;
const HASH_CONCURRENCY: usize = 4;
const HASH_QUEUE_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Debug)]
pub enum PasswordVerifyError {
    Busy,
    Internal,
}

#[derive(Clone)]
pub struct PasswordHasher {
    permits: Arc<Semaphore>,
    dummy_hash: Arc<String>,
}

impl PasswordHasher {
    pub fn new() -> Result<Self> {
        let dummy = hash_password_sync(Zeroizing::new(
            "apiman-dummy-verification-secret-only".to_owned(),
        ))?;
        Ok(Self {
            permits: Arc::new(Semaphore::new(HASH_CONCURRENCY)),
            dummy_hash: Arc::new(dummy),
        })
    }

    pub async fn hash_password(&self, password: Zeroizing<String>) -> Result<String> {
        let permit = timeout(HASH_QUEUE_TIMEOUT, self.permits.clone().acquire_owned())
            .await
            .map_err(|_| anyhow!("password hashing queue timed out"))?
            .map_err(|_| anyhow!("password hashing queue closed"))?;

        tokio::task::spawn_blocking(move || {
            let _permit = permit;
            hash_password_sync(password)
        })
        .await
        .map_err(|_| anyhow!("password hashing task failed"))?
    }

    pub async fn verify_password(
        &self,
        password: Zeroizing<String>,
        stored_hash: Option<String>,
    ) -> Result<bool, PasswordVerifyError> {
        let permit = timeout(HASH_QUEUE_TIMEOUT, self.permits.clone().acquire_owned())
            .await
            .map_err(|_| PasswordVerifyError::Busy)?
            .map_err(|_| PasswordVerifyError::Internal)?;

        let dummy = Arc::clone(&self.dummy_hash);
        tokio::task::spawn_blocking(move || {
            let _permit = permit;
            let has_real_hash = stored_hash.is_some();
            let candidate = stored_hash.as_deref().unwrap_or(dummy.as_str());
            let matched = verify_password_sync(&password, candidate);
            has_real_hash && matched
        })
        .await
        .map_err(|_| PasswordVerifyError::Internal)
    }
}

pub fn validate_new_password(password: &str) -> Result<()> {
    ensure!(
        password.len() <= MAX_PASSWORD_BYTES,
        "password must not exceed {MAX_PASSWORD_BYTES} bytes"
    );
    let chars = password.chars().count();
    ensure!(
        (MIN_PASSWORD_CHARS..=MAX_PASSWORD_CHARS).contains(&chars),
        "password must be between {MIN_PASSWORD_CHARS} and {MAX_PASSWORD_CHARS} characters"
    );
    ensure!(
        !password.chars().all(char::is_whitespace),
        "password must not be blank"
    );
    ensure!(
        !password.chars().any(char::is_control),
        "password must not contain control characters"
    );
    Ok(())
}

pub fn hash_password_sync(password: Zeroizing<String>) -> Result<String> {
    let params = Params::new(
        ARGON2_MEMORY_KIB,
        ARGON2_ITERATIONS,
        ARGON2_PARALLELISM,
        Some(ARGON2_OUTPUT_LEN),
    )
    .map_err(|_| anyhow!("invalid Argon2id parameters"))?;
    let argon2 = Argon2::new(Algorithm::Argon2id, Version::V0x13, params);
    let salt = SaltString::generate(&mut OsRng);
    let hash = argon2
        .hash_password(password.as_bytes(), &salt)
        .map_err(|_| anyhow!("password hashing failed"))?
        .to_string();
    Ok(hash)
}

pub fn verify_password_sync(password: &str, encoded_hash: &str) -> bool {
    if password.is_empty() || password.len() > MAX_PASSWORD_BYTES {
        return false;
    }
    let Ok(parsed) = PasswordHash::new(encoded_hash) else {
        return false;
    };
    if parsed.algorithm != argon2::ARGON2ID_IDENT || parsed.version != Some(Version::V0x13 as u32) {
        return false;
    }
    let Ok(params) = Params::try_from(&parsed) else {
        return false;
    };
    if !(MIN_VERIFY_MEMORY_KIB..=MAX_VERIFY_MEMORY_KIB).contains(&params.m_cost())
        || !(MIN_VERIFY_ITERATIONS..=MAX_VERIFY_ITERATIONS).contains(&params.t_cost())
        || !(MIN_VERIFY_PARALLELISM..=MAX_VERIFY_PARALLELISM).contains(&params.p_cost())
        || params
            .output_len()
            .is_some_and(|len| len != ARGON2_OUTPUT_LEN)
    {
        return false;
    }

    Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
        .verify_password(password.as_bytes(), &parsed)
        .is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn argon2id_hashes_with_unique_salts_and_verifies() {
        let p1 = Zeroizing::new("correct-horse-battery-staple".to_owned());
        let p2 = Zeroizing::new("correct-horse-battery-staple".to_owned());
        let h1 = hash_password_sync(p1).unwrap();
        let h2 = hash_password_sync(p2).unwrap();
        assert_ne!(h1, h2);
        assert!(h1.starts_with("$argon2id$v=19$m=19456,t=2,p=1$"));
        assert!(verify_password_sync("correct-horse-battery-staple", &h1));
        assert!(!verify_password_sync("wrong-password-123", &h1));
    }

    #[test]
    fn rejects_non_argon2id_or_weak_parameters() {
        let weak = Argon2::new(
            Algorithm::Argon2i,
            Version::V0x13,
            Params::new(4096, 1, 1, Some(32)).unwrap(),
        );
        let salt = SaltString::generate(&mut OsRng);
        let weak_hash = weak
            .hash_password(b"correct-horse-battery-staple", &salt)
            .unwrap()
            .to_string();
        assert!(!verify_password_sync(
            "correct-horse-battery-staple",
            &weak_hash
        ));

        let weak_id = Argon2::new(
            Algorithm::Argon2id,
            Version::V0x13,
            Params::new(4096, 1, 1, Some(32)).unwrap(),
        );
        let weak_id_hash = weak_id
            .hash_password(b"correct-horse-battery-staple", &salt)
            .unwrap()
            .to_string();
        assert!(!verify_password_sync(
            "correct-horse-battery-staple",
            &weak_id_hash
        ));
    }

    #[tokio::test]
    async fn dummy_verification_returns_false_for_missing_hash() {
        let hasher = PasswordHasher::new().unwrap();
        let matched = hasher
            .verify_password(Zeroizing::new("any-password-value".to_owned()), None)
            .await
            .unwrap();
        assert!(!matched);
    }
}
