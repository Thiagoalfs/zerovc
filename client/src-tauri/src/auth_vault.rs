pub use crate::auth_proxy::constant_time_eq;
use crate::auth_proxy::AuthProxy;
use crate::vault::TokenVault;
use std::net::SocketAddr;
use std::path::PathBuf;

#[derive(Clone, Default)]
pub struct AuthVault {
    vault: TokenVault,
    proxy: AuthProxy,
}

impl AuthVault {
    pub fn new() -> Self {
        Self::default()
    }

    /// Configures the fallback token file path in `app_data_dir` and loads it if keyring had no token.
    pub async fn init_storage(&self, app_data_dir: PathBuf) {
        self.vault.init_storage(app_data_dir).await;
    }

    /// Updates the stored JWT in memory and OS keyring (or owner-only fallback file). Never returns the JWT to callers.
    pub async fn set_token(&self, token: Option<String>) -> Result<(), String> {
        self.vault.set_token(token).await
    }

    pub fn proxy_secret(&self) -> &str {
        self.proxy.secret()
    }

    pub async fn proxy_addr(&self) -> Option<SocketAddr> {
        self.proxy.addr().await
    }

    pub async fn proxy_url(&self) -> Option<String> {
        self.proxy.url().await
    }

    /// Starts the loopback HTTP/WS auth proxy on `127.0.0.1:<ephemeral>`.
    pub async fn start_proxy(&self) -> Result<SocketAddr, String> {
        self.start_proxy_with_default(None).await
    }

    pub async fn start_proxy_with_default(
        &self,
        default_upstream: Option<String>,
    ) -> Result<SocketAddr, String> {
        self.proxy
            .start(self.vault.token_handle(), default_upstream)
            .await
    }
}
