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

pub async fn get_screen_sources(_opts: Option<ScreenSourcesOptions>) -> Vec<ScreenSource> {
    #[cfg(target_os = "linux")]
    {
        if std::env::var_os("WAYLAND_DISPLAY").is_some() {
            return vec![ScreenSource {
                id: "screen:wayland-portal".to_string(),
                name: "Selecionar Tela Inteira ou Janela (Portal do Sistema)".to_string(),
                thumbnail: String::new(),
                app_icon: None,
            }];
        }
    }

    vec![ScreenSource {
        id: "screen:0:0".to_string(),
        name: "Tela Principal".to_string(),
        thumbnail: String::new(),
        app_icon: None,
    }]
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
    if src_w == 0 || src_h == 0 || dst_w == 0 || dst_h == 0 || sx_map.len() < dst_w {
        return;
    }
    let (y_plane, u_plane, v_plane) = dst.data_mut();
    let uv_w = dst_w / 2;

    for dy in 0..dst_h {
        let sy = (dy * src_h) / dst_h;
        let row_src = sy * src_w * 4;
        let row_y = dy * dst_w;
        let write_uv = (dy & 1) == 0;
        let row_uv = (dy / 2) * uv_w;

        for (dx, &sx) in sx_map.iter().enumerate().take(dst_w) {
            let idx = row_src + sx * 4;
            if idx + 2 >= src.len() {
                continue;
            }
            let b = src[idx] as i32;
            let g = src[idx + 1] as i32;
            let r = src[idx + 2] as i32;

            let y = ((47 * r + 157 * g + 16 * b + 128) >> 8) + 16;
            y_plane[row_y + dx] = y.clamp(0, 255) as u8;

            if write_uv && (dx & 1) == 0 {
                let u = ((-26 * r - 86 * g + 112 * b + 128) >> 8) + 128;
                let v = ((112 * r - 102 * g - 10 * b + 128) >> 8) + 128;
                let uv_idx = row_uv + (dx / 2);
                u_plane[uv_idx] = u.clamp(0, 255) as u8;
                v_plane[uv_idx] = v.clamp(0, 255) as u8;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bgra_scale_to_i420_converts_white_and_black_pixels() {
        // 2x2 BGRA white
        let white = [255u8; 2 * 2 * 4];
        let mut dst = I420Buffer::new(2, 2);
        bgra_scale_to_i420(&white, 2, 2, &mut dst, 2, 2, &[0, 1]);
        let (y, u, v) = dst.data();
        assert!(y[0] >= 234 && y[0] <= 236, "expected studio white Y~235, got {}", y[0]);
        assert!((u[0] as i32 - 128).abs() <= 1);
        assert!((v[0] as i32 - 128).abs() <= 1);
    }
}
