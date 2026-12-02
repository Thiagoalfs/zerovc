use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

use gpui::prelude::FluentBuilder;
use gpui::{
    div, img, px, rgb, rgba, Context, Div, Entity, FocusHandle, Focusable, FontWeight,
    InteractiveElement, IntoElement, KeyDownEvent, MouseButton, ObjectFit, ParentElement,
    PathPromptOptions, Render, SharedString, StatefulInteractiveElement, Styled, StyledImage,
    Subscription, Task, Window,
};
use serde_json::{json, Value};
use tokio::task::AbortHandle;
use zerovc_core::api::UpdateProfileRequest;
use zerovc_core::types::{RegisteredGame, UserSettings, UserStatus};
use zerovc_media::{AudioDeviceInfo, AudioInputConfig, MediaBridge};

use crate::bridge::{ActiveModal, AppBridge};
use crate::theme::{
    avatar_circle, handle_text_input_key_with_clipboard, pill_badge, resolve_media_url,
    status_color, status_label, svg_icon, svg_icon_button, BG_ACTIVE, BG_DARK, BG_DARKER,
    BG_DARKEST, BG_ELEVATED, BG_HOVER, BORDER_SUBTLE, BRAND, BRAND_HOVER, DND_RED,
    SPEAKING_GREEN, STREAMER_PURPLE, TEXT_MUTED, TEXT_PRIMARY, TEXT_SECONDARY,
};

const STREAMER_SETTINGS_KEY: &str = "zerovc_streamer_mode_settings";
const DEVICE_ID_STORAGE_KEY: &str = "zerovc_device_id";
const MAX_BIO_CHARS: usize = 255;
const MAX_PROFILE_IMAGE_BYTES: usize = 10 * 1024 * 1024;

struct KeybindDef {
    id: &'static str,
    storage_key: &'static str,
    title: &'static str,
    description: &'static str,
    default_key: &'static str,
}

const KEYBIND_DEFS: &[KeybindDef] = &[
    KeybindDef {
        id: "ptt_key",
        storage_key: "zerovc_ptt_key",
        title: "Tecla Push-to-Talk (PTT)",
        description: "Mantenha pressionada para falar quando o modo PTT estiver ativo.",
        default_key: "Space",
    },
    KeybindDef {
        id: "toggle_mute",
        storage_key: "zerovc_keybind_mute",
        title: "Mutar / Desmutar Microfone",
        description: "Alterna rapidamente o estado do microfone no canal de voz.",
        default_key: "Control+Shift+M",
    },
    KeybindDef {
        id: "toggle_deafen",
        storage_key: "zerovc_keybind_deafen",
        title: "Silenciar / Ouvir Áudio (Deafen)",
        description: "Silencia simultaneamente todo o áudio recebido e o microfone.",
        default_key: "Control+Shift+D",
    },
    KeybindDef {
        id: "toggle_screenshare",
        storage_key: "zerovc_keybind_screenshare",
        title: "Iniciar / Parar Transmissão de Tela",
        description: "Abre o seletor de tela ou encerra o compartilhamento atual.",
        default_key: "Control+Shift+S",
    },
];

const ACCENT_SWATCHES: &[(&str, &str, u32)] = &[
    ("indigo", "Índigo", 0x5865f2),
    ("purple", "Roxo", 0xa855f7),
    ("emerald", "Esmeralda", 0x10b981),
    ("rose", "Rosa", 0xf43f5e),
    ("cyan", "Ciano", 0x06b6d4),
    ("amber", "Âmbar", 0xf59e0b),
];

#[derive(Debug, Clone)]
struct E2eeDeviceEntry {
    id: String,
    created_at: String,
    revoked_at: Option<String>,
    ed25519_key: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingsTab {
    Account,
    VoiceVideo,
    Appearance,
    Privacy,
    Notifications,
    Keybinds,
    Preferences,
    Sessions,
    StreamerMode,
    RegisteredGames,
}

impl SettingsTab {
    fn all() -> &'static [Self] {
        &[
            Self::Account,
            Self::VoiceVideo,
            Self::Appearance,
            Self::Privacy,
            Self::Notifications,
            Self::Keybinds,
            Self::Preferences,
            Self::Sessions,
            Self::StreamerMode,
            Self::RegisteredGames,
        ]
    }

    fn label(self) -> &'static str {
        match self {
            Self::Account => "Conta & Perfil",
            Self::VoiceVideo => "Voz & Vídeo",
            Self::Appearance => "Aparência & Acessibilidade",
            Self::Privacy => "Privacidade & Segurança",
            Self::Notifications => "Notificações & Sons",
            Self::Keybinds => "Atalhos",
            Self::Preferences => "Preferências",
            Self::Sessions => "Sessões & Dispositivos",
            Self::StreamerMode => "Modo Streamer",
            Self::RegisteredGames => "Jogos Registrados",
        }
    }

    fn short_id(self) -> &'static str {
        match self {
            Self::Account => "account",
            Self::VoiceVideo => "voice",
            Self::Appearance => "appearance",
            Self::Privacy => "privacy",
            Self::Notifications => "notifications",
            Self::Keybinds => "keybinds",
            Self::Preferences => "preferences",
            Self::Sessions => "sessions",
            Self::StreamerMode => "streamer",
            Self::RegisteredGames => "games",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct StreamerModeConfig {
    enabled: bool,
    auto_detect: bool,
    censor_usernames: bool,
    hide_personal_data: bool,
    hide_invite_links: bool,
    disable_sounds: bool,
    disable_notifications: bool,
}

impl StreamerModeConfig {
    fn from_value(v: &Value) -> Self {
        let mut cfg = Self::default();
        if let Some(b) = v.get("enabled").and_then(Value::as_bool) {
            cfg.enabled = b;
        }
        if let Some(b) = v.get("autoDetect").and_then(Value::as_bool) {
            cfg.auto_detect = b;
        }
        if let Some(b) = v.get("censorUsernames").and_then(Value::as_bool) {
            cfg.censor_usernames = b;
        }
        if let Some(b) = v.get("hidePersonalData").and_then(Value::as_bool) {
            cfg.hide_personal_data = b;
        }
        if let Some(b) = v.get("hideInviteLinks").and_then(Value::as_bool) {
            cfg.hide_invite_links = b;
        }
        if let Some(b) = v.get("disableSounds").and_then(Value::as_bool) {
            cfg.disable_sounds = b;
        }
        if let Some(b) = v.get("disableNotifications").and_then(Value::as_bool) {
            cfg.disable_notifications = b;
        }
        cfg
    }

    fn to_value(&self) -> Value {
        json!({
            "enabled": self.enabled,
            "autoDetect": self.auto_detect,
            "censorUsernames": self.censor_usernames,
            "hidePersonalData": self.hide_personal_data,
            "hideInviteLinks": self.hide_invite_links,
            "disableSounds": self.disable_sounds,
            "disableNotifications": self.disable_notifications,
        })
    }
}

impl Default for StreamerModeConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            auto_detect: true,
            censor_usernames: true,
            hide_personal_data: true,
            hide_invite_links: true,
            disable_sounds: true,
            disable_notifications: true,
        }
    }
}

#[derive(Default)]
struct TaskSlot {
    gen: u64,
    task: Option<Task<()>>,
    abort: Option<AbortHandle>,
}

impl TaskSlot {
    fn begin(&mut self, abort: Option<AbortHandle>) -> u64 {
        if let Some(prev) = self.abort.take() {
            prev.abort();
        }
        self.task = None;
        self.abort = abort;
        self.gen = self.gen.wrapping_add(1);
        self.gen
    }

    fn finish(&mut self, gen: u64) -> bool {
        if self.gen == gen {
            self.abort = None;
            true
        } else {
            false
        }
    }

    fn cancel(&mut self) {
        if let Some(prev) = self.abort.take() {
            prev.abort();
        }
        self.task = None;
        self.gen = self.gen.wrapping_add(1);
    }
}

fn guess_image_mime(path: &Path) -> Result<&'static str, String> {
    match path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .as_deref()
    {
        Some("png") => Ok("image/png"),
        Some("jpg") | Some("jpeg") => Ok("image/jpeg"),
        Some("gif") => Ok("image/gif"),
        Some("webp") => Ok("image/webp"),
        _ => Err("Formato inválido. Use uma imagem PNG, JPG, GIF ou WEBP.".to_string()),
    }
}

fn format_keystroke_combo(ev: &KeyDownEvent) -> Option<String> {
    let key = ev.keystroke.key.as_str();
    let lower = key.to_ascii_lowercase();
    if matches!(
        lower.as_str(),
        "control"
            | "shift"
            | "alt"
            | "meta"
            | "super"
            | "platform"
            | "lcontrol"
            | "rcontrol"
            | "lshift"
            | "rshift"
            | "lalt"
            | "ralt"
            | "capslock"
            | "numlock"
            | "scrolllock"
    ) {
        return None;
    }

    let mut parts: Vec<String> = Vec::new();
    let mods = &ev.keystroke.modifiers;
    if mods.control || mods.platform {
        parts.push("Control".to_string());
    }
    if mods.shift {
        parts.push("Shift".to_string());
    }
    if mods.alt {
        parts.push("Alt".to_string());
    }

    let normalized_key = if lower == "space" || key == " " {
        "Space".to_string()
    } else if key.chars().count() == 1 {
        key.to_ascii_uppercase()
    } else {
        let mut chars = key.chars();
        match chars.next() {
            Some(first) => format!("{}{}", first.to_ascii_uppercase(), chars.as_str()),
            None => return None,
        }
    };

    parts.push(normalized_key);
    Some(parts.join("+"))
}

pub struct SettingsModal {
    bridge: Entity<AppBridge>,
    modal_focus: FocusHandle,
    active_tab: SettingsTab,

    // Account profile drafts
    display_name_input: String,
    bio_input: String,
    custom_status_input: String,
    selected_status: UserStatus,
    display_name_focus: FocusHandle,
    bio_focus: FocusHandle,
    custom_status_focus: FocusHandle,
    is_saving_profile: bool,
    is_uploading_image: bool,
    profile_feedback: Option<(bool, String)>,

    // Media devices & local video device choice
    devices: Vec<AudioDeviceInfo>,
    selected_video_device_id: String,

    // Streamer mode local config
    streamer_cfg: StreamerModeConfig,

    // Keybinds
    keybinds: HashMap<&'static str, String>,
    recording_shortcut: Option<&'static str>,
    keybinds_feedback: Option<String>,

    // Sessions & E2EE devices
    current_device_id: Option<String>,
    devices_list: Vec<E2eeDeviceEntry>,
    sessions_loading: bool,
    sessions_loaded: bool,
    sessions_error: Option<String>,
    revoking_device_id: Option<String>,

    // General save status & in-flight task tracking
    settings_error: Option<String>,
    devices_slot: TaskSlot,
    persist_slot: TaskSlot,
    profile_slot: TaskSlot,
    upload_slot: TaskSlot,
    privacy_slot: TaskSlot,
    streamer_slot: TaskSlot,
    games_slot: TaskSlot,
    keybinds_slot: TaskSlot,
    sessions_slot: TaskSlot,
    revoke_slot: TaskSlot,
    device_select_slots: [TaskSlot; 3],
    _sub: Subscription,
}

impl Drop for SettingsModal {
    fn drop(&mut self) {
        self.devices_slot.cancel();
        self.upload_slot.cancel();
        self.sessions_slot.cancel();
        self.revoke_slot.cancel();
    }
}

impl Focusable for SettingsModal {
    fn focus_handle(&self, _cx: &gpui::App) -> FocusHandle {
        self.modal_focus.clone()
    }
}

