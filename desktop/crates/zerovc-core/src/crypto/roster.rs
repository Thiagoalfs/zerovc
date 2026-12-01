//! ZeroVC Opt-in E2EE - Chained Signed Roster Validation & TOFU/Pinned Key Verification.
//!
//! Mirrors `client/src/crypto/rosterManager.ts`:
//! - Canonical JSON signing payload (RFC 8785 key order)
//! - Deterministic SHA-256 `audience_hash` and `prev_roster_hash` chaining
//! - Monotonic version and epoch enforcement
//! - Ed25519 signature verification via `vodozemac::Ed25519PublicKey`
//! - TOFU (Trust On First Use) / pinned device identity key verification

use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};
use vodozemac::{Ed25519PublicKey, Ed25519Signature};

use super::{
    envelope::canonical_json_stringify, identity::DeviceIdentity, sha256_hex, CryptoError, Result,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConversationType {
    Dm,
    DmGroup,
    Channel,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RosterDeviceEntry {
    pub device_id: String,
    pub user_id: String,
    pub curve25519_key: String,
    pub ed25519_key: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SignedRoster {
    pub conversation_type: ConversationType,
    pub conversation_id: String,
    pub version: u64,
    pub epoch: u64,
    pub members: Vec<String>,
    pub devices: Vec<RosterDeviceEntry>,
    pub signer_user_id: String,
    pub signer_device_id: String,
    pub prev_roster_hash: String,
    pub audience_hash: String,
    pub signature: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RosterSigningPayload {
    pub audience_hash: String,
    pub conversation_id: String,
    pub conversation_type: ConversationType,
    pub devices: Vec<RosterDeviceEntry>,
    pub epoch: u64,
    pub members: Vec<String>,
    pub prev_roster_hash: String,
    pub signer_device_id: String,
    pub signer_user_id: String,
    pub version: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RosterValidationResult {
    pub valid: bool,
    pub reason: Option<String>,
}

impl RosterValidationResult {
    fn ok() -> Self {
        Self {
            valid: true,
            reason: None,
        }
    }

    fn err(reason: impl Into<String>) -> Self {
        Self {
            valid: false,
            reason: Some(reason.into()),
        }
    }
}

/// Computes canonical `audience_hash`: `SHA-256(canonicalJson({ devices, members }))`.
pub fn compute_audience_hash(members: &[String], devices: &[RosterDeviceEntry]) -> String {
    let mut sorted_members = members.to_vec();
    sorted_members.sort();
    let mut sorted_devices = devices.to_vec();
    sorted_devices.sort_by(|a, b| a.device_id.cmp(&b.device_id));

    let payload = serde_json::json!({
        "devices": sorted_devices,
        "members": sorted_members,
    });
    sha256_hex(canonical_json_stringify(&payload).as_bytes())
}

/// Extracts canonical signing payload from a `SignedRoster`.
pub fn extract_roster_payload(roster: &SignedRoster) -> RosterSigningPayload {
    let mut sorted_members = roster.members.clone();
    sorted_members.sort();
    let mut sorted_devices = roster.devices.clone();
    sorted_devices.sort_by(|a, b| a.device_id.cmp(&b.device_id));

    RosterSigningPayload {
        audience_hash: roster.audience_hash.clone(),
        conversation_id: roster.conversation_id.clone(),
        conversation_type: roster.conversation_type,
        devices: sorted_devices,
        epoch: roster.epoch,
        members: sorted_members,
        prev_roster_hash: roster.prev_roster_hash.clone(),
        signer_device_id: roster.signer_device_id.clone(),
        signer_user_id: roster.signer_user_id.clone(),
        version: roster.version,
    }
}

/// Computes SHA-256 hex of the canonical signing payload for chaining `prev_roster_hash`.
pub fn compute_roster_payload_hash(roster: &SignedRoster) -> String {
    let payload = extract_roster_payload(roster);
    let val = serde_json::to_value(&payload).expect("RosterSigningPayload is serializable");
    sha256_hex(canonical_json_stringify(&val).as_bytes())
}

/// Verifies a Base64 Ed25519 signature using `vodozemac::Ed25519PublicKey`.
pub fn verify_ed25519_signature(
    pub_key_b64: &str,
    message: &[u8],
    signature_b64: &str,
) -> Result<bool> {
    let pub_key = Ed25519PublicKey::from_base64(pub_key_b64)
        .map_err(|e| CryptoError::InvalidKey(format!("Invalid Ed25519 public key: {e}")))?;
    let sig = Ed25519Signature::from_base64(signature_b64)
        .map_err(|e| CryptoError::InvalidInput(format!("Invalid Ed25519 signature encoding: {e}")))?;
    Ok(pub_key.verify(message, &sig).is_ok())
}

/// Pinned identity keys stored for TOFU / manual verification of peer devices.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PinnedDeviceKeys {
    pub device_id: String,
    pub user_id: String,
    pub curve25519_key: String,
    pub ed25519_key: String,
    pub verified: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TofuOutcome {
    /// Device was not previously known and has now been pinned (TOFU).
    Pinned,
    /// Device matched previously pinned Curve25519 & Ed25519 keys.
    Matched { verified: bool },
    /// Device key changed unexpectedly — potential MITM / key substitution!
    KeyMismatch {
        expected_curve25519: String,
        actual_curve25519: String,
        expected_ed25519: String,
        actual_ed25519: String,
    },
}

/// In-memory TOFU and manually-verified device identity key store.
#[derive(Debug, Default)]
pub struct IdentityKeyPinStore {
    pinned: HashMap<String, PinnedDeviceKeys>,
}

impl IdentityKeyPinStore {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn get(&self, device_id: &str) -> Option<&PinnedDeviceKeys> {
        self.pinned.get(device_id)
    }

    /// Verifies a device's identity keys against pinned state, or pins them on first use (TOFU).
    pub fn verify_or_pin(&mut self, device: &RosterDeviceEntry) -> TofuOutcome {
        if let Some(existing) = self.pinned.get(&device.device_id) {
            if existing.user_id == device.user_id
                && existing.curve25519_key == device.curve25519_key
                && existing.ed25519_key == device.ed25519_key
            {
                TofuOutcome::Matched {
                    verified: existing.verified,
                }
            } else {
                TofuOutcome::KeyMismatch {
                    expected_curve25519: existing.curve25519_key.clone(),
                    actual_curve25519: device.curve25519_key.clone(),
                    expected_ed25519: existing.ed25519_key.clone(),
                    actual_ed25519: device.ed25519_key.clone(),
                }
            }
        } else {
            self.pinned.insert(
                device.device_id.clone(),
                PinnedDeviceKeys {
                    device_id: device.device_id.clone(),
                    user_id: device.user_id.clone(),
                    curve25519_key: device.curve25519_key.clone(),
                    ed25519_key: device.ed25519_key.clone(),
                    verified: false,
                },
            );
            TofuOutcome::Pinned
        }
    }

    /// Validates all devices in a `SignedRoster` against TOFU/pinned identity keys.
    pub fn verify_roster_devices(&mut self, roster: &SignedRoster) -> Result<()> {
        for dev in &roster.devices {
            if let TofuOutcome::KeyMismatch {
                expected_ed25519,
                actual_ed25519,
                expected_curve25519,
                actual_curve25519,
            } = self.verify_or_pin(dev)
            {
                return Err(CryptoError::IdentityKeyMismatch {
                    device_id: dev.device_id.clone(),
                    expected: format!("{expected_ed25519}/{expected_curve25519}"),
                    actual: format!("{actual_ed25519}/{actual_curve25519}"),
                });
            }
        }
        Ok(())
    }

    /// Explicitly accepts and re-pins a device's new identity keys (e.g. after user confirmation).
    pub fn repin_device(&mut self, device: &RosterDeviceEntry, verified: bool) {
        self.pinned.insert(
            device.device_id.clone(),
            PinnedDeviceKeys {
                device_id: device.device_id.clone(),
                user_id: device.user_id.clone(),
                curve25519_key: device.curve25519_key.clone(),
                ed25519_key: device.ed25519_key.clone(),
                verified,
            },
        );
    }

    pub fn set_verified(&mut self, device_id: &str, verified: bool) -> bool {
        if let Some(entry) = self.pinned.get_mut(device_id) {
            entry.verified = verified;
            true
        } else {
            false
        }
    }
}

/// Manages active chained rosters per conversation and validates incoming roster updates.
#[derive(Debug, Default)]
pub struct RosterManager {
    active_rosters: HashMap<String, SignedRoster>,
    pin_store: IdentityKeyPinStore,
}

impl RosterManager {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn pin_store(&self) -> &IdentityKeyPinStore {
        &self.pin_store
    }

    pub fn pin_store_mut(&mut self) -> &mut IdentityKeyPinStore {
        &mut self.pin_store
    }

    pub fn get_active_roster(&self, conversation_id: &str) -> Option<&SignedRoster> {
        self.active_rosters.get(conversation_id)
    }

    pub fn set_active_roster(&mut self, roster: SignedRoster) {
        self.active_rosters
            .insert(roster.conversation_id.clone(), roster);
    }

    pub fn clear(&mut self) {
        self.active_rosters.clear();
    }

    /// Constructs and signs a new `SignedRoster` using `identity`.
    #[allow(clippy::too_many_arguments)]
    pub fn create_and_sign_roster(
        &self,
        identity: &DeviceIdentity,
        conversation_type: ConversationType,
        conversation_id: &str,
        version: u64,
        epoch: u64,
        members: &[String],
        devices: &[RosterDeviceEntry],
        signer_user_id: &str,
        signer_device_id: &str,
        prev_roster: Option<&SignedRoster>,
    ) -> Result<SignedRoster> {
        let mut sorted_members = members.to_vec();
        sorted_members.sort();
        let mut sorted_devices = devices.to_vec();
        sorted_devices.sort_by(|a, b| a.device_id.cmp(&b.device_id));

        let prev_roster_hash = if version > 1 {
            let prev = prev_roster.ok_or_else(|| {
                CryptoError::RosterValidation(format!(
                    "Previous roster required for chained versioning > 1 (creating version {version})"
                ))
            })?;
            if version != prev.version + 1 {
                return Err(CryptoError::RosterValidation(format!(
                    "Non-monotonic version step: cannot create version {version} from version {}",
                    prev.version
                )));
            }
            compute_roster_payload_hash(prev)
        } else {
            String::new()
        };

        let audience_hash = compute_audience_hash(&sorted_members, &sorted_devices);
        let payload = RosterSigningPayload {
            audience_hash: audience_hash.clone(),
            conversation_id: conversation_id.to_owned(),
            conversation_type,
            devices: sorted_devices.clone(),
            epoch,
            members: sorted_members.clone(),
            prev_roster_hash: prev_roster_hash.clone(),
            signer_device_id: signer_device_id.to_owned(),
            signer_user_id: signer_user_id.to_owned(),
            version,
        };

        let canonical =
            canonical_json_stringify(&serde_json::to_value(&payload)?);
        let signature = identity.sign(canonical.as_bytes());

        Ok(SignedRoster {
            conversation_type,
            conversation_id: conversation_id.to_owned(),
            version,
            epoch,
            members: sorted_members,
            devices: sorted_devices,
            signer_user_id: signer_user_id.to_owned(),
            signer_device_id: signer_device_id.to_owned(),
            prev_roster_hash,
            audience_hash,
            signature,
            created_at: None,
        })
    }

    /// Verifies all 6 cryptographic invariants of a `SignedRoster` (matching `rosterManager.ts`).
    pub fn verify_roster(
        &self,
        roster: &SignedRoster,
        prev_roster: Option<&SignedRoster>,
        signer_identity_key: Option<&str>,
    ) -> RosterValidationResult {
        if roster.version < 1 {
            return RosterValidationResult::err(format!(
                "Invalid roster version: {}",
                roster.version
            ));
        }

        // 2. Chained hash & monotonicity
        if let Some(prev) = prev_roster {
            if roster.version != prev.version + 1 {
                return RosterValidationResult::err(format!(
                    "Monotonic version violation: expected {}, got {}",
                    prev.version + 1,
                    roster.version
                ));
            }
            if roster.epoch < prev.epoch {
                return RosterValidationResult::err(format!(
                    "Epoch rollback violation: roster epoch {} < prev epoch {}",
                    roster.epoch, prev.epoch
                ));
            }
            let expected_prev_hash = compute_roster_payload_hash(prev);
            if roster.prev_roster_hash != expected_prev_hash {
                return RosterValidationResult::err(format!(
                    "Cryptographic hash chain broken: prev_roster_hash mismatch (expected {expected_prev_hash}, got {})",
                    roster.prev_roster_hash
                ));
            }
        } else if roster.version == 1 {
            if !roster.prev_roster_hash.is_empty() {
                return RosterValidationResult::err(format!(
                    "Genesis roster version 1 must have empty prev_roster_hash, got \"{}\"",
                    roster.prev_roster_hash
                ));
            }
        } else {
            return RosterValidationResult::err(format!(
                "Roster version {} requires previous roster to verify cryptographic chain",
                roster.version
            ));
        }

        // 3. Audience hash verification
        let expected_audience_hash = compute_audience_hash(&roster.members, &roster.devices);
        if roster.audience_hash != expected_audience_hash {
            return RosterValidationResult::err(format!(
                "Audience hash mismatch: computed {expected_audience_hash}, got {}",
                roster.audience_hash
            ));
        }

        // 4. Member & device consistency
        let member_set: HashSet<&str> = roster.members.iter().map(String::as_str).collect();
        for dev in &roster.devices {
            if !member_set.contains(dev.user_id.as_str()) {
                return RosterValidationResult::err(format!(
                    "Device {} belongs to user {} who is not in roster members",
                    dev.device_id, dev.user_id
                ));
            }
        }

        // 5. Signer authorization
        if let Some(prev) = prev_roster {
            if !prev.members.iter().any(|m| m == &roster.signer_user_id) {
                return RosterValidationResult::err(format!(
                    "Signer {} was not an authorized member in previous roster v{}",
                    roster.signer_user_id, prev.version
                ));
            }
        }
        if !member_set.contains(roster.signer_user_id.as_str()) {
            return RosterValidationResult::err(format!(
                "Signer {} is not an authorized member of this roster",
                roster.signer_user_id
            ));
        }

        // 6. Ed25519 signature verification
        verify_roster_signature(roster, signer_identity_key)
    }

    /// Bootstraps an active roster from an authenticated server snapshot without previous chain history,
    /// verifying self-contained consistency, Ed25519 signature, and TOFU/pinned device keys.
    pub fn bootstrap_roster(
        &mut self,
        roster: SignedRoster,
        signer_identity_key: Option<&str>,
    ) -> Result<bool> {
        if let Some(curr) = self.active_rosters.get(&roster.conversation_id) {
            return Err(CryptoError::RosterValidation(format!(
                "Bootstrap rejected: active roster v{} already exists for conversation {}; use handle_roster_update",
                curr.version, roster.conversation_id
            )));
        }

        let expected_audience_hash = compute_audience_hash(&roster.members, &roster.devices);
        if roster.audience_hash != expected_audience_hash {
            return Err(CryptoError::RosterValidation(
                "Bootstrap rejected: audience hash mismatch".to_owned(),
            ));
        }

        let member_set: HashSet<&str> = roster.members.iter().map(String::as_str).collect();
        for dev in &roster.devices {
            if !member_set.contains(dev.user_id.as_str()) {
                return Err(CryptoError::RosterValidation(format!(
                    "Bootstrap rejected: device {} user {} not in members",
                    dev.device_id, dev.user_id
                )));
            }
        }

        if !member_set.contains(roster.signer_user_id.as_str()) {
            return Err(CryptoError::RosterValidation(format!(
                "Bootstrap rejected: signer {} not in members",
                roster.signer_user_id
            )));
        }

        let sig_res = verify_roster_signature(&roster, signer_identity_key);
        if !sig_res.valid {
            return Err(CryptoError::RosterValidation(
                sig_res.reason.unwrap_or_else(|| "Invalid signature".to_owned()),
            ));
        }

        self.pin_store.verify_roster_devices(&roster)?;
        self.active_rosters
            .insert(roster.conversation_id.clone(), roster);
        Ok(true)
    }

    /// Validates an incoming chained roster update against active state and TOFU/pinned keys.
    pub fn handle_roster_update(
        &mut self,
        incoming: SignedRoster,
        signer_identity_key: Option<&str>,
    ) -> Result<bool> {
        let current = self.active_rosters.get(&incoming.conversation_id);
        if let Some(curr) = current {
            if incoming.version <= curr.version {
                return Ok(false);
            }
        }

        let validation = self.verify_roster(&incoming, current, signer_identity_key);
        if !validation.valid {
            return Err(CryptoError::RosterValidation(
                validation
                    .reason
                    .unwrap_or_else(|| "Roster validation failed".to_owned()),
            ));
        }

        self.pin_store.verify_roster_devices(&incoming)?;
        self.active_rosters
            .insert(incoming.conversation_id.clone(), incoming);
        Ok(true)
    }
}

fn verify_roster_signature(
    roster: &SignedRoster,
    signer_identity_key: Option<&str>,
) -> RosterValidationResult {
    let key = match signer_identity_key {
        Some(k) => k,
        None => {
            match roster.devices.iter().find(|d| {
                d.device_id == roster.signer_device_id && d.user_id == roster.signer_user_id
            }) {
                Some(dev) => dev.ed25519_key.as_str(),
                None => {
                    return RosterValidationResult::err(format!(
                        "Signer identity key unavailable for user {}",
                        roster.signer_user_id
                    ));
                }
            }
        }
    };

    let payload = extract_roster_payload(roster);
    let canonical = match serde_json::to_value(&payload) {
        Ok(val) => canonical_json_stringify(&val),
        Err(e) => return RosterValidationResult::err(format!("Serialization error: {e}")),
    };

    match verify_ed25519_signature(key, canonical.as_bytes(), &roster.signature) {
        Ok(true) => RosterValidationResult::ok(),
        Ok(false) => RosterValidationResult::err(format!(
            "Ed25519 signature verification failed for signer {}",
            roster.signer_user_id
        )),
        Err(e) => RosterValidationResult::err(format!(
            "Ed25519 signature verification error for signer {}: {e}",
            roster.signer_user_id
        )),
    }
}
