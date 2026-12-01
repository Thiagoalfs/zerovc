//! ZeroVC Opt-in E2EE - Client-Side Attachments (AES-256-GCM).
//!
//! Mirrors `client/src/crypto/attachments.ts`:
//! - Ephemeral 256-bit (32-byte) AES-GCM key (Base64 standard)
//! - Random 96-bit (12-byte) IV (Base64 standard)
//! - SHA-256 lowercase hex digest over ciphertext verified before decryption

use aes_gcm::{
    aead::{Aead, KeyInit},
    Aes256Gcm, Nonce,
};
use base64::{engine::general_purpose::STANDARD, Engine};
use zeroize::Zeroizing;

use super::{random_bytes, sha256_hex, CryptoError, Result};

/// Encrypted attachment blob and metadata packaged into `EnvelopeV1::attachments`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EncryptedAttachment {
    pub ciphertext: Vec<u8>,
    pub key: String,
    pub iv: String,
    pub sha256: String,
    pub size: usize,
    pub name: String,
    pub mime: String,
}

/// Computes lowercase 64-character hex SHA-256 digest of raw bytes.
pub fn compute_sha256_hex(data: &[u8]) -> String {
    sha256_hex(data)
}

/// Encrypts attachment bytes with a fresh 256-bit AES-GCM key and 96-bit IV.
pub fn encrypt_attachment(
    data: &[u8],
    filename: &str,
    mime_type: &str,
) -> Result<EncryptedAttachment> {
    let key_bytes = random_bytes::<32>()?;
    let iv_bytes = random_bytes::<12>()?;

    let cipher = Aes256Gcm::new_from_slice(&*key_bytes)
        .map_err(|e| CryptoError::AesGcm(format!("Invalid AES-256-GCM key: {e}")))?;
    let nonce = Nonce::from_slice(&*iv_bytes);

    let ciphertext = cipher
        .encrypt(nonce, data)
        .map_err(|e| CryptoError::AesGcm(format!("Attachment encryption failed: {e}")))?;

    let sha256 = sha256_hex(&ciphertext);
    let mime = if mime_type.is_empty() {
        "application/octet-stream".to_owned()
    } else {
        mime_type.to_owned()
    };

    Ok(EncryptedAttachment {
        ciphertext,
        key: STANDARD.encode(&*key_bytes),
        iv: STANDARD.encode(&*iv_bytes),
        sha256,
        size: data.len(),
        name: filename.to_owned(),
        mime,
    })
}

/// Verifies SHA-256 integrity of `ciphertext` and decrypts with AES-256-GCM.
pub fn decrypt_attachment(
    ciphertext: &[u8],
    key_b64: &str,
    iv_b64: &str,
    expected_sha256_hex: &str,
) -> Result<Vec<u8>> {
    let computed_hash = sha256_hex(ciphertext);
    if !computed_hash.eq_ignore_ascii_case(expected_sha256_hex) {
        return Err(CryptoError::IntegrityMismatch(format!(
            "Attachment SHA-256 mismatch: expected {}, got {}",
            expected_sha256_hex.to_ascii_lowercase(),
            computed_hash
        )));
    }

    let key_vec = Zeroizing::new(STANDARD.decode(key_b64)?);
    if key_vec.len() != 32 {
        return Err(CryptoError::InvalidKey(format!(
            "Attachment AES key must be 32 bytes, got {}",
            key_vec.len()
        )));
    }

    let iv_vec = STANDARD.decode(iv_b64)?;
    if iv_vec.len() != 12 {
        return Err(CryptoError::InvalidKey(format!(
            "Attachment AES-GCM IV must be 12 bytes, got {}",
            iv_vec.len()
        )));
    }

    let cipher = Aes256Gcm::new_from_slice(&key_vec)
        .map_err(|e| CryptoError::AesGcm(format!("Invalid AES-256-GCM key: {e}")))?;
    let nonce = Nonce::from_slice(&iv_vec);

    cipher
        .decrypt(nonce, ciphertext)
        .map_err(|e| CryptoError::AesGcm(format!("Attachment decryption failed: {e}")))
}
