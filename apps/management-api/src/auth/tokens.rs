use super::config::AuthConfig;
use argon2::password_hash::rand_core::{OsRng, RngCore};
use axum::http::{HeaderMap, header};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use hmac::{Hmac, Mac};
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;
use uuid::Uuid;
use zeroize::Zeroizing;

pub const SESSION_COOKIE_NAME: &str = "apiman_session";
const SESSION_TOKEN_BYTES: usize = 32;
const CSRF_DOMAIN_TAG: &[u8] = b"apiman:csrf:v1:";

type HmacSha256 = Hmac<Sha256>;

pub fn generate_session_token() -> (Zeroizing<String>, [u8; 32]) {
    let mut raw_bytes = [0u8; SESSION_TOKEN_BYTES];
    OsRng.fill_bytes(&mut raw_bytes);
    let encoded = Zeroizing::new(URL_SAFE_NO_PAD.encode(raw_bytes));
    let digest = Sha256::digest(encoded.as_bytes());
    let mut hash = [0u8; 32];
    hash.copy_from_slice(&digest);
    (encoded, hash)
}

pub fn hash_session_token(raw: &str) -> Option<[u8; 32]> {
    let decoded = URL_SAFE_NO_PAD.decode(raw.as_bytes()).ok()?;
    if decoded.len() != SESSION_TOKEN_BYTES {
        return None;
    }
    let digest = Sha256::digest(raw.as_bytes());
    let mut hash = [0u8; 32];
    hash.copy_from_slice(&digest);
    Some(hash)
}

pub fn derive_csrf_token(raw_session_token: &str, session_id: Uuid) -> String {
    let mut mac = HmacSha256::new_from_slice(raw_session_token.as_bytes())
        .expect("HMAC accepts any key size");
    mac.update(CSRF_DOMAIN_TAG);
    mac.update(session_id.as_bytes());
    URL_SAFE_NO_PAD.encode(mac.finalize().into_bytes())
}

pub fn verify_csrf_token(raw_session_token: &str, session_id: Uuid, provided: &str) -> bool {
    let expected = derive_csrf_token(raw_session_token, session_id);
    expected.len() == provided.len() && expected.as_bytes().ct_eq(provided.as_bytes()).into()
}

/// Extract a single `apiman_session` cookie value. Duplicate cookies are rejected
/// to prevent cookie-shadowing ambiguity.
pub fn extract_session_cookie(headers: &HeaderMap) -> Option<Zeroizing<String>> {
    let mut found: Option<Zeroizing<String>> = None;
    for value in headers.get_all(header::COOKIE) {
        let Ok(raw) = value.to_str() else {
            return None;
        };
        for pair in raw.split(';') {
            let trimmed = pair.trim();
            if trimmed.is_empty() {
                continue;
            }
            let Some((name, val)) = trimmed.split_once('=') else {
                continue;
            };
            if name.trim() == SESSION_COOKIE_NAME {
                if found.is_some() {
                    return None;
                }
                let cleaned = val.trim();
                if cleaned.is_empty() {
                    return None;
                }
                found = Some(Zeroizing::new(cleaned.to_owned()));
            }
        }
    }
    found
}

pub fn build_session_cookie(token: &str, max_age_secs: i64, config: &AuthConfig) -> String {
    let max_age = max_age_secs.max(0);
    let mut cookie = format!(
        "{SESSION_COOKIE_NAME}={token}; HttpOnly; Path=/; SameSite={}; Max-Age={max_age}",
        config.cookie_same_site.as_header_value()
    );
    if config.cookie_secure {
        cookie.push_str("; Secure");
    }
    cookie
}

pub fn build_clear_cookie(config: &AuthConfig) -> String {
    let mut cookie = format!(
        "{SESSION_COOKIE_NAME}=; HttpOnly; Path=/; SameSite={}; Max-Age=0",
        config.cookie_same_site.as_header_value()
    );
    if config.cookie_secure {
        cookie.push_str("; Secure");
    }
    cookie
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::HeaderValue;

    #[test]
    fn token_hashing_and_csrf_verification_work() {
        let (token, hash) = generate_session_token();
        assert_eq!(hash_session_token(&token), Some(hash));
        assert_ne!(token.as_bytes(), &hash);
        assert!(hash_session_token("too-short").is_none());

        let session_id = Uuid::new_v4();
        let csrf = derive_csrf_token(&token, session_id);
        assert!(verify_csrf_token(&token, session_id, &csrf));
        assert!(!verify_csrf_token(&token, Uuid::new_v4(), &csrf));
        assert!(!verify_csrf_token(&token, session_id, "tampered"));
    }

    #[test]
    fn cookie_parser_rejects_duplicate_session_cookies() {
        let mut headers = HeaderMap::new();
        headers.insert(
            header::COOKIE,
            HeaderValue::from_static("other=1; apiman_session=abc123; theme=dark"),
        );
        assert_eq!(
            extract_session_cookie(&headers)
                .as_ref()
                .map(|s| s.as_str()),
            Some("abc123")
        );

        headers.append(
            header::COOKIE,
            HeaderValue::from_static("apiman_session=shadow"),
        );
        assert!(extract_session_cookie(&headers).is_none());
    }

    #[test]
    fn builds_cookie_with_expected_security_attributes() {
        let config = AuthConfig::parse(
            true,
            Some("https://console.example.com"),
            Some("true"),
            "strict",
            "28800",
            "86400",
            "300",
            "5",
            "300",
            "60",
        )
        .unwrap();
        let set_cookie = build_session_cookie("tok", 3600, &config);
        assert!(set_cookie.contains("HttpOnly"));
        assert!(set_cookie.contains("SameSite=Strict"));
        assert!(set_cookie.contains("Max-Age=3600"));
        assert!(set_cookie.contains("; Secure"));

        let clear = build_clear_cookie(&config);
        assert!(clear.contains("Max-Age=0"));
        assert!(clear.contains("; Secure"));
    }
}
