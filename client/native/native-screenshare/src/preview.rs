use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::watch;

/// Zero-overhead local OBS-style raw I420 preview hub over 127.0.0.1.
/// Does zero work when no local preview client is connected, and caps preview to ~30fps.
#[derive(Clone)]
pub struct PreviewHub {
    active: Arc<AtomicBool>,
    epoch: Instant,
    last_publish_ms: Arc<AtomicU64>,
    tx: watch::Sender<Option<Arc<Vec<u8>>>>,
}

struct ActiveGuard {
    clients: Arc<AtomicUsize>,
    active: Arc<AtomicBool>,
}

impl ActiveGuard {
    fn new(clients: Arc<AtomicUsize>, active: Arc<AtomicBool>) -> Self {
        clients.fetch_add(1, Ordering::Relaxed);
        active.store(true, Ordering::Relaxed);
        Self { clients, active }
    }
}

impl Drop for ActiveGuard {
    fn drop(&mut self) {
        if self.clients.fetch_sub(1, Ordering::AcqRel) == 1 {
            self.active.store(false, Ordering::Relaxed);
        }
    }
}

#[cfg(unix)]
fn fill_os_random(buf: &mut [u8]) {
    use std::io::Read;
    let mut f = std::fs::File::open("/dev/urandom").expect("OS CSPRNG (/dev/urandom) unavailable");
    f.read_exact(buf).expect("Failed to read OS CSPRNG");
}

#[cfg(windows)]
fn fill_os_random(buf: &mut [u8]) {
    #[link(name = "bcrypt")]
    extern "system" {
        fn BCryptGenRandom(
            h_algorithm: *mut std::ffi::c_void,
            pb_buffer: *mut u8,
            cb_buffer: u32,
            dw_flags: u32,
        ) -> i32;
    }
    const BCRYPT_USE_SYSTEM_PREFERRED_RNG: u32 = 0x0000_0002;
    let status = unsafe {
        BCryptGenRandom(
            std::ptr::null_mut(),
            buf.as_mut_ptr(),
            buf.len() as u32,
            BCRYPT_USE_SYSTEM_PREFERRED_RNG,
        )
    };
    assert_eq!(status, 0, "OS CSPRNG (BCryptGenRandom) unavailable");
}

