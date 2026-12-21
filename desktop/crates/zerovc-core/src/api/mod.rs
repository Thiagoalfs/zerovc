use crate::storage::TokenVault;
use crate::types::{
    Channel, ChannelReadState, ChannelType, CustomActivity, DMGroup, DMRoom, FavoriteGif,
    Friendship, GameIconResult, GameSearchResult, GifItem, Guild, Invite, LinkPreview, Message,
    Role, ServerEmoji, ServerFolder, User, UserStatus, VoiceJoinResponse, VoiceSession,
};
use reqwest::header::{HeaderMap, HeaderValue, AUTHORIZATION, CONTENT_TYPE};
use reqwest::{multipart, Method, StatusCode};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;
use thiserror::Error;
use tokio::sync::RwLock;
use url::form_urlencoded;

pub const DEFAULT_SERVER_URL: &str = "http://127.0.0.1:8080";
pub const CLIENT_E2EE_VERSION: &str = "1";
const HEX_UPPER: &[u8; 16] = b"0123456789ABCDEF";

#[derive(Debug, Error)]
pub enum ApiError {
    #[error("HTTP {status}: {message}")]
    Http {
        status: u16,
        message: String,
        requires_2fa: bool,
        upgrade_required: bool,
        min_version: Option<u32>,
    },
    #[error("Invalid path segment")]
    InvalidPathSegment,
    #[error("Network error: {0}")]
    Network(#[from] reqwest::Error),
    #[error("JSON error: {0}")]
    Json(#[from] serde_json::Error),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AuthResponse {
    pub token: String,
    #[serde(default)]
    pub csrf_token: Option<String>,
    pub user: User,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RegisterResponse {
    #[serde(default)]
    pub requires_verification: bool,
    #[serde(default)]
    pub email: Option<String>,
    #[serde(default)]
    pub user: Option<User>,
    #[serde(default)]
    pub token: Option<String>,
    #[serde(default)]
    pub csrf_token: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub enum LoginOutcome {
    Authenticated(AuthResponse),
    Requires2FA {
        twofa_challenge: String,
    },
    RequiresEmailVerification {
        email: String,
        message: String,
    },
}

impl<'de> Deserialize<'de> for LoginOutcome {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let val = Value::deserialize(deserializer)?;
        if val
            .get("requires_2fa")
            .and_then(|v| v.as_bool())
            .unwrap_or(false)
        {
            let twofa_challenge = val
                .get("twofa_challenge")
                .and_then(|v| v.as_str())
                .unwrap_or_default()
                .to_string();
            return Ok(Self::Requires2FA { twofa_challenge });
        }
        if val
            .get("requires_verification")
            .and_then(|v| v.as_bool())
            .unwrap_or(false)
        {
            let email = val
                .get("email")
                .and_then(|v| v.as_str())
                .unwrap_or_default()
                .to_string();
            let message = val
                .get("message")
                .or_else(|| val.get("error"))
                .and_then(|v| v.as_str())
                .unwrap_or("Verifique seu e-mail para continuar.")
                .to_string();
            return Ok(Self::RequiresEmailVerification { email, message });
        }
        let auth: AuthResponse = serde_json::from_value(val).map_err(serde::de::Error::custom)?;
        Ok(Self::Authenticated(auth))
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ChannelPositionUpdate {
    pub id: String,
    pub position: i32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub category_id: Option<String>,
    pub clear_category: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct UpdateProfileRequest {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub username: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub display_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub avatar_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub banner_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bio: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status: Option<UserStatus>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub custom_status: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub custom_activity: Option<Option<CustomActivity>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub show_activity_status: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub auto_detect_activity: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub server_folders: Option<Vec<ServerFolder>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub guild_positions: Option<Vec<String>>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct SendMessageRequest {
    pub content: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub attachments: Option<Vec<Value>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reply_to_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub is_tts: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub encrypted: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub e2ee_ciphertext: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub e2ee_meta: Option<Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct UpdateVoiceStateRequest {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub is_muted: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub is_deafened: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub is_screensharing: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct FriendsListResponse {
    #[serde(default)]
    pub friends: Vec<Friendship>,
    #[serde(default)]
    pub pending: Vec<Friendship>,
    #[serde(default)]
    pub incoming: Vec<Friendship>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UploadResult {
    #[serde(default)]
    pub id: Option<String>,
    pub url: String,
    #[serde(default)]
    pub filename: String,
    #[serde(default)]
    pub size: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UserProfileResponse {
    pub user: User,
    #[serde(default)]
    pub joined_at: Option<String>,
    #[serde(default)]
    pub mutual_guilds: Vec<Value>,
    #[serde(default)]
    pub mutual_friends: Vec<Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct E2eeDeviceRegistration {
    pub curve25519_key: String,
    pub ed25519_key: String,
    pub identity_signature: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fallback_key: Option<String>,
    pub one_time_keys: HashMap<String, String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToDeviceMessageInput {
    pub recipient_device_id: String,
    pub sender_device_id: String,
    pub msg_type: String,
    pub payload: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToDeviceMessage {
    pub id: String,
    pub recipient_device_id: String,
    pub sender_device_id: String,
    pub msg_type: String,
    pub payload: String,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct E2eeConfig {
    pub min_version: u32,
    pub recommended_version: u32,
    #[serde(default)]
    pub features: HashMap<String, bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct E2eeChannelAudience {
    pub channel_id: String,
    pub audience_hash: String,
    pub rotation_epoch: i32,
    #[serde(default)]
    pub epoch: Option<i32>,
    pub audience_limit: u32,
    pub member_count: u32,
    #[serde(default)]
    pub members: Vec<String>,
    #[serde(default)]
    pub devices: Vec<E2eeAudienceDevice>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct E2eeAudienceDevice {
    pub user_id: String,
    pub device_id: String,
    pub curve25519_key: String,
    pub ed25519_key: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct KeyRequestPayload {
    pub conversation_id: String,
    pub conversation_type: String,
    pub session_id: String,
    pub epoch: i32,
    pub requester_device_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct E2eeBackupPayload {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ciphertext: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub backup_ciphertext: Option<String>,
    pub iv: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub salt: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub key_count: Option<u32>,
    pub version: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub backup_public_key: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub wrapped_private_key: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RoomKeyPayload {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub conversation_type: Option<String>,
    pub conversation_id: String,
    pub session_id: String,
    pub session_key: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sender_device_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub epoch: Option<i32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StoredRoomKey {
    pub id: String,
    pub conversation_type: String,
    pub conversation_id: String,
    pub session_id: String,
    pub session_key: String,
    #[serde(default)]
    pub sender_device_id: Option<String>,
    pub epoch: i32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AuditLogActor {
    pub id: String,
    pub username: String,
    #[serde(default)]
    pub display_name: Option<String>,
    #[serde(default)]
    pub avatar_url: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AuditLogEntry {
    pub id: String,
    pub guild_id: String,
    pub actor_id: String,
    #[serde(default)]
    pub actor: Option<AuditLogActor>,
    pub action_type: String,
    #[serde(default)]
    pub target_id: Option<String>,
    #[serde(default)]
    pub target_user: Option<AuditLogActor>,
    #[serde(default)]
    pub details: Option<Value>,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ServerHealthInfo {
    pub status: String,
    #[serde(default)]
    pub version: Option<String>,
    #[serde(default)]
    pub require_email_verification: Option<bool>,
    pub normalized_url: String,
}

fn looks_like_local_host_or_port(raw: &str) -> bool {
    let authority = raw.split('/').next().unwrap_or(raw);
    if authority.starts_with('[') {
        return true;
    }
    let (host, has_explicit_port) = match authority.rsplit_once(':') {
        Some((h, p)) if !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()) => (h, true),
        _ => (authority, false),
    };
    if has_explicit_port {
        return true;
    }
    host.eq_ignore_ascii_case("localhost") || host.parse::<std::net::Ipv4Addr>().is_ok()
}

pub fn normalize_server_url(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("URL do servidor vazia.".to_string());
    }

    let lower = trimmed.to_ascii_lowercase();
    let (candidate, added_http) = if lower.starts_with("http://") || lower.starts_with("https://") {
        (trimmed.to_string(), false)
    } else if trimmed.contains("://") {
        (trimmed.to_string(), false)
    } else if looks_like_local_host_or_port(trimmed) {
        (format!("http://{trimmed}"), true)
    } else {
        (format!("https://{trimmed}"), false)
    };

    let mut parsed =
        url::Url::parse(&candidate).map_err(|e| format!("URL do servidor inválida: {e}"))?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return Err(format!(
            "Esquema inválido '{}': use http:// ou https://.",
            parsed.scheme()
        ));
    }
    if !parsed.has_host() {
        return Err("URL do servidor sem host.".to_string());
    }

    if added_http && parsed.port().is_none() {
        let _ = parsed.set_port(Some(8080));
    }

    let mut path = parsed.path().trim_end_matches('/').to_string();
    if let Some(stripped) = path.strip_suffix("/api") {
        path = stripped.trim_end_matches('/').to_string();
    }
    parsed.set_path(&path);
    parsed.set_query(None);
    parsed.set_fragment(None);

    Ok(parsed.as_str().trim_end_matches('/').to_string())
}

pub async fn check_server_health(raw_url: &str) -> Result<ServerHealthInfo, ApiError> {
    let normalized_url = normalize_server_url(raw_url).map_err(|message| ApiError::Http {
        status: 400,
        message,
        requires_2fa: false,
        upgrade_required: false,
        min_version: None,
    })?;

    let client = reqwest::Client::builder()
        .user_agent("ZeroVC-Desktop/2.0.0")
        .connect_timeout(Duration::from_secs(4))
        .timeout(Duration::from_secs(4))
        .build()?;

    let health_url = format!("{normalized_url}/health");
    let resp = client.get(&health_url).send().await?;
    if !resp.status().is_success() {
        let status = resp.status();
        return Err(parse_http_error(status, resp).await);
    }

    let body = resp.text().await.unwrap_or_default();
    if let Ok(val) = serde_json::from_str::<Value>(&body) {
        if val.is_object() {
            let status = val
                .get("status")
                .and_then(|v| v.as_str())
                .filter(|s| !s.trim().is_empty())
                .unwrap_or("ok")
                .to_string();
            let version = val
                .get("version")
                .and_then(|v| v.as_str())
                .filter(|s| !s.trim().is_empty())
                .map(str::to_string);
            let require_email_verification = val
                .get("require_email_verification")
                .and_then(|v| v.as_bool());
            return Ok(ServerHealthInfo {
                status,
                version,
                require_email_verification,
                normalized_url,
            });
        }
    }

    Ok(ServerHealthInfo {
        status: "ok".to_string(),
        version: None,
        require_email_verification: None,
        normalized_url,
    })
}

#[derive(Debug, Clone)]
pub struct RawHttpResponse {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

#[derive(Clone)]
pub struct ApiClient {
    http: reqwest::Client,
    base_url: Arc<RwLock<String>>,
    vault: TokenVault,
    csrf_token: Arc<RwLock<Option<String>>>,
}

impl ApiClient {
    pub fn new(vault: TokenVault, base_url: Option<String>) -> Self {
        let http = reqwest::Client::builder()
            .user_agent("ZeroVC-Desktop/2.0.0")
            .connect_timeout(Duration::from_secs(10))
            .timeout(Duration::from_secs(30))
            .build()
            .expect("failed to build reqwest client");
        Self {
            http,
            base_url: Arc::new(RwLock::new(
                base_url
                    .unwrap_or_else(|| DEFAULT_SERVER_URL.to_string())
                    .trim_end_matches('/')
                    .to_string(),
            )),
            vault,
            csrf_token: Arc::new(RwLock::new(None)),
        }
    }

    pub async fn base_url(&self) -> String {
        self.base_url.read().await.clone()
    }

    pub async fn set_base_url(&self, url: impl Into<String>) {
        let mut guard = self.base_url.write().await;
        *guard = url.into().trim_end_matches('/').to_string();
    }

    pub async fn set_csrf_token(&self, token: Option<String>) {
        let mut guard = self.csrf_token.write().await;
        *guard = token.filter(|t| !t.trim().is_empty());
    }

    pub fn resolve_asset_url(&self, raw: &str) -> String {
        let base = self
            .base_url
            .try_read()
            .map(|g| g.clone())
            .unwrap_or_else(|_| DEFAULT_SERVER_URL.to_string());
        resolve_asset_url_with_base(&base, raw)
    }

    pub async fn fetch_asset_bytes(&self, url: &str) -> Result<RawHttpResponse, String> {
        let base = self.base_url.read().await.clone();
        let resolved = resolve_asset_url_with_base(&base, url);
        let parsed = url::Url::parse(&resolved)
            .map_err(|e| format!("URL de asset inválida '{resolved}': {e}"))?;
        if !matches!(parsed.scheme(), "http" | "https") {
            return Err(format!("Esquema de URL não suportado: {}", parsed.scheme()));
        }

        let mut req = self.http.get(parsed.as_str());
        if let Ok(base_parsed) = url::Url::parse(&base) {
            if parsed.origin() == base_parsed.origin() {
                if let Some(token) = self.vault.get_token().await {
                    if let Ok(val) = HeaderValue::from_str(&format!("Bearer {token}")) {
                        req = req.header(AUTHORIZATION, val);
                    }
                }
            }
        }

        let resp = req
            .send()
            .await
            .map_err(|e| format!("Falha ao buscar asset '{resolved}': {e}"))?;
        let status = resp.status().as_u16();
        let headers = resp
            .headers()
            .iter()
            .filter_map(|(k, v)| {
                v.to_str()
                    .ok()
                    .map(|s| (k.as_str().to_string(), s.to_string()))
            })
            .collect();
        let body = resp
            .bytes()
            .await
            .map_err(|e| format!("Falha ao ler corpo do asset '{resolved}': {e}"))?
            .to_vec();

        Ok(RawHttpResponse {
            status,
            headers,
            body,
        })
    }

    async fn build_headers(
        &self,
        method: &Method,
        endpoint: &str,
        extra_headers: Option<&HeaderMap>,
    ) -> Result<HeaderMap, ApiError> {
        let mut headers = HeaderMap::new();
        headers.insert(
            "X-Client-E2EE-Version",
            HeaderValue::from_static(CLIENT_E2EE_VERSION),
        );

        if let Some(token) = self.vault.get_token().await {
            if let Ok(val) = HeaderValue::from_str(&format!("Bearer {token}")) {
                headers.insert(AUTHORIZATION, val);
            }
        }

        let is_mutating = matches!(
            *method,
            Method::POST | Method::PUT | Method::PATCH | Method::DELETE
        );
        if is_mutating && !is_public_auth_endpoint(endpoint) {
            let mut csrf = self.csrf_token.read().await.clone();
            if csrf.is_none() && self.vault.has_token().await {
                if let Ok(user) = Box::pin(self.request_inner::<User, ()>(
                    Method::GET,
                    "/auth/me",
                    None,
                    None,
                    true,
                ))
                .await
                {
                    if let Some(tok) = user.csrf_token {
                        self.set_csrf_token(Some(tok.clone())).await;
                        csrf = Some(tok);
                    } else {
                        csrf = self.csrf_token.read().await.clone();
                    }
                }
            }
            if let Some(tok) = csrf {
                if let Ok(val) = HeaderValue::from_str(&tok) {
                    headers.insert("X-CSRF-Token", val);
                }
            }
        }

        if let Some(extra) = extra_headers {
            for (k, v) in extra {
                headers.insert(k, v.clone());
            }
        }
        Ok(headers)
    }

    async fn request<T: DeserializeOwned>(
        &self,
        method: Method,
        endpoint: &str,
    ) -> Result<T, ApiError> {
        self.request_inner::<T, ()>(method, endpoint, None, None, false)
            .await
    }

    async fn request_json<T: DeserializeOwned, B: Serialize>(
        &self,
        method: Method,
        endpoint: &str,
        body: &B,
    ) -> Result<T, ApiError> {
        self.request_inner(method, endpoint, Some(body), None, false)
            .await
    }

    async fn request_empty<B: Serialize>(
        &self,
        method: Method,
        endpoint: &str,
        body: Option<&B>,
    ) -> Result<(), ApiError> {
        let _: Value = self
            .request_inner(method, endpoint, body, None, false)
            .await?;
        Ok(())
    }

    async fn request_inner<T: DeserializeOwned, B: Serialize>(
        &self,
        method: Method,
        endpoint: &str,
        body: Option<&B>,
        extra_headers: Option<&HeaderMap>,
        is_retry: bool,
    ) -> Result<T, ApiError> {
        let base = self.base_url.read().await.clone();
        let url = format!("{base}/api{endpoint}");
        let headers = self.build_headers(&method, endpoint, extra_headers).await?;

        let mut builder = self.http.request(method.clone(), &url).headers(headers);
        if let Some(payload) = body {
            builder = builder
                .header(CONTENT_TYPE, "application/json")
                .json(payload);
        }

        let resp = builder.send().await?;
        self.capture_response_csrf(resp.headers()).await;

        let status = resp.status();
        if !status.is_success() {
            let err = parse_http_error(status, resp).await;
            if status == StatusCode::FORBIDDEN
                && !is_retry
                && !is_public_auth_endpoint(endpoint)
                && matches!(&err, ApiError::Http { message, .. } if message.to_lowercase().contains("csrf"))
            {
                let _ = Box::pin(self.request_inner::<User, ()>(
                    Method::GET,
                    "/auth/me",
                    None,
                    None,
                    true,
                ))
                .await;
                return Box::pin(self.request_inner(method, endpoint, body, extra_headers, true))
                    .await;
            }
            return Err(err);
        }

        if status == StatusCode::NO_CONTENT {
            return serde_json::from_str("{}").map_err(Into::into);
        }

        let text = resp.text().await?;
        if text.trim().is_empty() {
            return serde_json::from_str("{}").map_err(Into::into);
        }
        let val: Value = serde_json::from_str(&text)?;
        if let Some(csrf) = val.get("csrf_token").and_then(|v| v.as_str()) {
            self.set_csrf_token(Some(csrf.to_string())).await;
        }
        serde_json::from_value(val).map_err(Into::into)
    }

    async fn capture_response_csrf(&self, headers: &HeaderMap) {
        if let Some(val) = headers.get("X-CSRF-Token").and_then(|v| v.to_str().ok()) {
            self.set_csrf_token(Some(val.to_string())).await;
        }
    }

    async fn upload_multipart(
        &self,
        endpoint: &str,
        bytes: Vec<u8>,
        filename: &str,
        mime: &str,
    ) -> Result<UploadResult, ApiError> {
        let base = self.base_url.read().await.clone();
        let url = format!("{base}/api{endpoint}");
        let headers = self.build_headers(&Method::POST, endpoint, None).await?;
        let part = multipart::Part::bytes(bytes)
            .file_name(filename.to_string())
            .mime_str(mime)?;
        let form = multipart::Form::new().part("file", part);

        let resp = self
            .http
            .post(&url)
            .headers(headers)
            .multipart(form)
            .send()
            .await?;
        self.capture_response_csrf(resp.headers()).await;
        if !resp.status().is_success() {
            return Err(parse_http_error(resp.status(), resp).await);
        }
        resp.json::<UploadResult>().await.map_err(Into::into)
    }

    // ---- Auth ----

    pub async fn login(
        &self,
        email: &str,
        password: &str,
        code: Option<&str>,
        twofa_challenge: Option<&str>,
    ) -> Result<LoginOutcome, ApiError> {
        let mut payload = json!({
            "email": email,
            "password": password,
        });
        if let Some(c) = code.map(str::trim).filter(|s| !s.is_empty()) {
            payload["code"] = json!(c);
        }
        if let Some(ch) = twofa_challenge.map(str::trim).filter(|s| !s.is_empty()) {
            payload["twofa_challenge"] = json!(ch);
        }

        let base = self.base_url.read().await.clone();
        let url = format!("{base}/api/auth/login");
        let headers = self.build_headers(&Method::POST, "/auth/login", None).await?;
        let resp = self
            .http
            .post(&url)
            .headers(headers)
            .header(CONTENT_TYPE, "application/json")
            .json(&payload)
            .send()
            .await?;
        self.capture_response_csrf(resp.headers()).await;

        let status = resp.status();
        let text = resp.text().await?;

        // Backend returns HTTP 403 with { "requires_verification": true, "email": "..." }
        // when the user's e-mail has not been verified yet.
        if status == StatusCode::FORBIDDEN {
            if let Ok(val) = serde_json::from_str::<Value>(&text) {
                if val
                    .get("requires_verification")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false)
                {
                    let outcome: LoginOutcome = serde_json::from_value(val)?;
                    return Ok(outcome);
                }
            }
            return Err(parse_http_error_body(status, &text));
        }

        if !status.is_success() {
            return Err(parse_http_error_body(status, &text));
        }

        let val: Value = serde_json::from_str(&text)?;
        if let Some(csrf) = val.get("csrf_token").and_then(|v| v.as_str()) {
            self.set_csrf_token(Some(csrf.to_string())).await;
        }
        let outcome: LoginOutcome = serde_json::from_value(val)?;
        if let LoginOutcome::Authenticated(ref auth) = outcome {
            if let Some(csrf) = &auth.csrf_token {
                self.set_csrf_token(Some(csrf.clone())).await;
            }
            let _ = self.vault.set_token(Some(auth.token.clone())).await;
        }
        Ok(outcome)
    }

    pub async fn register(
        &self,
        username: &str,
        email: &str,
        password: &str,
    ) -> Result<RegisterResponse, ApiError> {
        self.request_json(
            Method::POST,
            "/auth/register",
            &json!({
                "username": username,
                "email": email,
                "password": password,
            }),
        )
        .await
    }

    pub async fn verify_email(&self, email: &str, code: &str) -> Result<AuthResponse, ApiError> {
        let res: AuthResponse = self
            .request_json(
                Method::POST,
                "/auth/verify-email",
                &json!({
                    "email": email,
                    "code": code,
                }),
            )
            .await?;
        if let Some(csrf) = &res.csrf_token {
            self.set_csrf_token(Some(csrf.clone())).await;
        }
        if !res.token.trim().is_empty() {
            let _ = self.vault.set_token(Some(res.token.clone())).await;
        }
        Ok(res)
    }

    pub async fn resend_verification(&self, email: &str) -> Result<(), ApiError> {
        self.request_empty(
            Method::POST,
            "/auth/resend-verification",
            Some(&json!({ "email": email })),
        )
        .await
    }

    pub async fn forgot_password(&self, email: &str) -> Result<(), ApiError> {
        self.request_empty(
            Method::POST,
            "/auth/forgot-password",
            Some(&json!({ "email": email })),
        )
        .await
    }

    pub async fn verify_reset_token(&self, email: &str, code: &str) -> Result<(), ApiError> {
        self.request_empty(
            Method::POST,
            "/auth/verify-reset-token",
            Some(&json!({
                "email": email,
                "token": code,
            })),
        )
        .await
    }

    pub async fn reset_password(
        &self,
        email: &str,
        code: &str,
        new_password: &str,
    ) -> Result<(), ApiError> {
        self.request_empty(
            Method::POST,
            "/auth/reset-password",
            Some(&json!({
                "email": email,
                "token": code,
                "new_password": new_password,
            })),
        )
        .await
    }

    pub async fn me(&self) -> Result<User, ApiError> {
        self.request(Method::GET, "/auth/me").await
    }

    pub async fn logout(&self) -> Result<(), ApiError> {
        self.request_empty::<()>(Method::POST, "/auth/logout", None)
            .await
    }

    // ---- Users ----

    pub async fn update_profile(&self, req: &UpdateProfileRequest) -> Result<User, ApiError> {
        self.request_json(Method::PATCH, "/users/@me", req).await
    }

    pub async fn get_user_profile(
        &self,
        user_id: &str,
        guild_id: Option<&str>,
    ) -> Result<UserProfileResponse, ApiError> {
        let uid = encode_path_segment(user_id)?;
        let endpoint = match guild_id {
            Some(gid) => format!("/users/{uid}/profile?{}", encode_query(&[("guild_id", gid)])),
            None => format!("/users/{uid}/profile"),
        };
        self.request(Method::GET, &endpoint).await
    }

    pub async fn block_user(&self, user_id: &str) -> Result<(), ApiError> {
        let uid = encode_path_segment(user_id)?;
        self.request_empty::<()>(Method::POST, &format!("/users/{uid}/block"), None)
            .await
    }

    pub async fn unblock_user(&self, user_id: &str) -> Result<(), ApiError> {
        let uid = encode_path_segment(user_id)?;
        self.request_empty::<()>(Method::DELETE, &format!("/users/{uid}/block"), None)
            .await
    }

    pub async fn list_blocks(&self) -> Result<Vec<User>, ApiError> {
        self.request(Method::GET, "/users/me/blocks").await
    }

    // ---- Guilds ----

    pub async fn list_guilds(&self) -> Result<Vec<Guild>, ApiError> {
        self.request(Method::GET, "/guilds").await
    }

    pub async fn create_guild(
        &self,
        name: &str,
        icon_url: Option<&str>,
    ) -> Result<Guild, ApiError> {
        self.request_json(
            Method::POST,
            "/guilds",
            &json!({ "name": name, "icon_url": icon_url }),
        )
        .await
    }

    pub async fn get_guild(&self, guild_id: &str) -> Result<Guild, ApiError> {
        let gid = encode_path_segment(guild_id)?;
        self.request(Method::GET, &format!("/guilds/{gid}")).await
    }

    pub async fn update_guild(&self, guild_id: &str, patch: &Value) -> Result<Guild, ApiError> {
        let gid = encode_path_segment(guild_id)?;
        self.request_json(Method::PATCH, &format!("/guilds/{gid}"), patch)
            .await
    }

    pub async fn delete_guild(&self, guild_id: &str, code: Option<&str>) -> Result<(), ApiError> {
        let gid = encode_path_segment(guild_id)?;
        let endpoint = match code {
            Some(c) => format!("/guilds/{gid}?{}", encode_query(&[("code", c)])),
            None => format!("/guilds/{gid}"),
        };
        let mut extra = HeaderMap::new();
        if let Some(c) = code {
            if let Ok(val) = HeaderValue::from_str(c) {
                extra.insert("X-2FA-Code", val);
            }
        }
        let _: Value = self
            .request_inner(Method::DELETE, &endpoint, None::<&()>, Some(&extra), false)
            .await?;
        Ok(())
    }

    pub async fn leave_guild(&self, guild_id: &str) -> Result<(), ApiError> {
        let gid = encode_path_segment(guild_id)?;
        self.request_empty::<()>(Method::POST, &format!("/guilds/{gid}/leave"), None)
            .await
    }

    pub async fn transfer_guild_ownership(
        &self,
        guild_id: &str,
        new_owner_id: &str,
    ) -> Result<(), ApiError> {
        let gid = encode_path_segment(guild_id)?;
        self.request_empty(
            Method::POST,
            &format!("/guilds/{gid}/transfer-ownership"),
            Some(&json!({ "new_owner_id": new_owner_id })),
        )
        .await
    }

    pub async fn toggle_guild_mute(&self, guild_id: &str) -> Result<bool, ApiError> {
        #[derive(Deserialize)]
        struct Resp {
            is_muted: bool,
        }
        let gid = encode_path_segment(guild_id)?;
        let r: Resp = self
            .request(Method::POST, &format!("/guilds/{gid}/mute"))
            .await?;
        Ok(r.is_muted)
    }

    pub async fn get_guild_read_states(
        &self,
        guild_id: &str,
    ) -> Result<Vec<ChannelReadState>, ApiError> {
        let gid = encode_path_segment(guild_id)?;
        self.request(Method::GET, &format!("/guilds/{gid}/read-states"))
            .await
    }

    pub async fn get_guild_voice_states(
        &self,
        guild_id: &str,
    ) -> Result<HashMap<String, Vec<VoiceSession>>, ApiError> {
        #[derive(Deserialize)]
        struct Resp {
            #[serde(default)]
            voice_states: HashMap<String, Vec<VoiceSession>>,
        }
        let gid = encode_path_segment(guild_id)?;
        let r: Resp = self
            .request(Method::GET, &format!("/guilds/{gid}/voice-states"))
            .await?;
        Ok(r.voice_states)
    }

    pub async fn search_guild_messages(
        &self,
        guild_id: &str,
        query: &str,
    ) -> Result<Vec<Message>, ApiError> {
        let gid = encode_path_segment(guild_id)?;
        let qs = encode_query(&[("q", query)]);
        self.request(Method::GET, &format!("/guilds/{gid}/messages/search?{qs}"))
            .await
    }

    pub async fn get_guild_invites(&self, guild_id: &str) -> Result<Vec<Invite>, ApiError> {
        let gid = encode_path_segment(guild_id)?;
        self.request(Method::GET, &format!("/guilds/{gid}/invites"))
            .await
    }

    pub async fn create_invite(
        &self,
        guild_id: &str,
        force_new: bool,
        max_age: Option<u64>,
        max_uses: Option<u32>,
    ) -> Result<Invite, ApiError> {
        let gid = encode_path_segment(guild_id)?;
        let mut params = Vec::new();
        if force_new {
            params.push(("new", "true".to_string()));
        }
        if let Some(a) = max_age {
            params.push(("max_age", a.to_string()));
        }
        if let Some(u) = max_uses {
            params.push(("max_uses", u.to_string()));
        }
        let qs = if params.is_empty() {
            String::new()
        } else {
            let pairs: Vec<(&str, &str)> = params.iter().map(|(k, v)| (*k, v.as_str())).collect();
            format!("?{}", encode_query(&pairs))
        };
        self.request_json(
            Method::POST,
            &format!("/guilds/{gid}/invites{qs}"),
            &json!({ "max_age": max_age, "max_uses": max_uses }),
        )
        .await
    }

    pub async fn delete_invite(&self, guild_id: &str, code: &str) -> Result<(), ApiError> {
        let gid = encode_path_segment(guild_id)?;
        let c = encode_path_segment(code)?;
        self.request_empty::<()>(
            Method::DELETE,
            &format!("/guilds/{gid}/invites/{c}"),
            None,
        )
        .await
    }

    pub async fn get_invite(&self, code: &str) -> Result<Value, ApiError> {
        let c = encode_path_segment(code)?;
        self.request(Method::GET, &format!("/invites/{c}")).await
    }

    pub async fn join_invite(&self, code: &str) -> Result<String, ApiError> {
        #[derive(Deserialize)]
        struct Resp {
            guild_id: String,
        }
        let c = encode_path_segment(code)?;
        let r: Resp = self
            .request(Method::POST, &format!("/invites/{c}/join"))
            .await?;
        Ok(r.guild_id)
    }

    pub async fn get_guild_emojis(&self, guild_id: &str) -> Result<Vec<ServerEmoji>, ApiError> {
        let gid = encode_path_segment(guild_id)?;
        self.request(Method::GET, &format!("/guilds/{gid}/emojis"))
            .await
    }

    pub async fn create_emoji(
        &self,
        guild_id: &str,
        name: &str,
        image_url: &str,
    ) -> Result<ServerEmoji, ApiError> {
        let gid = encode_path_segment(guild_id)?;
        self.request_json(
            Method::POST,
            &format!("/guilds/{gid}/emojis"),
            &json!({ "name": name, "image_url": image_url }),
        )
        .await
    }

    pub async fn update_emoji(
        &self,
        guild_id: &str,
        emoji_id: &str,
        name: &str,
    ) -> Result<ServerEmoji, ApiError> {
        let gid = encode_path_segment(guild_id)?;
        let eid = encode_path_segment(emoji_id)?;
        self.request_json(
            Method::PATCH,
            &format!("/guilds/{gid}/emojis/{eid}"),
            &json!({ "name": name }),
        )
        .await
    }

    pub async fn delete_emoji(&self, guild_id: &str, emoji_id: &str) -> Result<(), ApiError> {
        let gid = encode_path_segment(guild_id)?;
        let eid = encode_path_segment(emoji_id)?;
        self.request_empty::<()>(
            Method::DELETE,
            &format!("/guilds/{gid}/emojis/{eid}"),
            None,
        )
        .await
    }

    pub async fn list_roles(&self, guild_id: &str) -> Result<Vec<Role>, ApiError> {
        let gid = encode_path_segment(guild_id)?;
        self.request(Method::GET, &format!("/guilds/{gid}/roles"))
            .await
    }

    pub async fn create_role(
        &self,
        guild_id: &str,
        name: &str,
        color: &str,
        permissions: Option<i64>,
    ) -> Result<Role, ApiError> {
        let gid = encode_path_segment(guild_id)?;
        self.request_json(
            Method::POST,
            &format!("/guilds/{gid}/roles"),
            &json!({ "name": name, "color": color, "permissions": permissions }),
        )
        .await
    }

    pub async fn update_role(
        &self,
        guild_id: &str,
        role_id: &str,
        patch: &Value,
    ) -> Result<Role, ApiError> {
        let gid = encode_path_segment(guild_id)?;
        let rid = encode_path_segment(role_id)?;
        self.request_json(
            Method::PATCH,
            &format!("/guilds/{gid}/roles/{rid}"),
            patch,
        )
        .await
    }

    pub async fn delete_role(&self, guild_id: &str, role_id: &str) -> Result<(), ApiError> {
        let gid = encode_path_segment(guild_id)?;
        let rid = encode_path_segment(role_id)?;
        self.request_empty::<()>(
            Method::DELETE,
            &format!("/guilds/{gid}/roles/{rid}"),
            None,
        )
        .await
    }

    pub async fn assign_role(
        &self,
        guild_id: &str,
        user_id: &str,
        role_id: &str,
    ) -> Result<(), ApiError> {
        let gid = encode_path_segment(guild_id)?;
        let uid = encode_path_segment(user_id)?;
        let rid = encode_path_segment(role_id)?;
        self.request_empty::<()>(
            Method::POST,
            &format!("/guilds/{gid}/members/{uid}/roles/{rid}"),
            None,
        )
        .await
    }

    pub async fn remove_role(
        &self,
        guild_id: &str,
        user_id: &str,
        role_id: &str,
    ) -> Result<(), ApiError> {
        let gid = encode_path_segment(guild_id)?;
        let uid = encode_path_segment(user_id)?;
        let rid = encode_path_segment(role_id)?;
        self.request_empty::<()>(
            Method::DELETE,
            &format!("/guilds/{gid}/members/{uid}/roles/{rid}"),
            None,
        )
        .await
    }

    pub async fn kick_member(&self, guild_id: &str, user_id: &str) -> Result<(), ApiError> {
        let gid = encode_path_segment(guild_id)?;
        let uid = encode_path_segment(user_id)?;
        self.request_empty::<()>(
            Method::POST,
            &format!("/guilds/{gid}/members/{uid}/kick"),
            None,
        )
        .await
    }

    pub async fn ban_member(
        &self,
        guild_id: &str,
        user_id: &str,
        reason: Option<&str>,
    ) -> Result<(), ApiError> {
        let gid = encode_path_segment(guild_id)?;
        let reason = reason.unwrap_or("").trim();
        self.request_empty(
            Method::POST,
            &format!("/guilds/{gid}/bans"),
            Some(&json!({ "user_id": user_id, "reason": reason })),
        )
        .await
    }

    pub async fn mute_member(
        &self,
        guild_id: &str,
        user_id: &str,
        duration_seconds: i64,
    ) -> Result<Option<String>, ApiError> {
        #[derive(Deserialize)]
        struct Resp {
            #[serde(default)]
            muted_until: Option<String>,
        }
        let gid = encode_path_segment(guild_id)?;
        let uid = encode_path_segment(user_id)?;
        let r: Resp = self
            .request_json(
                Method::POST,
                &format!("/guilds/{gid}/members/{uid}/mute"),
                &json!({ "duration_seconds": duration_seconds }),
            )
            .await?;
        Ok(r.muted_until)
    }

    pub async fn get_audit_logs(
        &self,
        guild_id: &str,
        action: Option<&str>,
        before: Option<&str>,
    ) -> Result<Vec<AuditLogEntry>, ApiError> {
        let gid = encode_path_segment(guild_id)?;
        let mut params = Vec::new();
        if let Some(a) = action
            .map(str::trim)
            .filter(|a| !a.is_empty() && *a != "ALL")
        {
            params.push(("action", a));
        }
        if let Some(b) = before.map(str::trim).filter(|b| !b.is_empty()) {
            params.push(("before", b));
        }
        let endpoint = if params.is_empty() {
            format!("/guilds/{gid}/audit-logs")
        } else {
            format!("/guilds/{gid}/audit-logs?{}", encode_query(&params))
        };
        self.request(Method::GET, &endpoint).await
    }

    // ---- Channels & Messages ----

    pub async fn create_channel(
        &self,
        guild_id: &str,
        name: &str,
        channel_type: ChannelType,
        category_id: Option<&str>,
        topic: Option<&str>,
    ) -> Result<Channel, ApiError> {
        let gid = encode_path_segment(guild_id)?;
        self.request_json(
            Method::POST,
            &format!("/guilds/{gid}/channels"),
            &json!({
                "name": name,
                "type": channel_type,
                "category_id": category_id,
                "topic": topic,
            }),
        )
        .await
    }

    pub async fn update_channel(&self, channel_id: &str, patch: &Value) -> Result<Channel, ApiError> {
        let cid = encode_path_segment(channel_id)?;
        self.request_json(Method::PATCH, &format!("/channels/{cid}"), patch)
            .await
    }

    pub async fn delete_channel(&self, channel_id: &str) -> Result<(), ApiError> {
        let cid = encode_path_segment(channel_id)?;
        self.request_empty::<()>(Method::DELETE, &format!("/channels/{cid}"), None)
            .await
    }

    pub async fn reorder_channels(
        &self,
        guild_id: &str,
        channels: &[ChannelPositionUpdate],
    ) -> Result<(), ApiError> {
        let gid = encode_path_segment(guild_id)?;
        let body = serde_json::json!({ "channels": channels });
        self.request_empty(
            Method::PUT,
            &format!("/guilds/{gid}/channels/positions"),
            Some(&body),
        )
        .await
    }

    pub async fn get_channel_messages(
        &self,
        channel_id: &str,
        limit: u32,
        before: Option<&str>,
    ) -> Result<Vec<Message>, ApiError> {
        let cid = encode_path_segment(channel_id)?;
        let limit_s = limit.to_string();
        let mut params = vec![("limit", limit_s.as_str())];
        if let Some(b) = before {
            params.push(("before", b));
        }
        let qs = encode_query(&params);
        self.request(Method::GET, &format!("/channels/{cid}/messages?{qs}"))
            .await
    }

    pub async fn send_channel_message(
        &self,
        channel_id: &str,
        req: &SendMessageRequest,
    ) -> Result<Message, ApiError> {
        let cid = encode_path_segment(channel_id)?;
        self.request_json(Method::POST, &format!("/channels/{cid}/messages"), req)
            .await
    }

    pub async fn update_channel_message(
        &self,
        channel_id: &str,
        message_id: &str,
        content: &str,
    ) -> Result<Message, ApiError> {
        let cid = encode_path_segment(channel_id)?;
        let mid = encode_path_segment(message_id)?;
        self.request_json(
            Method::PATCH,
            &format!("/channels/{cid}/messages/{mid}"),
            &json!({ "content": content }),
        )
        .await
    }

    pub async fn delete_channel_message(
        &self,
        channel_id: &str,
        message_id: &str,
    ) -> Result<(), ApiError> {
        let cid = encode_path_segment(channel_id)?;
        let mid = encode_path_segment(message_id)?;
        self.request_empty::<()>(
            Method::DELETE,
            &format!("/channels/{cid}/messages/{mid}"),
            None,
        )
        .await
    }

    pub async fn add_channel_reaction(
        &self,
        channel_id: &str,
        message_id: &str,
        emoji: &str,
    ) -> Result<(), ApiError> {
        let cid = encode_path_segment(channel_id)?;
        let mid = encode_path_segment(message_id)?;
        self.request_empty(
            Method::POST,
            &format!("/channels/{cid}/messages/{mid}/reactions"),
            Some(&json!({ "emoji": emoji })),
        )
        .await
    }

    pub async fn remove_channel_reaction(
        &self,
        channel_id: &str,
        message_id: &str,
        emoji: &str,
    ) -> Result<(), ApiError> {
        let cid = encode_path_segment(channel_id)?;
        let mid = encode_path_segment(message_id)?;
        let encoded = encode_path_segment(emoji)?;
        self.request_empty::<()>(
            Method::DELETE,
            &format!("/channels/{cid}/messages/{mid}/reactions/{encoded}"),
            None,
        )
        .await
    }

    pub async fn toggle_channel_pin(
        &self,
        channel_id: &str,
        message_id: &str,
    ) -> Result<bool, ApiError> {
        #[derive(Deserialize)]
        struct Resp {
            is_pinned: bool,
        }
        let cid = encode_path_segment(channel_id)?;
        let mid = encode_path_segment(message_id)?;
        let r: Resp = self
            .request(
                Method::POST,
                &format!("/channels/{cid}/messages/{mid}/pin"),
            )
            .await?;
        Ok(r.is_pinned)
    }

    pub async fn get_channel_pins(&self, channel_id: &str) -> Result<Vec<Message>, ApiError> {
        let cid = encode_path_segment(channel_id)?;
        self.request(Method::GET, &format!("/channels/{cid}/pins"))
            .await
    }

    pub async fn search_channel_messages(
        &self,
        channel_id: &str,
        query: &str,
    ) -> Result<Vec<Message>, ApiError> {
        let cid = encode_path_segment(channel_id)?;
        let qs = encode_query(&[("q", query)]);
        self.request(
            Method::GET,
            &format!("/channels/{cid}/messages/search?{qs}"),
        )
        .await
    }

    pub async fn ack_channel(
        &self,
        channel_id: &str,
        message_id: Option<&str>,
    ) -> Result<(), ApiError> {
        let cid = encode_path_segment(channel_id)?;
        self.request_empty(
            Method::POST,
            &format!("/channels/{cid}/ack"),
            Some(&json!({ "message_id": message_id })),
        )
        .await
    }

    // ---- DMs & DM Groups ----

    pub async fn list_dm_rooms(&self) -> Result<Vec<DMRoom>, ApiError> {
        self.request(Method::GET, "/dms").await
    }

    pub async fn create_or_get_dm(&self, recipient_id: &str) -> Result<DMRoom, ApiError> {
        self.request_json(
            Method::POST,
            "/dms",
            &json!({ "recipient_id": recipient_id }),
        )
        .await
    }

    pub async fn close_dm_room(&self, room_id: &str) -> Result<(), ApiError> {
        let rid = encode_path_segment(room_id)?;
        self.request_empty::<()>(Method::POST, &format!("/dms/{rid}/close"), None)
            .await
    }

    pub async fn get_dm_messages(
        &self,
        room_id: &str,
        limit: u32,
        before: Option<&str>,
    ) -> Result<Vec<Message>, ApiError> {
        let rid = encode_path_segment(room_id)?;
        let limit_s = limit.to_string();
        let mut params = vec![("limit", limit_s.as_str())];
        if let Some(b) = before {
            params.push(("before", b));
        }
        let qs = encode_query(&params);
        self.request(Method::GET, &format!("/dms/{rid}/messages?{qs}"))
            .await
    }

    pub async fn send_dm_message(
        &self,
        room_id: &str,
        req: &SendMessageRequest,
    ) -> Result<Message, ApiError> {
        let rid = encode_path_segment(room_id)?;
        self.request_json(Method::POST, &format!("/dms/{rid}/messages"), req)
            .await
    }

    pub async fn update_dm_message(
        &self,
        room_id: &str,
        message_id: &str,
        content: &str,
    ) -> Result<Message, ApiError> {
        let rid = encode_path_segment(room_id)?;
        let mid = encode_path_segment(message_id)?;
        self.request_json(
            Method::PATCH,
            &format!("/dms/{rid}/messages/{mid}"),
            &json!({ "content": content }),
        )
        .await
    }

    pub async fn delete_dm_message(
        &self,
        room_id: &str,
        message_id: &str,
    ) -> Result<(), ApiError> {
        let rid = encode_path_segment(room_id)?;
        let mid = encode_path_segment(message_id)?;
        self.request_empty::<()>(
            Method::DELETE,
            &format!("/dms/{rid}/messages/{mid}"),
            None,
        )
        .await
    }

    pub async fn add_dm_reaction(
        &self,
        room_id: &str,
        message_id: &str,
        emoji: &str,
    ) -> Result<(), ApiError> {
        let rid = encode_path_segment(room_id)?;
        let mid = encode_path_segment(message_id)?;
        self.request_empty(
            Method::POST,
            &format!("/dms/{rid}/messages/{mid}/reactions"),
            Some(&json!({ "emoji": emoji })),
        )
        .await
    }

    pub async fn remove_dm_reaction(
        &self,
        room_id: &str,
        message_id: &str,
        emoji: &str,
    ) -> Result<(), ApiError> {
        let rid = encode_path_segment(room_id)?;
        let mid = encode_path_segment(message_id)?;
        let encoded = encode_path_segment(emoji)?;
        self.request_empty::<()>(
            Method::DELETE,
            &format!("/dms/{rid}/messages/{mid}/reactions/{encoded}"),
            None,
        )
        .await
    }

    pub async fn toggle_dm_pin(&self, room_id: &str, message_id: &str) -> Result<bool, ApiError> {
        #[derive(Deserialize)]
        struct Resp {
            is_pinned: bool,
        }
        let rid = encode_path_segment(room_id)?;
        let mid = encode_path_segment(message_id)?;
        let r: Resp = self
            .request(
                Method::POST,
                &format!("/dms/{rid}/messages/{mid}/pin"),
            )
            .await?;
        Ok(r.is_pinned)
    }

    pub async fn get_dm_pins(&self, room_id: &str) -> Result<Vec<Message>, ApiError> {
        let rid = encode_path_segment(room_id)?;
        self.request(Method::GET, &format!("/dms/{rid}/pins"))
            .await
    }

    pub async fn list_dm_groups(&self) -> Result<Vec<DMGroup>, ApiError> {
        self.request(Method::GET, "/dm/groups").await
    }

    pub async fn create_dm_group(
        &self,
        name: Option<&str>,
        member_ids: &[String],
    ) -> Result<DMGroup, ApiError> {
        self.request_json(
            Method::POST,
            "/dm/groups",
            &json!({ "name": name, "member_ids": member_ids }),
        )
        .await
    }

    pub async fn get_dm_group(&self, group_id: &str) -> Result<DMGroup, ApiError> {
        let gid = encode_path_segment(group_id)?;
        self.request(Method::GET, &format!("/dm/groups/{gid}"))
            .await
    }

    pub async fn update_dm_group(
        &self,
        group_id: &str,
        name: Option<&str>,
        icon_url: Option<&str>,
    ) -> Result<DMGroup, ApiError> {
        let gid = encode_path_segment(group_id)?;
        self.request_json(
            Method::PATCH,
            &format!("/dm/groups/{gid}"),
            &json!({ "name": name, "icon_url": icon_url }),
        )
        .await
    }

    pub async fn delete_dm_group(&self, group_id: &str) -> Result<(), ApiError> {
        let gid = encode_path_segment(group_id)?;
        self.request_empty::<()>(Method::DELETE, &format!("/dm/groups/{gid}"), None)
            .await
    }

    pub async fn add_dm_group_members(
        &self,
        group_id: &str,
        member_ids: &[String],
    ) -> Result<Vec<User>, ApiError> {
        let gid = encode_path_segment(group_id)?;
        self.request_json(
            Method::POST,
            &format!("/dm/groups/{gid}/members"),
            &json!({ "member_ids": member_ids }),
        )
        .await
    }

    pub async fn remove_dm_group_member(
        &self,
        group_id: &str,
        user_id: &str,
    ) -> Result<(), ApiError> {
        let gid = encode_path_segment(group_id)?;
        let uid = encode_path_segment(user_id)?;
        self.request_empty::<()>(
            Method::DELETE,
            &format!("/dm/groups/{gid}/members/{uid}"),
            None,
        )
        .await
    }

    pub async fn transfer_dm_group_ownership(
        &self,
        group_id: &str,
        new_owner_id: &str,
    ) -> Result<DMGroup, ApiError> {
        let gid = encode_path_segment(group_id)?;
        self.request_json(
            Method::POST,
            &format!("/dm/groups/{gid}/transfer-ownership"),
            &json!({ "new_owner_id": new_owner_id }),
        )
        .await
    }

    pub async fn get_dm_group_messages(
        &self,
        group_id: &str,
        limit: u32,
        before: Option<&str>,
    ) -> Result<Vec<Message>, ApiError> {
        let gid = encode_path_segment(group_id)?;
        let limit_s = limit.to_string();
        let mut params = vec![("limit", limit_s.as_str())];
        if let Some(b) = before {
            params.push(("before", b));
        }
        let qs = encode_query(&params);
        self.request(Method::GET, &format!("/dm/groups/{gid}/messages?{qs}"))
            .await
    }

    pub async fn send_dm_group_message(
        &self,
        group_id: &str,
        req: &SendMessageRequest,
    ) -> Result<Message, ApiError> {
        let gid = encode_path_segment(group_id)?;
        self.request_json(Method::POST, &format!("/dm/groups/{gid}/messages"), req)
            .await
    }

    pub async fn update_dm_group_message(
        &self,
        group_id: &str,
        message_id: &str,
        content: &str,
    ) -> Result<Message, ApiError> {
        let gid = encode_path_segment(group_id)?;
        let mid = encode_path_segment(message_id)?;
        self.request_json(
            Method::PATCH,
            &format!("/dm/groups/{gid}/messages/{mid}"),
            &json!({ "content": content }),
        )
        .await
    }

    pub async fn delete_dm_group_message(
        &self,
        group_id: &str,
        message_id: &str,
    ) -> Result<(), ApiError> {
        let gid = encode_path_segment(group_id)?;
        let mid = encode_path_segment(message_id)?;
        self.request_empty::<()>(
            Method::DELETE,
            &format!("/dm/groups/{gid}/messages/{mid}"),
            None,
        )
        .await
    }

    pub async fn add_dm_group_reaction(
        &self,
        group_id: &str,
        message_id: &str,
        emoji: &str,
    ) -> Result<(), ApiError> {
        let gid = encode_path_segment(group_id)?;
        let mid = encode_path_segment(message_id)?;
        self.request_empty(
            Method::POST,
            &format!("/dm/groups/{gid}/messages/{mid}/reactions"),
            Some(&json!({ "emoji": emoji })),
        )
        .await
    }

    pub async fn remove_dm_group_reaction(
        &self,
        group_id: &str,
        message_id: &str,
        emoji: &str,
    ) -> Result<(), ApiError> {
        let gid = encode_path_segment(group_id)?;
        let mid = encode_path_segment(message_id)?;
        let encoded = encode_path_segment(emoji)?;
        self.request_empty::<()>(
            Method::DELETE,
            &format!("/dm/groups/{gid}/messages/{mid}/reactions/{encoded}"),
            None,
        )
        .await
    }

    pub async fn toggle_dm_group_pin(
        &self,
        group_id: &str,
        message_id: &str,
    ) -> Result<bool, ApiError> {
        #[derive(Deserialize)]
        struct Resp {
            is_pinned: bool,
        }
        let gid = encode_path_segment(group_id)?;
        let mid = encode_path_segment(message_id)?;
        let r: Resp = self
            .request(
                Method::POST,
                &format!("/dm/groups/{gid}/messages/{mid}/pin"),
            )
            .await?;
        Ok(r.is_pinned)
    }

    pub async fn get_dm_group_pins(&self, group_id: &str) -> Result<Vec<Message>, ApiError> {
        let gid = encode_path_segment(group_id)?;
        self.request(Method::GET, &format!("/dm/groups/{gid}/pins"))
            .await
    }

    // ---- Friends ----

    pub async fn list_friends(&self) -> Result<FriendsListResponse, ApiError> {
        self.request(Method::GET, "/friends").await
    }

    pub async fn send_friend_request(&self, username: &str) -> Result<Friendship, ApiError> {
        self.request_json(
            Method::POST,
            "/friends/request",
            &json!({ "username": username }),
        )
        .await
    }

    pub async fn accept_friend_request(&self, id: &str) -> Result<Friendship, ApiError> {
        let fid = encode_path_segment(id)?;
        self.request(Method::POST, &format!("/friends/{fid}/accept"))
            .await
    }

    pub async fn remove_friend(&self, id: &str) -> Result<(), ApiError> {
        let fid = encode_path_segment(id)?;
        self.request_empty::<()>(Method::POST, &format!("/friends/{fid}/reject"), None)
            .await
    }

    // ---- Voice ----

    pub async fn join_voice(
        &self,
        channel_id: &str,
        is_muted: Option<bool>,
        is_deafened: Option<bool>,
    ) -> Result<VoiceJoinResponse, ApiError> {
        let cid = encode_path_segment(channel_id)?;
        self.request_json(
            Method::POST,
            &format!("/channels/{cid}/join-voice"),
            &json!({ "is_muted": is_muted, "is_deafened": is_deafened }),
        )
        .await
    }

    pub async fn leave_voice(&self, channel_id: &str) -> Result<(), ApiError> {
        let cid = encode_path_segment(channel_id)?;
        self.request_empty::<()>(Method::POST, &format!("/channels/{cid}/leave-voice"), None)
            .await
    }

    pub async fn update_voice_state(
        &self,
        channel_id: &str,
        req: &UpdateVoiceStateRequest,
    ) -> Result<Value, ApiError> {
        let cid = encode_path_segment(channel_id)?;
        self.request_json(
            Method::POST,
            &format!("/channels/{cid}/voice-state"),
            req,
        )
        .await
    }

    pub async fn invite_dm_call(&self, room_id: &str) -> Result<Value, ApiError> {
        let rid = encode_path_segment(room_id)?;
        self.request(Method::POST, &format!("/dms/{rid}/call/invite"))
            .await
    }

    pub async fn accept_dm_call(&self, room_id: &str) -> Result<VoiceJoinResponse, ApiError> {
        let rid = encode_path_segment(room_id)?;
        self.request(Method::POST, &format!("/dms/{rid}/call/accept"))
            .await
    }

    pub async fn reject_dm_call(&self, room_id: &str) -> Result<(), ApiError> {
        let rid = encode_path_segment(room_id)?;
        self.request_empty::<()>(Method::POST, &format!("/dms/{rid}/call/reject"), None)
            .await
    }

    pub async fn leave_dm_call(&self, room_id: &str) -> Result<(), ApiError> {
        let rid = encode_path_segment(room_id)?;
        self.request_empty::<()>(Method::POST, &format!("/dms/{rid}/call/leave"), None)
            .await
    }

    pub async fn get_dm_group_voice_token(
        &self,
        group_id: &str,
    ) -> Result<VoiceJoinResponse, ApiError> {
        let gid = encode_path_segment(group_id)?;
        self.request(Method::POST, &format!("/dm/groups/{gid}/voice-token"))
            .await
    }

    // ---- Games ----

    pub async fn resolve_game_icon(&self, name: &str) -> Result<GameIconResult, ApiError> {
        let qs = encode_query(&[("name", name)]);
        self.request(Method::GET, &format!("/games/icon?{qs}")).await
    }

    pub async fn search_games(&self, query: &str) -> Result<Vec<GameSearchResult>, ApiError> {
        let qs = encode_query(&[("q", query)]);
        self.request(Method::GET, &format!("/games/search?{qs}")).await
    }

    // ---- GIFs ----

    pub async fn trending_gifs(&self, per_page: u32, page: u32) -> Result<Vec<GifItem>, ApiError> {
        let pp = per_page.to_string();
        let p = page.to_string();
        let qs = encode_query(&[("per_page", pp.as_str()), ("page", p.as_str())]);
        self.request(Method::GET, &format!("/gifs/trending?{qs}"))
            .await
    }

    pub async fn search_gifs(
        &self,
        query: &str,
        per_page: u32,
        page: u32,
    ) -> Result<Vec<GifItem>, ApiError> {
        let pp = per_page.to_string();
        let p = page.to_string();
        let qs = encode_query(&[("q", query), ("per_page", pp.as_str()), ("page", p.as_str())]);
        self.request(Method::GET, &format!("/gifs/search?{qs}"))
            .await
    }

    pub async fn get_link_preview(&self, target_url: &str) -> Result<LinkPreview, ApiError> {
        let qs = encode_query(&[("url", target_url)]);
        self.request(Method::GET, &format!("/link-preview?{qs}"))
            .await
    }

    pub async fn get_favorite_gifs(&self) -> Result<Vec<FavoriteGif>, ApiError> {
        self.request(Method::GET, "/users/me/favorite-gifs").await
    }

    pub async fn add_favorite_gif(
        &self,
        gif_url: &str,
        preview_url: Option<&str>,
        title: Option<&str>,
    ) -> Result<FavoriteGif, ApiError> {
        self.request_json(
            Method::POST,
            "/users/me/favorite-gifs",
            &json!({
                "gif_url": gif_url,
                "preview_url": preview_url,
                "title": title,
            }),
        )
        .await
    }

    pub async fn remove_favorite_gif(&self, gif_url: &str) -> Result<(), ApiError> {
        self.request_empty(
            Method::DELETE,
            "/users/me/favorite-gifs",
            Some(&json!({ "gif_url": gif_url })),
        )
        .await
    }

    // ---- Uploads ----

    pub async fn upload_avatar(
        &self,
        bytes: Vec<u8>,
        filename: &str,
        mime: &str,
    ) -> Result<UploadResult, ApiError> {
        self.upload_multipart("/upload/avatar", bytes, filename, mime)
            .await
    }

    pub async fn upload_banner(
        &self,
        bytes: Vec<u8>,
        filename: &str,
        mime: &str,
    ) -> Result<UploadResult, ApiError> {
        self.upload_multipart("/upload/banner", bytes, filename, mime)
            .await
    }

    pub async fn upload_guild_icon(
        &self,
        bytes: Vec<u8>,
        filename: &str,
        mime: &str,
    ) -> Result<UploadResult, ApiError> {
        self.upload_multipart("/upload/guild-icon", bytes, filename, mime)
            .await
    }

    pub async fn upload_guild_banner(
        &self,
        bytes: Vec<u8>,
        filename: &str,
        mime: &str,
    ) -> Result<UploadResult, ApiError> {
        self.upload_multipart("/upload/guild-banner", bytes, filename, mime)
            .await
    }

    pub async fn upload_attachment(
        &self,
        bytes: Vec<u8>,
        filename: &str,
        mime: &str,
        temp: bool,
    ) -> Result<UploadResult, ApiError> {
        let ep = if temp {
            "/upload/attachment?temp=true"
        } else {
            "/upload/attachment"
        };
        self.upload_multipart(ep, bytes, filename, mime).await
    }

    // ---- E2EE ----

    pub async fn e2ee_get_config(&self) -> Result<E2eeConfig, ApiError> {
        self.request(Method::GET, "/e2ee/config").await
    }

    pub async fn e2ee_register_identity(&self, identity_public_key: &str) -> Result<Value, ApiError> {
        self.request_json(
            Method::POST,
            "/e2ee/identities",
            &json!({ "identity_public_key": identity_public_key }),
        )
        .await
    }

    pub async fn e2ee_get_identity(&self, user_id: &str) -> Result<Value, ApiError> {
        let uid = encode_path_segment(user_id)?;
        self.request(Method::GET, &format!("/e2ee/identities/{uid}"))
            .await
    }

    pub async fn e2ee_register_device(
        &self,
        req: &E2eeDeviceRegistration,
    ) -> Result<Value, ApiError> {
        self.request_json(Method::POST, "/e2ee/devices", req).await
    }

    pub async fn e2ee_get_user_devices(&self, user_id: &str) -> Result<Vec<Value>, ApiError> {
        let uid = encode_path_segment(user_id)?;
        self.request(Method::GET, &format!("/e2ee/users/{uid}/devices"))
            .await
    }

    pub async fn e2ee_replenish_otks(
        &self,
        device_id: &str,
        keys: &HashMap<String, String>,
    ) -> Result<Value, ApiError> {
        let did = encode_path_segment(device_id)?;
        self.request_json(
            Method::POST,
            &format!("/e2ee/devices/{did}/keys"),
            &json!({ "keys": keys }),
        )
        .await
    }

    pub async fn e2ee_revoke_device(&self, device_id: &str) -> Result<(), ApiError> {
        let did = encode_path_segment(device_id)?;
        self.request_empty::<()>(
            Method::POST,
            &format!("/e2ee/devices/{did}/revoke"),
            None,
        )
        .await
    }

    pub async fn e2ee_claim_otks(&self, device_ids: &[String]) -> Result<Value, ApiError> {
        self.request_json(
            Method::POST,
            "/e2ee/devices/keys/claim",
            &json!({ "device_ids": device_ids }),
        )
        .await
    }

    pub async fn e2ee_send_to_device(
        &self,
        messages: &[ToDeviceMessageInput],
    ) -> Result<Value, ApiError> {
        self.request_json(
            Method::POST,
            "/e2ee/to-device",
            &json!({ "messages": messages }),
        )
        .await
    }

    pub async fn e2ee_get_to_device(&self) -> Result<Vec<ToDeviceMessage>, ApiError> {
        self.request(Method::GET, "/e2ee/to-device").await
    }

    pub async fn e2ee_ack_to_device(&self, message_ids: &[String]) -> Result<(), ApiError> {
        self.request_empty(
            Method::POST,
            "/e2ee/to-device/ack",
            Some(&json!({ "message_ids": message_ids })),
        )
        .await
    }

    pub async fn e2ee_submit_roster(&self, roster: &Value) -> Result<Value, ApiError> {
        self.request_json(Method::POST, "/e2ee/rosters", roster)
            .await
    }

    pub async fn e2ee_get_latest_roster(&self, conversation_id: &str) -> Result<Value, ApiError> {
        let cid = encode_path_segment(conversation_id)?;
        self.request(Method::GET, &format!("/e2ee/rosters/{cid}"))
            .await
    }

    pub async fn e2ee_enable_dm(&self, room_id: &str) -> Result<Value, ApiError> {
        let rid = encode_path_segment(room_id)?;
        self.request(Method::POST, &format!("/dms/{rid}/e2ee/enable"))
            .await
    }

    pub async fn e2ee_enable_dm_group(&self, group_id: &str) -> Result<Value, ApiError> {
        let gid = encode_path_segment(group_id)?;
        self.request(Method::POST, &format!("/dm/groups/{gid}/e2ee/enable"))
            .await
    }

    pub async fn e2ee_get_channel_audience(
        &self,
        channel_id: &str,
    ) -> Result<E2eeChannelAudience, ApiError> {
        let cid = encode_path_segment(channel_id)?;
        self.request(Method::GET, &format!("/channels/{cid}/e2ee/audience"))
            .await
    }

    pub async fn e2ee_enable_channel(&self, channel_id: &str) -> Result<Value, ApiError> {
        let cid = encode_path_segment(channel_id)?;
        self.request(Method::POST, &format!("/channels/{cid}/e2ee/enable"))
            .await
    }

    pub async fn e2ee_upload_attachment(
        &self,
        bytes: Vec<u8>,
        conversation_type: Option<&str>,
        conversation_id: Option<&str>,
    ) -> Result<UploadResult, ApiError> {
        let base = self.base_url.read().await.clone();
        let endpoint = "/e2ee/attachments";
        let url = format!("{base}/api{endpoint}");
        let mut extra = HeaderMap::new();
        extra.insert(
            CONTENT_TYPE,
            HeaderValue::from_static("application/octet-stream"),
        );
        if let (Some(ct), Some(cid)) = (conversation_type, conversation_id) {
            if let Ok(v) = HeaderValue::from_str(ct) {
                extra.insert("X-Conversation-Type", v);
            }
            if let Ok(v) = HeaderValue::from_str(cid) {
                extra.insert("X-Conversation-ID", v);
            }
        }
        let headers = self
            .build_headers(&Method::POST, endpoint, Some(&extra))
            .await?;

        let resp = self
            .http
            .post(&url)
            .headers(headers)
            .body(bytes)
            .send()
            .await?;
        self.capture_response_csrf(resp.headers()).await;
        if !resp.status().is_success() {
            return Err(parse_http_error(resp.status(), resp).await);
        }
        resp.json::<UploadResult>().await.map_err(Into::into)
    }

    pub async fn e2ee_download_attachment(&self, attachment_id: &str) -> Result<Vec<u8>, ApiError> {
        let aid = encode_path_segment(attachment_id)?;
        let base = self.base_url.read().await.clone();
        let endpoint = format!("/e2ee/attachments/{aid}");
        let headers = self.build_headers(&Method::GET, &endpoint, None).await?;
        let resp = self
            .http
            .get(format!("{base}/api{endpoint}"))
            .headers(headers)
            .send()
            .await?;
        if !resp.status().is_success() {
            return Err(parse_http_error(resp.status(), resp).await);
        }
        Ok(resp.bytes().await?.to_vec())
    }

    pub async fn e2ee_request_key(&self, req: &KeyRequestPayload) -> Result<(), ApiError> {
        self.request_empty(Method::POST, "/e2ee/key-requests", Some(req))
            .await
    }

    pub async fn e2ee_upload_backup(&self, req: &E2eeBackupPayload) -> Result<Value, ApiError> {
        self.request_json(Method::POST, "/e2ee/backup", req).await
    }

    pub async fn e2ee_get_backup(&self) -> Result<Value, ApiError> {
        self.request(Method::GET, "/e2ee/backup").await
    }

    pub async fn e2ee_delete_backup(&self, code: Option<&str>) -> Result<(), ApiError> {
        let mut extra = HeaderMap::new();
        if let Some(c) = code {
            if let Ok(val) = HeaderValue::from_str(c) {
                extra.insert("X-2FA-Code", val);
            }
        }
        let body = code.map(|c| json!({ "code": c }));
        let _: Value = self
            .request_inner(
                Method::POST,
                "/e2ee/backup/delete",
                body.as_ref(),
                Some(&extra),
                false,
            )
            .await?;
        Ok(())
    }

    pub async fn e2ee_save_room_key(&self, req: &RoomKeyPayload) -> Result<(), ApiError> {
        self.request_empty(Method::POST, "/e2ee/room-keys", Some(req))
            .await
    }

    pub async fn e2ee_save_room_keys_batch(
        &self,
        keys: &[RoomKeyPayload],
    ) -> Result<Value, ApiError> {
        self.request_json(
            Method::POST,
            "/e2ee/room-keys/batch",
            &json!({ "keys": keys }),
        )
        .await
    }

    pub async fn e2ee_get_my_room_keys(&self) -> Result<Vec<StoredRoomKey>, ApiError> {
        self.request(Method::GET, "/e2ee/my-room-keys").await
    }

    pub async fn e2ee_get_conversation_room_keys(
        &self,
        conversation_id: &str,
    ) -> Result<Vec<StoredRoomKey>, ApiError> {
        let cid = encode_path_segment(conversation_id)?;
        self.request(
            Method::GET,
            &format!("/e2ee/conversations/{cid}/keys"),
        )
        .await
    }
}

fn resolve_asset_url_with_base(base: &str, raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    if trimmed.starts_with("https://") || trimmed.starts_with("http://") {
        trimmed.to_string()
    } else if trimmed.starts_with("//") {
        format!("https:{trimmed}")
    } else {
        let base = base.trim_end_matches('/');
        if trimmed.starts_with('/') {
            format!("{base}{trimmed}")
        } else {
            format!("{base}/{trimmed}")
        }
    }
}

fn is_public_auth_endpoint(endpoint: &str) -> bool {
    endpoint.starts_with("/auth/login")
        || endpoint.starts_with("/auth/register")
        || endpoint.starts_with("/auth/verify")
        || endpoint.starts_with("/auth/resend")
        || endpoint.starts_with("/auth/forgot")
        || endpoint.starts_with("/auth/reset")
}

fn encode_query(pairs: &[(&str, &str)]) -> String {
    let mut ser = form_urlencoded::Serializer::new(String::new());
    for (k, v) in pairs {
        ser.append_pair(k, v);
    }
    ser.finish()
}

/// Strict RFC 3986 path-segment percent-encoding (rejects empty, `.`, `..`; never uses `+`).
fn encode_path_segment(seg: &str) -> Result<String, ApiError> {
    if seg.is_empty() || seg == "." || seg == ".." {
        return Err(ApiError::InvalidPathSegment);
    }
    let mut out = String::with_capacity(seg.len());
    for &b in seg.as_bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~') {
            out.push(b as char);
        } else {
            out.push('%');
            out.push(HEX_UPPER[(b >> 4) as usize] as char);
            out.push(HEX_UPPER[(b & 0x0f) as usize] as char);
        }
    }
    Ok(out)
}

async fn parse_http_error(status: StatusCode, resp: reqwest::Response) -> ApiError {
    let text = resp.text().await.unwrap_or_default();
    parse_http_error_body(status, &text)
}

fn parse_http_error_body(status: StatusCode, text: &str) -> ApiError {
    let code = status.as_u16();
    let mut message = format!("HTTP Error {code}");
    let mut requires_2fa = code == 428;
    let upgrade_required = code == 426;
    let mut min_version = None;

    if let Ok(err_json) = serde_json::from_str::<Value>(text) {
        if let Some(m) = err_json.get("message").and_then(|v| v.as_str()) {
            message = m.to_string();
        } else if let Some(e) = err_json.get("error").and_then(|v| v.as_str()) {
            message = e.to_string();
        }
        if let Some(mv) = err_json.get("min_version").and_then(|v| v.as_u64()) {
            min_version = Some(mv as u32);
        }
        if err_json
            .get("requires_2fa")
            .and_then(|v| v.as_bool())
            .unwrap_or(false)
            || err_json.get("error").and_then(|v| v.as_str()) == Some("2fa_required")
        {
            requires_2fa = true;
        }
    }

    ApiError::Http {
        status: code,
        message,
        requires_2fa,
        upgrade_required,
        min_version,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_encode_path_segment_rfc3986() {
        assert!(matches!(encode_path_segment(""), Err(ApiError::InvalidPathSegment)));
        assert!(matches!(encode_path_segment("."), Err(ApiError::InvalidPathSegment)));
        assert!(matches!(encode_path_segment(".."), Err(ApiError::InvalidPathSegment)));

        assert_eq!(encode_path_segment("abc-123_XYZ.~").unwrap(), "abc-123_XYZ.~");
        assert_eq!(encode_path_segment("a b").unwrap(), "a%20b");
        assert_eq!(encode_path_segment("../admin").unwrap(), "..%2Fadmin");
        assert_eq!(encode_path_segment("a?b=1&c#2").unwrap(), "a%3Fb%3D1%26c%232");
        assert_eq!(encode_path_segment("🔥").unwrap(), "%F0%9F%94%A5");
    }

    #[test]
    fn test_audit_log_entry_deserialize() {
        let raw = r#"[
            {
                "id": "1",
                "guild_id": "g1",
                "actor_id": "u1",
                "actor": { "id": "u1", "username": "mod", "display_name": "Mod" },
                "action_type": "MEMBER_KICK",
                "target_id": "u2",
                "target_user": { "id": "u2", "username": "bob", "display_name": "" },
                "details": { "reason": "spam" },
                "created_at": "2026-12-01T00:00:00Z"
            },
            {
                "id": "2",
                "guild_id": "g1",
                "actor_id": "u1",
                "action_type": "ROLE_DELETE",
                "details": null,
                "created_at": "2026-12-01T00:01:00Z"
            }
        ]"#;
        let entries: Vec<AuditLogEntry> = serde_json::from_str(raw).unwrap();
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].actor.as_ref().unwrap().username, "mod");
        assert!(entries[1].target_user.is_none());
        assert!(entries[1].details.is_none());
    }

    #[test]
    fn test_login_outcome_deserialize() {
        let twofa_raw = r#"{
            "requires_2fa": true,
            "twofa_challenge": "chal_abc123"
        }"#;
        let twofa: LoginOutcome = serde_json::from_str(twofa_raw).unwrap();
        match twofa {
            LoginOutcome::Requires2FA { twofa_challenge } => {
                assert_eq!(twofa_challenge, "chal_abc123");
            }
            _ => panic!("expected Requires2FA"),
        }

        let verify_raw = r#"{
            "requires_verification": true,
            "email": "alice@example.com"
        }"#;
        let verify: LoginOutcome = serde_json::from_str(verify_raw).unwrap();
        match verify {
            LoginOutcome::RequiresEmailVerification { email, message } => {
                assert_eq!(email, "alice@example.com");
                assert!(!message.is_empty());
            }
            _ => panic!("expected RequiresEmailVerification"),
        }

        let auth_raw = r#"{
            "token": "jwt-xyz",
            "csrf_token": "csrf-123",
            "user": {
                "id": "u1",
                "username": "alice",
                "email": "alice@example.com",
                "status": "online"
            }
        }"#;
        let auth: LoginOutcome = serde_json::from_str(auth_raw).unwrap();
        match auth {
            LoginOutcome::Authenticated(res) => {
                assert_eq!(res.token, "jwt-xyz");
                assert_eq!(res.csrf_token.as_deref(), Some("csrf-123"));
                assert_eq!(res.user.username, "alice");
            }
            _ => panic!("expected Authenticated"),
        }
    }

    #[test]
    fn test_normalize_server_url() {
        assert_eq!(
            normalize_server_url("26.10.20.30").unwrap(),
            "http://26.10.20.30:8080"
        );
        assert_eq!(
            normalize_server_url("26.10.20.30:9000").unwrap(),
            "http://26.10.20.30:9000"
        );
        assert_eq!(
            normalize_server_url("localhost").unwrap(),
            "http://localhost:8080"
        );
        assert_eq!(
            normalize_server_url("127.0.0.1:8080").unwrap(),
            "http://127.0.0.1:8080"
        );
        assert_eq!(
            normalize_server_url("[::1]:8080").unwrap(),
            "http://[::1]:8080"
        );
        assert_eq!(
            normalize_server_url("http://192.168.1.5:8080/").unwrap(),
            "http://192.168.1.5:8080"
        );
        assert_eq!(
            normalize_server_url("http://26.10.20.30:8080/api").unwrap(),
            "http://26.10.20.30:8080"
        );
        assert_eq!(
            normalize_server_url("https://zerovc.safiroko.xyz/").unwrap(),
            "https://zerovc.safiroko.xyz"
        );
        assert_eq!(
            normalize_server_url("zerovc.safiroko.xyz").unwrap(),
            "https://zerovc.safiroko.xyz"
        );
        assert!(normalize_server_url("").is_err());
        assert!(normalize_server_url("   ").is_err());
        assert!(normalize_server_url("ftp://bad").is_err());
    }
}
