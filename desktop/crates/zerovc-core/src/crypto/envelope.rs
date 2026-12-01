//! ZeroVC Opt-in E2EE - Canonical Envelopes (RFC 8785 Compatible) & Wire Framing.
//!
//! Mirrors `client/src/crypto/envelope.ts` and `client/src/messaging/messageCodec.ts`
//! for 100% wire compatibility with existing ZeroVC servers and web clients.

use std::cmp::Ordering;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use super::{CryptoError, Result};

/// Supported envelope schema version.
pub const ENVELOPE_VERSION: u32 = 1;

/// Megolm algorithm identifier on wire `e2ee_meta`.
pub const MEGOLM_ALGORITHM: &str = "m.megolm.v1.aes-sha2";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EnvelopeThumbnail {
    pub url: String,
    pub key: String,
    pub iv: String,
    pub sha256: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EnvelopeAttachment {
    pub url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    pub name: String,
    pub mime: String,
    pub size: u64,
    pub key: String,
    pub iv: String,
    pub sha256: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub w: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub h: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thumbnail: Option<EnvelopeThumbnail>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EnvelopeEdit {
    pub target_message_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub original_created_at: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ReactionAction {
    Add,
    Remove,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EnvelopeReaction {
    pub target_message_id: String,
    pub emoji: String,
    pub action: ReactionAction,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EnvelopeV1 {
    pub v: u32,
    pub body: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reply_to: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attachments: Option<Vec<EnvelopeAttachment>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mentions: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link_previews: Option<Vec<Value>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub edit: Option<EnvelopeEdit>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reaction: Option<EnvelopeReaction>,
}

impl EnvelopeV1 {
    /// Creates a minimal text `EnvelopeV1` with `v: 1`.
    pub fn text(body: impl Into<String>) -> Self {
        Self {
            v: ENVELOPE_VERSION,
            body: body.into(),
            reply_to: None,
            attachments: None,
            mentions: None,
            link_previews: None,
            edit: None,
            reaction: None,
        }
    }
}

/// Wire metadata sent alongside `e2ee_ciphertext` on REST / WebSocket messages.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct E2eeMeta {
    pub v: u32,
    pub alg: String,
    pub session_id: String,
    pub sender_device_id: String,
    pub msg_index: u32,
    pub epoch: u64,
    pub ciphertext_hash: String,
}

/// Top-level encrypted message wire envelope.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EncryptedMessageEnvelope {
    pub encrypted: bool,
    pub e2ee_ciphertext: String,
    pub e2ee_meta: E2eeMeta,
    #[serde(default)]
    pub content: String,
}

/// Compares two strings lexicographically by UTF-16 code units (RFC 8785 §3.2.3).
fn cmp_utf16(a: &str, b: &str) -> Ordering {
    a.encode_utf16().cmp(b.encode_utf16())
}

/// Deterministically serializes a JSON value according to RFC 8785 rules:
/// - Object keys sorted lexicographically by UTF-16 code units
/// - No whitespace between tokens
pub fn canonical_json_stringify(value: &Value) -> String {
    match value {
        Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => {
            serde_json::to_string(value).expect("primitive JSON serialization cannot fail")
        }
        Value::Array(items) => {
            let mut out = String::from("[");
            for (idx, item) in items.iter().enumerate() {
                if idx > 0 {
                    out.push(',');
                }
                out.push_str(&canonical_json_stringify(item));
            }
            out.push(']');
            out
        }
        Value::Object(map) => {
            let mut entries: Vec<(&String, &Value)> = map.iter().collect();
            entries.sort_by(|(ka, _), (kb, _)| cmp_utf16(ka, kb));

            let mut out = String::from("{");
            for (idx, (k, v)) in entries.iter().enumerate() {
                if idx > 0 {
                    out.push(',');
                }
                out.push_str(&serde_json::to_string(k).expect("string serialization cannot fail"));
                out.push(':');
                out.push_str(&canonical_json_stringify(v));
            }
            out.push('}');
            out
        }
    }
}

/// Serializes an `EnvelopeV1` into deterministic, canonical RFC 8785 JSON.
pub fn serialize_envelope(env: &EnvelopeV1) -> Result<String> {
    if env.v != ENVELOPE_VERSION {
        return Err(CryptoError::InvalidInput(format!(
            "UNSUPPORTED_ENVELOPE_VERSION: Only envelope v:1 is supported (got {})",
            env.v
        )));
    }

    let mut sanitized = Map::new();
    sanitized.insert("v".to_owned(), Value::from(ENVELOPE_VERSION));
    sanitized.insert("body".to_owned(), Value::from(env.body.as_str()));

    if let Some(reply_to) = &env.reply_to {
        sanitized.insert("reply_to".to_owned(), Value::from(reply_to.as_str()));
    }

    if let Some(attachments) = &env.attachments {
        if !attachments.is_empty() {
            let normalized: Vec<Value> = attachments
                .iter()
                .map(|att| {
                    let mut obj = Map::new();
                    obj.insert("url".to_owned(), Value::from(att.url.as_str()));
                    obj.insert("name".to_owned(), Value::from(att.name.as_str()));
                    obj.insert("mime".to_owned(), Value::from(att.mime.as_str()));
                    obj.insert("size".to_owned(), Value::from(att.size));
                    obj.insert("key".to_owned(), Value::from(att.key.as_str()));
                    obj.insert("iv".to_owned(), Value::from(att.iv.as_str()));
                    obj.insert(
                        "sha256".to_owned(),
                        Value::from(att.sha256.to_ascii_lowercase()),
                    );
                    if let Some(id) = att.id.as_deref().filter(|s| !s.is_empty()) {
                        obj.insert("id".to_owned(), Value::from(id));
                    }
                    if let Some(w) = att.w {
                        obj.insert("w".to_owned(), Value::from(w));
                    }
                    if let Some(h) = att.h {
                        obj.insert("h".to_owned(), Value::from(h));
                    }
                    if let Some(thumb) = &att.thumbnail {
                        if let Ok(v) = serde_json::to_value(thumb) {
                            obj.insert("thumbnail".to_owned(), v);
                        }
                    }
                    Value::Object(obj)
                })
                .collect();
            sanitized.insert("attachments".to_owned(), Value::Array(normalized));
        }
    }

    if let Some(mentions) = &env.mentions {
        if !mentions.is_empty() {
            let mut sorted = mentions.clone();
            sorted.sort_by(|a, b| cmp_utf16(a, b));
            sanitized.insert(
                "mentions".to_owned(),
                Value::Array(sorted.into_iter().map(Value::from).collect()),
            );
        }
    }

    if let Some(previews) = &env.link_previews {
        if !previews.is_empty() {
            sanitized.insert("link_previews".to_owned(), Value::Array(previews.clone()));
        }
    }

    if let Some(edit) = &env.edit {
        let mut obj = Map::new();
        obj.insert(
            "target_message_id".to_owned(),
            Value::from(edit.target_message_id.as_str()),
        );
        if let Some(ts) = edit
            .original_created_at
            .as_deref()
            .filter(|s| !s.is_empty())
        {
            obj.insert("original_created_at".to_owned(), Value::from(ts));
        }
        sanitized.insert("edit".to_owned(), Value::Object(obj));
    }

    if let Some(reaction) = &env.reaction {
        let mut obj = Map::new();
        obj.insert(
            "target_message_id".to_owned(),
            Value::from(reaction.target_message_id.as_str()),
        );
        obj.insert("emoji".to_owned(), Value::from(reaction.emoji.as_str()));
        obj.insert(
            "action".to_owned(),
            Value::from(match reaction.action {
                ReactionAction::Add => "add",
                ReactionAction::Remove => "remove",
            }),
        );
        sanitized.insert("reaction".to_owned(), Value::Object(obj));
    }

    Ok(canonical_json_stringify(&Value::Object(sanitized)))
}

/// Parses and strictly validates a canonical or serialized `EnvelopeV1` JSON string.
pub fn parse_envelope(serialized: &str) -> Result<EnvelopeV1> {
    let parsed: Value = serde_json::from_str(serialized)?;
    let obj = parsed.as_object().ok_or_else(|| {
        CryptoError::InvalidInput("MALFORMED_ENVELOPE: Root value must be an object".to_owned())
    })?;

    let v = obj.get("v").and_then(Value::as_u64).ok_or_else(|| {
        CryptoError::InvalidInput("UNSUPPORTED_ENVELOPE_VERSION: Missing version".to_owned())
    })?;
    if v != u64::from(ENVELOPE_VERSION) {
        return Err(CryptoError::InvalidInput(format!(
            "UNSUPPORTED_ENVELOPE_VERSION: Received version {v}, expected 1"
        )));
    }

    let body = obj
        .get("body")
        .and_then(Value::as_str)
        .ok_or_else(|| {
            CryptoError::InvalidInput("INVALID_ENVELOPE: body must be a string".to_owned())
        })?
        .to_owned();

    let mut env = EnvelopeV1::text(body);

    if let Some(reply_to) = obj.get("reply_to").and_then(Value::as_str) {
        if !reply_to.is_empty() {
            env.reply_to = Some(reply_to.to_owned());
        }
    }

    if let Some(Value::Array(arr)) = obj.get("attachments") {
        let mut attachments = Vec::with_capacity(arr.len());
        for item in arr {
            let mut att: EnvelopeAttachment = serde_json::from_value(item.clone())?;
            att.sha256 = att.sha256.to_ascii_lowercase();
            if att.mime.is_empty() {
                att.mime = "application/octet-stream".to_owned();
            }
            attachments.push(att);
        }
        env.attachments = Some(attachments);
    }

    if let Some(Value::Array(arr)) = obj.get("mentions") {
        let mentions = arr
            .iter()
            .filter_map(|m| m.as_str().map(str::to_owned))
            .collect();
        env.mentions = Some(mentions);
    }

    if let Some(Value::Array(arr)) = obj.get("link_previews") {
        env.link_previews = Some(arr.clone());
    }

    if let Some(edit_val) = obj.get("edit").filter(|v| v.is_object()) {
        env.edit = Some(serde_json::from_value(edit_val.clone())?);
    }

    if let Some(reaction_val) = obj.get("reaction").filter(|v| v.is_object()) {
        env.reaction = Some(serde_json::from_value(reaction_val.clone())?);
    }

    Ok(env)
}

/// Checks whether a parsed JSON wire message represents an encrypted ZeroVC envelope.
pub fn is_encrypted_envelope(payload: &Value) -> bool {
    let Some(obj) = payload.as_object() else {
        return false;
    };
    if obj.get("encrypted").and_then(Value::as_bool) != Some(true) {
        return false;
    }
    let has_ciphertext = obj
        .get("e2ee_ciphertext")
        .and_then(Value::as_str)
        .is_some_and(|s| !s.is_empty());
    let has_meta = obj
        .get("e2ee_meta")
        .and_then(Value::as_object)
        .and_then(|m| m.get("session_id"))
        .and_then(Value::as_str)
        .is_some_and(|s| !s.is_empty());
    has_ciphertext && has_meta
}

/// Checks whether a raw JSON string represents an encrypted ZeroVC wire envelope.
pub fn is_encrypted_envelope_str(raw: &str) -> bool {
    serde_json::from_str::<Value>(raw)
        .map(|v| is_encrypted_envelope(&v))
        .unwrap_or(false)
}

/// Encodes an `EncryptedMessageEnvelope` into JSON for transport.
pub fn encode_encrypted_envelope(envelope: &EncryptedMessageEnvelope) -> Result<String> {
    if !envelope.encrypted || envelope.e2ee_ciphertext.is_empty() {
        return Err(CryptoError::InvalidInput(
            "EncryptedMessageEnvelope must have encrypted=true and non-empty e2ee_ciphertext"
                .to_owned(),
        ));
    }
    Ok(serde_json::to_string(envelope)?)
}

/// Decodes an `EncryptedMessageEnvelope` from JSON wire representation.
pub fn decode_encrypted_envelope(raw: &str) -> Result<EncryptedMessageEnvelope> {
    let value: Value = serde_json::from_str(raw)?;
    if !is_encrypted_envelope(&value) {
        return Err(CryptoError::InvalidInput(
            "Payload is not a valid encrypted envelope".to_owned(),
        ));
    }
    Ok(serde_json::from_value(value)?)
}
