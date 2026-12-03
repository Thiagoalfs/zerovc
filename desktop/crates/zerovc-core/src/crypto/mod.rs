//! `zerovc-core::crypto`: Pure-Rust native E2EE cryptographic layer for ZeroVC.
//!
//! Provides 100% wire-compatible implementations of ZeroVC's TypeScript/WASM E2EE modules
//! (`client/src/crypto/`):
//! - `identity`: Device Olm `Account` keys, OTKs, signing, encrypted pickles
//! - `olm`: 1:1 Olm `Session` handshake, `OlmMessage` encrypt/decrypt, pickles
//! - `megolm`: Group Megolm `GroupSession` / `InboundGroupSession`, session key export/import
//! - `envelope`: Canonical RFC 8785 `EnvelopeV1` and encrypted wire framing
//! - `roster`: Chained signed roster verification & TOFU/pinned device key store
//! - `recovery` & `backup`: Recovery key, PBKDF2-HMAC-SHA256, AES-256-GCM cloud key backup
//! - `call_keys`: LiveKit call key distribution state machine, HKDF-SHA256 derivation & ratchet
//! - `attachments`: AES-256-GCM attachment encryption/decryption with SHA-256 integrity verification

pub mod attachments;
pub mod backup;
pub mod call_keys;
pub mod envelope;
pub mod identity;
pub mod megolm;
pub mod olm;
pub mod recovery;
pub mod roster;

use sha2::{Digest, Sha256};
use thiserror::Error;
use zeroize::Zeroizing;

pub use attachments::{compute_sha256_hex, decrypt_attachment, encrypt_attachment, EncryptedAttachment};
pub use backup::{
    decrypt_backup_sessions, decrypt_backup_with_recovery_key, encrypt_backup_sessions,
    encrypt_backup_with_recovery_key, merge_backup_sessions, BackupSessionItem, BackupStatus,
    BackupUploadPayload,
};
pub use call_keys::{
    derive_call_key_hkdf, elect_distributor, generate_call_key, key_slot, ratchet_call_key,
    CallKeyManager, CallKeyState, CallKeyToDevicePayload, CallKeyUpdate,
};
pub use envelope::{
    canonical_json_stringify, decode_encrypted_envelope, encode_encrypted_envelope,
    is_encrypted_envelope, is_encrypted_envelope_str, parse_envelope, serialize_envelope, E2eeMeta,
    EncryptedMessageEnvelope, EnvelopeAttachment, EnvelopeEdit, EnvelopeReaction, EnvelopeThumbnail,
    EnvelopeV1, ReactionAction,
};
pub use identity::{DeviceIdentity, DeviceIdentityKeys, UnpublishedKeys};
pub use megolm::{
    EncryptedMegolmMessage, InboundMegolmSession, KeyRequestToDevicePayload, OutboundMegolmSession,
    RoomKeyToDevicePayload,
};
pub use olm::{
    create_inbound_session, create_outbound_session, is_olm_encrypted_payload, InboundOlmResult,
    OlmEncryptedPayload, OlmMessageType, OlmSession,
};
pub use recovery::{
    decrypt_backup_payload, derive_account_vault_key, derive_backup_key,
    derive_backup_key_from_bytes, encrypt_backup_payload, generate_recovery_key,
    parse_recovery_key, EncryptedBackupEnvelope, RecoveryKeyData,
};
pub use roster::{
    compute_audience_hash, compute_roster_payload_hash, extract_roster_payload,
    verify_ed25519_signature, ConversationType, IdentityKeyPinStore, PinnedDeviceKeys,
    RosterDeviceEntry, RosterManager, RosterSigningPayload, RosterValidationResult, SignedRoster,
    TofuOutcome,
};

pub type Result<T> = std::result::Result<T, CryptoError>;

#[derive(Debug, Error)]
pub enum CryptoError {
    #[error("Vodozemac error: {0}")]
    Vodozemac(String),

