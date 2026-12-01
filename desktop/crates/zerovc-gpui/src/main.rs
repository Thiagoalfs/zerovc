#![cfg_attr(all(not(debug_assertions), target_os = "windows"), windows_subsystem = "windows")]

mod bridge;
mod theme;
mod views;

use std::sync::Arc;

use gpui::{
    px, size, App, AppContext, Application, TitlebarOptions, WindowBounds, WindowDecorations,
    WindowOptions,
};
use zerovc_core::state::CoreEngine;
use zerovc_core::storage::{default_app_data_dir, APP_IDENTIFIER};
use zerovc_core::updater;
use zerovc_media::{start_background_monitor, MediaBridge, ProcessMonitorState};

fn main() {
    let rt = tokio::runtime::Runtime::new().expect("Failed to create Tokio runtime");
    let rt_handle = rt.handle().clone();

    let app_data_dir = default_app_data_dir();
    let core = Arc::new(
        rt.block_on(CoreEngine::new(app_data_dir.clone(), None))
            .expect("Failed to initialize CoreEngine"),
    );

    let migrated_path = app_data_dir.join("migrated_settings.json");
    if migrated_path.is_file() {
        if let Err(err) = core.store().import_migrated_settings(&migrated_path) {
            tracing::warn!("Failed to import migrated_settings.json: {err}");
        }
    }

    let media = Arc::new(MediaBridge::new());
    {
        let _rt_guard = rt.enter();
        let monitor_state = Arc::new(ProcessMonitorState::default());
        start_background_monitor(media.event_sender(), monitor_state);
    }

    let core_for_hydrate = Arc::clone(&core);
    rt_handle.spawn(async move {
        if core_for_hydrate.vault().has_token().await {
            if let Err(err) = core_for_hydrate.hydrate().await {
                tracing::warn!("Failed to restore session on startup: {err}");
            }
        }
    });

    let update_task =
        rt_handle.spawn(async { updater::check_for_update(env!("CARGO_PKG_VERSION")).await });

    Application::new().run(move |cx: &mut App| {
        let bridge = cx.new(|cx| {
            bridge::AppBridge::new(
                Arc::clone(&core),
                Arc::clone(&media),
                rt_handle.clone(),
                cx,
            )
        });

        let bridge_for_update = bridge.clone();
        cx.spawn(async move |cx| {
            match update_task.await {
                Ok(Ok(Some(update))) => {
                    let _ = bridge_for_update.update(cx, |b, cx| {
                        b.update_available = Some(update.version);
                        cx.notify();
                    });
                }
                Ok(Ok(None)) => {}
                Ok(Err(err)) => {
                    tracing::warn!("Update check failed: {err}");
                }
                Err(err) => {
                    tracing::warn!("Update check task failed: {err}");
                }
            }
        })
        .detach();

        let bounds = WindowBounds::centered(size(px(1280.0), px(800.0)), cx);
        let options = WindowOptions {
            window_bounds: Some(bounds),
            titlebar: Some(TitlebarOptions {
                title: Some("ZeroVC".into()),
                appears_transparent: true,
                traffic_light_position: None,
            }),
            window_min_size: Some(size(px(940.0), px(560.0))),
            window_decorations: Some(WindowDecorations::Client),
            app_id: Some(APP_IDENTIFIER.to_string()),
            ..Default::default()
        };

        cx.open_window(options, |_, cx| {
            cx.new(|cx| views::shell::MainShell::new(bridge.clone(), cx))
        })
        .expect("Failed to open ZeroVC main window");

        cx.activate(true);
    });
}
