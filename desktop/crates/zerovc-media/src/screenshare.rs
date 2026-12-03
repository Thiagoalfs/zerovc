use livekit::webrtc::prelude::I420Buffer;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScreenSource {
    pub id: String,
    pub name: String,
    pub thumbnail: String,
    pub app_icon: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScreenSourcesOptions {
    pub thumbnail: Option<bool>,
    pub fetch_window_icons: Option<bool>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NativeScreenShareOptions {
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub token: String,
    pub source_id: String,
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub bitrate: u64,
    pub include_audio: bool,
    pub e2ee: Option<bool>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NativeScreenShareResult {
    pub success: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

pub async fn get_screen_sources(opts: Option<ScreenSourcesOptions>) -> Vec<ScreenSource> {
    #[cfg(target_os = "windows")]
    {
        let include_thumbnails = opts.as_ref().and_then(|o| o.thumbnail).unwrap_or(true);
        if let Ok(sources) =
            tokio::task::spawn_blocking(move || enumerate_windows_sources(include_thumbnails)).await
        {
            if !sources.is_empty() {
                return sources;
            }
        }
    }

    #[cfg(target_os = "linux")]
    {
        let _ = &opts;
        if std::env::var_os("WAYLAND_DISPLAY").is_some() {
            return vec![ScreenSource {
                id: "screen:wayland-portal".to_string(),
                name: "Selecionar Tela Inteira ou Janela (Portal do Sistema)".to_string(),
                thumbnail: String::new(),
                app_icon: None,
            }];
        }
    }

    #[cfg(not(any(target_os = "windows", target_os = "linux")))]
    let _ = &opts;

    vec![ScreenSource {
        id: "screen:0:0".to_string(),
        name: "Tela Principal".to_string(),
        thumbnail: String::new(),
        app_icon: None,
    }]
}

#[cfg(target_os = "windows")]
fn fit_thumbnail_size(src_w: i32, src_h: i32, max_w: i32, max_h: i32) -> (i32, i32) {
    if src_w <= 0 || src_h <= 0 {
        return (max_w.max(2), max_h.max(2));
    }
    let scale = (max_w as f64 / src_w as f64)
        .min(max_h as f64 / src_h as f64)
        .min(1.0);
    let w = ((src_w as f64 * scale).round() as i32).clamp(2, max_w);
    let h = ((src_h as f64 * scale).round() as i32).clamp(2, max_h);
    (w, h)
}

#[cfg(target_os = "windows")]
fn encode_bgr24_dib_to_bmp_data_url(width: i32, height: i32, pixel_bytes: &[u8]) -> String {
    use base64::Engine;

    let pixel_len = pixel_bytes.len() as u32;
    let file_size = 54u32.saturating_add(pixel_len);
    let mut bmp = Vec::with_capacity(54 + pixel_bytes.len());

    // BITMAPFILEHEADER (14 bytes)
    bmp.extend_from_slice(b"BM");
    bmp.extend_from_slice(&file_size.to_le_bytes());
    bmp.extend_from_slice(&0u32.to_le_bytes());
    bmp.extend_from_slice(&54u32.to_le_bytes());

    // BITMAPINFOHEADER (40 bytes)
    bmp.extend_from_slice(&40u32.to_le_bytes());
    bmp.extend_from_slice(&width.to_le_bytes());
    bmp.extend_from_slice(&height.to_le_bytes()); // positive = bottom-up DIB
    bmp.extend_from_slice(&1u16.to_le_bytes());
    bmp.extend_from_slice(&24u16.to_le_bytes());
    bmp.extend_from_slice(&0u32.to_le_bytes()); // BI_RGB
    bmp.extend_from_slice(&pixel_len.to_le_bytes());
    bmp.extend_from_slice(&[0u8; 16]);

    bmp.extend_from_slice(pixel_bytes);

    let b64 = base64::engine::general_purpose::STANDARD.encode(&bmp);
    format!("data:image/bmp;base64,{b64}")
}

#[cfg(target_os = "windows")]
fn enumerate_windows_sources(include_thumbnails: bool) -> Vec<ScreenSource> {
    use std::ffi::c_void;
    use std::mem::size_of;
    use windows::core::BOOL;
    use windows::Win32::Foundation::{HWND, LPARAM, RECT};
    use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED};
    use windows::Win32::Graphics::Gdi::{
        CreateCompatibleBitmap, CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject,
        EnumDisplayMonitors, GdiFlush, GetDC, GetMonitorInfoW, ReleaseDC, SelectObject,
        SetBrushOrgEx, SetStretchBltMode, StretchBlt, BITMAPINFO, BITMAPINFOHEADER, BI_RGB,
        DIB_RGB_COLORS, HALFTONE, HDC, HMONITOR, MONITORINFO, SRCCOPY,
    };
    use windows::Win32::Storage::Xps::{PrintWindow, PRINT_WINDOW_FLAGS};
    use windows::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetWindow, GetWindowLongW, GetWindowRect, GetWindowTextLengthW,
        GetWindowTextW, IsIconic, IsWindowVisible, GWL_EXSTYLE, GW_OWNER, MONITORINFOF_PRIMARY,
        WS_EX_APPWINDOW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
    };

    const MAX_THUMB_W: i32 = 320;
    const MAX_THUMB_H: i32 = 180;

    unsafe fn capture_dc_region_thumbnail(
        src_dc: HDC,
        src_x: i32,
        src_y: i32,
        src_w: i32,
        src_h: i32,
    ) -> String {
        if src_w <= 0 || src_h <= 0 {
            return String::new();
        }
        let (tw, th) = fit_thumbnail_size(src_w, src_h, MAX_THUMB_W, MAX_THUMB_H);
        let mem_dc = CreateCompatibleDC(Some(src_dc));
        if mem_dc.is_invalid() {
            return String::new();
        }

        let mut bmi = BITMAPINFO::default();
        bmi.bmiHeader = BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: tw,
            biHeight: th,
            biPlanes: 1,
            biBitCount: 24,
            biCompression: BI_RGB.0,
            ..Default::default()
        };

        let mut bits_ptr: *mut c_void = std::ptr::null_mut();
        let dib = CreateDIBSection(Some(src_dc), &bmi, DIB_RGB_COLORS, &mut bits_ptr, None, 0);
        let Ok(dib) = dib else {
            let _ = DeleteDC(mem_dc);
            return String::new();
        };
        if bits_ptr.is_null() {
            let _ = DeleteObject(dib.into());
            let _ = DeleteDC(mem_dc);
            return String::new();
        }

        let old = SelectObject(mem_dc, dib.into());
        let _ = SetStretchBltMode(mem_dc, HALFTONE);
        let _ = SetBrushOrgEx(mem_dc, 0, 0, None);
        let ok = StretchBlt(
            mem_dc, 0, 0, tw, th, Some(src_dc), src_x, src_y, src_w, src_h, SRCCOPY,
        )
        .as_bool();
        let _ = GdiFlush();

        let result = if ok {
            let stride = ((tw as usize) * 3 + 3) & !3;
            let byte_len = stride * (th as usize);
            let slice = std::slice::from_raw_parts(bits_ptr as *const u8, byte_len);
            encode_bgr24_dib_to_bmp_data_url(tw, th, slice)
        } else {
            String::new()
        };

        SelectObject(mem_dc, old);
        let _ = DeleteObject(dib.into());
        let _ = DeleteDC(mem_dc);
        result
    }

    unsafe fn capture_window_thumbnail(hwnd: HWND, win_w: i32, win_h: i32) -> String {
        if win_w <= 0 || win_h <= 0 || win_w > 8192 || win_h > 8192 {
            return String::new();
        }
        let screen_dc = GetDC(None);
        if screen_dc.is_invalid() {
            return String::new();
        }
        let full_dc = CreateCompatibleDC(Some(screen_dc));
        if full_dc.is_invalid() {
            ReleaseDC(None, screen_dc);
            return String::new();
        }
        let full_bmp = CreateCompatibleBitmap(screen_dc, win_w, win_h);
        if full_bmp.is_invalid() {
            let _ = DeleteDC(full_dc);
            ReleaseDC(None, screen_dc);
            return String::new();
        }
        let old_bmp = SelectObject(full_dc, full_bmp.into());

        // PW_RENDERFULLCONTENT (2) captures DWM-composited & hardware-accelerated windows
        let printed = PrintWindow(hwnd, full_dc, PRINT_WINDOW_FLAGS(2)).as_bool()
            || PrintWindow(hwnd, full_dc, PRINT_WINDOW_FLAGS(0)).as_bool();

        let thumb = if printed {
            capture_dc_region_thumbnail(full_dc, 0, 0, win_w, win_h)
        } else {
            String::new()
        };

        SelectObject(full_dc, old_bmp);
        let _ = DeleteObject(full_bmp.into());
        let _ = DeleteDC(full_dc);
        ReleaseDC(None, screen_dc);
        thumb
    }

    struct MonitorEntry {
        rect: RECT,
        is_primary: bool,
    }

    unsafe extern "system" fn enum_monitors_proc(
        hmon: HMONITOR,
        _hdc: HDC,
        _lprc: *mut RECT,
        lparam: LPARAM,
    ) -> BOOL {
        let list = &mut *(lparam.0 as *mut Vec<MonitorEntry>);
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if GetMonitorInfoW(hmon, &mut info).as_bool() {
            list.push(MonitorEntry {
                rect: info.rcMonitor,
                is_primary: (info.dwFlags & MONITORINFOF_PRIMARY) != 0,
            });
        }
        BOOL(1)
    }

    struct WindowEntry {
        hwnd: HWND,
        title: String,
        width: i32,
        height: i32,
        is_iconic: bool,
    }

    unsafe extern "system" fn enum_windows_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
        if !IsWindowVisible(hwnd).as_bool() {
            return BOOL(1);
        }

        let title_len = GetWindowTextLengthW(hwnd);
        if title_len <= 0 {
            return BOOL(1);
        }

        let ex_style = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
        let is_app_window = (ex_style & WS_EX_APPWINDOW.0) != 0;
        if (ex_style & WS_EX_TOOLWINDOW.0) != 0 && !is_app_window {
            return BOOL(1);
        }
        if (ex_style & WS_EX_NOACTIVATE.0) != 0 && !is_app_window {
            return BOOL(1);
        }
        if !is_app_window {
            if let Ok(owner) = GetWindow(hwnd, GW_OWNER) {
                if !owner.0.is_null() {
                    return BOOL(1);
                }
            }
        }

        let mut cloaked: u32 = 0;
        let _ = DwmGetWindowAttribute(
            hwnd,
            DWMWA_CLOAKED,
            &mut cloaked as *mut u32 as *mut c_void,
            size_of::<u32>() as u32,
        );
        if cloaked != 0 {
            return BOOL(1);
        }

        let is_iconic = IsIconic(hwnd).as_bool();
        let mut rect = RECT::default();
        let _ = GetWindowRect(hwnd, &mut rect);
        let width = rect.right - rect.left;
        let height = rect.bottom - rect.top;
        if !is_iconic && (width < 32 || height < 32) {
            return BOOL(1);
        }

        let mut buf = vec![0u16; (title_len as usize) + 1];
        let copied = GetWindowTextW(hwnd, &mut buf);
        if copied <= 0 {
            return BOOL(1);
        }
        let title = String::from_utf16_lossy(&buf[..copied as usize])
            .trim()
            .to_string();
        if title.is_empty()
            || title == "Program Manager"
            || title == "Windows Input Experience"
            || title == "Microsoft Text Input Application"
        {
            return BOOL(1);
        }

        let list = &mut *(lparam.0 as *mut Vec<WindowEntry>);
        list.push(WindowEntry {
            hwnd,
            title,
            width,
            height,
            is_iconic,
        });
        BOOL(1)
    }

    let mut sources = Vec::new();

    unsafe {
        let mut monitors: Vec<MonitorEntry> = Vec::new();
        let _ = EnumDisplayMonitors(
            None,
            None,
            Some(enum_monitors_proc),
            LPARAM(&mut monitors as *mut Vec<MonitorEntry> as isize),
        );

        let screen_dc = if include_thumbnails {
            Some(GetDC(None))
        } else {
            None
        };

        for (idx, mon) in monitors.iter().enumerate() {
            let mon_w = mon.rect.right - mon.rect.left;
            let mon_h = mon.rect.bottom - mon.rect.top;
            let thumbnail = match screen_dc {
                Some(dc) if !dc.is_invalid() => {
                    capture_dc_region_thumbnail(dc, mon.rect.left, mon.rect.top, mon_w, mon_h)
                }
                _ => String::new(),
            };
            let name = if mon.is_primary {
                format!("Tela {} (Principal)", idx + 1)
            } else {
                format!("Tela {}", idx + 1)
            };
            sources.push(ScreenSource {
                id: format!("screen:{idx}:0"),
                name,
                thumbnail,
                app_icon: None,
            });
        }

        if let Some(dc) = screen_dc {
            if !dc.is_invalid() {
                ReleaseDC(None, dc);
            }
        }

        let mut windows: Vec<WindowEntry> = Vec::new();
        let _ = EnumWindows(
            Some(enum_windows_proc),
            LPARAM(&mut windows as *mut Vec<WindowEntry> as isize),
        );

        for win in windows {
            let thumbnail = if include_thumbnails && !win.is_iconic {
                capture_window_thumbnail(win.hwnd, win.width, win.height)
            } else {
                String::new()
            };
            sources.push(ScreenSource {
                id: format!("window:{}:0", win.hwnd.0 as isize),
                name: win.title,
                thumbnail,
                app_icon: None,
            });
        }
    }

    sources
}