    #[error("Base64 decode error: {0}")]
    Base64(#[from] base64::DecodeError),

    #[error("JSON serialization error: {0}")]
    Json(#[from] serde_json::Error),

    #[error("AES-GCM error: {0}")]
    AesGcm(String),

    #[error("Invalid key or IV: {0}")]
    InvalidKey(String),

    #[error("Invalid input: {0}")]
    InvalidInput(String),

    #[error("Integrity verification failed: {0}")]
    IntegrityMismatch(String),

    #[error("Replay or message index mismatch: expected {expected}, received {received}")]
    ReplayOrIndexMismatch { expected: u32, received: u32 },

    #[error("Roster validation failed: {0}")]
    RosterValidation(String),

    #[error("Device {device_id} identity key mismatch (expected {expected}, got {actual})")]
    IdentityKeyMismatch {
        device_id: String,
        expected: String,
        actual: String,
    },

    #[error("CSPRNG failure: {0}")]
    Rng(String),

    #[error("HKDF derivation error: {0}")]
    Hkdf(String),
}

pub(crate) fn random_bytes<const N: usize>() -> Result<Zeroizing<[u8; N]>> {
    let mut buf = Zeroizing::new([0u8; N]);
    getrandom::getrandom(&mut *buf)
        .map_err(|e| CryptoError::Rng(format!("getrandom failed: {e}")))?;
    Ok(buf)
}

pub(crate) fn sha256_hex(data: &[u8]) -> String {
    let digest = Sha256::digest(data);
    bytes_to_hex(&digest)
}

pub(crate) fn bytes_to_hex(bytes: &[u8]) -> String {
    const HEX_DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(HEX_DIGITS[(b >> 4) as usize] as char);
        out.push(HEX_DIGITS[(b & 0x0f) as usize] as char);
    }
    out
}

pub(crate) fn hex_to_bytes(hex: &str) -> Result<Vec<u8>> {
    let clean: Vec<u8> = hex
        .bytes()
        .filter(|b| b.is_ascii_hexdigit())
        .collect();
    if clean.len() % 2 != 0 {
        return Err(CryptoError::InvalidInput(
            "Hex string has odd number of digits".to_owned(),
        ));
    }
    let mut out = Vec::with_capacity(clean.len() / 2);
    for pair in clean.chunks_exact(2) {
        let hi = hex_nibble(pair[0])?;
        let lo = hex_nibble(pair[1])?;
        out.push((hi << 4) | lo);
    }
    Ok(out)
}

fn hex_nibble(b: u8) -> Result<u8> {
    match b {
        b'0'..=b'9' => Ok(b - b'0'),
        b'a'..=b'f' => Ok(b - b'a' + 10),
        b'A'..=b'F' => Ok(b - b'A' + 10),
        _ => Err(CryptoError::InvalidInput("Invalid hex character".to_owned())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn identity_and_pickle_roundtrip() {
        let pickle_key = Zeroizing::new([0x42u8; 32]);
        let mut id = DeviceIdentity::new();
        let keys = id.identity_keys();
        assert!(!keys.curve25519.is_empty());
        assert!(!keys.ed25519.is_empty());

        let unpublished = id.generate_one_time_keys(5);
        assert_eq!(unpublished.one_time_keys.len(), 5);
        assert!(unpublished.fallback_key.is_some());

        let sig = id.sign_device_keys();
        let canonical = DeviceIdentity::canonical_device_message(&keys.curve25519, &keys.ed25519);
        assert!(verify_ed25519_signature(&keys.ed25519, canonical.as_bytes(), &sig).unwrap());

        let pickled = id.to_encrypted_pickle(&pickle_key);
        let mut restored = DeviceIdentity::from_encrypted_pickle(&pickled, &pickle_key).unwrap();
        assert_eq!(restored.identity_keys(), keys);

        restored.mark_keys_as_published();
        assert!(restored.unpublished_keys().one_time_keys.is_empty());
    }

    #[test]
    fn olm_session_roundtrip_and_pickle() {
        let pickle_key = Zeroizing::new([0x11u8; 32]);
        let alice = DeviceIdentity::new();
        let mut bob = DeviceIdentity::new();

        let bob_otks = bob.generate_one_time_keys(1);
        let (_, bob_otk) = bob_otks.one_time_keys.iter().next().unwrap();

        let mut alice_session =
            create_outbound_session(&alice, &bob.identity_keys().curve25519, bob_otk).unwrap();

        let payload = json!({ "msg_type": "room_key", "secret": "hello-bob" });
        let enc1 = alice_session
            .encrypt_json(&payload, Some(&alice.identity_keys().curve25519))
            .unwrap();
        assert_eq!(enc1.msg_type, 0);
        assert!(is_olm_encrypted_payload(&serde_json::to_value(&enc1).unwrap()));

        let inbound = create_inbound_session(
            &mut bob,
            &enc1.body,
            Some(&alice.identity_keys().curve25519),
        )
        .unwrap();
        assert_eq!(inbound.sender_identity_key, alice.identity_keys().curve25519);
        let decrypted1: serde_json::Value = serde_json::from_slice(&inbound.plaintext).unwrap();
        assert_eq!(decrypted1, payload);

        let mut bob_session = inbound.session;
        let (reply_ty, reply_body) = bob_session.encrypt(b"ack-from-bob");
        assert_eq!(reply_ty, OlmMessageType::Normal);

        let alice_decrypted = alice_session.decrypt(reply_ty, &reply_body).unwrap();
        assert_eq!(alice_decrypted, b"ack-from-bob");

        // Pickle and continue normal message exchange
        let alice_pickled = alice_session.to_encrypted_pickle(&pickle_key);
        let mut alice_restored =
            OlmSession::from_encrypted_pickle(&alice_pickled, &pickle_key).unwrap();
        let enc2 = alice_restored.encrypt_json(&json!({"n": 2}), None).unwrap();
        assert_eq!(enc2.msg_type, 1);
        let dec2: serde_json::Value = bob_session.decrypt_payload(&enc2).unwrap();
        assert_eq!(dec2, json!({"n": 2}));
    }

    #[test]
    fn megolm_group_roundtrip_export_and_anti_replay() {
        let pickle_key = Zeroizing::new([0x22u8; 32]);
        let mut outbound = OutboundMegolmSession::new();
        let session_key = outbound.session_key();
        let session_id = outbound.session_id();

        let mut inbound = InboundMegolmSession::from_session_key(&session_key).unwrap();
        assert_eq!(inbound.session_id(), session_id);
        assert_eq!(inbound.first_known_index(), 0);

        let env0 = EnvelopeV1 {
            v: 1,
            body: "Hello encrypted room!".to_owned(),
            reply_to: Some("msg-0".to_owned()),
            attachments: None,
            mentions: Some(vec!["u2".to_owned(), "u1".to_owned()]),
            link_previews: None,
            edit: None,
            reaction: Some(EnvelopeReaction {
                target_message_id: "msg-0".to_owned(),
                emoji: "🔥".to_owned(),
                action: ReactionAction::Add,
            }),
        };

        let enc0 = outbound.encrypt_envelope(&env0, 1, "dev-alice").unwrap();
        assert_eq!(enc0.meta.msg_index, 0);
        assert_eq!(enc0.meta.alg, "m.megolm.v1.aes-sha2");
        assert_eq!(enc0.meta.ciphertext_hash, compute_sha256_hex(enc0.ciphertext.as_bytes()));

        let dec0 = inbound.decrypt_envelope(&enc0.ciphertext, 0).unwrap();
        assert_eq!(dec0.body, "Hello encrypted room!");
        assert_eq!(dec0.mentions, Some(vec!["u1".to_owned(), "u2".to_owned()]));
        assert_eq!(dec0.reaction, env0.reaction);

        // Wrong expected index must be rejected
        let err = inbound.decrypt_envelope(&enc0.ciphertext, 99).unwrap_err();
        assert!(matches!(err, CryptoError::ReplayOrIndexMismatch { expected: 99, received: 0 }));

        // Export at index 1 and ensure history before index 1 is isolated
        let env1 = EnvelopeV1::text("Second message");
        let enc1 = outbound.encrypt_envelope(&env1, 1, "dev-alice").unwrap();
        let exported = inbound.export_at(1).unwrap();
        let mut late_joiner = InboundMegolmSession::from_session_key(&exported).unwrap();
        assert_eq!(late_joiner.first_known_index(), 1);
        assert!(late_joiner.decrypt_envelope(&enc0.ciphertext, 0).is_err());
        assert_eq!(late_joiner.decrypt_envelope(&enc1.ciphertext, 1).unwrap().body, "Second message");

        // Pickle round-trip
        let out_pickle = outbound.to_encrypted_pickle(&pickle_key);
        let in_pickle = inbound.to_encrypted_pickle(&pickle_key);
        let mut out_restored =
            OutboundMegolmSession::from_encrypted_pickle(&out_pickle, &pickle_key).unwrap();
        let mut in_restored =
            InboundMegolmSession::from_encrypted_pickle(&in_pickle, &pickle_key).unwrap();
        let enc2 = out_restored.encrypt_envelope(&EnvelopeV1::text("After restart"), 1, "dev-alice").unwrap();
        assert_eq!(in_restored.decrypt_envelope(&enc2.ciphertext, 2).unwrap().body, "After restart");
    }

    #[test]
    fn envelope_canonical_json_and_wire_detection() {
        let env = EnvelopeV1 {
            v: 1,
            body: "Hi".to_owned(),
            reply_to: None,
            attachments: Some(vec![]),
            mentions: Some(vec!["z".to_owned(), "a".to_owned()]),
            link_previews: None,
            edit: None,
            reaction: None,
        };
        let serialized = serialize_envelope(&env).unwrap();
        assert_eq!(serialized, r#"{"body":"Hi","mentions":["a","z"],"v":1}"#);
        let parsed = parse_envelope(&serialized).unwrap();
        assert_eq!(parsed.body, "Hi");
        assert_eq!(parsed.mentions, Some(vec!["a".to_owned(), "z".to_owned()]));

        let mut bad_env = env;
        bad_env.v = 2;
        assert!(serialize_envelope(&bad_env).is_err());

        let wire = EncryptedMessageEnvelope {
            encrypted: true,
            e2ee_ciphertext: "ciphertext-b64".to_owned(),
            e2ee_meta: E2eeMeta {
                v: 1,
                alg: "m.megolm.v1.aes-sha2".to_owned(),
                session_id: "sess-1".to_owned(),
                sender_device_id: "dev-1".to_owned(),
                msg_index: 0,
                epoch: 1,
                ciphertext_hash: "abc".to_owned(),
            },
            content: String::new(),
        };
        let wire_json = encode_encrypted_envelope(&wire).unwrap();
        assert!(is_encrypted_envelope_str(&wire_json));
        assert!(!is_encrypted_envelope(&json!({"encrypted": false, "content": "plain"})));
        assert_eq!(decode_encrypted_envelope(&wire_json).unwrap(), wire);
    }

    #[test]
    fn roster_chaining_and_tofu_pinning() {
        let alice = DeviceIdentity::new();
        let bob = DeviceIdentity::new();
        let alice_keys = alice.identity_keys();
        let bob_keys = bob.identity_keys();

        let dev_alice = RosterDeviceEntry {
            device_id: "dev-a".to_owned(),
            user_id: "user-a".to_owned(),
            curve25519_key: alice_keys.curve25519,
            ed25519_key: alice_keys.ed25519,
        };
        let dev_bob = RosterDeviceEntry {
            device_id: "dev-b".to_owned(),
            user_id: "user-b".to_owned(),
            curve25519_key: bob_keys.curve25519,
            ed25519_key: bob_keys.ed25519,
        };

        let mut mgr = RosterManager::new();
        let r1 = mgr
            .create_and_sign_roster(
                &alice,
                ConversationType::Dm,
                "dm-1",
                1,
                1,
                &["user-b".to_owned(), "user-a".to_owned()],
                &[dev_bob.clone(), dev_alice.clone()],
                "user-a",
                "dev-a",
                None,
            )
            .unwrap();

        assert!(mgr.verify_roster(&r1, None, None).valid);
        assert!(mgr.handle_roster_update(r1.clone(), None).unwrap());

        // Chained v2 update
        let r2 = mgr
            .create_and_sign_roster(
                &alice,
                ConversationType::Dm,
                "dm-1",
                2,
                2,
                &["user-a".to_owned(), "user-b".to_owned()],
                &[dev_alice.clone(), dev_bob],
                "user-a",
                "dev-a",
                Some(&r1),
            )
            .unwrap();
        assert!(mgr.handle_roster_update(r2.clone(), None).unwrap());

        // TOFU key change detection on bob's device
        let mallory = DeviceIdentity::new();
        let mut evil_bob = RosterDeviceEntry {
            device_id: "dev-b".to_owned(),
            user_id: "user-b".to_owned(),
            curve25519_key: mallory.identity_keys().curve25519,
            ed25519_key: mallory.identity_keys().ed25519,
        };
        let r3 = mgr
            .create_and_sign_roster(
                &alice,
                ConversationType::Dm,
                "dm-1",
                3,
                3,
                &["user-a".to_owned(), "user-b".to_owned()],
                &[dev_alice, evil_bob.clone()],
                "user-a",
                "dev-a",
                Some(&r2),
            )
            .unwrap();
        let err = mgr.handle_roster_update(r3, None).unwrap_err();
        assert!(matches!(err, CryptoError::IdentityKeyMismatch { .. }));

        // Explicit repin works
        evil_bob.user_id = "user-b".to_owned();
        mgr.pin_store_mut().repin_device(&evil_bob, true);
        assert_eq!(
            mgr.pin_store_mut().verify_or_pin(&evil_bob),
            TofuOutcome::Matched { verified: true }
        );

        // Cold-start bootstrap succeeds once, then rejects re-bootstrap on active conversation
        let mut mgr2 = RosterManager::new();
        assert!(mgr2.bootstrap_roster(r2.clone(), None).unwrap());
        let rebootstrap_err = mgr2.bootstrap_roster(r2, None).unwrap_err();
        assert!(matches!(rebootstrap_err, CryptoError::RosterValidation(_)));
    }

    #[test]
    fn recovery_and_backup_pbkdf2_aes_gcm_roundtrip() {
        let rec = generate_recovery_key().unwrap();
        assert!(rec.recovery_key.starts_with("ZVC-"));
        assert_eq!(rec.recovery_key.len(), 39);

        let sessions = vec![BackupSessionItem {
            conversation_id: "conv-1".to_owned(),
            session_id: "sess-1".to_owned(),
            session_key: "key-b64".to_owned(),
            sender_device_id: Some("dev-1".to_owned()),
            epoch: Some(3),
        }];

        let uploaded =
            encrypt_backup_with_recovery_key(&sessions, &rec.recovery_key, None).unwrap();
        assert_eq!(uploaded.key_count, 1);
        assert_eq!(uploaded.iv.len(), 24); // 12 bytes in hex

        // Lowercase/spaces in user-entered key still work identically to recovery.ts
        let messy_key = format!("  {}  ", rec.recovery_key.to_lowercase());
        let restored = decrypt_backup_with_recovery_key(
            &uploaded.ciphertext,
            &uploaded.iv,
            &uploaded.salt,
            &messy_key,
        )
        .unwrap();
        assert_eq!(restored, sessions);

        // Wrong recovery key fails decryption
        let wrong = generate_recovery_key().unwrap();
        assert!(decrypt_backup_with_recovery_key(
            &uploaded.ciphertext,
            &uploaded.iv,
            &uploaded.salt,
            &wrong.recovery_key
        )
        .is_err());

        // Account vault key determinism
        let (vk1, salt1) = derive_account_vault_key("correct horse battery", "user-42");
        let (vk2, salt2) = derive_account_vault_key("correct horse battery", "user-42");
        assert_eq!(salt1, "user-42:zerovc-e2ee-vault-salt-v1");
        assert_eq!(salt1, salt2);
        assert_eq!(*vk1, *vk2);

        // Deduplicating merge
        let merged = merge_backup_sessions(
            sessions.clone(),
            vec![
                sessions[0].clone(),
                BackupSessionItem {
                    conversation_id: "conv-2".to_owned(),
                    session_id: "sess-2".to_owned(),
                    session_key: "key-2".to_owned(),
                    sender_device_id: None,
                    epoch: None,
                },
            ],
        );
        assert_eq!(merged.len(), 2);
    }

    #[test]
    fn call_keys_hkdf_ratchet_and_security_guards() {
        assert_eq!(
            elect_distributor(&["dev-z".into(), "dev-a".into(), "dev-m".into()]),
            Some("dev-a".to_owned())
        );

        let mut alice = CallKeyManager::new();
        let mut bob = CallKeyManager::new();

        let devices = vec!["dev-alice".to_owned(), "dev-bob".to_owned()];
        let initial = alice.start_call("call-1", "dev-alice", &devices).unwrap().unwrap();
        assert_eq!(alice.state(), CallKeyState::Active);
        assert_eq!(initial.key_index, 1);
        assert_eq!(initial.key_slot, 1);

        assert!(bob.start_call("call-1", "dev-bob", &devices).unwrap().is_none());
        assert_eq!(bob.state(), CallKeyState::Requesting);

        let payload1 = alice.build_to_device_payload().unwrap();
        let applied = bob.handle_incoming_call_key(&payload1).unwrap().unwrap();
        assert_eq!(*applied.key, *initial.key);
        assert_eq!(bob.state(), CallKeyState::Active);

        // Security Guard 1: Echo rejection
        assert!(alice.handle_incoming_call_key(&payload1).unwrap().is_none());
        // Security Guard 4: Replay rejection
        assert!(bob.handle_incoming_call_key(&payload1).unwrap().is_none());
        // Security Guard 3: Unauthorized sender rejection
        let rogue_payload = CallKeyToDevicePayload {
            sender_device_id: "dev-rogue".to_owned(),
            key_index: 2,
            epoch: 2,
            ..payload1.clone()
        };
        assert!(bob.handle_incoming_call_key(&rogue_payload).unwrap().is_none());

        // HKDF ratchet produces distinct 32-byte keys & advances slot mod 16
        let ratcheted = alice.ratchet_in_place().unwrap();
        assert_ne!(*ratcheted.key, *initial.key);
        assert_eq!(ratcheted.key_index, 2);
        assert_eq!(ratcheted.key_slot, key_slot(2));

        let payload2 = alice.build_to_device_payload().unwrap();
        let bob_ratcheted = bob.handle_incoming_call_key(&payload2).unwrap().unwrap();
        assert_eq!(*bob_ratcheted.key, *ratcheted.key);

        // Participant leave triggers rotation
        let after_leave = alice.handle_participant_left("dev-bob").unwrap().unwrap();
        assert_eq!(after_leave.key_index, 3);
        alice.end_call();
        assert_eq!(alice.state(), CallKeyState::NoKey);
        assert!(alice.current_key().is_none());

        // Reject incoming call keys when state == NoKey
        assert!(alice.handle_incoming_call_key(&payload1).unwrap().is_none());
        bob.end_call();
        assert!(bob.handle_incoming_call_key(&payload1).unwrap().is_none());

        // Enforce strict (key_index, epoch) anti-replay even when key_index == 0
        let mut peer = CallKeyManager::new();
        assert!(peer.start_call("call-zero", "dev-bob", &devices).unwrap().is_none());
        let zero_idx_payload = CallKeyToDevicePayload {
            call_id: "call-zero".to_owned(),
            key_index: 0,
            epoch: 1,
            ..payload1.clone()
        };
        assert!(peer.handle_incoming_call_key(&zero_idx_payload).unwrap().is_some());
        // Replay at key_index == 0, same epoch must be rejected
        assert!(peer.handle_incoming_call_key(&zero_idx_payload).unwrap().is_none());
        // Lower epoch at key_index == 0 must also be rejected
        let lower_epoch = CallKeyToDevicePayload {
            epoch: 0,
            ..zero_idx_payload.clone()
        };
        assert!(peer.handle_incoming_call_key(&lower_epoch).unwrap().is_none());
        // Higher epoch at key_index == 0 is accepted
        let higher_epoch = CallKeyToDevicePayload {
            epoch: 2,
            ..zero_idx_payload
        };
        assert!(peer.handle_incoming_call_key(&higher_epoch).unwrap().is_some());
    }

    #[test]
    fn attachments_aes_gcm_and_tamper_rejection() {
        let data = b"binary attachment payload \x00\x01\x02\xff";
        let mut enc = encrypt_attachment(data, "test.bin", "application/octet-stream").unwrap();
        assert_eq!(enc.size, data.len());
        assert_eq!(enc.sha256, compute_sha256_hex(&enc.ciphertext));

        let dec = decrypt_attachment(&enc.ciphertext, &enc.key, &enc.iv, &enc.sha256).unwrap();
        assert_eq!(dec, data);

        // Tamper ciphertext -> rejected on SHA-256 check
        enc.ciphertext[0] ^= 0xff;
        let err = decrypt_attachment(&enc.ciphertext, &enc.key, &enc.iv, &enc.sha256).unwrap_err();
        assert!(matches!(err, CryptoError::IntegrityMismatch(_)));

        // Recomputed hash with tampered GCM tag -> rejected by AES-GCM auth tag check
        let new_hash = compute_sha256_hex(&enc.ciphertext);
        let gcm_err = decrypt_attachment(&enc.ciphertext, &enc.key, &enc.iv, &new_hash).unwrap_err();
        assert!(matches!(gcm_err, CryptoError::AesGcm(_)));
    }
}
