//! Minimal E2EE send/receive coordinator for `CoreEngine`.
//!
//! Bridges `crate::crypto` (`DeviceIdentity`, `OutboundMegolmSession`, `InboundMegolmSession`,
//! `EnvelopeV1`, `BackupSessionItem`), `LocalStore` (`e2ee_kv`), and `ApiClient` so E2EE-enabled
//! DMs, DM groups, and channels encrypt outgoing messages, persist room keys to the DB, and
//! decrypt history/live messages using both server room keys and restored cloud backup keys.

use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::api::{ApiClient, ApiError, E2eeDeviceRegistration, RoomKeyPayload, SendMessageRequest};
use crate::crypto::{
    BackupSessionItem, DeviceIdentity, EnvelopeAttachment, EnvelopeV1, InboundMegolmSession,
    OutboundMegolmSession,
};
use crate::storage::LocalStore;
use crate::types::{Attachment, Message};

const NS_LOCAL_META: &str = "local_meta";
const KEY_PICKLE_KEY: &str = "pickle_key";
const NS_DEVICE: &str = "device";
const KEY_DEVICE_ID: &str = "zerovc_device_id";
const NS_OLM_ACCOUNT: &str = "olm_account";
const KEY_IDENTITY: &str = "identity";
const NS_MEGOLM_OUTBOUND: &str = "megolm_outbound";
const NS_MEGOLM_INBOUND: &str = "megolm_inbound";

const MAX_SESSION_AGE_MS: u64 = 7 * 24 * 60 * 60 * 1000;