impl SettingsModal {
    pub fn new(bridge: Entity<AppBridge>, cx: &mut Context<Self>) -> Self {
        let (user_opt, core) = {
            let b = bridge.read(cx);
            (b.snapshot.current_user.clone(), Arc::clone(&b.core))
        };

        let display_name_input = user_opt
            .as_ref()
            .and_then(|u| u.display_name.clone())
            .unwrap_or_default();
        let bio_input = user_opt
            .as_ref()
            .and_then(|u| u.bio.clone())
            .unwrap_or_default();
        let custom_status_input = user_opt
            .as_ref()
            .and_then(|u| u.custom_status.clone())
            .unwrap_or_default();
        let selected_status = user_opt
            .as_ref()
            .map(|u| u.status)
            .unwrap_or(UserStatus::Online);

        let streamer_cfg = core
            .store()
            .get_setting(STREAMER_SETTINGS_KEY)
            .ok()
            .flatten()
            .map(|v| StreamerModeConfig::from_value(&v))
            .unwrap_or_default();

        let mut keybinds = HashMap::new();
        for def in KEYBIND_DEFS {
            let val = core
                .store()
                .get_setting(def.storage_key)
                .ok()
                .flatten()
                .and_then(|v| v.as_str().map(str::to_string))
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| def.default_key.to_string());
            keybinds.insert(def.id, val);
        }

        let current_device_id = core
            .store()
            .get_setting(DEVICE_ID_STORAGE_KEY)
            .ok()
            .flatten()
            .and_then(|v| v.as_str().map(str::to_string))
            .filter(|s| !s.trim().is_empty());

        let sub = cx.observe(&bridge, |_, _, cx| cx.notify());

