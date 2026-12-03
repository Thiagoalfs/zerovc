//! 256-bit Recovery Key and PBKDF2-HMAC-SHA256 / AES-256-GCM Backup Cryptography.
//!
//! Mirrors `client/src/crypto/recovery.ts` for exact compatibility with the web client:
//! - Recovery key format: `ZVC-XXXXXXXX-XXXXXXXX-XXXXXXXX-XXXXXXXX`
//! - Key derivation: PBKDF2-HMAC-SHA256, 100,000 iterations over normalized uppercase alphanumeric key
//! - Backup payload encryption: AES-256-GCM with 12-byte random IV, hex-encoded ciphertext & IV

use aes_gcm::{
    aead::{Aead, KeyInit},
    Aes256Gcm, Nonce,
};
use base64::{engine::general_purpose::STANDARD, Engine};
use pbkdf2::pbkdf2_hmac;
use serde::{Deserialize, Serialize};
use sha2::Sha256;
use zeroize::Zeroizing;

use super::{bytes_to_hex, hex_to_bytes, random_bytes, CryptoError, Result};

pub const DEFAULT_BACKUP_SALT: &str = "zerovc-e2ee-backup-salt-v1";
pub const VAULT_SALT_SUFFIX: &str = "zerovc-e2ee-vault-salt-v1";
pub const PBKDF2_ITERATIONS: u32 = 100_000;

/// Generated recovery key material (`ZVC-XXXXXXXX-XXXXXXXX-XXXXXXXX-XXXXXXXX` + raw 32 bytes).
#[derive(Clone)]
pub struct RecoveryKeyData {
    pub recovery_key: String,
    pub raw_bytes: Zeroizing<[u8; 32]>,
}

/// Encrypted backup payload envelope (hex-encoded ciphertext and 12-byte IV, matching `recovery.ts`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EncryptedBackupEnvelope {
    pub ciphertext: String,
    pub iv: String,
    pub salt: String,
}

/// Generates a 256-bit CSPRNG Recovery Key formatted as `ZVC-XXXXXXXX-XXXXXXXX-XXXXXXXX-XXXXXXXX`.
pub fn generate_recovery_key() -> Result<RecoveryKeyData> {
    loop {
        let raw_bytes = random_bytes::<32>()?;
        let b64 = Zeroizing::new(STANDARD.encode(&*raw_bytes));
        let clean: String = b64
            .chars()
            .filter(|c| !matches!(c, '/' | '+' | '='))
            .take(32)
            .map(|c| c.to_ascii_uppercase())
            .collect();

        if clean.len() == 32 {
            let formatted = format!(
                "ZVC-{}-{}-{}-{}",
                &clean[0..8],
                &clean[8..16],
                &clean[16..24],
                &clean[24..32]
            );
            return Ok(RecoveryKeyData {
                recovery_key: formatted,
                raw_bytes,
            });
        }
    }
}

/// Normalizes a user-entered Recovery Key into the UTF-8 byte sequence used by PBKDF2.
///
/// Matches `parseRecoveryKey` in `client/src/crypto/recovery.ts`:
/// trims, uppercases, strips leading `ZVC-` and non-alphanumeric characters, requires >= 16 chars.
pub fn parse_recovery_key(formatted: &str) -> Result<Zeroizing<Vec<u8>>> {
    let trimmed = formatted.trim().to_ascii_uppercase();
    let stripped = trimmed.strip_prefix("ZVC-").unwrap_or(&trimmed);
    let clean: String = stripped
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .collect();

    if clean.len() < 16 {
        return Err(CryptoError::InvalidKey(
            "Invalid recovery key format or length".to_owned(),
        ));
    }

    Ok(Zeroizing::new(clean.into_bytes()))
}

/// Derives a 256-bit AES-GCM key from a Recovery Key string using PBKDF2-HMAC-SHA256 (100,000 rounds).
pub fn derive_backup_key(
    recovery_key: &str,
    salt: Option<&str>,
) -> Result<Zeroizing<[u8; 32]>> {
    let key_bytes = parse_recovery_key(recovery_key)?;
    let salt_str = salt.unwrap_or(DEFAULT_BACKUP_SALT);
    Ok(derive_backup_key_from_bytes(&key_bytes, salt_str.as_bytes()))
}

/// Derives a 256-bit AES-GCM key from raw key material and salt bytes using PBKDF2-HMAC-SHA256.
pub fn derive_backup_key_from_bytes(key_bytes: &[u8], salt: &[u8]) -> Zeroizing<[u8; 32]> {
    let mut derived = Zeroizing::new([0u8; 32]);
    pbkdf2_hmac::<Sha256>(key_bytes, salt, PBKDF2_ITERATIONS, &mut *derived);
    derived
}

/// Derives the deterministic Account Vault Key (`<user_id>:zerovc-e2ee-vault-salt-v1`).
pub fn derive_account_vault_key(password: &str, user_id: &str) -> (Zeroizing<[u8; 32]>, String) {
    let salt = format!("{user_id}:{VAULT_SALT_SUFFIX}");
    let raw_bytes = derive_backup_key_from_bytes(password.as_bytes(), salt.as_bytes());
    (raw_bytes, salt)
}

/// Encrypts arbitrary payload bytes with an AES-256-GCM key, returning hex ciphertext and hex 12-byte IV.
pub fn encrypt_backup_payload(
    plaintext: &[u8],
    backup_key: &[u8; 32],
    salt: Option<&str>,
) -> Result<EncryptedBackupEnvelope> {
    let iv = random_bytes::<12>()?;
    let cipher = Aes256Gcm::new_from_slice(backup_key)
        .map_err(|e| CryptoError::AesGcm(format!("Invalid AES-256-GCM key: {e}")))?;
    let nonce = Nonce::from_slice(&*iv);

    let ciphertext = cipher
        .encrypt(nonce, plaintext)
        .map_err(|e| CryptoError::AesGcm(format!("Backup encryption failed: {e}")))?;

    Ok(EncryptedBackupEnvelope {
        ciphertext: bytes_to_hex(&ciphertext),
        iv: bytes_to_hex(&*iv),
        salt: salt.unwrap_or(DEFAULT_BACKUP_SALT).to_owned(),
    })
}

/// Decrypts hex-encoded AES-256-GCM backup ciphertext and IV.
pub fn decrypt_backup_payload(
    ciphertext_hex: &str,
    iv_hex: &str,
    backup_key: &[u8; 32],
) -> Result<Vec<u8>> {
    let iv_bytes = hex_to_bytes(iv_hex)?;
    if iv_bytes.len() != 12 {
        return Err(CryptoError::InvalidKey(format!(
            "Backup AES-GCM IV must be 12 bytes, got {}",
            iv_bytes.len()
        )));
    }
    let ciphertext_bytes = hex_to_bytes(ciphertext_hex)?;

    let cipher = Aes256Gcm::new_from_slice(backup_key)
        .map_err(|e| CryptoError::AesGcm(format!("Invalid AES-256-GCM key: {e}")))?;
    let nonce = Nonce::from_slice(&iv_bytes);

    cipher
        .decrypt(nonce, ciphertext_bytes.as_slice())
        .map_err(|e| CryptoError::AesGcm(format!("Backup decryption failed: {e}")))
}
