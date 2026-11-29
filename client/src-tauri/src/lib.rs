pub mod audio;
pub mod auth_vault;
pub mod commands;
pub mod media_audio_in;
pub mod media_audio_out;
pub mod media_bridge;
pub mod media_camera;
pub mod media_video_hub;
pub mod oauth;
pub mod process_monitor;
pub mod screenshare;
pub mod tray;
pub mod updater;

use audio::AudioCaptureState;
use auth_vault::AuthVault;
use commands::{
    extract_valid_deep_link_path, is_allowed_origin, open_url_with_os, SplashColors,
    REMOTE_SERVER_URL,
};
use process_monitor::ProcessMonitorState;
use screenshare::ScreenShareState;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use tauri::{AppHandle, Emitter, Manager, WindowEvent};
use tauri_plugin_autostart::MacosLauncher;
use tauri_plugin_deep_link::DeepLinkExt;
use tauri_plugin_global_shortcut::ShortcutState;
use tokio::sync::Mutex;
use tray::TrayState;
use url::Url;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct DesktopSettings {
    pub minimize_to_tray: bool,
    pub hardware_acceleration: bool,
    pub splash_colors: Option<SplashColors>,
}

impl Default for DesktopSettings {
    fn default() -> Self {
        Self {
            minimize_to_tray: true,
            hardware_acceleration: true,
            splash_colors: None,
        }
    }
}

pub struct AppState {
    pub auth_vault: AuthVault,
    pub audio_state: Arc<Mutex<AudioCaptureState>>,
    pub screenshare_state: Arc<Mutex<ScreenShareState>>,
    pub media_bridge: Arc<media_bridge::MediaBridge>,
    pub process_monitor: Arc<ProcessMonitorState>,
    pub tray_state: Arc<TrayState>,
    pub settings: Mutex<DesktopSettings>,
    pub registered_shortcuts: Mutex<HashMap<String, String>>,
    pub is_quitting: AtomicBool,
    pub pending_turnstile_token: std::sync::Mutex<Option<String>>,
    pub turnstile_return_url: std::sync::Mutex<Option<String>>,
    pub pending_desktop_auth_code: std::sync::Mutex<Option<String>>,
}

fn settings_file_path(app: &AppHandle) -> Option<PathBuf> {
    app.path()
        .app_data_dir()
        .ok()
        .map(|dir| dir.join("settings.json"))
}

fn load_settings_from_path(path: &std::path::Path) -> DesktopSettings {
    if let Ok(raw) = std::fs::read_to_string(path) {
        if let Ok(parsed) = serde_json::from_str::<DesktopSettings>(&raw) {
            return parsed;
        }
    }
    DesktopSettings::default()
}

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
    Some(base.join("xyz.safiroko.zerovc").join("settings.json"))
}

pub fn load_settings(app: &AppHandle) -> DesktopSettings {
    let Some(path) = settings_file_path(app) else {
        return DesktopSettings::default();
    };
    load_settings_from_path(&path)
}

