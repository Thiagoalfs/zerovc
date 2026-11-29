#[cfg(target_os = "linux")]
use crate::config::{is_allowed_origin, APP_IDENTIFIER};
#[cfg(target_os = "linux")]
use std::path::PathBuf;
#[cfg(target_os = "linux")]
use tauri::Manager;

#[cfg(target_os = "linux")]
fn linux_preinit_settings_path() -> Option<PathBuf> {
    // Matches Tauri's app_data_dir() on Linux ($XDG_DATA_HOME or $HOME/.local/share).
    let base = std::env::var_os("XDG_DATA_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| {
            std::env::var_os("HOME")
                .filter(|v| !v.is_empty())
                .map(|h| PathBuf::from(h).join(".local").join("share"))
        })?;
    Some(base.join(APP_IDENTIFIER).join("settings.json"))
}

pub fn apply_preinit_webview_env() {
    #[cfg(target_os = "linux")]
    if let Some(settings_path) = linux_preinit_settings_path() {
        if !crate::load_settings_from_path(&settings_path).hardware_acceleration {
            std::env::set_var("WEBKIT_DISABLE_COMPOSITING_MODE", "1");
        }
    }
}

pub fn configure_main_webview(app: &tauri::AppHandle, hw_accel_enabled: bool) {
    #[cfg(target_os = "linux")]
    if let Some(win) = app.get_webview_window("main") {
        let _ = win.with_webview(move |platform_webview| {
            use webkit2gtk::glib::ObjectExt;
            use webkit2gtk::{
                DeviceInfoPermissionRequest, HardwareAccelerationPolicy, PermissionRequestExt,
                SettingsExt, UserMediaPermissionRequest, WebViewExt,
            };
            let wv = platform_webview.inner();
            if let Some(settings) = wv.settings() {
                let was_webrtc = settings.enables_webrtc();
                settings.set_enable_webrtc(true);
                settings.set_enable_media_stream(true);
                settings.set_enable_webaudio(true);
                settings.set_enable_smooth_scrolling(true);
                if hw_accel_enabled {
                    settings.set_hardware_acceleration_policy(HardwareAccelerationPolicy::Always);
                }
                eprintln!(
                    "[WebKitGTK] WebRTC was={}, now={}",
                    was_webrtc,
                    settings.enables_webrtc()
                );
                if !was_webrtc {
                    wv.reload();
                }
            }
            wv.connect_permission_request(|webview, request| {
                let allowed = webview
                    .uri()
                    .map(|u| is_allowed_origin(u.as_str()))
                    .unwrap_or(false);
                if allowed
                    && (request.is::<UserMediaPermissionRequest>()
                        || request.is::<DeviceInfoPermissionRequest>())
                {
                    request.allow();
                } else {
                    request.deny();
                }
                true
            });
        });
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (app, hw_accel_enabled);
    }
}

#[cfg(target_os = "windows")]
pub fn set_webview_memory_low(win: &tauri::WebviewWindow, low: bool) {
    let _ = win.with_webview(move |platform_webview| {
        use webview2_com::Microsoft::Web::WebView2::Win32::{
            ICoreWebView2_19, COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW,
            COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL,
        };
        use windows_core::Interface;
        unsafe {
            if let Ok(wv) = platform_webview.controller().CoreWebView2() {
                if let Ok(wv19) = wv.cast::<ICoreWebView2_19>() {
                    let level = if low {
                        COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW
                    } else {
                        COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL
                    };
                    let _ = wv19.SetMemoryUsageTargetLevel(level);
                }
            }
        }
    });
}

#[cfg(not(target_os = "windows"))]
pub fn set_webview_memory_low(_win: &tauri::WebviewWindow, _low: bool) {}