        let mut modal = Self {
            bridge,
            modal_focus: cx.focus_handle(),
            active_tab: SettingsTab::Account,
            display_name_input,
            bio_input,
            custom_status_input,
            selected_status,
            display_name_focus: cx.focus_handle(),
            bio_focus: cx.focus_handle(),
            custom_status_focus: cx.focus_handle(),
            is_saving_profile: false,
            is_uploading_image: false,
            profile_feedback: None,
            devices: Vec::new(),
            selected_video_device_id: String::new(),
            streamer_cfg,
            keybinds,
            recording_shortcut: None,
            keybinds_feedback: None,
            current_device_id,
            devices_list: Vec::new(),
            sessions_loading: false,
            sessions_loaded: false,
            sessions_error: None,
            revoking_device_id: None,
            settings_error: None,
            devices_slot: TaskSlot::default(),
            persist_slot: TaskSlot::default(),
            profile_slot: TaskSlot::default(),
            upload_slot: TaskSlot::default(),
            privacy_slot: TaskSlot::default(),
            streamer_slot: TaskSlot::default(),
            games_slot: TaskSlot::default(),
            keybinds_slot: TaskSlot::default(),
            sessions_slot: TaskSlot::default(),
            revoke_slot: TaskSlot::default(),
            device_select_slots: Default::default(),
            _sub: sub,
        };
        modal.refresh_devices(cx);
        modal
    }

    fn refresh_devices(&mut self, cx: &mut Context<Self>) {
        let rt = self.bridge.read(cx).rt.clone();
        let task = rt.spawn(async move {
            tokio::task::spawn_blocking(MediaBridge::list_devices)
                .await
                .unwrap_or_default()
        });
        let gen = self.devices_slot.begin(Some(task.abort_handle()));
        self.devices_slot.task = Some(cx.spawn(async move |this, cx| {
            if let Ok(devices) = task.await {
                let _ = this.update(cx, |modal, cx| {
                    if modal.devices_slot.finish(gen) {
                        modal.devices = devices;
                        cx.notify();
                    }
                });
            }
        }));
    }

    fn current_settings(&self, cx: &Context<Self>) -> UserSettings {
        self.bridge.read(cx).snapshot.settings.clone()
    }

    fn persist_settings(&mut self, next: UserSettings, sync_audio: bool, cx: &mut Context<Self>) {
        self.settings_error = None;

        let (core, media, rt) = {
            let b = self.bridge.read(cx);
            (Arc::clone(&b.core), Arc::clone(&b.media), b.rt.clone())
        };

        // Optimistically reflect in bridge snapshot for snappy UI feedback
        self.bridge.update(cx, |b, cx| {
            b.snapshot.settings = next.clone();
            cx.notify();
        });

        let task = rt.spawn(async move {
            core.update_settings(next.clone()).await?;
            if sync_audio {
                let cfg = AudioInputConfig {
                    mode: next.audio_processing_mode.clone(),
                    rnnoise_level: next.rnnoise_level.clone(),
                    vad_auto_sensitivity: next.vad_auto_sensitivity,
                    vad_sensitivity: next.vad_sensitivity,
                    vad_hangover: next.vad_hangover as u64,
                    echo_cancellation: next.echo_cancellation,
                    noise_suppression: next.noise_suppression,
                    auto_gain_control: next.auto_gain_control,
                    volume: next.input_volume as f32,
                };
                media.update_mic_config(cfg).await;
                media.set_input_volume(next.input_volume as f32).await;
                media.set_output_volume(next.output_volume as f32).await;
            }
            Ok::<(), String>(())
        });

        let gen = self.persist_slot.begin(Some(task.abort_handle()));
        self.persist_slot.task = Some(cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |modal, cx| {
                if !modal.persist_slot.finish(gen) {
                    return;
                }
                if let Ok(Err(err)) = res {
                    modal.settings_error = Some(err);
                    cx.notify();
                }
            });
        }));
    }

    fn save_profile(&mut self, cx: &mut Context<Self>) {
        if self.is_saving_profile {
            return;
        }
        self.is_saving_profile = true;
        self.profile_feedback = None;
        cx.notify();

        let (core, rt) = {
            let b = self.bridge.read(cx);
            (Arc::clone(&b.core), b.rt.clone())
        };

        let req = UpdateProfileRequest {
            display_name: Some(self.display_name_input.trim().to_string()),
            bio: Some(self.bio_input.trim().to_string()),
            custom_status: Some(self.custom_status_input.trim().to_string()),
            status: Some(self.selected_status),
            ..Default::default()
        };

        let task = rt.spawn(async move {
            core.api()
                .update_profile(&req)
                .await
                .map_err(|e| e.to_string())?;
            let _ = core.hydrate().await;
            Ok::<(), String>(())
        });

        let gen = self.profile_slot.begin(Some(task.abort_handle()));
        self.profile_slot.task = Some(cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |modal, cx| {
                if !modal.profile_slot.finish(gen) {
                    return;
                }
                modal.is_saving_profile = false;
                match res {
                    Ok(Ok(())) => {
                        modal.profile_feedback =
                            Some((true, "Perfil atualizado com sucesso.".to_string()));
                        modal.bridge.update(cx, |b, cx| b.refresh_snapshot(cx));
                    }
                    Ok(Err(err)) => {
                        modal.profile_feedback = Some((false, err));
                    }
                    Err(err) => {
                        modal.profile_feedback = Some((false, err.to_string()));
                    }
                }
                cx.notify();
            });
        }));
    }

    fn pick_and_upload_profile_image(&mut self, is_banner: bool, cx: &mut Context<Self>) {
        if self.is_uploading_image {
            return;
        }
        self.profile_feedback = None;
        let prompt = if is_banner {
            "Selecionar banner do perfil"
        } else {
            "Selecionar avatar do perfil"
        };
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(prompt.into()),
        });

        let (core, rt) = {
            let b = self.bridge.read(cx);
            (Arc::clone(&b.core), b.rt.clone())
        };

        let task = rt.spawn(async move {
            let paths = rx
                .await
                .map_err(|_| "Seleção de arquivo cancelada.".to_string())?
                .map_err(|e| format!("Falha ao abrir seletor de arquivos: {e}"))?;
            let Some(path) = paths.and_then(|v| v.into_iter().next()) else {
                return Ok::<bool, String>(false);
            };
            let mime = guess_image_mime(&path)?;
            let filename = path
                .file_name()
                .and_then(|n| n.to_str())
                .filter(|s| !s.is_empty())
                .unwrap_or("image.png")
                .to_string();
            let bytes = tokio::task::spawn_blocking(move || std::fs::read(&path))
                .await
                .map_err(|e| format!("Erro ao ler arquivo: {e}"))?
                .map_err(|e| format!("Não foi possível ler a imagem: {e}"))?;

            if bytes.is_empty() {
                return Err("O arquivo selecionado está vazio.".to_string());
            }
            if bytes.len() > MAX_PROFILE_IMAGE_BYTES {
                return Err("A imagem excede o limite de 10 MB.".to_string());
            }

            let uploaded = if is_banner {
                core.api().upload_banner(bytes, &filename, mime).await
            } else {
                core.api().upload_avatar(bytes, &filename, mime).await
            }
            .map_err(|e| format!("Falha no upload: {e}"))?;

            let req = if is_banner {
                UpdateProfileRequest {
                    banner_url: Some(uploaded.url),
                    ..Default::default()
                }
            } else {
                UpdateProfileRequest {
                    avatar_url: Some(uploaded.url),
                    ..Default::default()
                }
            };
            core.api()
                .update_profile(&req)
                .await
                .map_err(|e| format!("Falha ao atualizar perfil: {e}"))?;
            let _ = core.hydrate().await;
            Ok(true)
        });

        self.is_uploading_image = true;
        cx.notify();

        let gen = self.upload_slot.begin(Some(task.abort_handle()));
        self.upload_slot.task = Some(cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |modal, cx| {
                if !modal.upload_slot.finish(gen) {
                    return;
                }
                modal.is_uploading_image = false;
                match res {
                    Ok(Ok(true)) => {
                        let label = if is_banner { "Banner" } else { "Avatar" };
                        modal.profile_feedback =
                            Some((true, format!("{label} atualizado com sucesso.")));
                        modal.bridge.update(cx, |b, cx| b.refresh_snapshot(cx));
                    }
                    Ok(Ok(false)) => {}
                    Ok(Err(err)) => {
                        modal.profile_feedback = Some((false, err));
                    }
                    Err(err) => {
                        modal.profile_feedback = Some((false, err.to_string()));
                    }
                }
                cx.notify();
            });
        }));
    }

    fn save_keybind(
        &mut self,
        id: &'static str,
        storage_key: &'static str,
        combo: String,
        cx: &mut Context<Self>,
    ) {
        self.keybinds.insert(id, combo.clone());
        self.recording_shortcut = None;
        self.keybinds_feedback = Some(format!("Atalho atualizado: {combo}"));
        self.settings_error = None;
        cx.notify();

        let (core, rt) = {
            let b = self.bridge.read(cx);
            (Arc::clone(&b.core), b.rt.clone())
        };

        let task = rt.spawn(async move {
            core.store()
                .set_setting(storage_key, &Value::String(combo))
                .map_err(|e| e.to_string())
        });

        let gen = self.keybinds_slot.begin(Some(task.abort_handle()));
        self.keybinds_slot.task = Some(cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |modal, cx| {
                if !modal.keybinds_slot.finish(gen) {
                    return;
                }
                if let Ok(Err(err)) = res {
                    modal.settings_error = Some(err);
                    cx.notify();
                }
            });
        }));
    }

    fn load_sessions(&mut self, cx: &mut Context<Self>) {
        let (user_id, core, rt) = {
            let b = self.bridge.read(cx);
            (
                b.snapshot.current_user.as_ref().map(|u| u.id.clone()),
                Arc::clone(&b.core),
                b.rt.clone(),
            )
        };

        let Some(uid) = user_id else {
            self.sessions_loaded = true;
            self.sessions_loading = false;
            self.devices_list.clear();
            cx.notify();
            return;
        };

        self.sessions_loading = true;
        self.sessions_error = None;
        cx.notify();

        let task = rt.spawn(async move {
            let current_dev = core
                .store()
                .get_setting(DEVICE_ID_STORAGE_KEY)
                .ok()
                .flatten()
                .and_then(|v| v.as_str().map(str::to_string))
                .filter(|s| !s.trim().is_empty());

            let raw_devices = core
                .api()
                .e2ee_get_user_devices(&uid)
                .await
                .map_err(|e| format!("Falha ao carregar dispositivos: {e}"))?;

            let parsed: Vec<E2eeDeviceEntry> = raw_devices
                .into_iter()
                .filter_map(|v| {
                    let id = v
                        .get("id")
                        .or_else(|| v.get("device_id"))
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_string();
                    if id.is_empty() {
                        return None;
                    }
                    Some(E2eeDeviceEntry {
                        id,
                        created_at: v
                            .get("created_at")
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .to_string(),
                        revoked_at: v
                            .get("revoked_at")
                            .and_then(Value::as_str)
                            .filter(|s| !s.is_empty())
                            .map(str::to_string),
                        ed25519_key: v
                            .get("ed25519_key")
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .to_string(),
                    })
                })
                .collect();

            Ok::<(Option<String>, Vec<E2eeDeviceEntry>), String>((current_dev, parsed))
        });

        let gen = self.sessions_slot.begin(Some(task.abort_handle()));
        self.sessions_slot.task = Some(cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |modal, cx| {
                if !modal.sessions_slot.finish(gen) {
                    return;
                }
                modal.sessions_loading = false;
                modal.sessions_loaded = true;
                match res {
                    Ok(Ok((cur_dev, list))) => {
                        if cur_dev.is_some() {
                            modal.current_device_id = cur_dev;
                        }
                        modal.devices_list = list;
                    }
                    Ok(Err(err)) => modal.sessions_error = Some(err),
                    Err(err) => modal.sessions_error = Some(err.to_string()),
                }
                cx.notify();
            });
        }));
    }

    fn revoke_device(&mut self, device_id: String, cx: &mut Context<Self>) {
        if self.revoking_device_id.is_some() {
            return;
        }
        if self.current_device_id.as_deref() == Some(device_id.as_str()) {
            return;
        }
        self.revoking_device_id = Some(device_id.clone());
        self.sessions_error = None;
        cx.notify();

        let (core, rt) = {
            let b = self.bridge.read(cx);
            (Arc::clone(&b.core), b.rt.clone())
        };

        let did_for_req = device_id.clone();
        let task = rt.spawn(async move {
            core.api()
                .e2ee_revoke_device(&did_for_req)
                .await
                .map_err(|e| format!("Falha ao revogar dispositivo: {e}"))
        });

        let gen = self.revoke_slot.begin(Some(task.abort_handle()));
        self.revoke_slot.task = Some(cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |modal, cx| {
                if !modal.revoke_slot.finish(gen) {
                    return;
                }
                modal.revoking_device_id = None;
                match res {
                    Ok(Ok(())) => {
                        modal.load_sessions(cx);
                    }
                    Ok(Err(err)) => modal.sessions_error = Some(err),
                    Err(err) => modal.sessions_error = Some(err.to_string()),
                }
                cx.notify();
            });
        }));
    }

    fn update_privacy_profile_flags(
        &mut self,
        show_activity: Option<bool>,
        auto_detect: Option<bool>,
        cx: &mut Context<Self>,
    ) {
        self.settings_error = None;
        let (core, rt) = {
            let b = self.bridge.read(cx);
            (Arc::clone(&b.core), b.rt.clone())
        };

        // Optimistic update on snapshot user; merge both flags so rapid toggles carry latest state.
        let mut req_show = show_activity;
        let mut req_auto = auto_detect;
        self.bridge.update(cx, |b, cx| {
            if let Some(ref mut user) = b.snapshot.current_user {
                if let Some(v) = show_activity {
                    user.show_activity_status = Some(v);
                }
                if let Some(v) = auto_detect {
                    user.auto_detect_activity = Some(v);
                }
                req_show = user.show_activity_status.or(req_show);
                req_auto = user.auto_detect_activity.or(req_auto);
            }
            cx.notify();
        });

        let req = UpdateProfileRequest {
            show_activity_status: req_show,
            auto_detect_activity: req_auto,
            ..Default::default()
        };

        let task = rt.spawn(async move {
            core.api()
                .update_profile(&req)
                .await
                .map_err(|e| e.to_string())?;
            let _ = core.hydrate().await;
            Ok::<(), String>(())
        });

        let gen = self.privacy_slot.begin(Some(task.abort_handle()));
        self.privacy_slot.task = Some(cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |modal, cx| {
                if !modal.privacy_slot.finish(gen) {
                    return;
                }
                if let Ok(Err(err)) = res {
                    modal.settings_error = Some(err);
                    cx.notify();
                }
            });
        }));
    }

    fn save_streamer_cfg(&mut self, cfg: StreamerModeConfig, cx: &mut Context<Self>) {
        self.streamer_cfg = cfg.clone();
        self.settings_error = None;
        cx.notify();

        let (core, rt) = {
            let b = self.bridge.read(cx);
            (Arc::clone(&b.core), b.rt.clone())
        };

        let task = rt.spawn(async move {
            let val = cfg.to_value();
            core.store()
                .set_setting(STREAMER_SETTINGS_KEY, &val)
                .map_err(|e| e.to_string())
        });

        let gen = self.streamer_slot.begin(Some(task.abort_handle()));
        self.streamer_slot.task = Some(cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |modal, cx| {
                if !modal.streamer_slot.finish(gen) {
                    return;
                }
                if let Ok(Err(err)) = res {
                    modal.settings_error = Some(err);
                    cx.notify();
                }
            });
        }));
    }

    fn toggle_registered_game(&mut self, game_id: String, enabled: bool, cx: &mut Context<Self>) {
        self.settings_error = None;
        let (core, rt) = {
            let b = self.bridge.read(cx);
            (Arc::clone(&b.core), b.rt.clone())
        };

        // Optimistic update on snapshot list
        self.bridge.update(cx, |b, cx| {
            if let Some(game) = b
                .snapshot
                .registered_games
                .iter_mut()
                .find(|g| g.id == game_id)
            {
                game.enabled = enabled;
            }
            cx.notify();
        });

        let task = rt.spawn(async move {
            core.store()
                .set_game_enabled(&game_id, enabled)
                .map_err(|e| e.to_string())?;
            core.store().list_games().map_err(|e| e.to_string())
        });

        // Keep each per-game SQLite write alive; generation check discards stale list_games().
        let gen = self.games_slot.begin(None);
        self.games_slot.task = Some(cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |modal, cx| {
                if !modal.games_slot.finish(gen) {
                    return;
                }
                match res {
                    Ok(Ok(games)) => {
                        modal.bridge.update(cx, |b, cx| {
                            b.snapshot.registered_games = games;
                            cx.notify();
                        });
                        cx.notify();
                    }
                    Ok(Err(err)) => {
                        modal.settings_error = Some(err);
                        cx.notify();
                    }
                    Err(err) => {
                        modal.settings_error = Some(err.to_string());
                        cx.notify();
                    }
                }
            });
        }));
    }

    fn select_audio_device(&mut self, kind: &str, device_id: String, cx: &mut Context<Self>) {
        let mut s = self.current_settings(cx);
        let media = Arc::clone(&self.bridge.read(cx).media);
        let rt = self.bridge.read(cx).rt.clone();
        let dev_clone = device_id.clone();

        let (slot_idx, task) = match kind {
            "audioinput" => {
                s.audio_input_device_id = device_id;
                self.persist_settings(s, false, cx);
                (
                    0,
                    rt.spawn(async move { media.set_input_device(dev_clone).await }),
                )
            }
            "audiooutput" => {
                s.audio_output_device_id = device_id;
                self.persist_settings(s, false, cx);
                (
                    1,
                    rt.spawn(async move { media.set_output_device(dev_clone).await }),
                )
            }
            "videoinput" => {
                self.selected_video_device_id = device_id;
                cx.notify();
                (
                    2,
                    rt.spawn(async move { media.set_video_device(dev_clone).await }),
                )
            }
            _ => return,
        };

        let gen = self.device_select_slots[slot_idx].begin(Some(task.abort_handle()));
        self.device_select_slots[slot_idx].task = Some(cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |m, cx| {
                if !m.device_select_slots[slot_idx].finish(gen) {
                    return;
                }
                if let Ok(Err(err)) = res {
                    m.settings_error = Some(err);
                    cx.notify();
                }
            });
        }));
    }

    // ---- UI Building Helpers ----

    fn section_title(title: impl Into<SharedString>) -> Div {
        div()
            .text_color(rgb(TEXT_MUTED))
            .text_xs()
            .font_weight(FontWeight::BOLD)
            .child(title.into())
    }

    fn toggle_row(
        id: &'static str,
        title: impl Into<SharedString>,
        subtitle: impl Into<SharedString>,
        checked: bool,
        on_toggle: impl Fn(&mut Self, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) -> Div {
        div()
            .p(px(12.0))
            .rounded(px(8.0))
            .bg(rgb(BG_DARKER))
            .border_1()
            .border_color(rgba(BORDER_SUBTLE))
            .flex()
            .items_center()
            .justify_between()
            .gap(px(12.0))
            .child(
                div()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    .child(
                        div()
                            .text_color(rgb(TEXT_PRIMARY))
                            .text_sm()
                            .font_weight(FontWeight::MEDIUM)
                            .child(title.into()),
                    )
                    .child(
                        div()
                            .text_color(rgb(TEXT_MUTED))
                            .text_xs()
                            .child(subtitle.into()),
                    ),
            )
            .child(
                div()
                    .id(id)
                    .w(px(44.0))
                    .h(px(24.0))
                    .p(px(2.0))
                    .rounded_full()
                    .flex_shrink_0()
                    .bg(if checked {
                        rgb(SPEAKING_GREEN)
                    } else {
                        rgb(BG_ACTIVE)
                    })
                    .flex()
                    .items_center()
                    .justify_end()
                    .when(!checked, |d| d.justify_start())
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        on_toggle(this, cx);
                    }))
                    .child(div().w(px(20.0)).h(px(20.0)).rounded_full().bg(rgb(TEXT_PRIMARY))),
            )
    }

    fn stepper_row(
        id_prefix: &'static str,
        title: impl Into<SharedString>,
        value_label: impl Into<SharedString>,
        on_dec: impl Fn(&mut Self, &mut Context<Self>) + 'static,
        on_inc: impl Fn(&mut Self, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) -> Div {
        let dec_id: SharedString = format!("{id_prefix}-dec").into();
        let inc_id: SharedString = format!("{id_prefix}-inc").into();

        div()
            .p(px(12.0))
            .rounded(px(8.0))
            .bg(rgb(BG_DARKER))
            .border_1()
            .border_color(rgba(BORDER_SUBTLE))
            .flex()
            .items_center()
            .justify_between()
            .gap(px(12.0))
            .child(
                div()
                    .text_color(rgb(TEXT_PRIMARY))
                    .text_sm()
                    .font_weight(FontWeight::MEDIUM)
                    .child(title.into()),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(
                        div()
                            .id(dec_id)
                            .w(px(28.0))
                            .h(px(28.0))
                            .rounded(px(6.0))
                            .bg(rgb(BG_ELEVATED))
                            .hover(|s| s.bg(rgb(BG_HOVER)))
                            .text_color(rgb(TEXT_PRIMARY))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| on_dec(this, cx)))
                            .child(svg_icon("icons/minus.svg", 14.0, rgb(TEXT_PRIMARY))),
                    )
                    .child(
                        div()
                            .min_w(px(56.0))
                            .text_center()
                            .text_color(rgb(TEXT_PRIMARY))
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(value_label.into()),
                    )
                    .child(
                        div()
                            .id(inc_id)
                            .w(px(28.0))
                            .h(px(28.0))
                            .rounded(px(6.0))
                            .bg(rgb(BG_ELEVATED))
                            .hover(|s| s.bg(rgb(BG_HOVER)))
                            .text_color(rgb(TEXT_PRIMARY))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| on_inc(this, cx)))
                            .child(svg_icon("icons/plus.svg", 14.0, rgb(TEXT_PRIMARY))),
                    ),
            )
    }

    fn text_field(
        id: &'static str,
        label: &'static str,
        placeholder: &'static str,
        value: &str,
        focus: &FocusHandle,
        window: &Window,
        on_key: impl Fn(&mut Self, &gpui::KeyDownEvent, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) -> Div {
        let is_focused = focus.is_focused(window);
        let is_empty = value.is_empty();
        let display = if is_empty {
            placeholder.to_string()
        } else {
            value.to_string()
        };
        let focus_clone = focus.clone();

        div()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .child(Self::section_title(label))
            .child(
                div()
                    .id(id)
                    .track_focus(focus)
                    .h(px(38.0))
                    .px(px(12.0))
                    .rounded(px(8.0))
                    .bg(rgb(BG_DARKEST))
                    .border_1()
                    .border_color(if is_focused {
                        rgb(BRAND)
                    } else {
                        rgba(BORDER_SUBTLE)
                    })
                    .overflow_hidden()
                    .flex()
                    .items_center()
                    .text_sm()
                    .text_color(if is_empty {
                        rgb(TEXT_MUTED)
                    } else {
                        rgb(TEXT_PRIMARY)
                    })
                    .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                        cx.stop_propagation();
                        window.focus(&focus_clone);
                    })
                    .on_key_down(cx.listener(move |this, ev, _, cx| {
                        on_key(this, ev, cx);
                    }))
                    .child(display),
            )
    }

    fn option_pills<T: Copy + PartialEq + 'static>(
        id_prefix: &'static str,
        options: &[(T, &'static str)],
        selected: T,
        on_select: impl Fn(&mut Self, T, &mut Context<Self>) + Clone + 'static,
        cx: &mut Context<Self>,
    ) -> Div {
        let mut row = div().flex().flex_wrap().gap(px(8.0));
        for (idx, (val, label)) in options.iter().copied().enumerate() {
            let is_active = val == selected;
            let btn_id: SharedString = format!("{id_prefix}-{idx}").into();
            let cb = on_select.clone();
            row = row.child(
                div()
                    .id(btn_id)
                    .px(px(12.0))
                    .py(px(7.0))
                    .rounded(px(6.0))
                    .bg(if is_active {
                        rgb(BRAND)
                    } else {
                        rgb(BG_DARKER)
                    })
                    .border_1()
                    .border_color(if is_active {
                        rgb(BRAND)
                    } else {
                        rgba(BORDER_SUBTLE)
                    })
                    .hover(|s| {
                        if is_active {
                            s.bg(rgb(BRAND_HOVER))
                        } else {
                            s.bg(rgb(BG_HOVER))
                        }
                    })
                    .text_color(rgb(TEXT_PRIMARY))
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cb(this, val, cx);
                    }))
                    .child(label),
            );
        }
        row
    }

    fn render_device_selector(
        &self,
        id_prefix: &'static str,
        title: &'static str,
        kind: &'static str,
        selected_id: &str,
        cx: &mut Context<Self>,
    ) -> Div {
        let filtered: Vec<&AudioDeviceInfo> =
            self.devices.iter().filter(|d| d.kind == kind).collect();

        let mut list = div().flex().flex_col().gap(px(6.0)).child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .child(Self::section_title(title)),
        );

        let is_default = selected_id.is_empty() || selected_id == "default";
        let default_id: SharedString = format!("{id_prefix}-default").into();
        list = list.child(
            div()
                .id(default_id)
                .px(px(12.0))
                .py(px(8.0))
                .rounded(px(6.0))
                .bg(if is_default {
                    rgb(BG_ACTIVE)
                } else {
                    rgb(BG_DARKER)
                })
                .border_1()
                .border_color(if is_default {
                    rgb(BRAND)
                } else {
                    rgba(BORDER_SUBTLE)
                })
                .hover(|s| s.bg(rgb(BG_HOVER)))
                .text_color(rgb(TEXT_PRIMARY))
                .text_xs()
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.select_audio_device(kind, String::new(), cx);
                }))
                .child("Padrão do Sistema"),
        );

        for (idx, dev) in filtered.iter().enumerate() {
            let active = dev.device_id == selected_id;
            let dev_id = dev.device_id.clone();
            let row_id: SharedString = format!("{id_prefix}-{idx}").into();
            list = list.child(
                div()
                    .id(row_id)
                    .px(px(12.0))
                    .py(px(8.0))
                    .rounded(px(6.0))
                    .bg(if active {
                        rgb(BG_ACTIVE)
                    } else {
                        rgb(BG_DARKER)
                    })
                    .border_1()
                    .border_color(if active {
                        rgb(BRAND)
                    } else {
                        rgba(BORDER_SUBTLE)
                    })
                    .hover(|s| s.bg(rgb(BG_HOVER)))
                    .text_color(rgb(TEXT_PRIMARY))
                    .text_xs()
                    .truncate()
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.select_audio_device(kind, dev_id.clone(), cx);
                    }))
                    .child(dev.label.clone()),
            );
        }

        if filtered.is_empty() {
            list = list.child(
                div()
                    .text_color(rgb(TEXT_MUTED))
                    .text_xs()
                    .child("Nenhum dispositivo adicional detectado."),
            );
        }

        list
    }

    // ---- Tab Renderers ----

    fn render_account_tab(&mut self, window: &Window, cx: &mut Context<Self>) -> Div {
        let user = self.bridge.read(cx).snapshot.current_user.clone();
        let streamer_hide =
            (self.bridge.read(cx).is_streamer_mode() || self.streamer_cfg.enabled)
                && self.streamer_cfg.hide_personal_data;

        let display_name_preview = if !self.display_name_input.trim().is_empty() {
            self.display_name_input.trim().to_string()
        } else {
            user.as_ref()
                .map(|u| u.username.clone())
                .unwrap_or_else(|| "Usuário".to_string())
        };
        let username = user
            .as_ref()
            .map(|u| u.username.clone())
            .unwrap_or_else(|| "desconhecido".to_string());
        let email_text = user
            .as_ref()
            .and_then(|u| u.email.clone())
            .filter(|e| !e.is_empty())
            .map(|e| {
                if streamer_hide {
                    "••••••••••••@•••••••".to_string()
                } else {
                    e
                }
            })
            .unwrap_or_else(|| "Sem e-mail vinculado".to_string());
        let avatar_url = user.as_ref().and_then(|u| u.avatar_url.clone());
        let banner_url = user
            .as_ref()
            .and_then(|u| u.banner_url.as_deref())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|raw| resolve_media_url(&self.bridge.read(cx).base_url, raw));
        let bio_len = self.bio_input.chars().count();

        let mut profile_card = div()
            .rounded(px(10.0))
            .bg(rgb(BG_DARKER))
            .border_1()
            .border_color(rgba(BORDER_SUBTLE))
            .overflow_hidden()
            .flex()
            .flex_col();

        if let Some(banner_src) = banner_url {
            profile_card = profile_card.child(
                div().w_full().h(px(84.0)).bg(rgb(BG_DARKEST)).child(
                    img(banner_src)
                        .size_full()
                        .object_fit(ObjectFit::Cover),
                ),
            );
        }

        profile_card = profile_card.child(
            div()
                .p(px(14.0))
                .flex()
                .items_center()
                .justify_between()
                .gap(px(12.0))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(14.0))
                        .min_w_0()
                        .flex_1()
                        .child(avatar_circle(
                            &display_name_preview,
                            avatar_url.as_deref(),
                            56.0,
                            false,
                            Some(self.selected_status),
                        ))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .gap(px(3.0))
                                .child(
                                    div()
                                        .text_color(rgb(TEXT_PRIMARY))
                                        .text_base()
                                        .font_weight(FontWeight::BOLD)
                                        .truncate()
                                        .child(display_name_preview),
                                )
                                .child(
                                    div()
                                        .text_color(rgb(TEXT_MUTED))
                                        .text_xs()
                                        .truncate()
                                        .child(format!("@{username} • {email_text}")),
                                ),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .flex_shrink_0()
                        .child(
                            div()
                                .id("settings-change-avatar")
                                .px(px(10.0))
                                .py(px(6.0))
                                .rounded(px(6.0))
                                .bg(rgb(BG_ELEVATED))
                                .hover(|s| s.bg(rgb(BG_HOVER)))
                                .text_color(rgb(TEXT_PRIMARY))
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.pick_and_upload_profile_image(false, cx);
                                }))
                                .child(if self.is_uploading_image {
                                    "Enviando..."
                                } else {
                                    "Alterar Avatar"
                                }),
                        )
                        .child(
                            div()
                                .id("settings-change-banner")
                                .px(px(10.0))
                                .py(px(6.0))
                                .rounded(px(6.0))
                                .bg(rgb(BG_ELEVATED))
                                .hover(|s| s.bg(rgb(BG_HOVER)))
                                .text_color(rgb(TEXT_PRIMARY))
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.pick_and_upload_profile_image(true, cx);
                                }))
                                .child("Alterar Banner"),
                        ),
                ),
        );

        let mut col = div()
            .flex()
            .flex_col()
            .gap(px(16.0))
            .child(profile_card)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.0))
                    .child(Self::section_title("STATUS DE PRESENÇA"))
                    .child({
                        let mut row = div().flex().flex_wrap().gap(px(8.0));
                        for (idx, st) in [
                            UserStatus::Online,
                            UserStatus::Idle,
                            UserStatus::Dnd,
                            UserStatus::Offline,
                        ]
                        .into_iter()
                        .enumerate()
                        {
                            let active = self.selected_status == st;
                            let id: SharedString = format!("settings-status-{idx}").into();
                            row = row.child(
                                div()
                                    .id(id)
                                    .px(px(10.0))
                                    .py(px(6.0))
                                    .rounded(px(6.0))
                                    .bg(if active {
                                        rgb(BG_ACTIVE)
                                    } else {
                                        rgb(BG_DARKER)
                                    })
                                    .border_1()
                                    .border_color(if active {
                                        rgb(BRAND)
                                    } else {
                                        rgba(BORDER_SUBTLE)
                                    })
                                    .flex()
                                    .items_center()
                                    .gap(px(6.0))
                                    .text_color(rgb(TEXT_PRIMARY))
                                    .text_xs()
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.selected_status = st;
                                        cx.notify();
                                    }))
                                    .child(
                                        div()
                                            .w(px(8.0))
                                            .h(px(8.0))
                                            .rounded_full()
                                            .bg(status_color(st)),
                                    )
                                    .child(status_label(st)),
                            );
                        }
                        row
                    }),
            )
            .child(Self::text_field(
                "settings-display-name",
                "NOME DE EXIBIÇÃO",
                "Seu nome de exibição",
                &self.display_name_input,
                &self.display_name_focus.clone(),
                window,
                |this, ev, cx| {
                    if ev.keystroke.key == "escape" {
                        return;
                    }
                    let clipboard = cx.read_from_clipboard().and_then(|item| item.text());
                    if handle_text_input_key_with_clipboard(
                        &mut this.display_name_input,
                        ev,
                        64,
                        clipboard.as_deref(),
                    ) {
                        this.save_profile(cx);
                    } else {
                        cx.notify();
                    }
                },
                cx,
            ))
            .child(Self::text_field(
                "settings-custom-status",
                "STATUS PERSONALIZADO",
                "O que você está fazendo agora?",
                &self.custom_status_input,
                &self.custom_status_focus.clone(),
                window,
                |this, ev, cx| {
                    if ev.keystroke.key == "escape" {
                        return;
                    }
                    let clipboard = cx.read_from_clipboard().and_then(|item| item.text());
                    if handle_text_input_key_with_clipboard(
                        &mut this.custom_status_input,
                        ev,
                        128,
                        clipboard.as_deref(),
                    ) {
                        this.save_profile(cx);
                    } else {
                        cx.notify();
                    }
                },
                cx,
            ))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.0))
                    .child(Self::text_field(
                        "settings-bio",
                        "SOBRE MIM (BIO)",
                        "Conte um pouco sobre você...",
                        &self.bio_input,
                        &self.bio_focus.clone(),
                        window,
                        |this, ev, cx| {
                            if ev.keystroke.key == "escape" {
                                return;
                            }
                            let clipboard =
                                cx.read_from_clipboard().and_then(|item| item.text());
                            if handle_text_input_key_with_clipboard(
                                &mut this.bio_input,
                                ev,
                                MAX_BIO_CHARS,
                                clipboard.as_deref(),
                            ) {
                                this.save_profile(cx);
                            } else {
                                cx.notify();
                            }
                        },
                        cx,
                    ))
                    .child(
                        div()
                            .flex()
                            .justify_end()
                            .text_xs()
                            .text_color(if bio_len >= MAX_BIO_CHARS {
                                rgb(DND_RED)
                            } else {
                                rgb(TEXT_MUTED)
                            })
                            .child(format!("{bio_len}/{MAX_BIO_CHARS}")),
                    ),
            );

        if let Some((ok, msg)) = &self.profile_feedback {
            col = col.child(
                div()
                    .p(px(10.0))
                    .rounded(px(6.0))
                    .bg(if *ok {
                        rgba(0x23a55a22)
                    } else {
                        rgba(0xda373c22)
                    })
                    .text_color(if *ok {
                        rgb(SPEAKING_GREEN)
                    } else {
                        rgb(DND_RED)
                    })
                    .text_xs()
                    .child(msg.clone()),
            );
        }

        col.child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(12.0))
                .pt(px(4.0))
                .child(
                    div()
                        .id("settings-save-profile")
                        .px(px(16.0))
                        .h(px(36.0))
                        .rounded(px(8.0))
                        .bg(rgb(BRAND))
                        .hover(|s| s.bg(rgb(BRAND_HOVER)))
                        .text_color(rgb(TEXT_PRIMARY))
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.save_profile(cx);
                        }))
                        .child(if self.is_saving_profile {
                            "Salvando..."
                        } else {
                            "Salvar Perfil"
                        }),
                )
                .child(
                    div()
                        .id("settings-logout")
                        .px(px(16.0))
                        .h(px(36.0))
                        .rounded(px(8.0))
                        .bg(rgb(DND_RED))
                        .hover(|s| s.opacity(0.9))
                        .text_color(rgb(TEXT_PRIMARY))
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.bridge.update(cx, |b, cx| b.logout(cx));
                        }))
                        .child("Sair da Conta"),
                ),
        )
    }

    fn render_voice_video_tab(&mut self, cx: &mut Context<Self>) -> Div {
        let s = self.current_settings(cx);
        let is_ptt = s.input_mode == "ptt";
        let noise_mode_idx = match s.audio_processing_mode.as_str() {
            "webrtc" => 1u8,
            "none" => 2u8,
            _ if !s.noise_suppression && s.audio_processing_mode.is_empty() => 2u8,
            _ => 0u8,
        };
        let vad_pct = (s.vad_sensitivity * 100.0).round() as i32;

        let mut col = div()
            .flex()
            .flex_col()
            .gap(px(14.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(Self::section_title("DISPOSITIVOS DE MÍDIA"))
                    .child(
                        div()
                            .id("settings-refresh-devices")
                            .px(px(10.0))
                            .py(px(4.0))
                            .rounded(px(6.0))
                            .bg(rgb(BG_ELEVATED))
                            .hover(|st| st.bg(rgb(BG_HOVER)))
                            .text_color(rgb(TEXT_SECONDARY))
                            .text_xs()
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.refresh_devices(cx);
                            }))
                            .child(svg_icon("icons/refresh-cw.svg", 12.0, rgb(TEXT_SECONDARY)))
                            .child("Atualizar Dispositivos"),
                    ),
            )
            .child(self.render_device_selector(
                "dev-in",
                "ENTRADA (MICROFONE)",
                "audioinput",
                &s.audio_input_device_id,
                cx,
            ))
            .child(self.render_device_selector(
                "dev-out",
                "SAÍDA (ALTO-FALANTE / FONE)",
                "audiooutput",
                &s.audio_output_device_id,
                cx,
            ))
            .child(self.render_device_selector(
                "dev-cam",
                "CÂMERA",
                "videoinput",
                &self.selected_video_device_id,
                cx,
            ))
            .child(Self::section_title("VOLUMES"))
            .child(Self::stepper_row(
                "vol-in",
                "Volume de Entrada (Microfone)",
                format!("{}%", s.input_volume),
                |this, cx| {
                    let mut next = this.current_settings(cx);
                    next.input_volume = next.input_volume.saturating_sub(10);
                    this.persist_settings(next, true, cx);
                },
                |this, cx| {
                    let mut next = this.current_settings(cx);
                    next.input_volume = (next.input_volume + 10).min(200);
                    this.persist_settings(next, true, cx);
                },
                cx,
            ))
            .child(Self::stepper_row(
                "vol-out",
                "Volume de Saída",
                format!("{}%", s.output_volume),
                |this, cx| {
                    let mut next = this.current_settings(cx);
                    next.output_volume = next.output_volume.saturating_sub(10);
                    this.persist_settings(next, true, cx);
                },
                |this, cx| {
                    let mut next = this.current_settings(cx);
                    next.output_volume = (next.output_volume + 10).min(200);
                    this.persist_settings(next, true, cx);
                },
                cx,
            ))
            .child(Self::section_title("MODO DE ENTRADA"))
            .child(Self::option_pills(
                "input-mode",
                &[(false, "Detecção de Voz (VAD)"), (true, "Push-to-Talk (PTT)")],
                is_ptt,
                |this, ptt, cx| {
                    let mut next = this.current_settings(cx);
                    next.input_mode = if ptt { "ptt" } else { "activity" }.to_string();
                    this.persist_settings(next, true, cx);
                },
                cx,
            ))
            .child(Self::section_title("SUPRESSÃO DE RUÍDO"))
            .child(Self::option_pills(
                "noise-suppression-mode",
                &[(0u8, "RNNoise"), (1u8, "WebRTC"), (2u8, "Desativado")],
                noise_mode_idx,
                |this, idx, cx| {
                    let mut next = this.current_settings(cx);
                    match idx {
                        1 => {
                            next.audio_processing_mode = "webrtc".to_string();
                            next.noise_suppression = true;
                        }
                        2 => {
                            next.audio_processing_mode = "none".to_string();
                            next.noise_suppression = false;
                        }
                        _ => {
                            next.audio_processing_mode = "rnnoise_silero".to_string();
                            next.noise_suppression = true;
                        }
                    }
                    this.persist_settings(next, true, cx);
                },
                cx,
            ))
            .child(Self::section_title("PROCESSAMENTO DE ÁUDIO"))
            .child(Self::toggle_row(
                "toggle-show-voice-users-bar",
                "Exibir Usuários na Barra de Voz",
                "Mostra os participantes conectados diretamente na barra inferior de voz.",
                s.show_voice_users_in_bar,
                |this, cx| {
                    let mut next = this.current_settings(cx);
                    next.show_voice_users_in_bar = !next.show_voice_users_in_bar;
                    this.persist_settings(next, false, cx);
                },
                cx,
            ))
            .child(Self::toggle_row(
                "toggle-aec",
                "Cancelamento de Eco",
                "Evita retorno do áudio dos alto-falantes pelo microfone.",
                s.echo_cancellation,
                |this, cx| {
                    let mut next = this.current_settings(cx);
                    next.echo_cancellation = !next.echo_cancellation;
                    this.persist_settings(next, true, cx);
                },
                cx,
            ))
            .child(Self::toggle_row(
                "toggle-agc",
                "Controle Automático de Ganho",
                "Ajusta automaticamente o ganho do microfone.",
                s.auto_gain_control,
                |this, cx| {
                    let mut next = this.current_settings(cx);
                    next.auto_gain_control = !next.auto_gain_control;
                    this.persist_settings(next, true, cx);
                },
                cx,
            ))
            .child(Self::toggle_row(
                "toggle-vad-auto",
                "Sensibilidade Automática (VAD)",
                "Calibra automaticamente o limiar de detecção de fala.",
                s.vad_auto_sensitivity,
                |this, cx| {
                    let mut next = this.current_settings(cx);
                    next.vad_auto_sensitivity = !next.vad_auto_sensitivity;
                    this.persist_settings(next, true, cx);
                },
                cx,
            ));

        if !s.vad_auto_sensitivity {
            col = col.child(Self::stepper_row(
                "vad-sens",
                "Sensibilidade Manual VAD",
                format!("{vad_pct}%"),
                |this, cx| {
                    let mut next = this.current_settings(cx);
                    next.vad_sensitivity = (next.vad_sensitivity - 0.05).max(0.05);
                    this.persist_settings(next, true, cx);
                },
                |this, cx| {
                    let mut next = this.current_settings(cx);
                    next.vad_sensitivity = (next.vad_sensitivity + 0.05).min(0.95);
                    this.persist_settings(next, true, cx);
                },
                cx,
            ));
        }

        col
    }

    fn render_appearance_tab(&mut self, cx: &mut Context<Self>) -> Div {
        let s = self.current_settings(cx);
        let is_compact = s.chat_density == "compact";
        let animations_enabled = !s.reduced_motion;
        let zoom_pct = s.ui_zoom.round() as i32;
        let theme_idx = match s.theme.as_str() {
            "oled" => 1u8,
            "light" => 2u8,
            _ => 0u8,
        };
        let active_accent = if ACCENT_SWATCHES
            .iter()
            .any(|(k, _, _)| *k == s.accent_color.as_str())
        {
            s.accent_color.as_str()
        } else {
            "indigo"
        };

        let mut accent_row = div().flex().flex_wrap().gap(px(10.0));
        for (idx, (key, label, hex)) in ACCENT_SWATCHES.iter().copied().enumerate() {
            let is_selected = active_accent == key;
            let swatch_id: SharedString = format!("accent-swatch-{idx}").into();
            accent_row = accent_row.child(
                div()
                    .id(swatch_id)
                    .px(px(10.0))
                    .py(px(7.0))
                    .rounded(px(8.0))
                    .bg(if is_selected {
                        rgb(BG_ACTIVE)
                    } else {
                        rgb(BG_DARKER)
                    })
                    .border_1()
                    .border_color(if is_selected {
                        rgb(hex)
                    } else {
                        rgba(BORDER_SUBTLE)
                    })
                    .hover(|st| st.bg(rgb(BG_HOVER)))
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let mut next = this.current_settings(cx);
                        next.accent_color = key.to_string();
                        this.persist_settings(next, false, cx);
                    }))
                    .child(
                        div()
                            .w(px(18.0))
                            .h(px(18.0))
                            .rounded_full()
                            .bg(rgb(hex))
                            .flex()
                            .items_center()
                            .justify_center()
                            .when(is_selected, |d| {
                                d.child(svg_icon("icons/check.svg", 11.0, rgb(TEXT_PRIMARY)))
                            }),
                    )
                    .child(
                        div()
                            .text_color(rgb(TEXT_PRIMARY))
                            .text_xs()
                            .font_weight(if is_selected {
                                FontWeight::SEMIBOLD
                            } else {
                                FontWeight::MEDIUM
                            })
                            .child(label),
                    ),
            );
        }

        div()
            .flex()
            .flex_col()
            .gap(px(14.0))
            .child(Self::section_title("TEMA"))
            .child(Self::option_pills(
                "appearance-theme",
                &[(0u8, "Dark"), (1u8, "OLED"), (2u8, "Claro")],
                theme_idx,
                |this, idx, cx| {
                    let mut next = this.current_settings(cx);
                    next.theme = match idx {
                        1 => "oled",
                        2 => "light",
                        _ => "dark",
                    }
                    .to_string();
                    this.persist_settings(next, false, cx);
                },
                cx,
            ))
            .child(Self::section_title("COR DE DESTAQUE"))
            .child(accent_row)
            .child(Self::section_title("EXIBIÇÃO DO CHAT"))
            .child(Self::toggle_row(
                "toggle-compact-mode",
                "Modo Compacto",
                "Exibe mais mensagens por tela com espaçamento reduzido.",
                is_compact,
                |this, cx| {
                    let mut next = this.current_settings(cx);
                    next.chat_density = if next.chat_density == "compact" {
                        "cozy"
                    } else {
                        "compact"
                    }
                    .to_string();
                    this.persist_settings(next, false, cx);
                },
                cx,
            ))
            .child(Self::stepper_row(
                "ui-zoom",
                "Zoom da Interface",
                format!("{zoom_pct}%"),
                |this, cx| {
                    let mut next = this.current_settings(cx);
                    next.ui_zoom = (next.ui_zoom - 5.0).max(75.0);
                    this.persist_settings(next, false, cx);
                },
                |this, cx| {
                    let mut next = this.current_settings(cx);
                    next.ui_zoom = (next.ui_zoom + 5.0).min(150.0);
                    this.persist_settings(next, false, cx);
                },
                cx,
            ))
            .child(Self::stepper_row(
                "chat-font",
                "Tamanho da Fonte do Chat",
                format!("{}px", s.chat_font_size),
                |this, cx| {
                    let mut next = this.current_settings(cx);
                    next.chat_font_size = next.chat_font_size.saturating_sub(1).max(11);
                    this.persist_settings(next, false, cx);
                },
                |this, cx| {
                    let mut next = this.current_settings(cx);
                    next.chat_font_size = (next.chat_font_size + 1).min(22);
                    this.persist_settings(next, false, cx);
                },
                cx,
            ))
            .child(Self::section_title("ACESSIBILIDADE & MOVIMENTO"))
            .child(Self::toggle_row(
                "toggle-animations",
                "Animações da Interface",
                "Desative para reduzir movimento e transições visuais.",
                animations_enabled,
                |this, cx| {
                    let mut next = this.current_settings(cx);
                    next.reduced_motion = !next.reduced_motion;
                    this.persist_settings(next, false, cx);
                },
                cx,
            ))
            .child(Self::toggle_row(
                "toggle-autoplay-gifs",
                "Reproduzir GIFs Automaticamente",
                "Anima GIFs no chat sem necessidade de passar o mouse.",
                s.autoplay_gifs,
                |this, cx| {
                    let mut next = this.current_settings(cx);
                    next.autoplay_gifs = !next.autoplay_gifs;
                    this.persist_settings(next, false, cx);
                },
                cx,
            ))
            .child(Self::toggle_row(
                "toggle-high-contrast",
                "Modo Alto Contraste",
                "Aumenta o contraste de bordas e textos para melhor leitura.",
                s.high_contrast,
                |this, cx| {
                    let mut next = this.current_settings(cx);
                    next.high_contrast = !next.high_contrast;
                    this.persist_settings(next, false, cx);
                },
                cx,
            ))
    }

    fn render_privacy_tab(&mut self, cx: &mut Context<Self>) -> Div {
        let (user, settings) = {
            let b = self.bridge.read(cx);
            (b.snapshot.current_user.clone(), b.snapshot.settings.clone())
        };
        let show_activity = user
            .as_ref()
            .and_then(|u| u.show_activity_status)
            .unwrap_or(true);
        let auto_detect = user
            .as_ref()
            .and_then(|u| u.auto_detect_activity)
            .unwrap_or(true);
        let backup_enabled = user
            .as_ref()
            .and_then(|u| u.e2ee_backup_enabled)
            .unwrap_or(false);
        let dm_idx = match settings.dm_privacy.as_str() {
            "friends" => 1u8,
            "none" => 2u8,
            _ => 0u8,
        };

        div()
            .flex()
            .flex_col()
            .gap(px(14.0))
            .child(Self::section_title("ATIVIDADE & PRESENÇA"))
            .child(Self::toggle_row(
                "toggle-show-activity",
                "Exibir Status de Atividade",
                "Permite que outros usuários vejam o jogo ou aplicativo atual.",
                show_activity,
                |this, cx| {
                    let current = this
                        .bridge
                        .read(cx)
                        .snapshot
                        .current_user
                        .as_ref()
                        .and_then(|u| u.show_activity_status)
                        .unwrap_or(true);
                    this.update_privacy_profile_flags(Some(!current), None, cx);
                },
                cx,
            ))
            .child(Self::toggle_row(
                "toggle-auto-detect-games",
                "Detectar Jogos Automaticamente",
                "Identifica jogos em execução no computador para exibir no perfil.",
                auto_detect,
                |this, cx| {
                    let current = this
                        .bridge
                        .read(cx)
                        .snapshot
                        .current_user
                        .as_ref()
                        .and_then(|u| u.auto_detect_activity)
                        .unwrap_or(true);
                    this.update_privacy_profile_flags(None, Some(!current), cx);
                },
                cx,
            ))
            .child(Self::section_title("MENSAGENS DIRETAS"))
            .child(Self::option_pills(
                "dm-privacy",
                &[
                    (0u8, "Todos"),
                    (1u8, "Apenas Amigos"),
                    (2u8, "Ninguém"),
                ],
                dm_idx,
                |this, idx, cx| {
                    let mut next = this.current_settings(cx);
                    next.dm_privacy = match idx {
                        1 => "friends",
                        2 => "none",
                        _ => "everyone",
                    }
                    .to_string();
                    this.persist_settings(next, false, cx);
                },
                cx,
            ))
            .child(Self::section_title("CRIPTOGRAFIA DE PONTA A PONTA (E2EE)"))
            .child(
                div()
                    .p(px(14.0))
                    .rounded(px(10.0))
                    .bg(rgb(BG_DARKER))
                    .border_1()
                    .border_color(rgba(BORDER_SUBTLE))
                    .flex()
                    .flex_col()
                    .gap(px(10.0))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_color(rgb(TEXT_PRIMARY))
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child("Chave de Recuperação & Backup E2EE"),
                            )
                            .child(if backup_enabled {
                                pill_badge("Backup Ativo", SPEAKING_GREEN, TEXT_PRIMARY)
                            } else {
                                pill_badge("Configurar", BG_ACTIVE, TEXT_SECONDARY)
                            }),
                    )
                    .child(
                        div()
                            .text_color(rgb(TEXT_MUTED))
                            .text_xs()
                            .child("Gere uma nova chave de recuperação (ZVC-...) ou restaure seu histórico criptografado a partir do backup na nuvem."),
                    )
                    .child(
                        div()
                            .id("settings-open-recovery-key")
                            .h(px(36.0))
                            .px(px(14.0))
                            .rounded(px(8.0))
                            .bg(rgb(BRAND))
                            .hover(|s| s.bg(rgb(BRAND_HOVER)))
                            .text_color(rgb(TEXT_PRIMARY))
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.bridge
                                    .update(cx, |b, cx| b.open_modal(ActiveModal::RecoveryKey, cx));
                            }))
                            .child("Gerenciar Chave de Recuperação E2EE"),
                    ),
            )
    }

    fn render_notifications_tab(&mut self, cx: &mut Context<Self>) -> Div {
        let s = self.current_settings(cx);

        div()
            .flex()
            .flex_col()
            .gap(px(14.0))
            .child(Self::section_title("NOTIFICAÇÕES"))
            .child(Self::toggle_row(
                "toggle-notif-desktop",
                "Notificações na Área de Trabalho",
                "Exibe alertas nativos quando você receber novas mensagens ou chamadas.",
                s.notifications_desktop,
                |this, cx| {
                    let mut next = this.current_settings(cx);
                    next.notifications_desktop = !next.notifications_desktop;
                    this.persist_settings(next, false, cx);
                },
                cx,
            ))
            .child(Self::section_title("SONS DO APLICATIVO"))
            .child(Self::toggle_row(
                "toggle-sounds-all",
                "Habilitar Sons do Sistema",
                "Controle mestre para todos os efeitos sonoros do ZeroVC.",
                s.sounds_enabled,
                |this, cx| {
                    let mut next = this.current_settings(cx);
                    next.sounds_enabled = !next.sounds_enabled;
                    this.persist_settings(next, false, cx);
                },
                cx,
            ))
            .child(Self::stepper_row(
                "sound-vol",
                "Volume dos Efeitos Sonoros",
                format!("{}%", s.sound_volume),
                |this, cx| {
                    let mut next = this.current_settings(cx);
                    next.sound_volume = next.sound_volume.saturating_sub(10);
                    this.persist_settings(next, false, cx);
                },
                |this, cx| {
                    let mut next = this.current_settings(cx);
                    next.sound_volume = (next.sound_volume + 10).min(100);
                    this.persist_settings(next, false, cx);
                },
                cx,
            ))
            .child(Self::toggle_row(
                "toggle-sound-message",
                "Som de Mensagens",
                "Reproduz um alerta sonoro ao receber mensagens diretas ou menções.",
                s.sound_message_events,
                |this, cx| {
                    let mut next = this.current_settings(cx);
                    next.sound_message_events = !next.sound_message_events;
                    this.persist_settings(next, false, cx);
                },
                cx,
            ))
            .child(Self::toggle_row(
                "toggle-sound-channel",
                "Som de Eventos de Canal",
                "Sons ao entrar ou sair de um canal de voz.",
                s.sound_channel_events,
                |this, cx| {
                    let mut next = this.current_settings(cx);
                    next.sound_channel_events = !next.sound_channel_events;
                    this.persist_settings(next, false, cx);
                },
                cx,
            ))
            .child(Self::toggle_row(
                "toggle-sound-mute",
                "Som de Mutar / Ensurdecer",
                "Feedback sonoro ao alternar microfone ou áudio.",
                s.sound_mute_events,
                |this, cx| {
                    let mut next = this.current_settings(cx);
                    next.sound_mute_events = !next.sound_mute_events;
                    this.persist_settings(next, false, cx);
                },
                cx,
            ))
            .child(Self::toggle_row(
                "toggle-sound-join",
                "Som de Entrada e Saída de Usuários",
                "Avisa quando outros participantes entram ou saem da chamada.",
                s.sound_user_join_leave,
                |this, cx| {
                    let mut next = this.current_settings(cx);
                    next.sound_user_join_leave = !next.sound_user_join_leave;
                    this.persist_settings(next, false, cx);
                },
                cx,
            ))
            .child(Self::toggle_row(
                "toggle-sound-stream",
                "Som de Transmissão",
                "Alerta sonoro ao iniciar ou encerrar compartilhamento de tela.",
                s.sound_stream_events,
                |this, cx| {
                    let mut next = this.current_settings(cx);
                    next.sound_stream_events = !next.sound_stream_events;
                    this.persist_settings(next, false, cx);
                },
                cx,
            ))
    }

    fn render_streamer_mode_tab(&mut self, cx: &mut Context<Self>) -> Div {
        let detected_apps = self.bridge.read(cx).streamer_apps.clone();
        let cfg = self.streamer_cfg.clone();

        let mut col = div().flex().flex_col().gap(px(14.0));

        if !detected_apps.is_empty() {
            col = col.child(
                div()
                    .p(px(12.0))
                    .rounded(px(8.0))
                    .bg(rgb(STREAMER_PURPLE))
                    .text_color(rgb(TEXT_PRIMARY))
                    .text_xs()
                    .font_weight(FontWeight::MEDIUM)
                    .child(format!(
                        "Software de transmissão detectado: {}",
                        detected_apps.join(", ")
                    )),
            );
        }

        col.child(Self::section_title("MODO STREAMER"))
            .child(Self::toggle_row(
                "toggle-streamer-enabled",
                "Ativar Modo Streamer",
                "Oculta informações pessoais, convites e notificações durante transmissões.",
                cfg.enabled,
                |this, cx| {
                    let mut next = this.streamer_cfg.clone();
                    next.enabled = !next.enabled;
                    this.save_streamer_cfg(next, cx);
                },
                cx,
            ))
            .child(Self::toggle_row(
                "toggle-streamer-autodetect",
                "Detectar OBS / Streamlabs Automaticamente",
                "Ativa o modo streamer sempre que um software de captura estiver aberto.",
                cfg.auto_detect,
                |this, cx| {
                    let mut next = this.streamer_cfg.clone();
                    next.auto_detect = !next.auto_detect;
                    this.save_streamer_cfg(next, cx);
                },
                cx,
            ))
            .child(Self::toggle_row(
                "toggle-streamer-censor",
                "Censurar Nomes de Usuário",
                "Abrevia nomes de usuário exibidos na interface durante a live.",
                cfg.censor_usernames,
                |this, cx| {
                    let mut next = this.streamer_cfg.clone();
                    next.censor_usernames = !next.censor_usernames;
                    this.save_streamer_cfg(next, cx);
                },
                cx,
            ))
            .child(Self::toggle_row(
                "toggle-streamer-invites",
                "Ocultar Códigos de Convite",
                "Esconde links e códigos de convite de servidores na tela.",
                cfg.hide_invite_links,
                |this, cx| {
                    let mut next = this.streamer_cfg.clone();
                    next.hide_invite_links = !next.hide_invite_links;
                    this.save_streamer_cfg(next, cx);
                },
                cx,
            ))
            .child(Self::toggle_row(
                "toggle-streamer-personal",
                "Ocultar Dados Pessoais",
                "Esconde endereço de e-mail e informações sensíveis da conta.",
                cfg.hide_personal_data,
                |this, cx| {
                    let mut next = this.streamer_cfg.clone();
                    next.hide_personal_data = !next.hide_personal_data;
                    this.save_streamer_cfg(next, cx);
                },
                cx,
            ))
            .child(Self::toggle_row(
                "toggle-streamer-sounds",
                "Silenciar Efeitos Sonoros",
                "Suprime alertas sonoros enquanto o modo streamer estiver ativo.",
                cfg.disable_sounds,
                |this, cx| {
                    let mut next = this.streamer_cfg.clone();
                    next.disable_sounds = !next.disable_sounds;
                    this.save_streamer_cfg(next, cx);
                },
                cx,
            ))
            .child(Self::toggle_row(
                "toggle-streamer-notifs",
                "Suprimir Notificações",
                "Bloqueia pop-ups de notificação na área de trabalho durante a transmissão.",
                cfg.disable_notifications,
                |this, cx| {
                    let mut next = this.streamer_cfg.clone();
                    next.disable_notifications = !next.disable_notifications;
                    this.save_streamer_cfg(next, cx);
                },
                cx,
            ))
    }

    fn render_registered_games_tab(&mut self, cx: &mut Context<Self>) -> Div {
        let (games, detected): (Vec<RegisteredGame>, Option<String>) = {
            let b = self.bridge.read(cx);
            (
                b.snapshot.registered_games.clone(),
                b.detected_activity.as_ref().map(|a| a.name.clone()),
            )
        };

        let mut col = div().flex().flex_col().gap(px(14.0));

        if let Some(active_name) = detected {
            col = col.child(
                div()
                    .p(px(12.0))
                    .rounded(px(8.0))
                    .bg(rgb(BG_DARKER))
                    .border_1()
                    .border_color(rgb(SPEAKING_GREEN))
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(2.0))
                            .child(
                                div()
                                    .text_color(rgb(SPEAKING_GREEN))
                                    .text_xs()
                                    .font_weight(FontWeight::BOLD)
                                    .child("EM EXECUÇÃO AGORA"),
                            )
                            .child(
                                div()
                                    .text_color(rgb(TEXT_PRIMARY))
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(active_name),
                            ),
                    )
                    .child(pill_badge("Detectado", SPEAKING_GREEN, TEXT_PRIMARY)),
            );
        }

        col = col.child(Self::section_title("JOGOS REGISTRADOS"));

        if games.is_empty() {
            return col.child(
                div()
                    .p(px(16.0))
                    .rounded(px(8.0))
                    .bg(rgb(BG_DARKER))
                    .border_1()
                    .border_color(rgba(BORDER_SUBTLE))
                    .text_color(rgb(TEXT_MUTED))
                    .text_xs()
                    .child("Nenhum jogo registrado ainda. Os jogos detectados automaticamente aparecerão aqui."),
            );
        }

        for (idx, game) in games.into_iter().enumerate() {
            let gid = game.id.clone();
            let next_enabled = !game.enabled;
            let row_id: SharedString = format!("reg-game-toggle-{idx}").into();
            let exe_text = game
                .executable
                .as_deref()
                .filter(|s| !s.is_empty())
                .unwrap_or("Executável desconhecido")
                .to_string();

            col = col.child(
                div()
                    .p(px(12.0))
                    .rounded(px(8.0))
                    .bg(rgb(BG_DARKER))
                    .border_1()
                    .border_color(rgba(BORDER_SUBTLE))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(12.0))
                    .child(
                        div()
                            .flex_1()
                            .flex()
                            .flex_col()
                            .gap(px(2.0))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.0))
                                    .child(
                                        div()
                                            .text_color(rgb(TEXT_PRIMARY))
                                            .text_sm()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child(game.name),
                                    )
                                    .when(game.is_verified, |d| {
                                        d.child(pill_badge("Verificado", BRAND, TEXT_PRIMARY))
                                    }),
                            )
                            .child(
                                div()
                                    .text_color(rgb(TEXT_MUTED))
                                    .text_xs()
                                    .child(exe_text),
                            ),
                    )
                    .child(
                        div()
                            .id(row_id)
                            .px(px(12.0))
                            .py(px(6.0))
                            .rounded(px(6.0))
                            .bg(if game.enabled {
                                rgb(SPEAKING_GREEN)
                            } else {
                                rgb(BG_ACTIVE)
                            })
                            .hover(|s| s.opacity(0.9))
                            .text_color(rgb(TEXT_PRIMARY))
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.toggle_registered_game(gid.clone(), next_enabled, cx);
                            }))
                            .child(if game.enabled { "Ativado" } else { "Desativado" }),
                    ),
            );
        }

        col
    }

    fn render_keybinds_tab(&mut self, cx: &mut Context<Self>) -> Div {
        let mut col = div()
            .flex()
            .flex_col()
            .gap(px(14.0))
            .child(Self::section_title("ATALHOS DE TECLADO & PUSH-TO-TALK"))
            .child(
                div()
                    .text_color(rgb(TEXT_MUTED))
                    .text_xs()
                    .child("Clique em um atalho para gravar uma nova combinação de teclas. Pressione Esc para cancelar a gravação."),
            );

        if let Some(msg) = &self.keybinds_feedback {
            col = col.child(
                div()
                    .p(px(10.0))
                    .rounded(px(6.0))
                    .bg(rgba(0x23a55a22))
                    .text_color(rgb(SPEAKING_GREEN))
                    .text_xs()
                    .child(msg.clone()),
            );
        }

        for (idx, def) in KEYBIND_DEFS.iter().enumerate() {
            let is_recording = self.recording_shortcut == Some(def.id);
            let current_combo = self
                .keybinds
                .get(def.id)
                .cloned()
                .unwrap_or_else(|| def.default_key.to_string());
            let is_modified = current_combo != def.default_key;
            let btn_id: SharedString = format!("keybind-record-{idx}").into();
            let cancel_id: SharedString = format!("keybind-cancel-{idx}").into();
            let reset_id: SharedString = format!("keybind-reset-{idx}").into();

            let mut actions = div().flex().items_center().gap(px(8.0)).flex_shrink_0();
            if is_recording {
                actions = actions
                    .child(
                        div()
                            .px(px(12.0))
                            .py(px(6.0))
                            .rounded(px(6.0))
                            .bg(rgb(BRAND))
                            .text_color(rgb(TEXT_PRIMARY))
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("Pressione uma tecla..."),
                    )
                    .child(
                        svg_icon_button(cancel_id, "icons/x.svg", false, false).on_click(
                            cx.listener(|this, _, _, cx| {
                                this.recording_shortcut = None;
                                cx.notify();
                            }),
                        ),
                    );
            } else {
                actions = actions.child(
                    div()
                        .id(btn_id)
                        .px(px(12.0))
                        .py(px(6.0))
                        .rounded(px(6.0))
                        .bg(rgb(BG_DARKEST))
                        .border_1()
                        .border_color(rgba(BORDER_SUBTLE))
                        .hover(|s| s.bg(rgb(BG_HOVER)).border_color(rgb(BRAND)))
                        .text_color(rgb(TEXT_PRIMARY))
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.recording_shortcut = Some(def.id);
                            this.keybinds_feedback = None;
                            window.focus(&this.modal_focus);
                            cx.notify();
                        }))
                        .child(current_combo),
                );
                if is_modified {
                    actions = actions.child(
                        div()
                            .id(reset_id)
                            .w(px(30.0))
                            .h(px(30.0))
                            .rounded(px(6.0))
                            .bg(rgb(BG_ELEVATED))
                            .hover(|s| s.bg(rgb(BG_HOVER)))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.save_keybind(
                                    def.id,
                                    def.storage_key,
                                    def.default_key.to_string(),
                                    cx,
                                );
                            }))
                            .child(svg_icon("icons/refresh-cw.svg", 14.0, rgb(TEXT_SECONDARY))),
                    );
                }
            }

            col = col.child(
                div()
                    .p(px(12.0))
                    .rounded(px(8.0))
                    .bg(rgb(BG_DARKER))
                    .border_1()
                    .border_color(if is_recording {
                        rgb(BRAND)
                    } else {
                        rgba(BORDER_SUBTLE)
                    })
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(12.0))
                    .child(
                        div()
                            .flex_1()
                            .flex()
                            .flex_col()
                            .gap(px(2.0))
                            .child(
                                div()
                                    .text_color(rgb(TEXT_PRIMARY))
                                    .text_sm()
                                    .font_weight(FontWeight::MEDIUM)
                                    .child(def.title),
                            )
                            .child(
                                div()
                                    .text_color(rgb(TEXT_MUTED))
                                    .text_xs()
                                    .child(def.description),
                            ),
                    )
                    .child(actions),
            );
        }

        col
    }

    fn render_preferences_tab(&mut self, cx: &mut Context<Self>) -> Div {
        let s = self.current_settings(cx);

        div()
            .flex()
            .flex_col()
            .gap(px(14.0))
            .child(Self::section_title("COMPORTAMENTO DO APLICATIVO"))
            .child(Self::toggle_row(
                "toggle-minimize-tray",
                "Minimizar para a Bandeja do Sistema",
                "Mantém o ZeroVC rodando em segundo plano ao fechar a janela.",
                s.minimize_to_tray,
                |this, cx| {
                    let mut next = this.current_settings(cx);
                    next.minimize_to_tray = !next.minimize_to_tray;
                    this.persist_settings(next, false, cx);
                },
                cx,
            ))
            .child(Self::toggle_row(
                "toggle-auto-start",
                "Iniciar com o Sistema",
                "Abre o ZeroVC automaticamente quando você faz login no computador.",
                s.auto_start,
                |this, cx| {
                    let mut next = this.current_settings(cx);
                    next.auto_start = !next.auto_start;
                    this.persist_settings(next, false, cx);
                },
                cx,
            ))
            .child(Self::section_title("DESEMPENHO & RECURSOS"))
            .child(Self::toggle_row(
                "toggle-hardware-accel",
                "Aceleração por Hardware",
                "Usa a GPU para renderização mais fluida da interface e vídeos.",
                s.hardware_acceleration,
                |this, cx| {
                    let mut next = this.current_settings(cx);
                    next.hardware_acceleration = !next.hardware_acceleration;
                    this.persist_settings(next, false, cx);
                },
                cx,
            ))
            .child(Self::toggle_row(
                "toggle-tts-enabled",
                "Leitura de Mensagens (Text-to-Speech)",
                "Permite reproduzir mensagens marcadas como TTS usando síntese de voz.",
                s.text_to_speech_enabled,
                |this, cx| {
                    let mut next = this.current_settings(cx);
                    next.text_to_speech_enabled = !next.text_to_speech_enabled;
                    this.persist_settings(next, false, cx);
                },
                cx,
            ))
    }

    fn render_sessions_tab(&mut self, cx: &mut Context<Self>) -> Div {
        let (user, base_url, ws_connected) = {
            let b = self.bridge.read(cx);
            (
                b.snapshot.current_user.clone(),
                b.base_url.clone(),
                b.snapshot.ws_connected,
            )
        };
        let current_dev_label = self
            .current_device_id
            .as_deref()
            .filter(|s| !s.is_empty())
            .unwrap_or("Não registrado");
        let backup_enabled = user
            .as_ref()
            .and_then(|u| u.e2ee_backup_enabled)
            .unwrap_or(false);

        let mut col = div()
            .flex()
            .flex_col()
            .gap(px(14.0))
            .child(Self::section_title("SESSÃO ATUAL"))
            .child(
                div()
                    .p(px(14.0))
                    .rounded(px(10.0))
                    .bg(rgb(BG_DARKER))
                    .border_1()
                    .border_color(rgba(BORDER_SUBTLE))
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(8.0))
                                    .child(svg_icon("icons/lock.svg", 14.0, rgb(SPEAKING_GREEN)))
                                    .child(
                                        div()
                                            .text_color(rgb(TEXT_PRIMARY))
                                            .text_sm()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child("ZeroVC Desktop (GPUI)"),
                                    ),
                            )
                            .child(if ws_connected {
                                pill_badge("Conectado", SPEAKING_GREEN, TEXT_PRIMARY)
                            } else {
                                pill_badge("Desconectado", BG_ACTIVE, TEXT_SECONDARY)
                            }),
                    )
                    .child(
                        div()
                            .text_color(rgb(TEXT_MUTED))
                            .text_xs()
                            .child(format!("ID do Dispositivo E2EE: {current_dev_label}")),
                    )
                    .child(
                        div()
                            .text_color(rgb(TEXT_MUTED))
                            .text_xs()
                            .child(format!(
                                "Servidor: {base_url} • Backup E2EE: {}",
                                if backup_enabled { "Ativo" } else { "Inativo" }
                            )),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(Self::section_title("DISPOSITIVOS E2EE REGISTRADOS"))
                    .child(
                        div()
                            .id("settings-refresh-sessions")
                            .px(px(10.0))
                            .py(px(4.0))
                            .rounded(px(6.0))
                            .bg(rgb(BG_ELEVATED))
                            .hover(|st| st.bg(rgb(BG_HOVER)))
                            .text_color(rgb(TEXT_SECONDARY))
                            .text_xs()
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.load_sessions(cx);
                            }))
                            .child(svg_icon("icons/refresh-cw.svg", 12.0, rgb(TEXT_SECONDARY)))
                            .child(if self.sessions_loading {
                                "Atualizando..."
                            } else {
                                "Atualizar"
                            }),
                    ),
            );

        if let Some(err) = &self.sessions_error {
            col = col.child(
                div()
                    .p(px(10.0))
                    .rounded(px(6.0))
                    .bg(rgba(0xda373c22))
                    .text_color(rgb(DND_RED))
                    .text_xs()
                    .child(err.clone()),
            );
        }

        if self.sessions_loading && !self.sessions_loaded {
            return col.child(
                div()
                    .p(px(14.0))
                    .rounded(px(8.0))
                    .bg(rgb(BG_DARKER))
                    .border_1()
                    .border_color(rgba(BORDER_SUBTLE))
                    .text_color(rgb(TEXT_MUTED))
                    .text_xs()
                    .child("Carregando dispositivos E2EE..."),
            );
        }

        if self.devices_list.is_empty() {
            return col.child(
                div()
                    .p(px(14.0))
                    .rounded(px(8.0))
                    .bg(rgb(BG_DARKER))
                    .border_1()
                    .border_color(rgba(BORDER_SUBTLE))
                    .text_color(rgb(TEXT_MUTED))
                    .text_xs()
                    .child("Nenhum dispositivo E2EE adicional encontrado para esta conta."),
            );
        }

        for (idx, dev) in self.devices_list.iter().enumerate() {
            let is_current = self.current_device_id.as_deref() == Some(dev.id.as_str());
            let is_revoked = dev.revoked_at.is_some();
            let is_revoking = self.revoking_device_id.as_deref() == Some(dev.id.as_str());
            let dev_id = dev.id.clone();
            let revoke_btn_id: SharedString = format!("session-revoke-{idx}").into();
            let short_fp = if dev.ed25519_key.chars().count() > 16 {
                let prefix: String = dev.ed25519_key.chars().take(16).collect();
                format!("{prefix}…")
            } else if dev.ed25519_key.is_empty() {
                "Sem chave Ed25519".to_string()
            } else {
                dev.ed25519_key.clone()
            };

            let mut row = div()
                .p(px(12.0))
                .rounded(px(8.0))
                .bg(rgb(BG_DARKER))
                .border_1()
                .border_color(if is_current {
                    rgb(BRAND)
                } else {
                    rgba(BORDER_SUBTLE)
                })
                .flex()
                .items_center()
                .justify_between()
                .gap(px(12.0))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(3.0))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(6.0))
                                .child(
                                    div()
                                        .text_color(rgb(TEXT_PRIMARY))
                                        .text_sm()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .truncate()
                                        .child(dev.id.clone()),
                                )
                                .when(is_current, |d| {
                                    d.child(pill_badge("Este Dispositivo", BRAND, TEXT_PRIMARY))
                                })
                                .when(is_revoked, |d| {
                                    d.child(pill_badge("Revogado", DND_RED, TEXT_PRIMARY))
                                }),
                        )
                        .child(
                            div()
                                .text_color(rgb(TEXT_MUTED))
                                .text_xs()
                                .truncate()
                                .child(if dev.created_at.is_empty() {
                                    format!("Chave: {short_fp}")
                                } else {
                                    format!("Chave: {short_fp} • Criado em {}", dev.created_at)
                                }),
                        ),
                );

            if !is_current && !is_revoked {
                row = row.child(
                    div()
                        .id(revoke_btn_id)
                        .px(px(10.0))
                        .py(px(6.0))
                        .rounded(px(6.0))
                        .bg(rgba(0xda373c22))
                        .hover(|s| s.bg(rgb(DND_RED)).text_color(rgb(TEXT_PRIMARY)))
                        .text_color(rgb(DND_RED))
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .flex()
                        .items_center()
                        .gap(px(4.0))
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.revoke_device(dev_id.clone(), cx);
                        }))
                        .child(svg_icon("icons/trash-2.svg", 12.0, rgb(DND_RED)))
                        .child(if is_revoking {
                            "Revogando..."
                        } else {
                            "Revogar"
                        }),
                );
            }

            col = col.child(row);
        }

        col
    }
}

