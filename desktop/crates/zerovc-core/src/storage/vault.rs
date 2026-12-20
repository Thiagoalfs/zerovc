use std::path::{Path, PathBuf};
use std::sync::Arc;
use tokio::sync::{Mutex, RwLock};

pub const APP_IDENTIFIER: &str = "xyz.safiroko.zerovc";
#[cfg(not(target_os = "android"))]
const KEYRING_SERVICE: &str = APP_IDENTIFIER;
#[cfg(not(target_os = "android"))]
const KEYRING_ACCOUNT: &str = "auth-token";

/// Abstraction for platform-specific secure token storage (OS keyring on desktop,
/// Android Keystore / EncryptedSharedPreferences via UniFFI on Android).
pub trait SecretStore: Send + Sync {
    fn load(&self) -> Option<String>;
    fn save(&self, token: Option<&str>) -> Result<(), String>;
}

/// Returns the default OS app data directory matching Tauri's `app_data_dir` (`xyz.safiroko.zerovc`).
#[cfg(not(target_os = "android"))]
pub fn default_app_data_dir() -> PathBuf {
    dirs::data_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join(APP_IDENTIFIER)
}

#[cfg(not(target_os = "android"))]
struct KeyringSecretStore;

#[cfg(not(target_os = "android"))]
impl SecretStore for KeyringSecretStore {
    fn load(&self) -> Option<String> {
        load_keyring_token()
    }

    fn save(&self, token: Option<&str>) -> Result<(), String> {
        save_keyring_token(token)
    }
}

fn normalize_token(token: Option<String>) -> Option<String> {
    token
        .map(|t| t.trim().to_string())
        .filter(|t| !t.is_empty() && t != "cookie_session")
}

#[derive(Clone)]
pub struct TokenVault {
    token: Arc<RwLock<Option<String>>>,
    fallback_path: Arc<RwLock<Option<PathBuf>>>,
    secret_store: Option<Arc<dyn SecretStore>>,
    write_lock: Arc<Mutex<()>>,
}

impl TokenVault {
    pub fn new() -> Self {
        #[cfg(not(target_os = "android"))]
        {
            Self::with_secret_store(Arc::new(KeyringSecretStore))
        }
        #[cfg(target_os = "android")]
        {
            Self {
                token: Arc::new(RwLock::new(None)),
                fallback_path: Arc::new(RwLock::new(None)),
                secret_store: None,
                write_lock: Arc::new(Mutex::new(())),
            }
        }
    }

    /// Creates a `TokenVault` backed by a custom `SecretStore` (e.g. Android Keystore via UniFFI).
    pub fn with_secret_store(store: Arc<dyn SecretStore>) -> Self {
        let initial = normalize_token(store.load());
        Self {
            token: Arc::new(RwLock::new(initial)),
            fallback_path: Arc::new(RwLock::new(None)),
            secret_store: Some(store),
            write_lock: Arc::new(Mutex::new(())),
        }
    }

    pub async fn get_token(&self) -> Option<String> {
        self.token.read().await.clone()
    }

    pub async fn has_token(&self) -> bool {
        self.token.read().await.is_some()
    }

    /// Configures the fallback token file path in `app_data_dir` and loads it if the secret store had no token.
    pub async fn init_storage(&self, app_data_dir: PathBuf) {
        let _write_guard = self.write_lock.lock().await;
        let path = app_data_dir.join("auth_token");
        {
            let mut guard = self.fallback_path.write().await;
            *guard = Some(path.clone());
        }
        if self.token.read().await.is_some() {
            return;
        }
        let loaded = tokio::task::spawn_blocking(move || read_fallback_token(&path))
            .await
            .ok()
            .flatten();
        if let Some(loaded) = loaded {
            let mut guard = self.token.write().await;
            if guard.is_none() {
                *guard = Some(loaded);
            }
        }
    }

    /// Updates the stored JWT in memory and the configured secret store (or owner-only fallback file).
    pub async fn set_token(&self, token: Option<String>) -> Result<(), String> {
        let _write_guard = self.write_lock.lock().await;

        let normalized = normalize_token(token);

        {
            let mut guard = self.token.write().await;
            *guard = normalized.clone();
        }

        let fallback = self.fallback_path.read().await.clone();
        let store = self.secret_store.clone();
        tokio::task::spawn_blocking(move || {
            persist_token_blocking(normalized.as_deref(), fallback.as_deref(), store.as_deref())
        })
        .await
        .map_err(|e| format!("Token persistence task failed: {e}"))?
    }
}

