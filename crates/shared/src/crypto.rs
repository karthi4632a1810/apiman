//! Envelope encryption for upstream provider credentials.
//!
//! Each credential is encrypted under a fresh 256-bit data encryption key (DEK)
//! using AES-256-GCM, and the DEK is wrapped using a key-versioned KEK derived
//! from `APIMAN_MASTER_KEY` via HMAC-SHA256.
use aes_gcm::{
    Aes256Gcm, Key, Nonce,
    aead::{Aead, KeyInit, OsRng, Payload, rand_core::RngCore},
};
use anyhow::{Result, anyhow, bail, ensure};
use hmac::{Hmac, Mac};
use sha2::Sha256;
use std::fmt;
use uuid::Uuid;
use zeroize::Zeroizing;

pub const PLACEHOLDER_MASTER_KEY: &str = "replace_with_a_random_32_byte_or_longer_secret";
pub const DEV_FALLBACK_MASTER_KEY: &str = "apiman-dev-only-master-key-do-not-use-in-production";

const ENVELOPE_FORMAT_V1: u8 = 0x01;
const NONCE_LEN: usize = 12;
const KEY_LEN: usize = 32;
const TAG_LEN: usize = 16;
const WRAPPED_DEK_LEN: usize = KEY_LEN + TAG_LEN;
const MIN_ENVELOPE_LEN: usize = 1 + NONCE_LEN + WRAPPED_DEK_LEN + NONCE_LEN + TAG_LEN;
const KEK_DOMAIN_PREFIX: &[u8] = b"apiman:vault:kek:";
const API_KEY_PEPPER_CONTEXT: &[u8] = b"apiman:api-key-pepper:v1";
const KEY_HASH_DOMAIN: &[u8] = b"apiman:api_key:v1:";

type HmacSha256 = Hmac<Sha256>;

pub fn resolve_master_key(
    master_key_raw: Option<&str>,
    is_production: bool,
) -> Result<Zeroizing<String>> {
    let trimmed = master_key_raw.map(str::trim).filter(|s| !s.is_empty());
    let key_material = match trimmed {
        Some(value) => {
            ensure!(
                !value.chars().any(char::is_control),
                "APIMAN_MASTER_KEY must not contain control characters"
            );
            ensure!(
                value.len() >= 32,
                "APIMAN_MASTER_KEY must be at least 32 bytes"
            );
            if is_production {
                ensure!(
                    value != PLACEHOLDER_MASTER_KEY,
                    "APIMAN_MASTER_KEY must not use the example placeholder in production"
                );
            }
            value
        }
        None => {
            ensure!(
                !is_production,
                "APIMAN_MASTER_KEY must be configured in production"
            );
            DEV_FALLBACK_MASTER_KEY
        }
    };
    Ok(Zeroizing::new(key_material.to_owned()))
}

pub fn derive_api_key_pepper(master_key: &str) -> Result<Zeroizing<[u8; KEY_LEN]>> {
    let mut mac = <HmacSha256 as Mac>::new_from_slice(master_key.as_bytes())
        .map_err(|_| anyhow!("APIMAN_MASTER_KEY could not initialize HMAC"))?;
    mac.update(API_KEY_PEPPER_CONTEXT);
    let digest = mac.finalize().into_bytes();
    let mut pepper = Zeroizing::new([0u8; KEY_LEN]);
    pepper.copy_from_slice(&digest);
    Ok(pepper)
}

pub fn hash_api_key(full_key: &str, pepper: &[u8; KEY_LEN]) -> String {
    let mut mac =
        <HmacSha256 as Mac>::new_from_slice(pepper).expect("HMAC-SHA256 accepts 32-byte key");
    mac.update(KEY_HASH_DOMAIN);
    mac.update(full_key.as_bytes());
    let bytes = mac.finalize().into_bytes();
    format!("hmac-sha256-v1:{}", to_lower_hex(&bytes))
}