fn generate_token() -> String {
    let mut bytes = [0u8; 16];
    fill_os_random(&mut bytes);
    let mut out = String::with_capacity(32);
    for b in bytes {
        out.push_str(&format!("{b:02x}"));
    }
    out
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

fn parse_preview_token(request: &str) -> Option<&str> {
    let first_line = request.lines().next()?;
    let mut parts = first_line.split_whitespace();
    if parts.next()? != "GET" {
        return None;
    }
    let raw_path = parts.next()?;
    let path = raw_path.split('?').next().unwrap_or(raw_path);
    let tok = path.strip_prefix("/preview/")?;
    if tok.is_empty() || tok.contains('/') {
        return None;
    }
    Some(tok)
}

impl PreviewHub {
    pub async fn start(mut stop_rx: watch::Receiver<bool>) -> Result<(Self, u16, String), String> {
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .map_err(|e| format!("Failed to bind local preview server: {}", e))?;
        let port = listener
            .local_addr()
            .map_err(|e| format!("Failed to read local preview port: {}", e))?
            .port();
        let token = generate_token();

        let active = Arc::new(AtomicBool::new(false));
        let clients = Arc::new(AtomicUsize::new(0));
        let (tx, _rx) = watch::channel::<Option<Arc<Vec<u8>>>>(None);

        let hub = Self {
            active: active.clone(),
            epoch: Instant::now(),
            last_publish_ms: Arc::new(AtomicU64::new(0)),
            tx: tx.clone(),
        };

        let expected_token = token.clone();
        tokio::spawn(async move {
            loop {
                if *stop_rx.borrow() {
                    break;
                }
                tokio::select! {
                    accept_res = listener.accept() => {
                        let Ok((socket, _)) = accept_res else { break; };
                        let expected = expected_token.clone();
                        let tx_c = tx.clone();
                        let clients_c = clients.clone();
                        let active_c = active.clone();
                        let client_stop_rx = stop_rx.clone();
                        tokio::spawn(async move {
                            handle_client(socket, &expected, tx_c, clients_c, active_c, client_stop_rx).await;
                        });
                    }
                    res = stop_rx.changed() => {
                        if res.is_err() || *stop_rx.borrow() {
                            break;
                        }
                    }
                }
            }
        });

        Ok((hub, port, token))
    }

    #[inline]
    pub fn is_active(&self) -> bool {
        self.active.load(Ordering::Relaxed)
    }

    #[inline]
    pub fn should_publish(&self) -> bool {
        if !self.is_active() {
            return false;
        }
        // Cap local preview to ~30fps even when capturing/streaming at 60fps
        let now_ms = self.epoch.elapsed().as_millis() as u64;
        let prev = self.last_publish_ms.load(Ordering::Relaxed);
        if prev > 0 && now_ms.saturating_sub(prev) < 30 {
            return false;
        }
        self.last_publish_ms.store(now_ms, Ordering::Relaxed);
        true
    }

    #[inline]
    pub fn publish_raw(&self, raw: &[u8]) {
        if !self.should_publish() {
            return;
        }
        let _ = self.tx.send_replace(Some(Arc::new(raw.to_vec())));
    }

    #[cfg_attr(not(target_os = "windows"), allow(dead_code))]
    #[inline]
    pub fn publish_vec(&self, raw: Vec<u8>) {
        if !self.is_active() {
            return;
        }
        let _ = self.tx.send_replace(Some(Arc::new(raw)));
    }
}

async fn handle_client(
    mut socket: TcpStream,
    expected_token: &str,
    tx: watch::Sender<Option<Arc<Vec<u8>>>>,
    clients: Arc<AtomicUsize>,
    active: Arc<AtomicBool>,
    mut stop_rx: watch::Receiver<bool>,
) {
    let _ = socket.set_nodelay(true);

    // Read HTTP request headers with a short timeout
    let mut req_buf = [0u8; 2048];
    let mut read_len = 0usize;
    let header_ok = tokio::time::timeout(Duration::from_secs(2), async {
        while read_len < req_buf.len() {
            match socket.read(&mut req_buf[read_len..]).await {
                Ok(0) => return false,
                Ok(n) => {
                    read_len += n;
                    if req_buf[..read_len].windows(4).any(|w| w == b"\r\n\r\n") {
                        return true;
                    }
                }
                Err(_) => return false,
            }
        }
        false
    })
    .await
    .unwrap_or(false);

    let req_str = std::str::from_utf8(&req_buf[..read_len]).unwrap_or("");
    let authorized = header_ok
        && parse_preview_token(req_str)
            .map(|tok| constant_time_eq(tok.as_bytes(), expected_token.as_bytes()))
            .unwrap_or(false);
    if !authorized {
        let _ = socket
            .write_all(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
            .await;
        return;
    }

    let headers = concat!(
        "HTTP/1.1 200 OK\r\n",
        "Content-Type: application/octet-stream\r\n",
        "Access-Control-Allow-Origin: *\r\n",
        "Cache-Control: no-store\r\n",
        "Connection: close\r\n",
        "\r\n"
    );
    if socket.write_all(headers.as_bytes()).await.is_err() {
        return;
    }

    let _guard = ActiveGuard::new(clients, active);
    let mut rx = tx.subscribe();

    let initial = rx.borrow_and_update().clone();
    if let Some(frame) = initial {
        if socket.write_all(&frame).await.is_err() {
            return;
        }
    }

    let mut eof_buf = [0u8; 16];
    loop {
        if *stop_rx.borrow() {
            break;
        }
        tokio::select! {
            changed = rx.changed() => {
                if changed.is_err() {
                    break;
                }
                let frame = rx.borrow_and_update().clone();
                if let Some(frame) = frame {
                    if socket.write_all(&frame).await.is_err() {
                        break;
                    }
                }
            }
            read_res = socket.read(&mut eof_buf) => {
                if matches!(read_res, Ok(0) | Err(_)) {
                    break;
                }
            }
            res = stop_rx.changed() => {
                if res.is_err() || *stop_rx.borrow() {
                    break;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn preview_hub_enforces_token_and_streams_frames() {
        let (stop_tx, stop_rx) = watch::channel(false);
        let (hub, port, token) = PreviewHub::start(stop_rx).await.unwrap();
        assert!(!hub.is_active());

        // Wrong token must get 403 Forbidden
        let mut bad = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        bad.write_all(b"GET /preview/wrong HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n")
            .await
            .unwrap();
        let mut bad_resp = vec![0u8; 64];
        let n = bad.read(&mut bad_resp).await.unwrap();
        assert!(std::str::from_utf8(&bad_resp[..n]).unwrap().starts_with("HTTP/1.1 403"));

        // Valid token receives raw frame bytes
        let mut good = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        good.write_all(format!("GET /preview/{} HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n", token).as_bytes())
            .await
            .unwrap();

        // Wait until hub marks client active, then publish a frame
        for _ in 0..50 {
            if hub.is_active() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert!(hub.is_active());
        hub.publish_raw(&[1u8, 2, 3, 4, 5, 6]);

        let mut buf = vec![0u8; 512];
        let mut total = 0usize;
        let payload = loop {
            let n = good.read(&mut buf[total..]).await.unwrap();
            assert!(n > 0);
            total += n;
            if let Some(pos) = buf[..total].windows(4).position(|w| w == b"\r\n\r\n") {
                let body = &buf[pos + 4..total];
                if body.len() >= 6 {
                    break body[..6].to_vec();
                }
            }
        };
        assert_eq!(payload, vec![1u8, 2, 3, 4, 5, 6]);

        drop(good);
        let _ = stop_tx.send(true);
    }
}
