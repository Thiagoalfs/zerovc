//! Encrypted Megolm Session Key Cloud Backup Formatting & Codec.
//!
//! Mirrors `client/src/crypto/backupManager.ts`.

use std::collections::HashSet;

use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use super::{
    recovery::{
        decrypt_backup_payload, derive_backup_key, encrypt_backup_payload, DEFAULT_BACKUP_SALT,
    },
    Result,
};

/// Single Megolm session entry stored inside the encrypted backup JSON array.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackupSessionItem {
    #[serde(rename = "conversationId")]
    pub conversation_id: String,
    #[serde(rename = "sessionId")]
    pub session_id: String,
    #[serde(rename = "sessionKey")]
    pub session_key: String,
    #[serde(rename = "senderDeviceId", default, skip_serializing_if = "Option::is_none")]
    pub sender_device_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub epoch: Option<u64>,
}

/// Encrypted backup upload payload matching `POST /api/e2ee/backup`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackupUploadPayload {
    pub ciphertext: String,
    pub backup_ciphertext: String,
    pub iv: String,
    pub salt: String,
    pub key_count: usize,
    pub version: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackupStatus {
    pub exists: bool,
    pub version: Option<u32>,
    pub key_count: Option<usize>,
    pub updated_at: Option<String>,
}

/// Serializes and encrypts `sessions` using a 256-bit AES-GCM vault/backup key.
pub fn encrypt_backup_sessions(
    sessions: &[BackupSessionItem],
    backup_key: &[u8; 32],
    salt: Option<&str>,
) -> Result<BackupUploadPayload> {
    if sessions.is_empty() {
        return Ok(BackupUploadPayload {
            ciphertext: String::new(),
            backup_ciphertext: String::new(),
            iv: String::new(),
            salt: String::new(),
            key_count: 0,
            version: 1,
        });
    }

    let plaintext = Zeroizing::new(serde_json::to_vec(sessions)?);
    let envelope = encrypt_backup_payload(&plaintext, backup_key, salt)?;

    Ok(BackupUploadPayload {
        backup_ciphertext: envelope.ciphertext.clone(),
        ciphertext: envelope.ciphertext,
        iv: envelope.iv,
        salt: envelope.salt,
        key_count: sessions.len(),
        version: 1,
    })
}

/// Decrypts and parses a cloud backup payload using a 256-bit AES-GCM vault/backup key.
pub fn decrypt_backup_sessions(
    ciphertext_hex: &str,
    iv_hex: &str,
    backup_key: &[u8; 32],
) -> Result<Vec<BackupSessionItem>> {
    let plaintext = Zeroizing::new(decrypt_backup_payload(ciphertext_hex, iv_hex, backup_key)?);
    let sessions: Vec<BackupSessionItem> = serde_json::from_slice(&plaintext)?;
    Ok(sessions)
}

/// Convenience helper: derives key from Recovery Key via PBKDF2 and encrypts sessions.
pub fn encrypt_backup_with_recovery_key(
    sessions: &[BackupSessionItem],
    recovery_key: &str,
    salt: Option<&str>,
) -> Result<BackupUploadPayload> {
    let salt_str = salt.unwrap_or(DEFAULT_BACKUP_SALT);
    let derived = derive_backup_key(recovery_key, Some(salt_str))?;
    encrypt_backup_sessions(sessions, &derived, Some(salt_str))
}

/// Convenience helper: derives key from Recovery Key via PBKDF2 and decrypts sessions.
pub fn decrypt_backup_with_recovery_key(
    ciphertext_hex: &str,
    iv_hex: &str,
    salt: &str,
    recovery_key: &str,
) -> Result<Vec<BackupSessionItem>> {
    let effective_salt = if salt.is_empty() {
        DEFAULT_BACKUP_SALT
    } else {
        salt
    };
    let derived = derive_backup_key(recovery_key, Some(effective_salt))?;
    decrypt_backup_sessions(ciphertext_hex, iv_hex, &derived)
}

/// Merges two backup session lists, deduplicating by `session_id` while preserving order.
pub fn merge_backup_sessions(
    primary: Vec<BackupSessionItem>,
    existing_remote: Vec<BackupSessionItem>,
) -> Vec<BackupSessionItem> {
    let mut seen = HashSet::new();
    let mut merged = Vec::with_capacity(primary.len() + existing_remote.len());

    for item in primary.into_iter().chain(existing_remote) {
        if !item.conversation_id.is_empty()
            && !item.session_id.is_empty()
            && !item.session_key.is_empty()
            && seen.insert(item.session_id.clone())
        {
            merged.push(item);
        }
    }

    merged
}