impl Default for TokenVault {
    fn default() -> Self {
        Self::new()
    }
}

fn persist_token_blocking(
    normalized: Option<&str>,
    fallback: Option<&Path>,
    store: Option<&dyn SecretStore>,
) -> Result<(), String> {
    match normalized {
        Some(t) => {
            let store_res = match store {
                Some(s) => s.save(Some(t)),
                None => Err("secret store not configured".to_string()),
            };
            // Always persist to the owner-only (0600) fallback file as well when configured,
            // because Linux Secret Service / OS keyrings can be ephemeral or locked on cold boot.
            let file_res = match fallback {
                Some(path) => write_fallback_token(path, t),
                None => Err("fallback path not configured".to_string()),
            };
            match (store_res, file_res) {
                (Ok(()), Ok(())) => Ok(()),
                (Ok(()), Err(fb_err)) => {
                    tracing::warn!("SecretStore saved token, but fallback file write failed: {fb_err}");
                    Ok(())
                }
                (Err(store_err), Ok(())) => {
                    tracing::warn!("SecretStore unavailable ({store_err}); persisted token to fallback file");
                    Ok(())
                }
                (Err(store_err), Err(fb_err)) => {
                    Err(format!("{store_err}; fallback failed: {fb_err}"))
                }
            }
        }
        None => {
            let store_res = match store {
                Some(s) => s.save(None),
                None => Ok(()),
            };
            if let Some(path) = fallback {
                delete_fallback_token(path)?;
            }
            if let Err(e) = store_res {
                if fallback.is_some() {
                    tracing::warn!("SecretStore delete warning ({e})");
                } else {
                    return Err(e);
                }
            }
            Ok(())
        }
    }
}

#[cfg(not(target_os = "android"))]
fn load_keyring_token() -> Option<String> {
    let entry = keyring::Entry::new(KEYRING_SERVICE, KEYRING_ACCOUNT).ok()?;
    match entry.get_password() {
        Ok(pw) if !pw.is_empty() && pw != "cookie_session" => Some(pw),
        _ => None,
    }
}

#[cfg(not(target_os = "android"))]
fn save_keyring_token(token: Option<&str>) -> Result<(), String> {
    let entry = keyring::Entry::new(KEYRING_SERVICE, KEYRING_ACCOUNT)
        .map_err(|e| format!("Keyring entry error: {e}"))?;
    match token {
        Some(t) => entry
            .set_password(t)
            .map_err(|e| format!("Keyring store error: {e}")),
        None => match entry.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(e) => Err(format!("Keyring delete error: {e}")),
        },
    }
}

fn read_fallback_token(path: &Path) -> Option<String> {
    let meta = std::fs::symlink_metadata(path).ok()?;
    if meta.file_type().is_symlink() || !meta.is_file() {
        return None;
    }
    let raw = std::fs::read_to_string(path).ok()?;
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed == "cookie_session" {
        return None;
    }
    Some(trimmed.to_string())
}

fn write_fallback_token(path: &Path, token: &str) -> Result<(), String> {
    if let Ok(meta) = std::fs::symlink_metadata(path) {
        if meta.file_type().is_symlink() || !meta.is_file() {
            return Err("Refusing to write token to symlink or non-regular file".to_string());
        }
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("Failed to create fallback dir: {e}"))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(parent, std::fs::Permissions::from_mode(0o700))
                .map_err(|e| format!("Failed to set fallback dir permissions: {e}"))?;
        }
    }

    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut file = opts
        .open(path)
        .map_err(|e| format!("Failed to open fallback token file: {e}"))?;
    use std::io::Write;
    file.write_all(token.as_bytes())
        .map_err(|e| format!("Failed to write fallback token: {e}"))?;

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))
            .map_err(|e| format!("Failed to set fallback token permissions: {e}"))?;
    }
    Ok(())
}