pub fn hash_app_password(application_id: Uuid, password: &str, pepper: &[u8; KEY_LEN]) -> String {
    hash_api_key(&format!("app:{application_id}:{password}"), pepper)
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

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CredentialAad {
    pub organization_id: Uuid,
    pub connection_id: Uuid,
    pub provider_id: Uuid,
    pub key_version: String,
}

impl CredentialAad {
    pub fn to_bytes(&self) -> Vec<u8> {
        format!(
            "apiman:provider-credential:v1|{}|{}|{}|{}",
            self.organization_id, self.connection_id, self.provider_id, self.key_version
        )
        .into_bytes()
    }
}

#[derive(Clone)]
pub struct EnvelopeVault {
    key_version: String,
    kek: Zeroizing<[u8; KEY_LEN]>,
}

// Never expose key material in Debug output.
impl fmt::Debug for EnvelopeVault {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("EnvelopeVault")
            .field("key_version", &self.key_version)
            .field("kek", &"<redacted>")
            .finish()
    }
}

impl EnvelopeVault {
    pub fn new(master_key: &str, key_version: impl Into<String>) -> Result<Self> {
        let key_version = key_version.into();
        ensure!(
            !key_version.is_empty()
                && key_version.len() <= 32
                && key_version
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-')),
            "encryption key version must be 1 to 32 safe ASCII characters"
        );
        ensure!(
            master_key.len() >= 32,
            "master key must be at least 32 bytes"
        );

        let mut mac = <HmacSha256 as Mac>::new_from_slice(master_key.as_bytes())
            .map_err(|_| anyhow::anyhow!("failed to initialize master key HMAC"))?;
        mac.update(KEK_DOMAIN_PREFIX);
        mac.update(key_version.as_bytes());
        let digest = mac.finalize().into_bytes();
        let mut kek = Zeroizing::new([0u8; KEY_LEN]);
        kek.copy_from_slice(&digest);

        Ok(Self { key_version, kek })
    }

    pub fn key_version(&self) -> &str {
        &self.key_version
    }

    pub fn encrypt(&self, plaintext: &[u8], aad: &CredentialAad) -> Result<Vec<u8>> {
        ensure!(
            !plaintext.is_empty(),
            "credential plaintext cannot be empty"
        );
        ensure!(
            aad.key_version == self.key_version,
            "AAD key version does not match active vault version"
        );

        self.seal(plaintext, aad.to_bytes())
    }

    fn document_context(&self, org: Uuid, log: Uuid, id: Uuid, part: &str) -> Vec<u8> {
        format!(
            "apiman:wati-document:v1|{org}|{log}|{id}|{part}|{}",
            self.key_version
        )
        .into_bytes()
    }
    pub fn seal_document(
        &self,
        bytes: &[u8],
        org: Uuid,
        log: Uuid,
        id: Uuid,
        part: &str,
    ) -> Result<Vec<u8>> {
        self.seal(bytes, self.document_context(org, log, id, part))
    }
    pub fn open_document(
        &self,
        bytes: &[u8],
        org: Uuid,
        log: Uuid,
        id: Uuid,
        part: &str,
    ) -> Result<Zeroizing<Vec<u8>>> {
        self.open(bytes, self.document_context(org, log, id, part))
    }

    pub fn encrypt_turn(
        &self,
        plaintext: &[u8],
        org: Uuid,
        user: Uuid,
        turn: Uuid,
    ) -> Result<Vec<u8>> {
        self.seal(plaintext, self.turn_context(org, user, turn))
    }

    fn turn_context(&self, org: Uuid, user: Uuid, turn: Uuid) -> Vec<u8> {
        format!(
            "apiman:assistant-turn:v1|{org}|{user}|{turn}|{}",
            self.key_version
        )
        .into_bytes()
    }

