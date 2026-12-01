use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use url::Url;

const CALLBACK_READ_TIMEOUT: Duration = Duration::from_secs(5);
const LOGIN_FLOW_TIMEOUT: Duration = Duration::from_secs(300);

pub fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

pub fn generate_oauth_state() -> String {
    let mut bytes = [0u8; 16];
    getrandom::getrandom(&mut bytes).expect("OS CSPRNG unavailable");
    let mut out = String::with_capacity(32);
    for b in bytes {
        out.push_str(&format!("{b:02x}"));
    }
    out
}

pub fn validate_external_url(raw_url: &str) -> Result<Url, String> {
    if raw_url.chars().any(|c| c.is_control()) {
        return Err("Blocked control characters in external URL".to_string());
    }
    let parsed = Url::parse(raw_url).map_err(|e| format!("Invalid URL: {e}"))?;
    match parsed.scheme() {
        "http" | "https" if parsed.has_host() => Ok(parsed),
        "http" | "https" => Err("External URL missing host".to_string()),
        other => Err(format!("Blocked external URL scheme: {other}")),
    }
}

pub fn open_url_with_os(url: &str) -> Result<(), String> {
    let valid = validate_external_url(url)?;

    #[cfg(target_os = "windows")]
    {
        std::process::Command::new("rundll32")
            .args(["url.dll,FileProtocolHandler", valid.as_str()])
            .spawn()
            .map_err(|e| format!("Failed to open external URL: {e}"))?;
        return Ok(());
    }

    #[cfg(target_os = "linux")]
    {
        std::process::Command::new("xdg-open")
            .arg(valid.as_str())
            .spawn()
            .map_err(|e| format!("Failed to open external URL: {e}"))?;
        return Ok(());
    }

    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open")
            .arg(valid.as_str())
            .spawn()
            .map_err(|e| format!("Failed to open external URL: {e}"))?;
        return Ok(());
    }
}

async fn read_callback_request(socket: &mut tokio::net::TcpStream) -> Option<String> {
    let mut buf = [0u8; 8192];
    let n = tokio::time::timeout(CALLBACK_READ_TIMEOUT, socket.read(&mut buf))
        .await
        .ok()?
        .ok()?;
    if n == 0 {
        return None;
    }
    Some(String::from_utf8_lossy(&buf[..n]).into_owned())
}

pub fn parse_oauth_callback_code(
    path: &str,
    expected_state: &str,
) -> Result<Option<String>, &'static str> {
    let parsed = Url::parse(&format!("http://127.0.0.1{path}")).map_err(|_| "invalid-url")?;
    let mut code: Option<String> = None;
    let mut state: Option<String> = None;
    for (k, v) in parsed.query_pairs() {
        match k.as_ref() {
            "code" => {
                let owned = v.into_owned();
                if !owned.trim().is_empty() {
                    code = Some(owned);
                }
            }
            "state" => {
                state = Some(v.into_owned());
            }
            _ => {}
        }
    }
    let Some(returned_state) = state else {
        return Err("missing-state");
    };
    if !constant_time_eq(returned_state.as_bytes(), expected_state.as_bytes()) {
        return Err("invalid-state");
    }
    Ok(code)
}

/// Starts a loopback OAuth listener on `127.0.0.1:0`, opens the system browser to
/// `{server_url}/desktop-auth`, validates the CSPRNG `state` in constant time,
/// and returns the received desktop auth `code`.
pub async fn start_browser_login(
    server_url: &str,
    mode: Option<&str>,
) -> Result<String, String> {
    let base = server_url.trim_end_matches('/');
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .map_err(|e| format!("Failed to bind desktop auth listener: {e}"))?;
    let port = listener
        .local_addr()
        .map_err(|e| format!("Failed to read desktop auth port: {e}"))?
        .port();

    let oauth_state = generate_oauth_state();
    let callback_url = format!("http://127.0.0.1:{port}/auth-callback?state={oauth_state}");

    let mut target = Url::parse(&format!("{base}/desktop-auth"))
        .map_err(|e| format!("Invalid server URL: {e}"))?;
    {
        let mut pairs = target.query_pairs_mut();
        pairs.append_pair("callback", &callback_url);
        if mode == Some("register") {
            pairs.append_pair("mode", "register");
        }
    }

    open_url_with_os(target.as_str())?;

    let allowed_origin = Url::parse(base)
        .map(|u| u.origin().ascii_serialization())
        .unwrap_or_else(|_| base.to_string());

    let deadline = tokio::time::Instant::now() + LOGIN_FLOW_TIMEOUT;
    loop {
        let accept_res = tokio::time::timeout_at(deadline, listener.accept()).await;
        let Ok(Ok((mut socket, _))) = accept_res else {
            return Err("Desktop login timed out waiting for browser callback".to_string());
        };

        let Some(req_text) = read_callback_request(&mut socket).await else {
            continue;
        };
        let first_line = req_text.lines().next().unwrap_or("");
        let path = first_line.split_whitespace().nth(1).unwrap_or("/");
        if path.starts_with("/favicon.ico") {
            let _ = socket
                .write_all(
                    b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                )
                .await;
            continue;
        }

        let parsed_code = match parse_oauth_callback_code(path, &oauth_state) {
            Ok(code) => code,
            Err(_) => {
                let resp = format!(
                    "HTTP/1.1 403 Forbidden\r\nAccess-Control-Allow-Origin: {allowed_origin}\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Length: 13\r\nConnection: close\r\n\r\nInvalid state"
                );
                let _ = socket.write_all(resp.as_bytes()).await;
                let _ = socket.shutdown().await;
                continue;
            }
        };

        let resp = format!(
            "HTTP/1.1 200 OK\r\nAccess-Control-Allow-Origin: {allowed_origin}\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok"
        );
        let _ = socket.write_all(resp.as_bytes()).await;
        let _ = socket.shutdown().await;

        if let Some(code) = parsed_code {
            return Ok(code);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_constant_time_eq() {
        assert!(constant_time_eq(b"abcdef", b"abcdef"));
        assert!(!constant_time_eq(b"abcdef", b"abcdeg"));
        assert!(!constant_time_eq(b"abcdef", b"abcde"));
        assert!(constant_time_eq(b"", b""));
    }

    #[test]
    fn test_oauth_callback_state_validation() {
        let state = generate_oauth_state();
        assert_eq!(state.len(), 32);

        let ok_path = format!("/auth-callback?state={state}&code=auth123");
        assert_eq!(
            parse_oauth_callback_code(&ok_path, &state),
            Ok(Some("auth123".to_string()))
        );

        assert_eq!(
            parse_oauth_callback_code("/auth-callback?code=auth123", &state),
            Err("missing-state")
        );
        assert_eq!(
            parse_oauth_callback_code("/auth-callback?state=wrong&code=auth123", &state),
            Err("invalid-state")
        );
        // Same length, single bit difference
        let mut tampered = state.clone();
        let replacement = if tampered.ends_with('a') { 'b' } else { 'a' };
        tampered.pop();
        tampered.push(replacement);
        assert_eq!(
            parse_oauth_callback_code(&format!("/auth-callback?state={tampered}&code=auth123"), &state),
            Err("invalid-state")
        );
    }

    #[test]
    fn test_validate_external_url() {
        assert!(validate_external_url("https://zerovc.safiroko.xyz/desktop-auth").is_ok());
        assert!(validate_external_url("http://127.0.0.1:8080/cb").is_ok());
        assert!(validate_external_url("javascript:alert(1)").is_err());
        assert!(validate_external_url("file:///etc/passwd").is_err());
        assert!(validate_external_url("https://example.com/\nfoo").is_err());
    }
}