/// Fast nearest-neighbor strided BGRA -> I420 (BT.709 limited range) conversion into `dst`.
pub fn bgra_scale_to_i420_strided(
    src: &[u8],
    src_w: usize,
    src_h: usize,
    src_stride: usize,
    dst: &mut I420Buffer,
    dst_w: usize,
    dst_h: usize,
    sx_map: &[usize],
) {
    let min_stride = src_w.saturating_mul(4);
    if src_w == 0
        || src_h == 0
        || dst_w == 0
        || dst_h == 0
        || src_stride < min_stride
        || sx_map.len() < dst_w
    {
        return;
    }
    let (sy_stride, su_stride, sv_stride) = dst.strides();
    let sy_stride = sy_stride as usize;
    let su_stride = su_stride as usize;
    let sv_stride = sv_stride as usize;
    let (y_plane, u_plane, v_plane) = dst.data_mut();

    for dy in 0..dst_h {
        let sy = (dy * src_h) / dst_h;
        let row_src = sy.saturating_mul(src_stride);
        let row_y = dy * sy_stride;
        let write_uv = (dy & 1) == 0;
        let row_u = (dy / 2) * su_stride;
        let row_v = (dy / 2) * sv_stride;

        for (dx, &sx) in sx_map.iter().enumerate().take(dst_w) {
            if sx >= src_w {
                continue;
            }
            let idx = row_src + sx * 4;
            if idx + 2 >= src.len() {
                continue;
            }
            let b = src[idx] as i32;
            let g = src[idx + 1] as i32;
            let r = src[idx + 2] as i32;

            let y = ((47 * r + 157 * g + 16 * b + 128) >> 8) + 16;
            if let Some(y_slot) = y_plane.get_mut(row_y + dx) {
                *y_slot = y.clamp(0, 255) as u8;
            }

            if write_uv && (dx & 1) == 0 {
                let u = ((-26 * r - 86 * g + 112 * b + 128) >> 8) + 128;
                let v = ((112 * r - 102 * g - 10 * b + 128) >> 8) + 128;
                let uv_dx = dx / 2;
                if let Some(u_slot) = u_plane.get_mut(row_u + uv_dx) {
                    *u_slot = u.clamp(0, 255) as u8;
                }
                if let Some(v_slot) = v_plane.get_mut(row_v + uv_dx) {
                    *v_slot = v.clamp(0, 255) as u8;
                }
            }
        }
    }
}

