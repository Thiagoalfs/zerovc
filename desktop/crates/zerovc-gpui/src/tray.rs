use std::sync::{Arc, Mutex};
use tokio::sync::mpsc;

const TRAY_ID: &str = "zerovc-tray";
const TRAY_TITLE: &str = "ZeroVC";
const EMBEDDED_TRAY_PNG: &[u8] = include_bytes!("../assets/tray-icon.png");
const CIRCLE_ICON_SIZE: u32 = 32;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayVoiceState {
    Idle,
    InCall,
    Speaking,
    Muted,
    Deafened,
}

impl TrayVoiceState {
    #[allow(dead_code)]
    pub fn from_str(s: &str) -> Option<Self> {
        match s {
            "idle" => Some(Self::Idle),
            "in-call" => Some(Self::InCall),
            "speaking" => Some(Self::Speaking),
            "muted" => Some(Self::Muted),
            "deafened" => Some(Self::Deafened),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayCommand {
    Open,
    CheckUpdates,
    Quit,
}

#[derive(Clone, Copy)]
enum CircleOverlay {
    None,
    Muted,
    Deafened,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct RgbaIconData {
    width: u32,
    height: u32,
    rgba: Vec<u8>,
}

fn dist_segment(px: f32, py: f32, x1: f32, y1: f32, x2: f32, y2: f32) -> f32 {
    let dx = x2 - x1;
    let dy = y2 - y1;
    let len2 = dx * dx + dy * dy;
    let t = if len2 == 0.0 {
        0.0
    } else {
        (((px - x1) * dx + (py - y1) * dy) / len2).clamp(0.0, 1.0)
    };
    (px - (x1 + t * dx)).hypot(py - (y1 + t * dy))
}

fn create_circle_rgba(r: u8, g: u8, b: u8, overlay: CircleOverlay) -> RgbaIconData {
    let size: u32 = CIRCLE_ICON_SIZE;
    let cx = (size as f32 - 1.0) / 2.0;
    let bg_radius = match overlay {
        CircleOverlay::None => size as f32 * 0.36,
        _ => size as f32 * 0.44,
    };

    let mut rgba = vec![0u8; (size * size * 4) as usize];
    for y in 0..size {
        for x in 0..size {
            let fx = x as f32;
            let fy = y as f32;
            let bg_alpha = (bg_radius + 0.5 - (fx - cx).hypot(fy - cx)).clamp(0.0, 1.0);
            if bg_alpha <= 0.0 {
                continue;
            }

            let glyph = match overlay {
                CircleOverlay::None => 0.0,
                CircleOverlay::Muted => {
                    let d_mic = dist_segment(fx, fy, cx, 9.5, cx, 15.5) - 2.4;
                    let d_stem = dist_segment(fx, fy, cx, 19.5, cx, 23.0) - 1.1;
                    let d_base = dist_segment(fx, fy, cx - 3.2, 23.0, cx + 3.2, 23.0) - 1.1;
                    let d_arc = ((fx - cx).hypot(fy - 15.5) - 4.6).abs() - 1.1;
                    let d_u = if fy >= 15.5 { d_arc } else { 10.0 };
                    let d_slash = dist_segment(fx, fy, 8.5, 8.5, 23.5, 23.5) - 1.4;
                    let d = d_mic.min(d_stem).min(d_base).min(d_u).min(d_slash);
                    (0.5 - d).clamp(0.0, 1.0)
                }
                CircleOverlay::Deafened => {
                    let d_band = ((fx - cx).hypot(fy - 15.5) - 6.6).abs() - 1.3;
                    let d_band_arc = if fy <= 16.5 { d_band } else { 10.0 };
                    let d_left = dist_segment(fx, fy, 9.0, 15.5, 9.0, 21.0) - 2.1;
                    let d_right = dist_segment(fx, fy, 22.0, 15.5, 22.0, 21.0) - 2.1;
                    let d_slash = dist_segment(fx, fy, 8.5, 8.5, 23.5, 23.5) - 1.4;
                    let d = d_band_arc.min(d_left).min(d_right).min(d_slash);
                    (0.5 - d).clamp(0.0, 1.0)
                }
            };

            let pr = (r as f32 + (255.0 - r as f32) * glyph).round() as u8;
            let pg = (g as f32 + (255.0 - g as f32) * glyph).round() as u8;
            let pb = (b as f32 + (255.0 - b as f32) * glyph).round() as u8;
            let pa = (bg_alpha * 255.0).round() as u8;

            let idx = ((y * size + x) * 4) as usize;
            rgba[idx] = pr;
            rgba[idx + 1] = pg;
            rgba[idx + 2] = pb;
            rgba[idx + 3] = pa;
        }
    }

    RgbaIconData {
        width: size,
        height: size,
        rgba,
    }
}

fn default_idle_rgba() -> Result<RgbaIconData, String> {
    let img = image::load_from_memory(EMBEDDED_TRAY_PNG)
        .map_err(|e| format!("Failed to decode embedded tray icon: {e}"))?;
    let rgba_img = img.into_rgba8();
    let (width, height) = rgba_img.dimensions();
    Ok(RgbaIconData {
        width,
        height,
        rgba: rgba_img.into_raw(),
    })
}

fn icon_for_voice_state(state: TrayVoiceState) -> Result<RgbaIconData, String> {
    match state {
        TrayVoiceState::Idle => default_idle_rgba(),
        TrayVoiceState::InCall => Ok(create_circle_rgba(128, 132, 142, CircleOverlay::None)),
        TrayVoiceState::Speaking => Ok(create_circle_rgba(35, 165, 90, CircleOverlay::None)),
        TrayVoiceState::Muted => Ok(create_circle_rgba(242, 63, 67, CircleOverlay::Muted)),
        TrayVoiceState::Deafened => Ok(create_circle_rgba(242, 63, 67, CircleOverlay::Deafened)),
    }
}

#[allow(dead_code)]
fn rgba_to_argb32(rgba: &[u8]) -> Vec<u8> {
    let mut argb = Vec::with_capacity(rgba.len());
    for chunk in rgba.chunks_exact(4) {
        argb.push(chunk[3]); // A
        argb.push(chunk[0]); // R
        argb.push(chunk[1]); // G
        argb.push(chunk[2]); // B
    }
    argb
}

#[cfg(target_os = "linux")]
mod platform {
    use super::*;
    use ksni::menu::StandardItem;
    use ksni::{MenuItem, Tray, TrayMethods};

    struct ZeroVcTray {
        cmd_tx: mpsc::UnboundedSender<TrayCommand>,
        icon: ksni::Icon,
    }

    impl ZeroVcTray {
        fn build_icon(state: TrayVoiceState) -> Option<ksni::Icon> {
            let rgba = icon_for_voice_state(state).ok()?;
            Some(ksni::Icon {
                width: rgba.width as i32,
                height: rgba.height as i32,
                data: rgba_to_argb32(&rgba.rgba),
            })
        }
    }

    impl Tray for ZeroVcTray {
        fn id(&self) -> String {
            TRAY_ID.to_string()
        }

        fn title(&self) -> String {
            TRAY_TITLE.to_string()
        }

        fn icon_pixmap(&self) -> Vec<ksni::Icon> {
            vec![self.icon.clone()]
        }

        fn activate(&mut self, _x: i32, _y: i32) {
            let _ = self.cmd_tx.send(TrayCommand::Open);
        }

        fn menu(&self) -> Vec<MenuItem<Self>> {
            vec![
                StandardItem {
                    label: "Abrir ZeroVC".to_string(),
                    activate: Box::new(|this: &mut Self| {
                        let _ = this.cmd_tx.send(TrayCommand::Open);
                    }),
                    ..Default::default()
                }
                .into(),
                StandardItem {
                    label: "Verificar atualizações".to_string(),
                    activate: Box::new(|this: &mut Self| {
                        let _ = this.cmd_tx.send(TrayCommand::CheckUpdates);
                    }),
                    ..Default::default()
                }
                .into(),
                MenuItem::Separator,
                StandardItem {
                    label: "Sair do ZeroVC".to_string(),
                    activate: Box::new(|this: &mut Self| {
                        let _ = this.cmd_tx.send(TrayCommand::Quit);
                    }),
                    ..Default::default()
                }
                .into(),
            ]
        }
    }

    #[derive(Clone)]
    pub(super) struct PlatformTray {
        update_tx: mpsc::UnboundedSender<TrayVoiceState>,
    }

    impl PlatformTray {
        pub(super) fn start(
            cmd_tx: mpsc::UnboundedSender<TrayCommand>,
        ) -> Result<Self, String> {
            let initial_icon = ZeroVcTray::build_icon(TrayVoiceState::Idle)
                .ok_or_else(|| "Failed to build initial idle tray icon".to_string())?;

            let (init_tx, init_rx) = std::sync::mpsc::sync_channel::<Result<(), String>>(1);
            let (update_tx, mut update_rx) = mpsc::unbounded_channel::<TrayVoiceState>();

            std::thread::Builder::new()
                .name("zerovc-tray".to_string())
                .spawn(move || {
                    let rt = match tokio::runtime::Builder::new_current_thread()
                        .enable_all()
                        .build()
                    {
                        Ok(rt) => rt,
                        Err(e) => {
                            let _ = init_tx.send(Err(format!("Failed to create tray runtime: {e}")));
                            return;
                        }
                    };

                    rt.block_on(async move {
                        let tray = ZeroVcTray {
                            cmd_tx,
                            icon: initial_icon,
                        };
                        let handle = match tray.spawn().await {
                            Ok(handle) => {
                                let _ = init_tx.send(Ok(()));
                                handle
                            }
                            Err(e) => {
                                let _ = init_tx.send(Err(format!("Failed to spawn SNI tray: {e}")));
                                return;
                            }
                        };

                        while let Some(next_state) = update_rx.recv().await {
                            if let Some(next_icon) = ZeroVcTray::build_icon(next_state) {
                                let _ = handle
                                    .update(|tray| {
                                        tray.icon = next_icon;
                                    })
                                    .await;
                            }
                        }
                    });
                })
                .map_err(|e| format!("Failed to spawn tray thread: {e}"))?;

            init_rx
                .recv()
                .map_err(|e| format!("Tray initialization channel closed: {e}"))??;

            Ok(Self { update_tx })
        }

        pub(super) fn set_voice_state(&self, state: TrayVoiceState) {
            let _ = self.update_tx.send(state);
        }
    }
}

#[cfg(not(target_os = "linux"))]
mod platform {
    use super::*;
    use std::cell::RefCell;
    use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
    use tray_icon::{
        Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent,
    };

    const MENU_OPEN_ID: &str = "open";
    const MENU_CHECK_UPDATES_ID: &str = "check-updates";
    const MENU_QUIT_ID: &str = "quit";

    thread_local! {
        static TRAY_ICON: RefCell<Option<TrayIcon>> = const { RefCell::new(None) };
    }

    fn build_tray_icon_image(state: TrayVoiceState) -> Result<Icon, String> {
        let data = icon_for_voice_state(state)?;
        Icon::from_rgba(data.rgba, data.width, data.height)
            .map_err(|e| format!("Failed to create tray icon image: {e}"))
    }

    #[derive(Clone)]
    pub(super) struct PlatformTray;

    impl PlatformTray {
        pub(super) fn start(
            cmd_tx: mpsc::UnboundedSender<TrayCommand>,
        ) -> Result<Self, String> {
            let menu = Menu::new();
            let open_item = MenuItem::with_id(MENU_OPEN_ID, "Abrir ZeroVC", true, None);
            let update_item = MenuItem::with_id(
                MENU_CHECK_UPDATES_ID,
                "Verificar atualizações",
                true,
                None,
            );
            let sep = PredefinedMenuItem::separator();
            let quit_item = MenuItem::with_id(MENU_QUIT_ID, "Sair do ZeroVC", true, None);

            menu.append_items(&[&open_item, &update_item, &sep, &quit_item])
                .map_err(|e| format!("Failed to build tray menu: {e}"))?;

            let icon = build_tray_icon_image(TrayVoiceState::Idle)?;

            let menu_tx = cmd_tx.clone();
            MenuEvent::set_event_handler(Some(move |event: tray_icon::menu::MenuEvent| {
                match event.id().as_ref() {
                    MENU_OPEN_ID => {
                        let _ = menu_tx.send(TrayCommand::Open);
                    }
                    MENU_CHECK_UPDATES_ID => {
                        let _ = menu_tx.send(TrayCommand::CheckUpdates);
                    }
                    MENU_QUIT_ID => {
                        let _ = menu_tx.send(TrayCommand::Quit);
                    }
                    _ => {}
                }
            }));

            let icon_tx = cmd_tx;
            TrayIconEvent::set_event_handler(Some(move |event: TrayIconEvent| match event {
                TrayIconEvent::Click {
                    button: MouseButton::Left,
                    button_state: MouseButtonState::Up,
                    ..
                }
                | TrayIconEvent::DoubleClick {
                    button: MouseButton::Left,
                    ..
                } => {
                    let _ = icon_tx.send(TrayCommand::Open);
                }
                _ => {}
            }));

            let tray = TrayIconBuilder::new()
                .with_id(TRAY_ID)
                .with_icon(icon)
                .with_tooltip(TRAY_TITLE)
                .with_menu(Box::new(menu))
                .with_menu_on_left_click(false)
                .build()
                .map_err(|e| format!("Failed to build tray icon: {e}"))?;

            TRAY_ICON.with(|cell| {
                *cell.borrow_mut() = Some(tray);
            });

            Ok(Self)
        }

        pub(super) fn set_voice_state(&self, state: TrayVoiceState) {
            if let Ok(icon) = build_tray_icon_image(state) {
                TRAY_ICON.with(|cell| {
                    if let Some(tray) = cell.borrow().as_ref() {
                        let _ = tray.set_icon(Some(icon));
                    }
                });
            }
        }
    }
}

#[derive(Clone)]
pub struct TrayController {
    inner: Arc<TrayControllerInner>,
}

struct TrayControllerInner {
    current_state: Mutex<TrayVoiceState>,
    platform: platform::PlatformTray,
}

impl TrayController {
    pub fn start() -> Result<(Self, mpsc::UnboundedReceiver<TrayCommand>), String> {
        let (cmd_tx, cmd_rx) = mpsc::unbounded_channel();
        let platform = platform::PlatformTray::start(cmd_tx)?;
        let controller = Self {
            inner: Arc::new(TrayControllerInner {
                current_state: Mutex::new(TrayVoiceState::Idle),
                platform,
            }),
        };
        Ok((controller, cmd_rx))
    }

    pub fn set_voice_state(&self, state: TrayVoiceState) {
        let mut current = match self.inner.current_state.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        };
        if *current == state {
            return;
        }
        *current = state;
        drop(current);
        self.inner.platform.set_voice_state(state);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generates_rgba_for_all_voice_states() {
        let idle = icon_for_voice_state(TrayVoiceState::Idle).expect("idle icon should decode");
        assert!(idle.width > 0 && idle.height > 0);
        assert_eq!(idle.rgba.len(), (idle.width * idle.height * 4) as usize);

        for state in [
            TrayVoiceState::InCall,
            TrayVoiceState::Speaking,
            TrayVoiceState::Muted,
            TrayVoiceState::Deafened,
        ] {
            let icon = icon_for_voice_state(state).expect("circle icon should generate");
            assert_eq!(icon.width, 32);
            assert_eq!(icon.height, 32);
            assert_eq!(icon.rgba.len(), 32 * 32 * 4);
        }

        // Center pixel of InCall / Speaking should match their respective RGBs with full alpha.
        let in_call = icon_for_voice_state(TrayVoiceState::InCall).unwrap();
        let center_idx = ((15 * 32 + 15) * 4) as usize;
        assert_eq!(&in_call.rgba[center_idx..center_idx + 4], &[128, 132, 142, 255]);

        let speaking = icon_for_voice_state(TrayVoiceState::Speaking).unwrap();
        assert_eq!(&speaking.rgba[center_idx..center_idx + 4], &[35, 165, 90, 255]);

        // Muted & Deafened have larger radius (0.44 * 32) and white glyphs over (242, 63, 67).
        let muted = icon_for_voice_state(TrayVoiceState::Muted).unwrap();
        let deafened = icon_for_voice_state(TrayVoiceState::Deafened).unwrap();
        assert_ne!(muted.rgba, deafened.rgba);
        // Corner pixel (0, 0) should be fully transparent.
        assert_eq!(muted.rgba[3], 0);
        assert_eq!(deafened.rgba[3], 0);
    }

    #[test]
    fn converts_rgba_to_argb32_network_byte_order() {
        let rgba = vec![10, 20, 30, 40, 255, 0, 128, 200];
        let argb = rgba_to_argb32(&rgba);
        assert_eq!(argb, vec![40, 10, 20, 30, 200, 255, 0, 128]);
    }
}
