use url::Url;

pub const REMOTE_SERVER_URL: &str = "https://zerovc.safiroko.xyz";
pub const APP_IDENTIFIER: &str = "xyz.safiroko.zerovc";
pub const GITHUB_RELEASE_REPO: &str = "Thiagoalfs/zerovc";
pub const E2EE_RATCHET_SALT: &[u8] = b"LK_RATCHET_SALT_V1";

pub const ALLOWED_ORIGINS: &[&str] = &[
    REMOTE_SERVER_URL,
    "http://localhost:5173",
    "http://tauri.localhost",
    "https://tauri.localhost",
];

pub fn is_allowed_origin(origin: &str) -> bool {
    let Ok(parsed) = Url::parse(origin) else {
        return false;
    };
    if parsed.scheme() == "tauri" && parsed.host_str() == Some("localhost") {
        return true;
    }
    let normalized = parsed.origin().ascii_serialization();
    ALLOWED_ORIGINS.contains(&normalized.as_str())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_is_allowed_origin() {
        assert!(is_allowed_origin("https://zerovc.safiroko.xyz/channels/1"));
        assert!(is_allowed_origin("https://zerovc.safiroko.xyz"));
        assert!(is_allowed_origin("http://localhost:5173/invite/abc"));
        assert!(is_allowed_origin("http://tauri.localhost"));
        assert!(is_allowed_origin("https://tauri.localhost"));
        assert!(is_allowed_origin("tauri://localhost"));
        assert!(!is_allowed_origin("https://evil.example.com/"));
        assert!(!is_allowed_origin("http://zerovc.safiroko.xyz/"));
        assert!(!is_allowed_origin("javascript:alert(1)"));
        assert!(!is_allowed_origin("not a url"));
    }
}