/// Fast nearest-neighbor BGRA -> I420 (BT.709 limited range) conversion into `dst`.
pub fn bgra_scale_to_i420(
    src: &[u8],
    src_w: usize,
    src_h: usize,
    dst: &mut I420Buffer,
    dst_w: usize,
    dst_h: usize,
    sx_map: &[usize],
) {
    bgra_scale_to_i420_strided(
        src,
        src_w,
        src_h,
        src_w.saturating_mul(4),
        dst,
        dst_w,
        dst_h,
        sx_map,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bgra_scale_to_i420_converts_white_and_black_pixels() {
        let white = [255u8; 2 * 2 * 4];
        let mut dst = I420Buffer::new(2, 2);
        bgra_scale_to_i420(&white, 2, 2, &mut dst, 2, 2, &[0, 1]);
        let (y, u, v) = dst.data();
        assert!(y[0] >= 234 && y[0] <= 236, "expected studio white Y~235, got {}", y[0]);
        assert!((u[0] as i32 - 128).abs() <= 1);
        assert!((v[0] as i32 - 128).abs() <= 1);
    }

    #[test]
    fn bgra_scale_to_i420_strided_handles_padded_stride_and_offset() {
        // 2x2 image with stride=16 (8 bytes pixel data + 8 bytes padding) and 12-byte leading offset.
        // Last row ends immediately after pixel data (no trailing padding) to test tight bounds too.
        let offset = 12usize;
        let src_w = 2usize;
        let src_h = 2usize;
        let stride = 16usize;
        let mut backing = vec![0xAAu8; offset + stride * (src_h - 1) + src_w * 4];

        // Row 0: pixel (0,0) = Red (B=0,G=0,R=255), pixel (1,0) = White (B=255,G=255,R=255)
        backing[offset..offset + 4].copy_from_slice(&[0, 0, 255, 255]);
        backing[offset + 4..offset + 8].copy_from_slice(&[255, 255, 255, 255]);
        // Row 1 (starts at offset + stride): pixel (0,1) = Blue (B=255,G=0,R=0), pixel (1,1) = Green (B=0,G=255,R=0)
        let r1 = offset + stride;
        backing[r1..r1 + 4].copy_from_slice(&[255, 0, 0, 255]);
        backing[r1 + 4..r1 + 8].copy_from_slice(&[0, 255, 0, 255]);

        let mut dst = I420Buffer::new(2, 2);
        bgra_scale_to_i420_strided(
            &backing[offset..],
            src_w,
            src_h,
            stride,
            &mut dst,
            2,
            2,
            &[0, 1],
        );

        let (sy, su, sv) = dst.strides();
        let (y, u, v) = dst.data();
        assert_eq!(y[0], 63); // Red Y
        assert_eq!(y[1], 235); // White Y
        assert_eq!(y[sy as usize], 32); // Blue Y
        assert_eq!(y[sy as usize + 1], 172); // Green Y
        assert_eq!(u[0], 102); // Red U
        assert_eq!(v[0], 240); // Red V
        assert_eq!(su, 1);
        assert_eq!(sv, 1);

        // Also verify scaling up to 4x4 with offset + full padded stride does not read padding or panic.
        let mut full_padded = vec![0x55u8; offset + stride * src_h];
        full_padded[offset..offset + 8].copy_from_slice(&backing[offset..offset + 8]);
        full_padded[r1..r1 + 8].copy_from_slice(&backing[r1..r1 + 8]);
        let mut dst4 = I420Buffer::new(4, 4);
        bgra_scale_to_i420_strided(
            &full_padded[offset..],
            src_w,
            src_h,
            stride,
            &mut dst4,
            4,
            4,
            &[0, 0, 1, 1],
        );
        let (sy4, su4, sv4) = dst4.strides();
        let (y4, u4, v4) = dst4.data();
        assert_eq!(y4[0], 63);
        assert_eq!(y4[2], 235);
        assert_eq!(y4[2 * sy4 as usize], 32);
        assert_eq!(y4[2 * sy4 as usize + 2], 172);
        assert_eq!(u4[0], 102);
        assert_eq!(v4[0], 240);
        // Second chroma row corresponds to sy=1 (Blue at dx=0, Green at dx=2)
        assert_eq!(u4[su4 as usize], 240);
        assert_eq!(v4[sv4 as usize], 118);
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn windows_screen_sources_enumerate_and_encode_bmp() {
        use base64::Engine;

        let sources = enumerate_windows_sources(false);
        assert!(
            sources.iter().any(|s| s.id == "screen:0:0"),
            "expected at least primary monitor screen:0:0"
        );

        assert_eq!(fit_thumbnail_size(1920, 1080, 320, 180), (320, 180));
        assert_eq!(fit_thumbnail_size(800, 800, 320, 180), (180, 180));

        let pixels = vec![0x42u8; 8 * 2];
        let url = encode_bgr24_dib_to_bmp_data_url(2, 2, &pixels);
        let b64 = url
            .strip_prefix("data:image/bmp;base64,")
            .expect("expected BMP data URL prefix");
        let raw = base64::engine::general_purpose::STANDARD
            .decode(b64)
            .expect("valid base64");
        assert_eq!(&raw[0..2], b"BM");
        assert_eq!(raw.len(), 54 + pixels.len());
    }
}