#[derive(Debug, Clone, Serialize, Deserialize)]
struct StoredOutboundSession {
    pickle: String,
    session_id: String,
    epoch: u32,
    created_at_ms: u64,
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn e2ee_err(msg: impl Into<String>) -> ApiError {
    ApiError::Http {
        status: 0,
        message: msg.into(),
        requires_2fa: false,
        upgrade_required: false,
        min_version: None,
    }
}

fn get_or_create_pickle_key(store: &LocalStore) -> Result<Zeroizing<[u8; 32]>, ApiError> {
    if let Ok(Some(bytes)) = store.e2ee_get(NS_LOCAL_META, KEY_PICKLE_KEY) {
        if bytes.len() == 32 {
            let mut key = Zeroizing::new([0u8; 32]);
            key.copy_from_slice(&bytes);
            return Ok(key);
        }
    }
    let mut key = Zeroizing::new([0u8; 32]);
    getrandom::getrandom(&mut *key).map_err(|e| e2ee_err(format!("CSPRNG failure: {e}")))?;
    store
        .e2ee_set(NS_LOCAL_META, KEY_PICKLE_KEY, &*key)
        .map_err(|e| e2ee_err(format!("SQLite e2ee_set failed: {e}")))?;
    Ok(key)
}

pub(crate) async fn ensure_device_id(
    api: &ApiClient,
    store: &LocalStore,
    user_id: Option<&str>,
) -> Result<String, ApiError> {
    if let Ok(Some(bytes)) = store.e2ee_get(NS_DEVICE, KEY_DEVICE_ID) {
        if let Ok(existing) = String::from_utf8(bytes) {
            let trimmed = existing.trim();
            if !trimmed.is_empty() && trimmed != "my_device" {
                return Ok(trimmed.to_string());
            }
        }
    }

    let pickle_key = get_or_create_pickle_key(store)?;
    let mut identity = DeviceIdentity::new();
    let keys = identity.identity_keys();
    let signature = identity.sign_device_keys();
    let otks = identity.generate_one_time_keys(20);

    let reg = E2eeDeviceRegistration {
        curve25519_key: keys.curve25519,
        ed25519_key: keys.ed25519,
        identity_signature: signature,
        fallback_key: otks.fallback_key.and_then(|m| m.into_values().next()),
        one_time_keys: otks.one_time_keys.into_iter().collect(),
    };

    let device_id = match api.e2ee_register_device(&reg).await {
        Ok(resp) => {
            identity.mark_keys_as_published();
            let pickled = Zeroizing::new(identity.to_encrypted_pickle(&pickle_key));
            let _ = store.e2ee_set(NS_OLM_ACCOUNT, KEY_IDENTITY, pickled.as_bytes());
            resp.get("device_id")
                .or_else(|| resp.get("id"))
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .ok_or_else(|| e2ee_err("Missing device_id from /e2ee/devices"))?
        }
        Err(ApiError::Http { status: 400, .. }) => {
            // Account already has an e2ee_identities key registered on another client (e.g. Tauri/Web),
            // so this fresh desktop identity cannot sign a new device under it. Reuse an existing
            // active device_id from the account (or a local random id) for Megolm metadata & room-keys.
            let mut reused: Option<String> = None;
            if let Some(uid) = user_id.filter(|s| !s.trim().is_empty()) {
                if let Ok(devices) = api.e2ee_get_user_devices(uid).await {
                    reused = devices.into_iter().find_map(|d| {
                        let revoked = d
                            .get("revoked_at")
                            .map(|v| !v.is_null())
                            .unwrap_or(false);
                        if revoked {
                            return None;
                        }
                        d.get("id")
                            .or_else(|| d.get("device_id"))
                            .and_then(|v| v.as_str())
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .map(str::to_string)
                    });
                }
            }
            reused.unwrap_or_else(|| {
                let mut rnd = [0u8; 8];
                let _ = getrandom::getrandom(&mut rnd);
                format!("gpui-{:016x}", u64::from_be_bytes(rnd))
            })
        }
        Err(err) => return Err(err),
    };

    let _ = store.e2ee_set(NS_DEVICE, KEY_DEVICE_ID, device_id.as_bytes());
    Ok(device_id)
}

/// Extracts a Megolm `session_key` from SQLite `"megolm_inbound"` bytes, accepting both
/// camelCase (`BackupSessionItem`) and snake_case (`StoredRoomKey`) JSON schemas.
fn parse_stored_session_key(raw_bytes: &[u8]) -> Option<String> {
    if let Ok(item) = serde_json::from_slice::<BackupSessionItem>(raw_bytes) {
        if !item.session_key.trim().is_empty() {
            return Some(item.session_key);
        }
    }
    let val: serde_json::Value = serde_json::from_slice(raw_bytes).ok()?;
    val.get("sessionKey")
        .or_else(|| val.get("session_key"))
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

/// Persists an inbound Megolm session key in SQLite using the same `BackupSessionItem` JSON
/// schema written by `RecoveryKeyModal` and `request_e2ee_key`, without overwriting existing valid keys.
pub(crate) fn store_inbound_session_if_missing(
    store: &LocalStore,
    item: &BackupSessionItem,
) -> bool {
    if item.session_id.trim().is_empty() || item.session_key.trim().is_empty() {
        return false;
    }
    if let Ok(Some(existing)) = store.e2ee_get(NS_MEGOLM_INBOUND, &item.session_id) {
        if serde_json::from_slice::<BackupSessionItem>(&existing).is_ok() {
            return false;
        }
    }
    if let Ok(bytes) = serde_json::to_vec(item).map(Zeroizing::new) {
        return store
            .e2ee_set(NS_MEGOLM_INBOUND, &item.session_id, &bytes)
            .is_ok();
    }
    false
}

/// Downloads room keys from the backend DB (`/e2ee/conversations/{id}/keys` or
/// `/e2ee/my-room-keys`) into local SQLite without erasing any keys restored from cloud backup.
pub(crate) async fn sync_room_keys(
    api: &ApiClient,
    store: &LocalStore,
    conversation_id: Option<&str>,
) -> usize {
    let keys = match conversation_id {
        Some(cid) => api.e2ee_get_conversation_room_keys(cid).await,
        None => api.e2ee_get_my_room_keys().await,
    };
    let Ok(list) = keys else {
        return 0;
    };
    let store = store.clone();
    tokio::task::spawn_blocking(move || {
        let mut added = 0usize;
        for k in list {
            let item = BackupSessionItem {
                conversation_id: k.conversation_id,
                session_id: k.session_id,
                session_key: k.session_key,
                epoch: Some(k.epoch.max(1) as u64),
                sender_device_id: Some(k.sender_device_id.unwrap_or_else(|| "remote".to_string())),
            };
            if store_inbound_session_if_missing(&store, &item) {
                added += 1;
            }
        }
        added
    })
    .await
    .unwrap_or(0)
}

/// Decrypts a single message using a pre-loaded session cache to avoid repeated SQLite reads
/// and repeated Megolm ratchet re-initialization from index 0 across a message batch.
fn decrypt_message_with_cache(
    store: &LocalStore,
    cache: &mut std::collections::HashMap<String, Option<InboundMegolmSession>>,
    msg: &mut Message,
) -> bool {
    if !msg.encrypted {
        if msg.decryption_status.is_none() {
            msg.decryption_status = Some("plaintext".to_string());
        }
        return true;
    }

    let Some(ciphertext) = msg
        .e2ee_ciphertext
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    else {
        msg.decryption_status = Some("unavailable".to_string());
        return false;
    };

    let Some(meta) = msg.e2ee_meta.as_ref() else {
        msg.decryption_status = Some("unavailable".to_string());
        return false;
    };

    let Some(session_id) = meta
        .get("session_id")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
    else {
        msg.decryption_status = Some("unavailable".to_string());
        return false;
    };

    let expected_index = meta
        .get("msg_index")
        .and_then(|v| v.as_u64())
        .map(|v| v as u32);

    let entry = cache.entry(session_id.to_string()).or_insert_with(|| {
        let raw_bytes = store.e2ee_get(NS_MEGOLM_INBOUND, session_id).ok()??;
        let session_key = parse_stored_session_key(&raw_bytes)?;
        InboundMegolmSession::from_session_key(&session_key).ok()
    });

    let Some(inbound) = entry.as_mut() else {
        msg.decryption_status = Some("unavailable".to_string());
        return false;
    };

    let decrypted = inbound
        .decrypt_bytes(ciphertext, expected_index)
        .and_then(|(bytes, _)| {
            let text = String::from_utf8(bytes)
                .map_err(|e| crate::crypto::CryptoError::InvalidInput(e.to_string()))?;
            crate::crypto::parse_envelope(&text)
        });

    match decrypted {
        Ok(env) => {
            msg.content = env.body;
            if msg.reply_to_id.is_none() {
                msg.reply_to_id = env.reply_to;
            }
            if let Some(env_atts) = env.attachments {
                if !env_atts.is_empty() {
                    msg.attachments = env_atts
                        .into_iter()
                        .map(envelope_attachment_to_type)
                        .collect();
                }
            }
            msg.decryption_status = Some("decrypted".to_string());
            true
        }
        Err(err) => {
            tracing::warn!(
                "E2EE decrypt failed for msg {} (session {}): {}",
                msg.id,
                session_id,
                err
            );
            msg.decryption_status = Some("unavailable".to_string());
            false
        }
    }
}

/// Attempts to decrypt a single message in place using keys stored in SQLite `"megolm_inbound"`.
/// Returns `true` if the message is already plaintext or was successfully decrypted.
pub(crate) fn decrypt_message_local(store: &LocalStore, msg: &mut Message) -> bool {
    let mut cache = std::collections::HashMap::new();
    decrypt_message_with_cache(store, &mut cache, msg)
}

/// Decrypts a batch of messages in a blocking worker with per-session caching, syncing server
/// room keys for `conversation_id` once if any encrypted message is missing its local key.
pub(crate) async fn decrypt_messages_with_sync(
    api: &ApiClient,
    store: &LocalStore,
    conversation_id: &str,
    msgs: &mut [Message],
) {
    if !msgs.iter().any(|m| m.encrypted) {
        for m in msgs.iter_mut() {
            if m.decryption_status.is_none() {
                m.decryption_status = Some("plaintext".to_string());
            }
        }
        return;
    }

    let mut cache = std::collections::HashMap::new();
    let mut missing_indices = Vec::new();
    for (idx, msg) in msgs.iter_mut().enumerate() {
        if !decrypt_message_with_cache(store, &mut cache, msg) {
            missing_indices.push(idx);
        }
    }
    if missing_indices.is_empty() {
        return;
    }
    if sync_room_keys(api, store, Some(conversation_id)).await > 0 {
        // Clear negative cache entries so newly synced keys are loaded.
        cache.retain(|_, v| v.is_some());
        for idx in missing_indices {
            decrypt_message_with_cache(store, &mut cache, &mut msgs[idx]);
        }
    }
}

/// Encrypts an outgoing `SendMessageRequest` using the conversation's outbound Megolm session,
/// persisting both the self-inbound key (for local history + cloud backup) and the DB room key
/// (`POST /api/e2ee/room-keys`) whenever a new session is created.
pub(crate) async fn encrypt_send_request(
    api: &ApiClient,
    store: &LocalStore,
    user_id: Option<&str>,
    conversation_type: &str,
    conversation_id: &str,
    epoch: u32,
    mut req: SendMessageRequest,
) -> Result<(SendMessageRequest, String), ApiError> {
    let device_id = ensure_device_id(api, store, user_id).await?;
    let pickle_key = get_or_create_pickle_key(store)?;
    let epoch = epoch.max(1);
    let now = now_ms();

    let (mut session, is_new, created_at_ms) = load_valid_outbound_session(
        store,
        conversation_id,
        epoch,
        now,
        &pickle_key,
    )
    .filter(|(s, _, _)| {
        // Ensure we still have the corresponding inbound key locally so we can decrypt our own messages.
        store
            .e2ee_get(NS_MEGOLM_INBOUND, &s.session_id())
            .ok()
            .flatten()
            .and_then(|b| parse_stored_session_key(&b))
            .is_some()
    })
    .unwrap_or_else(|| (OutboundMegolmSession::new(), true, now));

    if is_new {
        let session_id = session.session_id();
        let session_key = session.session_key();
        let self_item = BackupSessionItem {
            conversation_id: conversation_id.to_string(),
            session_id: session_id.clone(),
            session_key: session_key.clone(),
            epoch: Some(epoch as u64),
            sender_device_id: Some(device_id.clone()),
        };
        store_inbound_session_if_missing(store, &self_item);

        // Save room key to backend DB so both our other devices and the peer can decrypt.
        let payload = RoomKeyPayload {
            conversation_type: Some(conversation_type.to_string()),
            conversation_id: conversation_id.to_string(),
            session_id,
            session_key,
            sender_device_id: Some(device_id.clone()),
            epoch: Some(epoch as i32),
        };
        if let Err(err) = api.e2ee_save_room_key(&payload).await {
            tracing::warn!("Failed to persist E2EE room key to server: {err}");
        }
    }

    let plaintext_body = req.content.clone();
    let envelope_attachments = extract_envelope_attachments(req.attachments.take());
    let envelope = EnvelopeV1 {
        v: 1,
        body: plaintext_body.clone(),
        attachments: envelope_attachments,
        reply_to: req.reply_to_id.clone(),
        mentions: None,
        edit: None,
        reaction: None,
        link_previews: None,
    };

    let enc = session
        .encrypt_envelope(&envelope, epoch as u64, &device_id)
        .map_err(|e| e2ee_err(format!("Megolm encrypt failed: {e}")))?;

    let stored = StoredOutboundSession {
        pickle: session.to_encrypted_pickle(&pickle_key),
        session_id: session.session_id(),
        epoch,
        created_at_ms,
    };
    if let Ok(bytes) = serde_json::to_vec(&stored).map(Zeroizing::new) {
        let _ = store.e2ee_set(NS_MEGOLM_OUTBOUND, conversation_id, &bytes);
    }

    req.content = String::new();
    req.encrypted = Some(true);
    req.e2ee_ciphertext = Some(enc.ciphertext);
    req.e2ee_meta = Some(
        serde_json::to_value(&enc.meta)
            .map_err(|e| e2ee_err(format!("Failed to serialize e2ee_meta: {e}")))?,
    );

    Ok((req, plaintext_body))
}

fn load_valid_outbound_session(
    store: &LocalStore,
    conversation_id: &str,
    current_epoch: u32,
    now: u64,
    pickle_key: &Zeroizing<[u8; 32]>,
) -> Option<(OutboundMegolmSession, bool, u64)> {
    let raw = store.e2ee_get(NS_MEGOLM_OUTBOUND, conversation_id).ok()??;
    let stored: StoredOutboundSession = serde_json::from_slice(&raw).ok()?;
    let session = OutboundMegolmSession::from_encrypted_pickle(&stored.pickle, pickle_key).ok()?;
    let age_ms = now.saturating_sub(stored.created_at_ms);
    if session.should_rotate(
        stored.epoch as u64,
        current_epoch as u64,
        stored.created_at_ms / 1000,
        now / 1000,
    ) || age_ms >= MAX_SESSION_AGE_MS
    {
        return None;
    }
    Some((session, false, stored.created_at_ms))
}

pub(crate) fn is_e2ee_required_error(err: &ApiError) -> bool {
    matches!(
        err,
        ApiError::Http { status: 409, message, .. } if message.contains("e2ee_required")
    )
}

fn encode_fragment_component(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '%' => out.push_str("%25"),
            '+' => out.push_str("%2B"),
            '/' => out.push_str("%2F"),
            '=' => out.push_str("%3D"),
            '&' => out.push_str("%26"),
            '#' => out.push_str("%23"),
            '?' => out.push_str("%3F"),
            _ => out.push(ch),
        }
    }
    out
}