fn delete_fallback_token(path: &Path) -> Result<(), String> {
    match std::fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(format!("Failed to delete fallback token: {e}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct MemorySecretStore {
        stored: std::sync::Mutex<Option<String>>,
    }

    impl MemorySecretStore {
        fn new(initial: Option<&str>) -> Self {
            Self {
                stored: std::sync::Mutex::new(initial.map(str::to_string)),
            }
        }

        fn current(&self) -> Option<String> {
            self.stored.lock().unwrap().clone()
        }
    }

    impl SecretStore for MemorySecretStore {
        fn load(&self) -> Option<String> {
            self.stored.lock().unwrap().clone()
        }

        fn save(&self, token: Option<&str>) -> Result<(), String> {
            *self.stored.lock().unwrap() = token.map(str::to_string);
            Ok(())
        }
    }

    fn test_token_vault(token: Option<&str>) -> TokenVault {
        TokenVault {
            token: Arc::new(RwLock::new(token.map(str::to_string))),
            fallback_path: Arc::new(RwLock::new(None)),
            secret_store: None,
            write_lock: Arc::new(Mutex::new(())),
        }
    }

    fn unique_temp_dir(label: &str) -> PathBuf {
        let mut rng = [0u8; 8];
        getrandom::getrandom(&mut rng).unwrap();
        let suffix: String = rng.iter().map(|b| format!("{b:02x}")).collect();
        std::env::temp_dir().join(format!("zerovc_vault_{label}_{suffix}"))
    }

    #[test]
    fn test_fallback_file_permissions_and_symlink_rejection() {
        let dir = unique_temp_dir("fb_perms");
        let token_path = dir.join("auth_token");

        write_fallback_token(&token_path, "jwt-fallback-abc").unwrap();
        assert_eq!(
            read_fallback_token(&token_path).as_deref(),
            Some("jwt-fallback-abc")
        );

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let file_mode = std::fs::metadata(&token_path).unwrap().permissions().mode() & 0o777;
            let dir_mode = std::fs::metadata(&dir).unwrap().permissions().mode() & 0o777;
            assert_eq!(file_mode, 0o600);
            assert_eq!(dir_mode, 0o700);
        }

        delete_fallback_token(&token_path).unwrap();
        delete_fallback_token(&token_path).unwrap();
        assert!(read_fallback_token(&token_path).is_none());

        #[cfg(unix)]
        {
            let target = dir.join("real_target");
            std::fs::write(&target, "unrelated").unwrap();
            std::os::unix::fs::symlink(&target, &token_path).unwrap();
            assert!(write_fallback_token(&token_path, "evil").is_err());
            assert!(read_fallback_token(&token_path).is_none());
        }

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn test_init_storage_recovers_and_clears_fallback_token() {
        let dir = unique_temp_dir("fb_recover");
        let token_path = dir.join("auth_token");

        let vault1 = test_token_vault(None);
        vault1.init_storage(dir.clone()).await;
        vault1
            .set_token(Some("  persisted-jwt-123  ".to_string()))
            .await
            .unwrap();
        assert!(token_path.exists());

        let vault2 = test_token_vault(None);
        vault2.init_storage(dir.clone()).await;
        assert_eq!(vault2.get_token().await.as_deref(), Some("persisted-jwt-123"));

        vault2.set_token(None).await.unwrap();
        assert!(!token_path.exists());
        assert!(!vault2.has_token().await);

        let vault3 = test_token_vault(None);
        vault3.init_storage(dir.clone()).await;
        assert!(!vault3.has_token().await);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn test_custom_secret_store() {
        let mem = Arc::new(MemorySecretStore::new(Some("  initial-android-jwt  ")));
        let vault = TokenVault::with_secret_store(mem.clone());
        assert_eq!(vault.get_token().await.as_deref(), Some("initial-android-jwt"));

        vault
            .set_token(Some("updated-jwt-456".to_string()))
            .await
            .unwrap();
        assert_eq!(vault.get_token().await.as_deref(), Some("updated-jwt-456"));
        assert_eq!(mem.current().as_deref(), Some("updated-jwt-456"));

        vault
            .set_token(Some("cookie_session".to_string()))
            .await
            .unwrap();
        assert!(!vault.has_token().await);
        assert!(mem.current().is_none());

        // New vault backed by empty store should start empty.
        let vault2 = TokenVault::with_secret_store(mem);
        assert!(!vault2.has_token().await);
    }
}
