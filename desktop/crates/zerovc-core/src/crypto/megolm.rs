//! ZeroVC Opt-in E2EE - Megolm Group Session Management.
//!
//! Mirrors `client/src/crypto/megolmSession.ts` using `SessionConfig::version_1()`
//! (AES-256 + truncated 8-byte HMAC) for 100% wire compatibility with `@kinsh/vodozemac-wasm`.

use serde::{Deserialize, Serialize};
use vodozemac::megolm::{
    ExportedSessionKey, GroupSession, GroupSessionPickle, InboundGroupSession,
    InboundGroupSessionPickle, MegolmMessage, SessionConfig, SessionKey,
};
use zeroize::Zeroizing;

use super::{
    envelope::{parse_envelope, serialize_envelope, E2eeMeta, EnvelopeV1, MEGOLM_ALGORITHM},
    roster::ConversationType,
    sha256_hex, CryptoError, Result,
};

pub const MAX_SESSION_MESSAGES: u32 = 100;
pub const MAX_SESSION_AGE_SECS: u64 = 7 * 24 * 60 * 60;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RoomKeyToDevicePayload {
    pub msg_type: String,
    pub conversation_type: ConversationType,
    pub conversation_id: String,
    pub session_id: String,
    pub session_key: String,
    pub epoch: u64,
    pub sender_device_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeyRequestToDevicePayload {
    pub msg_type: String,
    pub conversation_type: ConversationType,
    pub conversation_id: String,
    pub session_id: String,
    pub epoch: u64,
    pub requester_device_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EncryptedMegolmMessage {
    pub ciphertext: String,
    pub meta: E2eeMeta,
}

/// Outbound Megolm group session (`vodozemac::megolm::GroupSession`).
pub struct OutboundMegolmSession {
    inner: GroupSession,
}

impl Default for OutboundMegolmSession {
    fn default() -> Self {
        Self::new()
    }
}

impl OutboundMegolmSession {
    /// Creates a new outbound Megolm session configured with `SessionConfig::version_1()`.
    pub fn new() -> Self {
        Self {
            inner: GroupSession::new(SessionConfig::version_1()),
        }
    }

    pub fn session_id(&self) -> String {
        self.inner.session_id()
    }

    pub const fn message_index(&self) -> u32 {
        self.inner.message_index()
    }

    /// Exports the signed `SessionKey` as Base64 for Olm distribution and self-inbound import.
    pub fn session_key(&self) -> String {
        self.inner.session_key().to_base64()
    }

    /// Returns `true` if the session should be rotated due to epoch change, >= 100 messages, or >= 7 days age.
    pub fn should_rotate(
        &self,
        session_epoch: u64,
        current_epoch: u64,
        created_at_secs: u64,
        now_secs: u64,
    ) -> bool {
        session_epoch != current_epoch
            || self.message_index() >= MAX_SESSION_MESSAGES
            || now_secs.saturating_sub(created_at_secs) >= MAX_SESSION_AGE_SECS
    }

    /// Encrypts raw plaintext bytes and returns `(base64_ciphertext, msg_index)`.
    pub fn encrypt_bytes(&mut self, plaintext: &[u8]) -> (String, u32) {
        let msg_index = self.inner.message_index();
        let ciphertext = self.inner.encrypt(plaintext).to_base64();
        (ciphertext, msg_index)
    }

    /// Serializes `envelope` canonically, encrypts it, and builds wire `E2eeMeta`.
    pub fn encrypt_envelope(
        &mut self,
        envelope: &EnvelopeV1,
        current_epoch: u64,
        sender_device_id: &str,
    ) -> Result<EncryptedMegolmMessage> {
        let canonical = Zeroizing::new(serialize_envelope(envelope)?);
        let (ciphertext, msg_index) = self.encrypt_bytes(canonical.as_bytes());
        let ciphertext_hash = sha256_hex(ciphertext.as_bytes());

        let meta = E2eeMeta {
            v: 1,
            alg: MEGOLM_ALGORITHM.to_owned(),
            session_id: self.session_id(),
            sender_device_id: sender_device_id.to_owned(),
            msg_index,
            epoch: current_epoch,
            ciphertext_hash,
        };

        Ok(EncryptedMegolmMessage { ciphertext, meta })
    }

    pub fn to_encrypted_pickle(&self, pickle_key: &Zeroizing<[u8; 32]>) -> String {
        self.inner.pickle().encrypt(pickle_key)
    }

    pub fn from_encrypted_pickle(
        ciphertext: &str,
        pickle_key: &Zeroizing<[u8; 32]>,
    ) -> Result<Self> {
        let pickle = GroupSessionPickle::from_encrypted(ciphertext, pickle_key)
            .map_err(|e| CryptoError::Vodozemac(format!("Megolm outbound unpickle failed: {e}")))?;
        Ok(Self {
            inner: GroupSession::from_pickle(pickle),
        })
    }
}

/// Inbound Megolm group session (`vodozemac::megolm::InboundGroupSession`).
pub struct InboundMegolmSession {
    inner: InboundGroupSession,
}

impl InboundMegolmSession {
    /// Imports an inbound session from either a signed `SessionKey` (version 2)
    /// or an `ExportedSessionKey` (version 1), matching `megolmSession.ts`.
    pub fn from_session_key(session_key_b64: &str) -> Result<Self> {
        if let Ok(key) = SessionKey::from_base64(session_key_b64) {
            return Ok(Self {
                inner: InboundGroupSession::new(&key, SessionConfig::version_1()),
            });
        }
        Self::from_exported_key(session_key_b64)
    }

    /// Imports an inbound session from an `ExportedSessionKey` Base64 string.
    pub fn from_exported_key(exported_key_b64: &str) -> Result<Self> {
        let exported = ExportedSessionKey::from_base64(exported_key_b64)
            .map_err(|e| CryptoError::Vodozemac(format!("Invalid Megolm session key: {e}")))?;
        Ok(Self {
            inner: InboundGroupSession::import(&exported, SessionConfig::version_1()),
        })
    }

    pub fn session_id(&self) -> String {
        self.inner.session_id()
    }

    pub const fn first_known_index(&self) -> u32 {
        self.inner.first_known_index()
    }

    /// Exports the session key at `index` for cloud backup or key sharing.
    pub fn export_at(&mut self, index: u32) -> Option<String> {
        self.inner.export_at(index).map(|k| k.to_base64())
    }

    /// Exports the session key at its `first_known_index()`.
    pub fn export_at_first_known_index(&self) -> String {
        self.inner.export_at_first_known_index().to_base64()
    }

    /// Decrypts a Base64 Megolm message and optionally enforces `expected_index` anti-replay check.
    pub fn decrypt_bytes(
        &mut self,
        ciphertext_b64: &str,
        expected_index: Option<u32>,
    ) -> Result<(Vec<u8>, u32)> {
        let msg = MegolmMessage::from_base64(ciphertext_b64)
            .map_err(|e| CryptoError::Vodozemac(format!("Invalid Megolm message: {e}")))?;
        let decrypted = self
            .inner
            .decrypt(&msg)
            .map_err(|e| CryptoError::Vodozemac(format!("Megolm decryption failed: {e}")))?;

        if let Some(expected) = expected_index {
            if decrypted.message_index != expected {
                return Err(CryptoError::ReplayOrIndexMismatch {
                    expected,
                    received: decrypted.message_index,
                });
            }
        }

        Ok((decrypted.plaintext, decrypted.message_index))
    }

    /// Decrypts a Base64 Megolm message, enforces `expected_index`, and parses `EnvelopeV1`.
    pub fn decrypt_envelope(
        &mut self,
        ciphertext_b64: &str,
        expected_index: u32,
    ) -> Result<EnvelopeV1> {
        let (plaintext, _) = self.decrypt_bytes(ciphertext_b64, Some(expected_index))?;
        let text = String::from_utf8(plaintext)
            .map_err(|e| CryptoError::InvalidInput(format!("Decrypted envelope is not UTF-8: {e}")))?;
        parse_envelope(&text)
    }

    pub fn to_encrypted_pickle(&self, pickle_key: &Zeroizing<[u8; 32]>) -> String {
        self.inner.pickle().encrypt(pickle_key)
    }

    pub fn from_encrypted_pickle(
        ciphertext: &str,
        pickle_key: &Zeroizing<[u8; 32]>,
    ) -> Result<Self> {
        let pickle = InboundGroupSessionPickle::from_encrypted(ciphertext, pickle_key)
            .map_err(|e| CryptoError::Vodozemac(format!("Megolm inbound unpickle failed: {e}")))?;
        Ok(Self {
            inner: InboundGroupSession::from_pickle(pickle),
        })
    }
}
