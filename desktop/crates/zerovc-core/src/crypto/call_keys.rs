//! ZeroVC Opt-in E2EE - Voice/Video Call Key State Machine, HKDF-SHA256 & Ratchet.
//!
//! Mirrors `client/src/crypto/callKeys.ts` and `client/src/lib/livekitE2EE.ts`:
//! - Deterministic distributor election (`min_lex(device_id)`)
//! - 256-bit call keys + HKDF-SHA256 derivation & ratcheting (`LK_RATCHET_SALT_V1`)
//! - Key slots modulo 16 (`key_index % 16`) compatible with `zerovc-media`'s `IndexedE2EEKeyProvider`
//! - Four security guards on incoming `call_key` payloads (echo, rogue distributor, authorized
//!   sender + failover successor, monotonic `key_index` / `epoch`)

use std::collections::BTreeSet;

use base64::{engine::general_purpose::STANDARD, Engine};
use hkdf::Hkdf;
use serde::{Deserialize, Serialize};
use sha2::Sha256;
use zeroize::Zeroizing;

use super::{random_bytes, CryptoError, Result};

/// LiveKit E2EE ratchet salt matching `client/src/lib/livekitE2EE.ts`.
pub const LIVEKIT_RATCHET_SALT: &[u8] = b"LK_RATCHET_SALT_V1";