/// Restores an `EnvelopeAttachment` to `Attachment`, encoding AES-GCM key/IV/SHA-256 in the URL
/// fragment so `types::Attachment` needs no schema changes and stays compatible with `extract_e2ee_attachment_id`.
fn envelope_attachment_to_type(att: EnvelopeAttachment) -> Attachment {
    let base = if !att.url.trim().is_empty() {
        att.url.trim().to_string()
    } else if let Some(id) = att.id.as_deref().filter(|s| !s.trim().is_empty()) {
        format!("/api/e2ee/attachments/{}", id.trim())
    } else {
        String::new()
    };
    let clean_base = base.split('#').next().unwrap_or(&base);
    let url = if !clean_base.is_empty() && !att.key.trim().is_empty() && !att.iv.trim().is_empty() {
        format!(
            "{}#e2ee_key={}&e2ee_iv={}&e2ee_sha256={}",
            clean_base,
            encode_fragment_component(att.key.trim()),
            encode_fragment_component(att.iv.trim()),
            att.sha256.trim().to_ascii_lowercase(),
        )
    } else {
        base
    };
    Attachment {
        url,
        filename: att.name,
        size: att.size,
        content_type: att.mime,
    }
}

fn extract_envelope_attachments(
    raw: Option<Vec<serde_json::Value>>,
) -> Option<Vec<EnvelopeAttachment>> {
    let items = raw?;
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        if let Ok(mut att) = serde_json::from_value::<EnvelopeAttachment>(item.clone()) {
            att.sha256 = att.sha256.to_ascii_lowercase();
            if att.mime.is_empty() {
                att.mime = "application/octet-stream".to_string();
            }
            out.push(att);
            continue;
        }
        let Some(obj) = item.as_object() else {
            continue;
        };
        let url = obj
            .get("url")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .unwrap_or("")
            .to_string();
        if url.is_empty() {
            continue;
        }
        let name = obj
            .get("name")
            .or_else(|| obj.get("filename"))
            .and_then(|v| v.as_str())
            .unwrap_or("anexo")
            .to_string();
        let mime = obj
            .get("mime")
            .or_else(|| obj.get("type"))
            .or_else(|| obj.get("content_type"))
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .unwrap_or("application/octet-stream")
            .to_string();
        let size = obj.get("size").and_then(|v| v.as_u64()).unwrap_or(0);
        let key = obj
            .get("key")
            .or_else(|| obj.get("e2ee_key"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let iv = obj
            .get("iv")
            .or_else(|| obj.get("e2ee_iv"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let sha256 = obj
            .get("sha256")
            .or_else(|| obj.get("e2ee_sha256"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        let id = obj
            .get("id")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string());
        out.push(EnvelopeAttachment {
            url,
            id,
            name,
            mime,
            size,
            key,
            iv,
            sha256,
            w: None,
            h: None,
            thumbnail: None,
        });
    }
    if out.is_empty() {
        None
    } else {
        Some(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn megolm_encrypt_and_backup_style_inbound_decrypt_roundtrip() {
        let db_path = std::env::temp_dir().join(format!(
            "zerovc_e2ee_test_{}_{}.db",
            std::process::id(),
            now_ms()
        ));
        let store = LocalStore::open(&db_path).unwrap();

        let mut outbound = OutboundMegolmSession::new();
        let item = BackupSessionItem {
            conversation_id: "dm-1".to_string(),
            session_id: outbound.session_id(),
            session_key: outbound.session_key(),
            epoch: Some(1),
            sender_device_id: Some("dev-1".to_string()),
        };
        assert!(store_inbound_session_if_missing(&store, &item));
        // Must not overwrite existing restored backup key.
        assert!(!store_inbound_session_if_missing(&store, &item));

        let env = EnvelopeV1 {
            v: 1,
            body: "olá mundo secreto".to_string(),
            attachments: None,
            reply_to: Some("msg-0".to_string()),
            mentions: None,
            edit: None,
            reaction: None,
            link_previews: None,
        };
        let enc = outbound.encrypt_envelope(&env, 1, "dev-1").unwrap();

        let mut msg: Message = serde_json::from_value(json!({
            "id": "msg-1",
            "dm_room_id": "dm-1",
            "author_id": "u1",
            "author": { "id": "u1", "username": "alice" },
            "content": "",
            "created_at": "2026-12-02T12:00:00Z",
            "encrypted": true,
            "e2ee_ciphertext": enc.ciphertext,
            "e2ee_meta": enc.meta,
        }))
        .unwrap();

        assert!(decrypt_message_local(&store, &mut msg));
        assert_eq!(msg.content, "olá mundo secreto");
        assert_eq!(msg.reply_to_id.as_deref(), Some("msg-0"));
        assert_eq!(msg.decryption_status.as_deref(), Some("decrypted"));

        let att_env = EnvelopeV1 {
            v: 1,
            body: String::new(),
            attachments: Some(vec![EnvelopeAttachment {
                url: "/api/e2ee/attachments/att-123".to_string(),
                id: Some("att-123".to_string()),
                name: "photo.png".to_string(),
                mime: "image/png".to_string(),
                size: 42,
                key: "a+b/c=".to_string(),
                iv: "x+y/z=".to_string(),
                sha256: "deadbeef".to_string(),
                w: None,
                h: None,
                thumbnail: None,
            }]),
            reply_to: None,
            mentions: None,
            edit: None,
            reaction: None,
            link_previews: None,
        };
        let enc_att = outbound.encrypt_envelope(&att_env, 1, "dev-1").unwrap();
        let mut att_msg: Message = serde_json::from_value(json!({
            "id": "msg-2",
            "dm_room_id": "dm-1",
            "author_id": "u1",
            "author": { "id": "u1", "username": "alice" },
            "content": "",
            "created_at": "2026-12-02T12:01:00Z",
            "encrypted": true,
            "e2ee_ciphertext": enc_att.ciphertext,
            "e2ee_meta": enc_att.meta,
        }))
        .unwrap();
        assert!(decrypt_message_local(&store, &mut att_msg));
        assert_eq!(att_msg.attachments.len(), 1);
        assert_eq!(att_msg.attachments[0].filename, "photo.png");
        assert_eq!(att_msg.attachments[0].content_type, "image/png");
        assert_eq!(att_msg.attachments[0].size, 42);
        assert_eq!(
            att_msg.attachments[0].url,
            "/api/e2ee/attachments/att-123#e2ee_key=a%2Bb%2Fc%3D&e2ee_iv=x%2By%2Fz%3D&e2ee_sha256=deadbeef"
        );

        let extracted = extract_envelope_attachments(Some(vec![serde_json::to_value(
            &att_env.attachments.as_ref().unwrap()[0],
        )
        .unwrap()]))
        .unwrap();
        assert_eq!(extracted.len(), 1);
        assert_eq!(extracted[0].key, "a+b/c=");

        let _ = std::fs::remove_file(&db_path);
    }
}