pub fn save_settings(app: &AppHandle, settings: &DesktopSettings) {
    let Some(path) = settings_file_path(app) else {
        return;
    };
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Ok(json) = serde_json::to_string_pretty(settings) {
        let _ = std::fs::write(path, json);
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

pub fn is_in_voice_call(state: &AppState) -> bool {
    let tray_active = state
        .tray_state
        .current_voice_state
        .try_lock()
        .map(|s| *s != tray::TrayVoiceState::Idle)
        .unwrap_or(true);
    tray_active || state.media_bridge.is_connected_try()
}

fn handle_deep_link_url(app: &AppHandle, raw_url: &str) {
    if raw_url.starts_with("zerovc://auth") {
        if let Ok(parsed) = Url::parse(raw_url) {
            if let Some(code) = parsed
                .query_pairs()
                .find(|(k, _)| k == "code")
                .map(|(_, v)| v.into_owned())
                .filter(|c| !c.trim().is_empty())
            {
                if let Some(state) = app.try_state::<AppState>() {
                    if let Ok(mut guard) = state.pending_desktop_auth_code.lock() {
                        *guard = Some(code.clone());
                    }
                }
                let _ = app.emit("desktop-auth-code", code);
                tray::restore_and_focus_main(app);
            }
        }
        return;
    }
    let Some(target_path) = extract_valid_deep_link_path(raw_url) else {
        return;
    };
    let base = if cfg!(debug_assertions) {
        "http://localhost:5173"
    } else {
        REMOTE_SERVER_URL
    };
    let dest = format!("{base}{target_path}");
    if let Some(win) = app.get_webview_window("main") {
        set_webview_memory_low(&win, false);
        let _ = win.unminimize();
        let _ = win.show();
        let _ = win.set_focus();
        if let Ok(parsed) = Url::parse(&dest) {
            let _ = win.navigate(parsed);
        }
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    #[cfg(target_os = "linux")]
    if let Some(settings_path) = linux_preinit_settings_path() {
        if !load_settings_from_path(&settings_path).hardware_acceleration {
            std::env::set_var("WEBKIT_DISABLE_COMPOSITING_MODE", "1");
        }
    }

    let nav_guard = tauri::plugin::Builder::<tauri::Wry, ()>::new("nav-guard")
        .on_navigation(|webview, url| {
            if url.scheme() == "https"
                && url.host_str() == Some("zerovc.safiroko.xyz")
                && (url.path() == "/__turnstile_done" || url.path() == "/__turnstile_cancel")
            {
                let token = if url.path() == "/__turnstile_done" {
                    url.query_pairs()
                        .find(|(k, _)| k == "token")
                        .map(|(_, v)| v.into_owned())
                        .filter(|t| !t.trim().is_empty())
                } else {
                    None
                };
                if let Some(state) = webview.app_handle().try_state::<AppState>() {
                    if let Some(tok) = token {
                        if let Ok(mut guard) = state.pending_turnstile_token.lock() {
                            *guard = Some(tok);
                        }
                    }
                    let fallback = if cfg!(debug_assertions) {
                        "http://localhost:5173/"
                    } else if cfg!(target_os = "windows") {
                        "http://tauri.localhost/"
                    } else {
                        "tauri://localhost/"
                    };
                    let ret_str = state
                        .turnstile_return_url
                        .lock()
                        .ok()
                        .and_then(|mut g| g.take())
                        .unwrap_or_else(|| fallback.to_string());
                    if let Ok(ret_url) = Url::parse(&ret_str) {
                        let wv = webview.clone();
                        std::thread::spawn(move || {
                            let _ = wv.navigate(ret_url);
                        });
                    }
                }
                return false;
            }
            let s = url.as_str();
            let is_turnstile =
                url.scheme() == "https" && url.host_str() == Some("challenges.cloudflare.com");
            if s == "about:blank" || is_allowed_origin(s) || is_turnstile {
                return true;
            }
            if matches!(url.scheme(), "http" | "https") {
                let _ = open_url_with_os(s);
            }
            false
        })
        .build();

    let screenshare_state = Arc::new(Mutex::new(ScreenShareState::default()));
    let media_bridge = Arc::new(media_bridge::MediaBridge::new(Arc::clone(
        &screenshare_state,
    )));

    let app_state = AppState {
        auth_vault: AuthVault::new(),
        audio_state: Arc::new(Mutex::new(AudioCaptureState::default())),
        screenshare_state,
        media_bridge,
        process_monitor: Arc::new(ProcessMonitorState::default()),
        tray_state: Arc::new(TrayState::default()),
        settings: Mutex::new(DesktopSettings::default()),
        registered_shortcuts: Mutex::new(HashMap::new()),
        is_quitting: AtomicBool::new(false),
        pending_turnstile_token: std::sync::Mutex::new(None),
        turnstile_return_url: std::sync::Mutex::new(None),
        pending_desktop_auth_code: std::sync::Mutex::new(None),
    };

    tauri::Builder::default()
        .manage(app_state)
        .plugin(nav_guard)
        .plugin(tauri_plugin_single_instance::init(|app, args, _cwd| {
            if let Some(win) = app.get_webview_window("main") {
                set_webview_memory_low(&win, false);
                let _ = win.unminimize();
                let _ = win.show();
                let _ = win.set_focus();
            }
            if let Some(url_arg) = args
                .iter()
                .find(|a| a.starts_with("zerovc://") || a.starts_with(REMOTE_SERVER_URL))
            {
                handle_deep_link_url(app, url_arg);
            }
        }))
        .plugin(tauri_plugin_deep_link::init())
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_autostart::init(
            MacosLauncher::LaunchAgent,
            Some(vec!["--autostart"]),
        ))
        .plugin(
            tauri_plugin_global_shortcut::Builder::new()
                .with_handler(|app, shortcut, event| {
                    if event.state == ShortcutState::Pressed {
                        let shortcut_str = shortcut.to_string();
                        if let Some(state) = app.try_state::<AppState>() {
                            if let Ok(map) = state.registered_shortcuts.try_lock() {
                                if let Some(action) = map.get(&shortcut_str) {
                                    let _ = app.emit("global-shortcut-triggered", action.clone());
                                }
                            }
                        }
                    }
                })
                .build(),
        )
        .plugin(tauri_plugin_updater::Builder::new().build())
        .setup(|app| {
            let handle = app.handle().clone();

            // Load persisted settings
            let loaded_settings = load_settings(&handle);
            let hw_accel_enabled = loaded_settings.hardware_acceleration;
            if let Some(state) = handle.try_state::<AppState>() {
                if let Ok(mut guard) = state.settings.try_lock() {
                    *guard = loaded_settings;
                }
                let vault = state.auth_vault.clone();
                if let Ok(app_data_dir) = handle.path().app_data_dir() {
                    tauri::async_runtime::block_on(vault.init_storage(app_data_dir));
                }
                if let Err(e) = tauri::async_runtime::block_on(
                    vault.start_proxy_with_default(Some(REMOTE_SERVER_URL.to_string())),
                ) {
                    eprintln!("[AuthVault] Failed to start loopback auth proxy: {e}");
                }

                process_monitor::start_background_monitor(
                    handle.clone(),
                    Arc::clone(&state.process_monitor),
                );
            }

            if let Err(e) = tray::create_tray(&handle) {
                eprintln!("[Tray] Failed to create system tray: {e}");
            }

            let dl_handle = handle.clone();
            app.deep_link().on_open_url(move |event| {
                for url in event.urls() {
                    handle_deep_link_url(&dl_handle, url.as_str());
                }
            });

            #[cfg(target_os = "linux")]
            if let Some(win) = handle.get_webview_window("main") {
                let _ = win.with_webview(move |platform_webview| {
                    use webkit2gtk::glib::ObjectExt;
                    use webkit2gtk::{
                        DeviceInfoPermissionRequest, HardwareAccelerationPolicy,
                        PermissionRequestExt, SettingsExt, UserMediaPermissionRequest, WebViewExt,
                    };
                    let wv = platform_webview.inner();
                    if let Some(settings) = wv.settings() {
                        let was_webrtc = settings.enables_webrtc();
                        settings.set_enable_webrtc(true);
                        settings.set_enable_media_stream(true);
                        settings.set_enable_webaudio(true);
                        settings.set_enable_smooth_scrolling(true);
                        if hw_accel_enabled {
                            settings.set_hardware_acceleration_policy(
                                HardwareAccelerationPolicy::Always,
                            );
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

            Ok(())
        })
        .on_window_event(|window, event| {
            if window.label() == "main" {
                if let WindowEvent::CloseRequested { api, .. } = event {
                    if let Some(state) = window.app_handle().try_state::<AppState>() {
                        let is_quitting = state.is_quitting.load(Ordering::SeqCst);
                        let minimize_to_tray = state
                            .settings
                            .try_lock()
                            .map(|s| s.minimize_to_tray)
                            .unwrap_or(true);
                        if !is_quitting && minimize_to_tray {
                            api.prevent_close();
                            let _ = window.hide();
                            if !is_in_voice_call(&state) {
                                if let Some(wv) = window.app_handle().get_webview_window("main") {
                                    set_webview_memory_low(&wv, true);
                                }
                            }
                        }
                    }
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            commands::set_auth_token,
            commands::get_proxy_url,
            commands::get_screen_sources,
            commands::is_process_running,
            commands::window_minimize,
            commands::window_maximize,
            commands::window_close,
            commands::window_is_maximized,
            commands::window_set_fullscreen,
            commands::window_is_fullscreen,
            commands::is_cursor_in_window,
            updater::check_for_updates,
            updater::start_download_update,
            updater::quit_and_install,
            updater::restart_to_update,
            updater::apply_titlebar_update,
            commands::open_external,
            commands::reload_app,
            commands::relaunch_app,
            commands::register_global_shortcut,
            commands::unregister_all_shortcuts,
            commands::start_process_audio_capture,
            commands::stop_process_audio_capture,
            commands::list_audio_sinks_cmd,
            commands::set_default_audio_sink_cmd,
            commands::start_native_screenshare,
            commands::stop_native_screenshare,
            commands::set_minimize_to_tray,
            commands::get_minimize_to_tray,
            commands::set_tray_voice_state,
            commands::set_auto_start,
            commands::get_auto_start,
            commands::set_zoom_factor,
            commands::send_native_notification,
            commands::get_gpu_info,
            commands::set_hardware_acceleration,
            commands::get_hardware_acceleration,
            commands::get_current_activity,
            commands::set_custom_streamer_processes,
            commands::get_streamer_software_status,
            commands::set_splash_colors,
            oauth::start_turnstile_verification,
            oauth::consume_turnstile_token,
            oauth::consume_desktop_auth_code,
            oauth::start_desktop_browser_login,
            commands::set_audio_output_device,
            commands::log_frontend_error,
            commands::media_connect,
            commands::media_disconnect,
            commands::media_set_muted,
            commands::media_set_deafened,
            commands::media_set_camera_enabled,
            commands::media_set_user_volume,
            commands::media_set_stream_volume,
            commands::media_set_output_volume,
            commands::media_set_input_volume,
            commands::media_set_stream_subscribed,
            commands::media_update_mic_config,
            commands::media_set_input_device,
            commands::media_set_output_device,
            commands::media_set_video_device,
            commands::media_list_devices,
            commands::media_set_e2ee_key,
            commands::media_ratchet_e2ee_key,
            commands::media_get_diagnostic_stats,
        ])
        .build(tauri::generate_context!())
        .expect("error while building ZeroVC Tauri application")
        .run(|app_handle, event| {
            if let tauri::RunEvent::Exit = event {
                if let Some(state) = app_handle.try_state::<AppState>() {
                    state.is_quitting.store(true, Ordering::SeqCst);
                    tauri::async_runtime::block_on(async {
                        {
                            let mut ss = state.screenshare_state.lock().await;
                            ss.stop_immediate().await;
                        }
                        {
                            let mut aud = state.audio_state.lock().await;
                            aud.stop();
                        }
                        state.media_bridge.disconnect().await;
                    });
                }
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_load_settings_from_path_parses_hardware_acceleration_and_defaults() {
        let dir =
            std::env::temp_dir().join(format!("zerovc-settings-test-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("settings.json");

        std::fs::write(&path, r#"{"hardwareAcceleration":false}"#).unwrap();
        let parsed = load_settings_from_path(&path);
        assert!(!parsed.hardware_acceleration);
        assert!(parsed.minimize_to_tray);

        std::fs::write(&path, "invalid json").unwrap();
        assert!(load_settings_from_path(&path).hardware_acceleration);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