/// Default LiveKit keyring size (16 slots: `0..16`).
pub const CALL_KEYRING_SIZE: u32 = 16;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum CallKeyState {
    NoKey,
    Generating,
    Distributing,
    Active,
    Rotating,
    Requesting,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CallKeyToDevicePayload {
    pub msg_type: String,
    pub call_id: String,
    pub key: String,
    pub key_index: u32,
    pub epoch: u64,
    pub sender_device_id: String,
}

/// Output produced whenever a call key is generated, ratcheted, or received for media encryption.
#[derive(Clone)]
pub struct CallKeyUpdate {
    pub key: Zeroizing<[u8; 32]>,
    pub key_index: u32,
    pub key_slot: u8,
    pub epoch: u64,
}

/// Deterministically elects the call key distributor: lexicographical minimum of non-empty device IDs.
pub fn elect_distributor(device_ids: &[String]) -> Option<String> {
    device_ids
        .iter()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .min()
        .map(str::to_owned)
}

/// Computes the LiveKit keyring slot (`0..16`) for a monotonic `key_index`.
pub const fn key_slot(key_index: u32) -> u8 {
    (key_index % CALL_KEYRING_SIZE) as u8
}

/// Generates a random 256-bit (32-byte) call key.
pub fn generate_call_key() -> Result<Zeroizing<[u8; 32]>> {
    random_bytes::<32>()
}

/// Derives a 256-bit call key from input key material using HKDF-SHA256.
pub fn derive_call_key_hkdf(ikm: &[u8], salt: &[u8], info: &[u8]) -> Result<Zeroizing<[u8; 32]>> {
    let hk = Hkdf::<Sha256>::new(Some(salt), ikm);
    let mut out = Zeroizing::new([0u8; 32]);
    hk.expand(info, &mut *out)
        .map_err(|e| CryptoError::Hkdf(format!("HKDF-SHA256 expand failed: {e}")))?;
    Ok(out)
}

/// Deterministically ratchets an existing 32-byte call key using HKDF-SHA256 and `LK_RATCHET_SALT_V1`.
pub fn ratchet_call_key(current_key: &[u8; 32], next_key_index: u32) -> Result<Zeroizing<[u8; 32]>> {
    let info = format!("zerovc:call_ratchet:{next_key_index}");
    derive_call_key_hkdf(current_key, LIVEKIT_RATCHET_SALT, info.as_bytes())
}

/// Stateful call key lifecycle manager matching `CallKeyManager` in `client/src/crypto/callKeys.ts`.
pub struct CallKeyManager {
    state: CallKeyState,
    call_id: Option<String>,
    my_device_id: Option<String>,
    distributor_device_id: Option<String>,
    connected_devices: BTreeSet<String>,
    current_key: Option<Zeroizing<[u8; 32]>>,
    key_index: u32,
    epoch: u64,
}

impl Default for CallKeyManager {
    fn default() -> Self {
        Self::new()
    }
}

impl CallKeyManager {
    pub fn new() -> Self {
        Self {
            state: CallKeyState::NoKey,
            call_id: None,
            my_device_id: None,
            distributor_device_id: None,
            connected_devices: BTreeSet::new(),
            current_key: None,
            key_index: 0,
            epoch: 0,
        }
    }

    pub const fn state(&self) -> CallKeyState {
        self.state
    }

    pub fn call_id(&self) -> Option<&str> {
        self.call_id.as_deref()
    }

    pub fn my_device_id(&self) -> Option<&str> {
        self.my_device_id.as_deref()
    }

    pub fn distributor_device_id(&self) -> Option<&str> {
        self.distributor_device_id.as_deref()
    }

    pub fn is_distributor(&self) -> bool {
        matches!(
            (&self.my_device_id, &self.distributor_device_id),
            (Some(mine), Some(dist)) if mine == dist
        )
    }

    pub const fn key_index(&self) -> u32 {
        self.key_index
    }

    pub const fn key_slot(&self) -> u8 {
        key_slot(self.key_index)
    }

    pub const fn epoch(&self) -> u64 {
        self.epoch
    }

    pub fn current_key(&self) -> Option<&[u8; 32]> {
        self.current_key.as_deref()
    }

    pub fn connected_devices(&self) -> Vec<String> {
        self.connected_devices.iter().cloned().collect()
    }

    /// Starts call key management for a call. Returns `Some(CallKeyUpdate)` if this device is
    /// elected distributor and generates the initial key; otherwise enters `Requesting`.
    pub fn start_call(
        &mut self,
        call_id: &str,
        my_device_id: &str,
        connected_device_ids: &[String],
    ) -> Result<Option<CallKeyUpdate>> {
        self.end_call();

        self.call_id = Some(call_id.to_owned());
        self.my_device_id = Some(my_device_id.to_owned());

        for id in std::iter::once(my_device_id).chain(connected_device_ids.iter().map(String::as_str))
        {
            let trimmed = id.trim();
            if !trimmed.is_empty() {
                self.connected_devices.insert(trimmed.to_owned());
            }
        }

        self.distributor_device_id = self.connected_devices.iter().next().cloned();

        if self.is_distributor() {
            Ok(Some(self.generate_new_key()?))
        } else {
            self.state = CallKeyState::Requesting;
            Ok(None)
        }
    }

    /// Handles a participant joining (backward secrecy: distributor rotates key).
    pub fn handle_participant_joined(&mut self, device_id: &str) -> Result<Option<CallKeyUpdate>> {
        if self.call_id.is_none() || device_id.trim().is_empty() {
            return Ok(None);
        }
        if !self.connected_devices.insert(device_id.trim().to_owned()) {
            return Ok(None);
        }

        let prev_distributor = self.distributor_device_id.clone();
        self.distributor_device_id = self.connected_devices.iter().next().cloned();

        if self.is_distributor() {
            if prev_distributor.as_deref() != self.my_device_id.as_deref() {
                Ok(Some(self.generate_new_key()?))
            } else {
                Ok(Some(self.rotate_key()?))
            }
        } else {
            if self.state == CallKeyState::NoKey {
                self.state = CallKeyState::Requesting;
            }
            Ok(None)
        }
    }

    /// Handles a participant leaving (forward secrecy: distributor rotates or successor takes over).
    pub fn handle_participant_left(&mut self, device_id: &str) -> Result<Option<CallKeyUpdate>> {
        if self.call_id.is_none() || device_id.trim().is_empty() {
            return Ok(None);
        }
        if !self.connected_devices.remove(device_id.trim()) {
            return Ok(None);
        }

        if self.connected_devices.is_empty() {
            self.end_call();
            return Ok(None);
        }

        let prev_distributor = self.distributor_device_id.clone();
        self.distributor_device_id = self.connected_devices.iter().next().cloned();

        if self.is_distributor() {
            if prev_distributor.as_deref() != self.my_device_id.as_deref() {
                Ok(Some(self.generate_new_key()?))
            } else {
                Ok(Some(self.rotate_key()?))
            }
        } else {
            Ok(None)
        }
    }

    /// Generates a fresh 256-bit call key as distributor and advances `key_index` and `epoch`.
    pub fn rotate_key(&mut self) -> Result<CallKeyUpdate> {
        if self.call_id.is_none() || !self.is_distributor() {
            return Err(CryptoError::InvalidInput(
                "Only active call distributor can rotate call key".to_owned(),
            ));
        }
        self.state = CallKeyState::Rotating;
        self.generate_new_key()
    }

    /// Performs a local HKDF-SHA256 ratchet step on the current key (for key ratcheting).
    pub fn ratchet_in_place(&mut self) -> Result<CallKeyUpdate> {
        let current = self.current_key.as_ref().ok_or_else(|| {
            CryptoError::InvalidInput("Cannot ratchet call key before key is active".to_owned())
        })?;
        let next_index = self.key_index.saturating_add(1);
        let ratcheted = ratchet_call_key(current, next_index)?;

        self.current_key = Some(ratcheted.clone());
        self.key_index = next_index;
        self.epoch = self.epoch.saturating_add(1);
        self.state = CallKeyState::Active;

        Ok(CallKeyUpdate {
            key: ratcheted,
            key_index: self.key_index,
            key_slot: key_slot(self.key_index),
            epoch: self.epoch,
        })
    }

    /// Builds a `call_key` to-device payload from the active call key.
    pub fn build_to_device_payload(&self) -> Result<CallKeyToDevicePayload> {
        let call_id = self
            .call_id
            .as_ref()
            .ok_or_else(|| CryptoError::InvalidInput("Call not started".to_owned()))?;
        let my_device_id = self
            .my_device_id
            .as_ref()
            .ok_or_else(|| CryptoError::InvalidInput("Device ID not set".to_owned()))?;
        let key = self
            .current_key
            .as_ref()
            .ok_or_else(|| CryptoError::InvalidInput("No active call key".to_owned()))?;

        Ok(CallKeyToDevicePayload {
            msg_type: "call_key".to_owned(),
            call_id: call_id.clone(),
            key: STANDARD.encode(&**key),
            key_index: self.key_index,
            epoch: self.epoch,
            sender_device_id: my_device_id.clone(),
        })
    }

    /// Validates and applies an incoming `call_key` to-device payload, enforcing all 4 security guards.
    ///
    /// Returns `Ok(Some(CallKeyUpdate))` when accepted, `Ok(None)` when ignored/rejected by a guard,
    /// or `Err` on malformed key material.
    pub fn handle_incoming_call_key(
        &mut self,
        payload: &CallKeyToDevicePayload,
    ) -> Result<Option<CallKeyUpdate>> {
        if self.state == CallKeyState::NoKey || self.call_id.is_none() {
            return Ok(None);
        }

        if payload.msg_type != "call_key" {
            return Ok(None);
        }

        // 1. Echo rejection
        if self
            .my_device_id
            .as_deref()
            .is_some_and(|mine| mine == payload.sender_device_id)
        {
            return Ok(None);
        }

        // 2. Distributor self-preservation
        if self.is_distributor() {
            return Ok(None);
        }

        // 3. Authorized sender (or valid failover successor)
        let is_current_distributor = self
            .distributor_device_id
            .as_deref()
            .is_none_or(|d| d == payload.sender_device_id);
        let mut is_failover_distributor = false;

        if !is_current_distributor && payload.key_index > self.key_index {
            if let Some(prev_dist) = &self.distributor_device_id {
                let remaining: Vec<String> = self
                    .connected_devices
                    .iter()
                    .filter(|id| *id != prev_dist)
                    .cloned()
                    .collect();
                if elect_distributor(&remaining).as_deref() == Some(payload.sender_device_id.as_str())
                {
                    is_failover_distributor = true;
                    let old_dist = prev_dist.clone();
                    self.connected_devices.remove(&old_dist);
                    self.distributor_device_id = Some(payload.sender_device_id.clone());
                }
            }
        }

        if !is_current_distributor && !is_failover_distributor {
            return Ok(None);
        }

        if self
            .call_id
            .as_deref()
            .is_some_and(|cid| cid != payload.call_id)
        {
            return Ok(None);
        }

        // 4. Monotonic (key_index, epoch) anti-replay (enforced even when key_index == 0)
        if self.current_key.is_some()
            && (payload.key_index, payload.epoch) <= (self.key_index, self.epoch)
        {
            return Ok(None);
        }

        let decoded = Zeroizing::new(STANDARD.decode(&payload.key)?);
        if decoded.len() != 32 {
            return Err(CryptoError::InvalidKey(format!(
                "Call key must be 32 bytes, got {}",
                decoded.len()
            )));
        }

        let mut key_arr = Zeroizing::new([0u8; 32]);
        key_arr.copy_from_slice(&decoded);

        self.current_key = Some(key_arr.clone());
        self.key_index = payload.key_index;
        self.epoch = payload.epoch;
        self.state = CallKeyState::Active;

        Ok(Some(CallKeyUpdate {
            key: key_arr,
            key_index: self.key_index,
            key_slot: key_slot(self.key_index),
            epoch: self.epoch,
        }))
    }

    /// Zeroizes and discards all ephemeral call keys and resets state to `NoKey`.
    pub fn end_call(&mut self) {
        self.current_key = None; // Zeroizing<[u8; 32]> zeroizes on drop
        self.call_id = None;
        self.my_device_id = None;
        self.distributor_device_id = None;
        self.connected_devices.clear();
        self.key_index = 0;
        self.epoch = 0;
        self.state = CallKeyState::NoKey;
    }

    fn generate_new_key(&mut self) -> Result<CallKeyUpdate> {
        self.state = CallKeyState::Generating;
        let key = generate_call_key()?;
        self.current_key = Some(key.clone());
        self.key_index = self.key_index.saturating_add(1);
        self.epoch = self.epoch.saturating_add(1);
        self.state = CallKeyState::Active;

        Ok(CallKeyUpdate {
            key,
            key_index: self.key_index,
            key_slot: key_slot(self.key_index),
            epoch: self.epoch,
        })
    }
}
