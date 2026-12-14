use anyhow::{Result, bail, ensure};
use argon2::password_hash::rand_core::{OsRng, RngCore};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use hmac::{Hmac, Mac};
use sha2::Sha256;
use std::collections::HashSet;
use zeroize::Zeroizing;

const KEY_HASH_DOMAIN: &[u8] = b"apiman:api_key:v1:";
const KEY_ID_BYTES: usize = 6;
const KEY_SECRET_BYTES: usize = 32;
const MAX_SCOPES: usize = 32;

type HmacSha256 = Hmac<Sha256>;

pub struct GeneratedApiKey {
    pub prefix: String,
    pub secret: Zeroizing<String>,
    pub key_hash: String,
}

pub fn environment_short_code(env_name: &str) -> Result<&'static str> {
    match env_name {
        "development" => Ok("dev"),
        "staging" => Ok("stg"),
        "production" => Ok("prd"),
        _ => bail!("unsupported environment name"),
    }
}

pub fn generate_api_key(env_name: &str, pepper: &[u8; 32]) -> Result<GeneratedApiKey> {
    let env_code = environment_short_code(env_name)?;
    let mut id_bytes = [0u8; KEY_ID_BYTES];
    let mut secret_bytes = [0u8; KEY_SECRET_BYTES];
    OsRng.fill_bytes(&mut id_bytes);
    OsRng.fill_bytes(&mut secret_bytes);

    let key_id = URL_SAFE_NO_PAD.encode(id_bytes);
    let key_secret = Zeroizing::new(URL_SAFE_NO_PAD.encode(secret_bytes));
    let prefix = format!("apm_{env_code}_{key_id}");
    let full_key = Zeroizing::new(format!("{prefix}_{}", key_secret.as_str()));
    let key_hash = hash_api_key(&full_key, pepper);

    Ok(GeneratedApiKey {
        prefix,
        secret: full_key,
        key_hash,
    })
}

pub fn hash_api_key(full_key: &str, pepper: &[u8; 32]) -> String {
    let mut mac = HmacSha256::new_from_slice(pepper).expect("HMAC-SHA256 accepts 32-byte key");
    mac.update(KEY_HASH_DOMAIN);
    mac.update(full_key.as_bytes());
    let bytes = mac.finalize().into_bytes();
    format!("hmac-sha256-v1:{}", to_lower_hex(&bytes))
}

fn to_lower_hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
}

pub fn validate_scopes(raw_scopes: &[String]) -> Result<Vec<String>> {
    ensure!(
        !raw_scopes.is_empty() && raw_scopes.len() <= MAX_SCOPES,
        "scopes must contain between 1 and {MAX_SCOPES} entries"
    );
    let mut seen = HashSet::with_capacity(raw_scopes.len());
    let mut normalized = Vec::with_capacity(raw_scopes.len());
    for raw in raw_scopes {
        let scope = raw.trim();
        let valid = (2..=64).contains(&scope.len())
            && scope
                .bytes()
                .next()
                .is_some_and(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
            && scope.bytes().all(|b| {
                b.is_ascii_lowercase()
                    || b.is_ascii_digit()
                    || matches!(b, b':' | b'.' | b'_' | b'-')
            });
        ensure!(valid, "invalid scope format");
        if seen.insert(scope.to_owned()) {
            normalized.push(scope.to_owned());
        }
    }
    Ok(normalized)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generates_distinct_keys_with_peppered_hashes() {
        let pepper_a = [0x11u8; 32];
        let pepper_b = [0x22u8; 32];

        let k1 = generate_api_key("production", &pepper_a).unwrap();
        let k2 = generate_api_key("production", &pepper_a).unwrap();
        assert_ne!(k1.secret.as_str(), k2.secret.as_str());
        assert_ne!(k1.key_hash, k2.key_hash);
        assert!(k1.prefix.starts_with("apm_prd_"));
        assert_eq!(k1.prefix.len(), 16);
        assert!(k1.secret.starts_with(&format!("{}_", k1.prefix)));
        assert!(k1.key_hash.starts_with("hmac-sha256-v1:"));
        assert_eq!(k1.key_hash.len(), "hmac-sha256-v1:".len() + 64);

        assert_eq!(hash_api_key(&k1.secret, &pepper_a), k1.key_hash);
        assert_ne!(hash_api_key(&k1.secret, &pepper_b), k1.key_hash);
        assert!(!k1.key_hash.contains(k1.secret.as_str()));
    }

    #[test]
    fn validates_and_deduplicates_scopes() {
        assert_eq!(
            validate_scopes(&[
                " chat:completions ".to_owned(),
                "proxy:wati".to_owned(),
                "chat:completions".to_owned(),
            ])
            .unwrap(),
            vec!["chat:completions", "proxy:wati"]
        );
        assert!(validate_scopes(&[]).is_err());
        assert!(validate_scopes(&["UPPER".to_owned()]).is_err());
        assert!(validate_scopes(&["bad scope".to_owned()]).is_err());
    }
}