    fn seal(&self, plaintext: &[u8], aad_bytes: Vec<u8>) -> Result<Vec<u8>> {
        let mut dek = Zeroizing::new([0u8; KEY_LEN]);
        let mut kek_nonce_bytes = [0u8; NONCE_LEN];
        let mut dek_nonce_bytes = [0u8; NONCE_LEN];
        OsRng.fill_bytes(dek.as_mut());
        OsRng.fill_bytes(&mut kek_nonce_bytes);
        OsRng.fill_bytes(&mut dek_nonce_bytes);

        let kek_cipher = Aes256Gcm::new(Key::<Aes256Gcm>::from_slice(self.kek.as_ref()));
        let wrapped_dek = kek_cipher
            .encrypt(
                Nonce::from_slice(&kek_nonce_bytes),
                Payload {
                    msg: dek.as_ref(),
                    aad: &aad_bytes,
                },
            )
            .map_err(|_| anyhow::anyhow!("failed to wrap credential key"))?;
        ensure!(
            wrapped_dek.len() == WRAPPED_DEK_LEN,
            "unexpected wrapped DEK size"
        );

        let dek_cipher = Aes256Gcm::new(Key::<Aes256Gcm>::from_slice(dek.as_ref()));
        let ciphertext = dek_cipher
            .encrypt(
                Nonce::from_slice(&dek_nonce_bytes),
                Payload {
                    msg: plaintext,
                    aad: &aad_bytes,
                },
            )
            .map_err(|_| anyhow::anyhow!("failed to encrypt credential"))?;

        let mut envelope =
            Vec::with_capacity(1 + NONCE_LEN + WRAPPED_DEK_LEN + NONCE_LEN + ciphertext.len());
        envelope.push(ENVELOPE_FORMAT_V1);
        envelope.extend_from_slice(&kek_nonce_bytes);
        envelope.extend_from_slice(&wrapped_dek);
        envelope.extend_from_slice(&dek_nonce_bytes);
        envelope.extend_from_slice(&ciphertext);
        Ok(envelope)
    }

    pub fn decrypt(&self, envelope: &[u8], aad: &CredentialAad) -> Result<Zeroizing<Vec<u8>>> {
        if aad.key_version != self.key_version {
            bail!("unsupported credential key version");
        }

        self.open(envelope, aad.to_bytes())
    }

    pub fn decrypt_turn(
        &self,
        envelope: &[u8],
        org: Uuid,
        user: Uuid,
        turn: Uuid,
    ) -> Result<Zeroizing<Vec<u8>>> {
        self.open(envelope, self.turn_context(org, user, turn))
    }

