//! ZeroVC Opt-in E2EE - Device Identity backed by `vodozemac::olm::Account`.
//!
//! Mirrors `client/src/crypto/identity.ts` and `client/src/crypto/deviceManager.ts`:
//! - Curve25519 + Ed25519 device identity keys
//! - One-Time Key (OTK) and fallback key generation & publication tracking
//! - Ed25519 signing (including canonical `zerovc:device:<curve>:<ed>` device binding)
//! - Encrypted pickle/unpickle with a 32-byte key wrapped in `Zeroizing<[u8; 32]>`

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use vodozemac::{
    olm::{Account, AccountPickle, PreKeyMessage, SessionConfig},
    Curve25519PublicKey, Ed25519PublicKey,
};
use zeroize::Zeroizing;

use super::{
    olm::{InboundOlmResult, OlmSession},
    CryptoError, Result,
};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceIdentityKeys {
    pub curve25519: String,
    pub ed25519: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnpublishedKeys {
    pub one_time_keys: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fallback_key: Option<BTreeMap<String, String>>,
}

/// Native Olm device identity backed by `vodozemac::olm::Account`.
pub struct DeviceIdentity {
    account: Account,
}

impl Default for DeviceIdentity {
    fn default() -> Self {
        Self::new()
    }
}

impl DeviceIdentity {
    /// Creates a new `DeviceIdentity` and generates an initial fallback key (matching `identity.ts`).
    pub fn new() -> Self {
        let mut account = Account::new();
        account.generate_fallback_key();
        Self { account }
    }

    /// Wraps an existing `vodozemac::olm::Account`.
    pub fn from_account(account: Account) -> Self {
        Self { account }
    }

    /// Restores a `DeviceIdentity` from an encrypted vodozemac pickle using a 32-byte key.
    pub fn from_encrypted_pickle(
        ciphertext: &str,
        pickle_key: &Zeroizing<[u8; 32]>,
    ) -> Result<Self> {
        let pickle = AccountPickle::from_encrypted(ciphertext, pickle_key)
            .map_err(|e| CryptoError::Vodozemac(format!("Account unpickle failed: {e}")))?;
        Ok(Self {
            account: Account::from_pickle(pickle),
        })
    }

    /// Serializes and encrypts the account state into a vodozemac pickle.
    pub fn to_encrypted_pickle(&self, pickle_key: &Zeroizing<[u8; 32]>) -> String {
        self.account.pickle().encrypt(pickle_key)
    }

    /// Returns the public Curve25519 and Ed25519 identity keys as Base64 strings.
    pub fn identity_keys(&self) -> DeviceIdentityKeys {
        let keys = self.account.identity_keys();
        DeviceIdentityKeys {
            curve25519: keys.curve25519.to_base64(),
            ed25519: keys.ed25519.to_base64(),
        }
    }

    pub fn curve25519_key(&self) -> Curve25519PublicKey {
        self.account.curve25519_key()
    }

    pub fn ed25519_key(&self) -> Ed25519PublicKey {
        self.account.ed25519_key()
    }

    /// Generates `count` new One-Time Keys (OTKs) and returns all currently unpublished OTKs & fallback key.
    pub fn generate_one_time_keys(&mut self, count: usize) -> UnpublishedKeys {
        self.account.generate_one_time_keys(count);
        self.unpublished_keys()
    }

    /// Returns currently unpublished OTKs and fallback key without generating new ones.
    pub fn unpublished_keys(&self) -> UnpublishedKeys {
        let otks: BTreeMap<String, String> = self
            .account
            .one_time_keys()
            .into_iter()
            .map(|(id, key)| (id.to_base64(), key.to_base64()))
            .collect();

        let fallback: BTreeMap<String, String> = self
            .account
            .fallback_key()
            .into_iter()
            .map(|(id, key)| (id.to_base64(), key.to_base64()))
            .collect();

        UnpublishedKeys {
            one_time_keys: otks,
            fallback_key: if fallback.is_empty() {
                None
            } else {
                Some(fallback)
            },
        }
    }

    /// Marks all currently unpublished OTKs and fallback key as published.
    pub fn mark_keys_as_published(&mut self) {
        self.account.mark_keys_as_published();
    }

    /// Returns the total number of stored private one-time keys.
    pub fn stored_one_time_key_count(&self) -> usize {
        self.account.stored_one_time_key_count()
    }

    /// Signs arbitrary bytes using the device's Ed25519 identity key (Base64 signature).
    pub fn sign(&self, message: &[u8]) -> String {
        self.account.sign(message).to_base64()
    }

    /// Constructs the canonical device registration signing message (`zerovc:device:<curve>:<ed>`).
    pub fn canonical_device_message(curve25519_key: &str, ed25519_key: &str) -> String {
        format!("zerovc:device:{curve25519_key}:{ed25519_key}")
    }

    /// Signs this device's Curve25519 + Ed25519 identity binding for `POST /api/e2ee/devices`.
    pub fn sign_device_keys(&self) -> String {
        let keys = self.identity_keys();
        let msg = Self::canonical_device_message(&keys.curve25519, &keys.ed25519);
        self.sign(msg.as_bytes())
    }

    /// Creates an outbound 1:1 Olm session using `SessionConfig::version_1()` (matching `@kinsh/vodozemac-wasm`).
    pub fn create_outbound_session(
        &self,
        peer_curve25519_b64: &str,
        peer_otk_b64: &str,
    ) -> Result<OlmSession> {
        let peer_identity = Curve25519PublicKey::from_base64(peer_curve25519_b64)
            .map_err(|e| CryptoError::InvalidKey(format!("Invalid peer Curve25519 key: {e}")))?;
        let peer_otk = Curve25519PublicKey::from_base64(peer_otk_b64)
            .map_err(|e| CryptoError::InvalidKey(format!("Invalid peer OTK: {e}")))?;

        let session = self.account.create_outbound_session(
            SessionConfig::version_1(),
            peer_identity,
            peer_otk,
        );
        Ok(OlmSession::from_raw(session))
    }

    /// Creates an inbound 1:1 Olm session from a Base64 PreKey message, consuming the used OTK.
    ///
    /// If `expected_sender_curve25519_b64` is provided, verifies the embedded sender identity key matches.
    pub fn create_inbound_session(
        &mut self,
        prekey_body_b64: &str,
        expected_sender_curve25519_b64: Option<&str>,
    ) -> Result<InboundOlmResult> {
        let prekey = PreKeyMessage::from_base64(prekey_body_b64)
            .map_err(|e| CryptoError::Vodozemac(format!("Invalid Olm PreKeyMessage: {e}")))?;

        let embedded_identity = prekey.identity_key();
        let expected_identity = match expected_sender_curve25519_b64 {
            Some(b64) => Curve25519PublicKey::from_base64(b64)
                .map_err(|e| CryptoError::InvalidKey(format!("Invalid expected Curve25519 key: {e}")))?,
            None => embedded_identity,
        };

        let result = self
            .account
            .create_inbound_session(expected_identity, &prekey)
            .map_err(|e| CryptoError::Vodozemac(format!("Failed to create inbound Olm session: {e}")))?;

        Ok(InboundOlmResult {
            session: OlmSession::from_raw(result.session),
            plaintext: result.plaintext,
            sender_identity_key: embedded_identity.to_base64(),
        })
    }
}