impl Render for SettingsModal {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut nav = div()
            .w(px(220.0))
            .h_full()
            .bg(rgb(BG_DARKER))
            .border_r_1()
            .border_color(rgba(BORDER_SUBTLE))
            .p(px(14.0))
            .flex()
            .flex_col()
            .gap(px(4.0))
            .flex_shrink_0()
            .child(
                div()
                    .px(px(10.0))
                    .pb(px(8.0))
                    .text_color(rgb(TEXT_MUTED))
                    .text_xs()
                    .font_weight(FontWeight::BOLD)
                    .child("CONFIGURAÇÕES"),
            );

        for tab in SettingsTab::all() {
            let is_active = self.active_tab == *tab;
            let tab_val = *tab;
            let tab_id: SharedString = format!("settings-tab-{}", tab.short_id()).into();
            nav = nav.child(
                div()
                    .id(tab_id)
                    .px(px(10.0))
                    .py(px(8.0))
                    .rounded(px(6.0))
                    .bg(if is_active {
                        rgb(BG_ACTIVE)
                    } else {
                        rgba(0x00000000)
                    })
                    .hover(|s| {
                        if is_active {
                            s.bg(rgb(BG_ACTIVE))
                        } else {
                            s.bg(rgb(BG_HOVER))
                        }
                    })
                    .text_color(if is_active {
                        rgb(TEXT_PRIMARY)
                    } else {
                        rgb(TEXT_SECONDARY)
                    })
                    .text_xs()
                    .font_weight(if is_active {
                        FontWeight::SEMIBOLD
                    } else {
                        FontWeight::MEDIUM
                    })
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.active_tab = tab_val;
                        this.recording_shortcut = None;
                        this.settings_error = None;
                        if tab_val == SettingsTab::Sessions
                            && !this.sessions_loaded
                            && !this.sessions_loading
                        {
                            this.load_sessions(cx);
                        }
                        cx.notify();
                    }))
                    .child(tab.label()),
            );
        }

        let body_content = match self.active_tab {
            SettingsTab::Account => self.render_account_tab(window, cx),
            SettingsTab::VoiceVideo => self.render_voice_video_tab(cx),
            SettingsTab::Appearance => self.render_appearance_tab(cx),
            SettingsTab::Privacy => self.render_privacy_tab(cx),
            SettingsTab::Notifications => self.render_notifications_tab(cx),
            SettingsTab::Keybinds => self.render_keybinds_tab(cx),
            SettingsTab::Preferences => self.render_preferences_tab(cx),
            SettingsTab::Sessions => self.render_sessions_tab(cx),
            SettingsTab::StreamerMode => self.render_streamer_mode_tab(cx),
            SettingsTab::RegisteredGames => self.render_registered_games_tab(cx),
        };

        let right_header = div()
            .h(px(54.0))
            .px(px(20.0))
            .border_b_1()
            .border_color(rgba(BORDER_SUBTLE))
            .flex()
            .items_center()
            .justify_between()
            .flex_shrink_0()
            .child(
                div()
                    .text_color(rgb(TEXT_PRIMARY))
                    .text_base()
                    .font_weight(FontWeight::BOLD)
                    .child(self.active_tab.label()),
            )
            .child(
                svg_icon_button("settings-modal-close", "icons/x.svg", false, false).on_click(
                    cx.listener(|this, _, _, cx| {
                        this.bridge.update(cx, |b, cx| b.close_modal(cx));
                    }),
                ),
            );

        let mut right_scroll = div()
            .id("settings-content-scroll")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .p(px(20.0));

        if let Some(err) = &self.settings_error {
            right_scroll = right_scroll.child(
                div()
                    .mb(px(12.0))
                    .p(px(10.0))
                    .rounded(px(6.0))
                    .bg(rgba(0xda373c22))
                    .text_color(rgb(DND_RED))
                    .text_xs()
                    .child(err.clone()),
            );
        }

        right_scroll = right_scroll.child(body_content);

        let right_col = div()
            .flex_1()
            .h_full()
            .min_w_0()
            .flex()
            .flex_col()
            .child(right_header)
            .child(right_scroll);

        div()
            .id("settings-modal-card")
            .track_focus(&self.modal_focus)
            .w(px(800.0))
            .h(px(580.0))
            .rounded(px(12.0))
            .bg(rgb(BG_DARK))
            .border_1()
            .border_color(rgba(BORDER_SUBTLE))
            .overflow_hidden()
            .flex()
            .flex_row()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    cx.stop_propagation();
                    window.focus(&this.modal_focus);
                }),
            )
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, _, cx| {
                if let Some(rec_id) = this.recording_shortcut {
                    cx.stop_propagation();
                    if ev.keystroke.key == "escape" {
                        this.recording_shortcut = None;
                        cx.notify();
                        return;
                    }
                    if let Some(combo) = format_keystroke_combo(ev) {
                        if let Some(def) = KEYBIND_DEFS.iter().find(|d| d.id == rec_id) {
                            this.save_keybind(def.id, def.storage_key, combo, cx);
                        }
                    }
                    return;
                }
                if ev.keystroke.key == "escape" {
                    cx.stop_propagation();
                    this.bridge.update(cx, |b, cx| b.close_modal(cx));
                }
            }))
            .child(nav)
            .child(right_col)
    }
}