    fn open(&self, envelope: &[u8], aad_bytes: Vec<u8>) -> Result<Zeroizing<Vec<u8>>> {
        if envelope.len() < MIN_ENVELOPE_LEN || envelope[0] != ENVELOPE_FORMAT_V1 {
            bail!("credential envelope format is invalid");
        }
        let kek_nonce = &envelope[1..1 + NONCE_LEN];
        let wrapped_dek = &envelope[1 + NONCE_LEN..1 + NONCE_LEN + WRAPPED_DEK_LEN];
        let dek_nonce_start = 1 + NONCE_LEN + WRAPPED_DEK_LEN;
        let dek_nonce = &envelope[dek_nonce_start..dek_nonce_start + NONCE_LEN];
        let ciphertext = &envelope[dek_nonce_start + NONCE_LEN..];

        let kek_cipher = Aes256Gcm::new(Key::<Aes256Gcm>::from_slice(self.kek.as_ref()));
        let dek_vec = Zeroizing::new(
            kek_cipher
                .decrypt(
                    Nonce::from_slice(kek_nonce),
                    Payload {
                        msg: wrapped_dek,
                        aad: &aad_bytes,
                    },
                )
                .map_err(|_| anyhow::anyhow!("credential decryption failed"))?,
        );
        if dek_vec.len() != KEY_LEN {
            bail!("credential decryption failed");
        }

        let dek_cipher = Aes256Gcm::new(Key::<Aes256Gcm>::from_slice(dek_vec.as_ref()));
        let plaintext = dek_cipher
            .decrypt(
                Nonce::from_slice(dek_nonce),
                Payload {
                    msg: ciphertext,
                    aad: &aad_bytes,
                },
            )
            .map_err(|_| anyhow::anyhow!("credential decryption failed"))?;

        Ok(Zeroizing::new(plaintext))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_aad() -> CredentialAad {
        CredentialAad {
            organization_id: Uuid::new_v4(),
            connection_id: Uuid::new_v4(),
            provider_id: Uuid::new_v4(),
            key_version: "v1".to_owned(),
        }
    }

    #[test]
    fn encrypts_with_unique_envelopes_and_round_trips() {
        let vault = EnvelopeVault::new("test-master-key-at-least-32-bytes-long", "v1").unwrap();
        let aad = sample_aad();
        let secret = b"sk-or-v1-test-provider-credential";

        let e1 = vault.encrypt(secret, &aad).unwrap();
        let e2 = vault.encrypt(secret, &aad).unwrap();
        assert_ne!(e1, e2);
        assert!(!format!("{vault:?}").contains("test-master-key"));

        let dec1 = vault.decrypt(&e1, &aad).unwrap();
        let dec2 = vault.decrypt(&e2, &aad).unwrap();
        assert_eq!(dec1.as_slice(), secret);
        assert_eq!(dec2.as_slice(), secret);
    }

    #[test]
    fn rejects_tampering_and_aad_or_key_mismatches() {
        let vault = EnvelopeVault::new("test-master-key-at-least-32-bytes-long", "v1").unwrap();
        let other_vault =
            EnvelopeVault::new("other-master-key-at-least-32-bytes-long", "v1").unwrap();
        let aad = sample_aad();
        let envelope = vault.encrypt(b"upstream-secret", &aad).unwrap();

        for idx in [0, 1, 20, 62, envelope.len() - 1] {
            let mut tampered = envelope.clone();
            tampered[idx] ^= 0x01;
            assert!(vault.decrypt(&tampered, &aad).is_err(), "index {idx}");
        }

        let mut wrong_org = aad.clone();
        wrong_org.organization_id = Uuid::new_v4();
        assert!(vault.decrypt(&envelope, &wrong_org).is_err());

        let mut wrong_conn = aad.clone();
        wrong_conn.connection_id = Uuid::new_v4();
        assert!(vault.decrypt(&envelope, &wrong_conn).is_err());

        let mut wrong_ver = aad.clone();
        wrong_ver.key_version = "v2".to_owned();
        assert!(vault.decrypt(&envelope, &wrong_ver).is_err());

        assert!(other_vault.decrypt(&envelope, &aad).is_err());
    }

    #[test]
    fn resolves_master_keys_and_hashes_api_keys_consistently() {
        assert_eq!(
            resolve_master_key(None, false).unwrap().as_str(),
            DEV_FALLBACK_MASTER_KEY
        );
        assert!(resolve_master_key(None, true).is_err());
        assert!(resolve_master_key(Some(PLACEHOLDER_MASTER_KEY), true).is_err());
        assert!(resolve_master_key(Some("short-key"), false).is_err());

        let mk = resolve_master_key(Some("production-master-key-at-least-32-bytes"), true).unwrap();
        let pepper_a = derive_api_key_pepper(&mk).unwrap();
        let pepper_b = derive_api_key_pepper(&mk).unwrap();
        assert_eq!(pepper_a.as_slice(), pepper_b.as_slice());

        let h1 = hash_api_key("apm_prd_abc123_secret", &pepper_a);
        let h2 = hash_api_key("apm_prd_abc123_secret", &pepper_a);
        assert_eq!(h1, h2);
        assert!(h1.starts_with("hmac-sha256-v1:"));
        assert_eq!(h1.len(), "hmac-sha256-v1:".len() + 64);
        assert!(!h1.contains("apm_prd_abc123_secret"));

        let app_1 = Uuid::new_v4();
        let app_2 = Uuid::new_v4();
        let p1 = hash_app_password(app_1, "ipreport-pass-123", &pepper_a);
        let p2 = hash_app_password(app_1, "ipreport-pass-123", &pepper_a);
        let p3 = hash_app_password(app_2, "ipreport-pass-123", &pepper_a);
        assert_eq!(p1, p2);
        assert_ne!(p1, p3);
        assert!(!p1.contains("ipreport-pass-123"));
    }
}
