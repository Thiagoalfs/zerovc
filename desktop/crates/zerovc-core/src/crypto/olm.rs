//! ZeroVC Opt-in E2EE - 1:1 Olm Session Management.
//!
//! Mirrors `client/src/crypto/olmSession.ts`:
//! - `create_outbound_session` & `create_inbound_session`
//! - `OlmEncryptedPayload` (`olm_v: 1`, `type: 0 | 1`, `body`, `sender_identity_key`)
//! - Session encrypt/decrypt & encrypted pickle/unpickle

use serde::{de::DeserializeOwned, Deserialize, Serialize};
use serde_json::Value;
use vodozemac::{
    base64_decode, base64_encode,
    olm::{OlmMessage, Session, SessionPickle},
};
use zeroize::Zeroizing;

use super::{identity::DeviceIdentity, CryptoError, Result};

/// Olm message type (`0` = PreKey, `1` = Normal).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[repr(u8)]
pub enum OlmMessageType {
    PreKey = 0,
    Normal = 1,
}

impl TryFrom<u8> for OlmMessageType {
    type Error = CryptoError;

    fn try_from(value: u8) -> Result<Self> {
        match value {
            0 => Ok(Self::PreKey),
            1 => Ok(Self::Normal),
            other => Err(CryptoError::InvalidInput(format!(
                "Invalid Olm message type {other}: expected 0 (PreKey) or 1 (Normal)"
            ))),
        }
    }
}

/// Wire payload for Olm-encrypted to-device messages (`client/src/crypto/olmSession.ts`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OlmEncryptedPayload {
    pub olm_v: u8,
    #[serde(rename = "type")]
    pub msg_type: u8,
    pub body: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sender_identity_key: Option<String>,
}

/// Checks whether a JSON value has valid Olm-encrypted to-device fields (`type` 0|1 and non-empty `body`).
pub fn is_olm_encrypted_payload(payload: &Value) -> bool {
    let Some(obj) = payload.as_object() else {
        return false;
    };
    let valid_type = matches!(obj.get("type").and_then(Value::as_u64), Some(0 | 1));
    let valid_body = obj
        .get("body")
        .and_then(Value::as_str)
        .is_some_and(|s| !s.is_empty());
    valid_type && valid_body
}

/// Result returned when establishing a new inbound Olm session from a PreKey message.
pub struct InboundOlmResult {
    pub session: OlmSession,
    pub plaintext: Vec<u8>,
    pub sender_identity_key: String,
}

/// Wrapper around `vodozemac::olm::Session`.
pub struct OlmSession {
    inner: Session,
}

impl OlmSession {
    pub(crate) fn from_raw(session: Session) -> Self {
        Self { inner: session }
    }

    pub fn session_id(&self) -> String {
        self.inner.session_id()
    }

    pub fn has_received_message(&self) -> bool {
        self.inner.has_received_message()
    }

    /// Encrypts plaintext bytes and returns `(OlmMessageType, base64_body)`.
    pub fn encrypt(&mut self, plaintext: &[u8]) -> (OlmMessageType, String) {
        let msg = self.inner.encrypt(plaintext);
        let (msg_type, bytes) = msg.to_parts();
        let ty = if msg_type == 0 {
            OlmMessageType::PreKey
        } else {
            OlmMessageType::Normal
        };
        (ty, base64_encode(bytes))
    }

    /// Serializes `payload` as JSON, encrypts it, and wraps it in `OlmEncryptedPayload`.
    pub fn encrypt_json<T: Serialize>(
        &mut self,
        payload: &T,
        sender_identity_key: Option<&str>,
    ) -> Result<OlmEncryptedPayload> {
        let plaintext = Zeroizing::new(serde_json::to_vec(payload)?);
        let (ty, body) = self.encrypt(&plaintext);
        Ok(OlmEncryptedPayload {
            olm_v: 1,
            msg_type: ty as u8,
            body,
            sender_identity_key: sender_identity_key.map(str::to_owned),
        })
    }

    /// Decrypts a Base64-encoded Olm message (`PreKey` or `Normal`).
    pub fn decrypt(&mut self, msg_type: OlmMessageType, body_b64: &str) -> Result<Vec<u8>> {
        let raw = base64_decode(body_b64)
            .map_err(|e| CryptoError::Vodozemac(format!("Invalid Olm base64 body: {e}")))?;
        let olm_msg = OlmMessage::from_parts(msg_type as usize, &raw)
            .map_err(|e| CryptoError::Vodozemac(format!("Malformed Olm message: {e}")))?;
        self.inner
            .decrypt(&olm_msg)
            .map_err(|e| CryptoError::Vodozemac(format!("Olm decryption failed: {e}")))
    }

    /// Decrypts an `OlmEncryptedPayload` (Normal message on existing session) and parses JSON `T`.
    pub fn decrypt_payload<T: DeserializeOwned>(&mut self, payload: &OlmEncryptedPayload) -> Result<T> {
        let ty = OlmMessageType::try_from(payload.msg_type)?;
        let plaintext = Zeroizing::new(self.decrypt(ty, &payload.body)?);
        Ok(serde_json::from_slice(&plaintext)?)
    }

    /// Encrypts the session state into a vodozemac pickle using a 32-byte key.
    pub fn to_encrypted_pickle(&self, pickle_key: &Zeroizing<[u8; 32]>) -> String {
        self.inner.pickle().encrypt(pickle_key)
    }

    /// Restores an `OlmSession` from an encrypted vodozemac pickle.
    pub fn from_encrypted_pickle(
        ciphertext: &str,
        pickle_key: &Zeroizing<[u8; 32]>,
    ) -> Result<Self> {
        let pickle = SessionPickle::from_encrypted(ciphertext, pickle_key)
            .map_err(|e| CryptoError::Vodozemac(format!("Olm session unpickle failed: {e}")))?;
        Ok(Self {
            inner: Session::from_pickle(pickle),
        })
    }
}

/// Creates an outbound 1:1 Olm session from a peer's Curve25519 identity key and claimed OTK.
pub fn create_outbound_session(
    identity: &DeviceIdentity,
    peer_curve25519_b64: &str,
    peer_otk_b64: &str,
) -> Result<OlmSession> {
    identity.create_outbound_session(peer_curve25519_b64, peer_otk_b64)
}

/// Creates an inbound 1:1 Olm session from an incoming PreKey message body.
pub fn create_inbound_session(
    identity: &mut DeviceIdentity,
    prekey_body_b64: &str,
    expected_sender_curve25519_b64: Option<&str>,
) -> Result<InboundOlmResult> {
    identity.create_inbound_session(prekey_body_b64, expected_sender_curve25519_b64)
}
