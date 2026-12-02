use std::path::Path;
use std::sync::Arc;

use gpui::prelude::FluentBuilder;
use gpui::{
    div, img, px, rgb, rgba, App, AppContext, ClipboardItem, Context, Div, Entity, FocusHandle,
    Focusable, FontWeight, InteractiveElement, IntoElement, KeyDownEvent, MouseButton, ObjectFit,
    ParentElement, PathPromptOptions, Render, SharedString, Stateful, StatefulInteractiveElement,
    Styled, StyledImage, Subscription, Window,
};
use serde_json::json;
use zerovc_core::types::{ChannelType, Guild, Invite, Role, ServerEmoji, User, UserStatus};

use crate::bridge::{ActiveView, AppBridge};
use crate::modals::dialog::{DialogEvent, DialogView};
use crate::theme::{
    avatar_circle, handle_text_input_key_with_clipboard, initials_for, pill_badge,
    resolve_media_url, status_label, svg_icon, BG_ACTIVE, BG_DARK, BG_DARKER, BG_DARKEST,
    BG_ELEVATED, BG_HOVER, BORDER_SUBTLE, BRAND, BRAND_HOVER, DND_RED, SPEAKING_GREEN, TEXT_MUTED,
    TEXT_PRIMARY, TEXT_SECONDARY,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ServerSettingsTab {
    Perfil,
    Cargos,
    Membros,
    Convites,
    Emojis,
    Auditoria,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ActiveInput {
    None,
    GuildName,
    GuildIconUrl,
    GuildBannerUrl,
    NewRoleName,
    EditRoleName,
    MemberSearch,
    NewEmojiName,
    NewEmojiUrl,
}

#[derive(Debug, Clone)]
pub struct AuditLogEntry {
    #[allow(dead_code)]
    pub id: String,
    pub action_type: String,
    pub actor_name: String,
    pub target_name: Option<String>,
    pub detail: String,
    pub created_at: String,
}

fn audit_user_label(u: &zerovc_core::api::AuditLogActor) -> String {
    u.display_name
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(&u.username)
        .to_string()
}

fn format_audit_detail(details: Option<&serde_json::Value>) -> String {
    let Some(map) = details.and_then(|v| v.as_object()) else {
        return String::new();
    };
    if let Some(reason) = map
        .get("reason")
        .and_then(|v| v.as_str())
        .filter(|s| !s.trim().is_empty())
    {
        return format!("Motivo: {}", reason.trim());
    }
    if let Some(secs) = map.get("duration_seconds").and_then(|v| v.as_i64()) {
        return match secs {
            0 => "Silenciamento removido".to_string(),
            s if s < 0 => "Silenciamento permanente".to_string(),
            s => format!("Duração: {s}s"),
        };
    }
    if let Some(name) = map
        .get("role_name")
        .or_else(|| map.get("channel_name"))
        .or_else(|| map.get("name"))
        .and_then(|v| v.as_str())
        .filter(|s| !s.trim().is_empty())
    {
        return name.trim().to_string();
    }
    if map.is_empty() {
        String::new()
    } else {
        serde_json::to_string(map).unwrap_or_default()
    }
}

const ROLE_COLOR_PRESETS: &[&str] = &[
    "#5865F2", "#57F287", "#FEE75C", "#EB459E", "#ED4245", "#9B59B6", "#1ABC9C", "#E67E22",
    "#3498DB", "#99AAB5", "#E91E63", "#607D8B",
];

const PERM_ADMINISTRATOR: i64 = 1 << 0;

const PERMISSION_GROUPS: &[(&str, &[(i64, &str, &str)])] = &[
    (
        "Permissões Gerais",
        &[
            (
                1 << 0,
                "Administrador",
                "Acesso total irrestrito e ignora bloqueios de canais.",
            ),
            (1 << 14, "Ver Canais", "Permite ver canais por padrão no servidor."),
            (
                1 << 1,
                "Gerenciar Servidor",
                "Permite alterar nome, ícone, banner e configurações gerais.",
            ),
            (
                1 << 2,
                "Gerenciar Cargos",
                "Permite criar e editar permissões de cargos inferiores.",
            ),
            (
                1 << 3,
                "Gerenciar Canais e Categorias",
                "Permite criar, editar, reordenar ou excluir canais.",
            ),
        ],
    ),
    (
        "Moderação de Membros",
        &[
            (1 << 4, "Expulsar Membros", "Permite expulsar membros inferiores."),
            (1 << 5, "Banir Membros", "Permite banir membros inferiores."),
            (
                1 << 6,
                "Silenciar / Castigar Membros",
                "Permite silenciar membros temporariamente ou permanentemente.",
            ),
        ],
    ),
    (
        "Permissões de Texto e Chat",
        &[
            (1 << 7, "Enviar Mensagens", "Permite enviar mensagens em canais de texto."),
            (
                1 << 9,
                "Anexar Arquivos e Mídias",
                "Permite enviar imagens, áudios, vídeos e documentos.",
            ),
            (
                1 << 8,
                "Gerenciar Mensagens",
                "Permite apagar ou fixar mensagens de outros usuários.",
            ),
            (1 << 17, "Permitir TTS", "Permite usar o comando /tts."),
            (
                1 << 19,
                "Usar Comandos de Barra",
                "Permite utilizar comandos com barra neste servidor.",
            ),
        ],
    ),
    (
        "Permissões de Voz e Vídeo",
        &[
            (1 << 10, "Conectar em Voz", "Permite entrar nos canais de voz."),
            (1 << 11, "Falar na Chamada", "Permite transmitir áudio do microfone."),
            (
                1 << 15,
                "Compartilhar Tela e Câmera",
                "Permite transmitir vídeo da tela ou webcam.",
            ),
            (
                1 << 12,
                "Silenciar Membros em Voz",
                "Permite mutar outros membros na chamada.",
            ),
            (
                1 << 13,
                "Ensurdecer Membros em Voz",
                "Permite ensurdecer outros membros na chamada.",
            ),
            (
                1 << 18,
                "Mover Membros",
                "Permite mover membros entre canais de voz.",
            ),
        ],
    ),
    (
        "Convites & Acesso",
        &[(
            1 << 16,
            "Criar Convites Instantâneos",
            "Permite gerar links de convite para o servidor.",
        )],
    ),
];

const MUTE_DURATIONS: &[(&str, i64)] = &[
    ("15 min", 900),
    ("1 hora", 3600),
    ("24 horas", 86400),
    ("7 dias", 604800),
    ("Permanente", -1),
    ("Remover Mute", 0),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum UploadTarget {
    GuildIcon,
    GuildBanner,
    Emoji,
}

const AUDIT_FILTERS: &[(&str, &str)] = &[
    ("ALL", "Todas"),
    ("MEMBER_KICK", "Expulsões"),
    ("MEMBER_BAN", "Banimentos"),
    ("MEMBER_MUTE", "Silenciamentos"),
    ("ROLE_CREATE", "Cargos"),
    ("CHANNEL_CREATE", "Canais"),
    ("EMOJI_CREATE", "Emojis"),
];

fn parse_hex_color(raw: &str, fallback: u32) -> u32 {
    let trimmed = raw.trim().trim_start_matches('#');
    if trimmed.len() == 6 {
        u32::from_str_radix(trimmed, 16).unwrap_or(fallback)
    } else {
        fallback
    }
}

fn format_invite_url(base_url: &str, code: &str) -> String {
    let base = base_url.trim().trim_end_matches('/');
    let base = if base.is_empty() {
        zerovc_core::api::DEFAULT_SERVER_URL
    } else {
        base
    };
    format!("{base}/invite/{code}")
}

fn extract_invite_code(raw: &str) -> String {
    let trimmed = raw.trim();
    let after_prefix = if let Some((_, rest)) = trimmed.rsplit_once("/invite/") {
        rest
    } else if let Some((_, rest)) = trimmed.rsplit_once('/') {
        rest
    } else {
        trimmed
    };
    after_prefix
        .split(['?', '#'])
        .next()
        .unwrap_or("")
        .trim()
        .trim_matches('/')
        .to_string()
}

fn guess_image_mime(path: &Path) -> Option<&'static str> {
    match path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .as_deref()
    {
        Some("png") => Some("image/png"),
        Some("jpg") | Some("jpeg") => Some("image/jpeg"),
        Some("gif") => Some("image/gif"),
        Some("webp") => Some("image/webp"),
        _ => None,
    }
}

fn handle_input_with_clipboard(buf: &mut String, ev: &KeyDownEvent, cx: &App) -> bool {
    let clipboard_text = cx.read_from_clipboard().and_then(|item| item.text());
    handle_text_input_key_with_clipboard(buf, ev, usize::MAX, clipboard_text.as_deref())
}

fn render_toggle_pill(id: impl Into<SharedString>, checked: bool, disabled: bool) -> Stateful<Div> {
    div()
        .id(id.into())
        .w(px(40.0))
        .h(px(22.0))
        .p(px(2.0))
        .rounded_full()
        .flex_shrink_0()
        .bg(if checked {
            rgb(SPEAKING_GREEN)
        } else {
            rgb(BG_ACTIVE)
        })
        .when(disabled, |d| d.opacity(0.5))
        .flex()
        .items_center()
        .justify_end()
        .when(!checked, |d| d.justify_start())
        .when(!disabled, |d| d.cursor_pointer())
        .child(div().w(px(18.0)).h(px(18.0)).rounded_full().bg(rgb(TEXT_PRIMARY)))
}

fn render_input_box(
    id: &'static str,
    value: &str,
    placeholder: &str,
    focus: FocusHandle,
    focused: bool,
    on_focus_click: impl Fn(&(), &mut Window, &mut App) + 'static,
    on_key: impl Fn(&KeyDownEvent, &mut Window, &mut App) + 'static,
) -> Div {
    let is_empty = value.is_empty();
    let display = if is_empty {
        placeholder.to_string()
    } else {
        value.to_string()
    };

    div().child(
        div()
            .id(id)
            .track_focus(&focus)
            .h(px(38.0))
            .px(px(12.0))
            .rounded(px(8.0))
            .bg(rgb(BG_DARKEST))
            .border_1()
            .border_color(if focused {
                rgb(BRAND)
            } else {
                rgba(BORDER_SUBTLE)
            })
            .flex()
            .items_center()
            .text_sm()
            .text_color(if is_empty {
                rgb(TEXT_MUTED)
            } else {
                rgb(TEXT_PRIMARY)
            })
            .overflow_hidden()
            .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                cx.stop_propagation();
                window.focus(&focus);
                on_focus_click(&(), window, cx);
            })
            .on_key_down(move |ev, window, cx| {
                on_key(ev, window, cx);
                cx.stop_propagation();
            })
            .child(display),
    )
}

pub struct ServerSettingsModal {
    bridge: Entity<AppBridge>,
    guild_id: String,
    active_tab: ServerSettingsTab,
    // Perfil state
    name_input: String,
    icon_url_input: String,
    banner_url_input: String,
    system_channel_id: String,
    is_saving_profile: bool,
    is_uploading_icon: bool,
    is_uploading_banner: bool,
    // Roles state
    roles: Vec<Role>,
    selected_role_id: Option<String>,
    new_role_name: String,
    new_role_color: String,
    edit_role_name: String,
    edit_role_color: String,
    edit_role_hoist: bool,
    edit_role_mentionable: bool,
    edit_role_permissions: i64,
    is_loading_roles: bool,
    is_saving_role: bool,
    // Members state
    member_search: String,
    member_role_filter: Option<String>,
    mute_target: Option<User>,
    mute_duration_secs: i64,
    // Invites state
    invites: Vec<Invite>,
    is_loading_invites: bool,
    copied_invite_code: Option<String>,
    // Emojis state
    emojis: Vec<ServerEmoji>,
    new_emoji_name: String,
    new_emoji_url: String,
    is_loading_emojis: bool,
    is_uploading_emoji: bool,
    // Audit logs state
    audit_filter: String,
    audit_logs: Vec<AuditLogEntry>,
    audit_notice: Option<String>,
    // Shared status / dialog
    status_message: Option<(String, bool)>,
    confirm_dialog: Option<Entity<DialogView>>,
    active_input: ActiveInput,
    modal_focus: FocusHandle,
    input_focus: FocusHandle,
    _bridge_sub: Subscription,
    _dialog_sub: Option<Subscription>,
}

impl Focusable for ServerSettingsModal {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.modal_focus.clone()
    }
}

impl ServerSettingsModal {
    pub fn new(bridge: Entity<AppBridge>, guild_id: String, cx: &mut Context<Self>) -> Self {
        let _bridge_sub = cx.observe(&bridge, |this, _, cx| {
            this.sync_guild_defaults_if_clean(cx);
            cx.notify();
        });

        let mut modal = Self {
            bridge,
            guild_id,
            active_tab: ServerSettingsTab::Perfil,
            name_input: String::new(),
            icon_url_input: String::new(),
            banner_url_input: String::new(),
            system_channel_id: String::new(),
            is_saving_profile: false,
            is_uploading_icon: false,
            is_uploading_banner: false,
            roles: Vec::new(),
            selected_role_id: None,
            new_role_name: String::new(),
            new_role_color: ROLE_COLOR_PRESETS[0].to_string(),
            edit_role_name: String::new(),
            edit_role_color: ROLE_COLOR_PRESETS[0].to_string(),
            edit_role_hoist: false,
            edit_role_mentionable: false,
            edit_role_permissions: 0,
            is_loading_roles: false,
            is_saving_role: false,
            member_search: String::new(),
            member_role_filter: None,
            mute_target: None,
            mute_duration_secs: 900,
            invites: Vec::new(),
            is_loading_invites: false,
            copied_invite_code: None,
            emojis: Vec::new(),
            new_emoji_name: String::new(),
            new_emoji_url: String::new(),
            is_loading_emojis: false,
            is_uploading_emoji: false,
            audit_filter: "ALL".to_string(),
            audit_logs: Vec::new(),
            audit_notice: None,
            status_message: None,
            confirm_dialog: None,
            active_input: ActiveInput::None,
            modal_focus: cx.focus_handle(),
            input_focus: cx.focus_handle(),
            _bridge_sub,
            _dialog_sub: None,
        };
        modal.hydrate_from_guild(cx);
        modal
    }

    #[allow(dead_code)]
    pub fn set_guild_id(&mut self, guild_id: String, cx: &mut Context<Self>) {
        if self.guild_id != guild_id {
            self.guild_id = guild_id;
            self.status_message = None;
            self.confirm_dialog = None;
            self.hydrate_from_guild(cx);
            cx.notify();
        }
    }

    fn current_guild(&self, cx: &App) -> Option<Guild> {
        let b = self.bridge.read(cx);
        b.snapshot
            .guilds
            .iter()
            .find(|g| g.id == self.guild_id)
            .cloned()
            .or_else(|| b.active_guild().cloned())
    }

    fn apply_selected_role(&mut self, role: Option<&Role>) {
        if let Some(r) = role {
            self.selected_role_id = Some(r.id.clone());
            self.edit_role_name = r.name.clone();
            self.edit_role_color = if r.color.trim().is_empty() {
                ROLE_COLOR_PRESETS[0].to_string()
            } else {
                r.color.clone()
            };
            self.edit_role_hoist = r.hoist.unwrap_or(false);
            self.edit_role_mentionable = r.mentionable.unwrap_or(false);
            self.edit_role_permissions = r.permissions;
        } else {
            self.selected_role_id = None;
            self.edit_role_name.clear();
            self.edit_role_color = ROLE_COLOR_PRESETS[0].to_string();
            self.edit_role_hoist = false;
            self.edit_role_mentionable = false;
            self.edit_role_permissions = 0;
        }
    }

    fn hydrate_from_guild(&mut self, cx: &mut Context<Self>) {
        if let Some(g) = self.current_guild(cx) {
            self.name_input = g.name.clone();
            self.icon_url_input = g.icon_url.clone().unwrap_or_default();
            self.banner_url_input = g.banner_url.clone().unwrap_or_default();
            self.system_channel_id = g.system_channel_id.clone().unwrap_or_default();
            self.roles = g.roles.clone();
            self.roles.sort_by(|a, b| b.position.cmp(&a.position));
            let first = self.roles.first().cloned();
            self.apply_selected_role(first.as_ref());
            self.emojis = g.emojis.clone();
        }
    }

    fn sync_guild_defaults_if_clean(&mut self, cx: &App) {
        if let Some(g) = self.current_guild(cx) {
            if self.roles.is_empty() && !g.roles.is_empty() {
                self.roles = g.roles.clone();
                self.roles.sort_by(|a, b| b.position.cmp(&a.position));
                if self.selected_role_id.is_none() {
                    let first = self.roles.first().cloned();
                    self.apply_selected_role(first.as_ref());
                }
            }
            if self.emojis.is_empty() && !g.emojis.is_empty() {
                self.emojis = g.emojis.clone();
            }
        }
    }

    fn close(&self, cx: &mut Context<Self>) {
        self.bridge.update(cx, |b, cx| b.close_modal(cx));
    }

    fn select_tab(&mut self, tab: ServerSettingsTab, cx: &mut Context<Self>) {
        self.active_tab = tab;
        self.status_message = None;
        match tab {
            ServerSettingsTab::Cargos => self.load_roles(cx),
            ServerSettingsTab::Convites => self.load_invites(cx),
            ServerSettingsTab::Emojis => self.load_emojis(cx),
            ServerSettingsTab::Auditoria => self.load_audit_logs(cx),
            _ => {}
        }
        cx.notify();
    }

    fn active_input_buf_mut(&mut self) -> Option<&mut String> {
        match self.active_input {
            ActiveInput::None => None,
            ActiveInput::GuildName => Some(&mut self.name_input),
            ActiveInput::GuildIconUrl => Some(&mut self.icon_url_input),
            ActiveInput::GuildBannerUrl => Some(&mut self.banner_url_input),
            ActiveInput::NewRoleName => Some(&mut self.new_role_name),
            ActiveInput::EditRoleName => Some(&mut self.edit_role_name),
            ActiveInput::MemberSearch => Some(&mut self.member_search),
            ActiveInput::NewEmojiName => Some(&mut self.new_emoji_name),
            ActiveInput::NewEmojiUrl => Some(&mut self.new_emoji_url),
        }
    }

    fn pick_and_upload_image(&mut self, target: UploadTarget, cx: &mut Context<Self>) {
        let prompt = match target {
            UploadTarget::GuildIcon => "Selecionar ícone do servidor",
            UploadTarget::GuildBanner => "Selecionar banner do servidor",
            UploadTarget::Emoji => "Selecionar imagem do emoji",
        };
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(prompt.into()),
        });

        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = rx.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            let _ = this.update(cx, |modal, cx| {
                let Some(mime) = guess_image_mime(&path) else {
                    modal.status_message = Some((
                        "Formato inválido. Use PNG, JPG, GIF ou WebP.".to_string(),
                        true,
                    ));
                    cx.notify();
                    return;
                };
                match target {
                    UploadTarget::GuildIcon => modal.is_uploading_icon = true,
                    UploadTarget::GuildBanner => modal.is_uploading_banner = true,
                    UploadTarget::Emoji => modal.is_uploading_emoji = true,
                }
                modal.status_message = None;
                cx.notify();

                let (core, rt) = {
                    let b = modal.bridge.read(cx);
                    (Arc::clone(&b.core), b.rt.clone())
                };
                let filename = path
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("image.png")
                    .to_string();
                let stem = path
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("")
                    .to_string();
                let path_clone = path.clone();

                let task = rt.spawn(async move {
                    let bytes = tokio::fs::read(&path_clone)
                        .await
                        .map_err(|e| format!("Falha ao ler arquivo: {e}"))?;
                    let res = match target {
                        UploadTarget::GuildIcon => {
                            core.api().upload_guild_icon(bytes, &filename, mime).await
                        }
                        UploadTarget::GuildBanner => {
                            core.api().upload_guild_banner(bytes, &filename, mime).await
                        }
                        UploadTarget::Emoji => {
                            core.api()
                                .upload_attachment(bytes, &filename, mime, false)
                                .await
                        }
                    }
                    .map_err(|e| e.to_string())?;
                    Ok::<String, String>(res.url)
                });

                cx.spawn(async move |this, cx| {
                    let res = task.await;
                    let _ = this.update(cx, |modal, cx| {
                        match target {
                            UploadTarget::GuildIcon => modal.is_uploading_icon = false,
                            UploadTarget::GuildBanner => modal.is_uploading_banner = false,
                            UploadTarget::Emoji => modal.is_uploading_emoji = false,
                        }
                        match res {
                            Ok(Ok(url)) => match target {
                                UploadTarget::GuildIcon => {
                                    modal.icon_url_input = url;
                                    modal.status_message = Some((
                                        "Ícone enviado. Clique em Salvar Alterações para aplicar."
                                            .to_string(),
                                        false,
                                    ));
                                }
                                UploadTarget::GuildBanner => {
                                    modal.banner_url_input = url;
                                    modal.status_message = Some((
                                        "Banner enviado. Clique em Salvar Alterações para aplicar."
                                            .to_string(),
                                        false,
                                    ));
                                }
                                UploadTarget::Emoji => {
                                    modal.new_emoji_url = url;
                                    if modal.new_emoji_name.trim().is_empty() && !stem.is_empty() {
                                        let sanitized: String = stem
                                            .to_lowercase()
                                            .chars()
                                            .map(|c| {
                                                if c.is_ascii_alphanumeric() || c == '_' {
                                                    c
                                                } else {
                                                    '_'
                                                }
                                            })
                                            .take(32)
                                            .collect();
                                        modal.new_emoji_name = sanitized;
                                    }
                                    modal.status_message = Some((
                                        "Imagem do emoji enviada. Clique em Adicionar."
                                            .to_string(),
                                        false,
                                    ));
                                }
                            },
                            Ok(Err(err)) => modal.status_message = Some((err, true)),
                            Err(err) => modal.status_message = Some((err.to_string(), true)),
                        }
                        cx.notify();
                    });
                })
                .detach();
            });
        })
        .detach();
    }

    fn save_profile(&mut self, cx: &mut Context<Self>) {
        let name = self.name_input.trim().to_string();
        if name.is_empty() {
            self.status_message = Some(("Informe o nome do servidor.".to_string(), true));
            cx.notify();
            return;
        }
        let icon = self.icon_url_input.trim().to_string();
        let banner = self.banner_url_input.trim().to_string();
        let sys_ch = self.system_channel_id.trim().to_string();
        let patch = json!({
            "name": name,
            "icon_url": if icon.is_empty() { serde_json::Value::Null } else { json!(icon) },
            "banner_url": if banner.is_empty() { serde_json::Value::Null } else { json!(banner) },
            "system_channel_id": if sys_ch.is_empty() { serde_json::Value::Null } else { json!(sys_ch) },
        });

        let (core, rt) = {
            let b = self.bridge.read(cx);
            (Arc::clone(&b.core), b.rt.clone())
        };
        let guild_id = self.guild_id.clone();
        self.is_saving_profile = true;
        self.status_message = None;
        cx.notify();

        let task = rt.spawn(async move {
            let updated = core
                .api()
                .update_guild(&guild_id, &patch)
                .await
                .map_err(|e| e.to_string())?;
            let _ = core.hydrate().await;
            Ok::<Guild, String>(updated)
        });

        cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |modal, cx| {
                modal.is_saving_profile = false;
                match res {
                    Ok(Ok(_)) => {
                        modal.status_message =
                            Some(("Perfil do servidor atualizado.".to_string(), false));
                        modal.bridge.update(cx, |b, cx| b.refresh_snapshot(cx));
                    }
                    Ok(Err(err)) => {
                        modal.status_message = Some((err, true));
                    }
                    Err(err) => {
                        modal.status_message = Some((err.to_string(), true));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn open_delete_or_leave_confirm(&mut self, is_owner: bool, cx: &mut Context<Self>) {
        let guild_name = self
            .current_guild(cx)
            .map(|g| g.name)
            .unwrap_or_else(|| "este servidor".to_string());

        let dialog = if is_owner {
            cx.new(|cx| {
                DialogView::single_input(
                    format!("Excluir {guild_name}"),
                    format!(
                        "Esta ação é permanente e não pode ser desfeita. Digite \"{guild_name}\" para confirmar:"
                    ),
                    guild_name.clone(),
                    "",
                    "Excluir Servidor",
                    cx,
                )
            })
        } else {
            cx.new(|cx| {
                DialogView::confirm(
                    format!("Sair de {guild_name}"),
                    "Você deixará de participar dos canais deste servidor.".to_string(),
                    "Sair do Servidor",
                    true,
                    cx,
                )
            })
        };

        let expected_name = guild_name;
        let sub = cx.subscribe(&dialog, move |modal, dialog_entity, ev: &DialogEvent, cx| match ev {
            DialogEvent::Confirmed(typed) => {
                if is_owner {
                    if typed.as_deref().map(str::trim) != Some(expected_name.trim()) {
                        dialog_entity.update(cx, |d, cx| {
                            d.set_error(
                                Some(format!(
                                    "Digite exatamente \"{expected_name}\" para confirmar."
                                )),
                                cx,
                            );
                        });
                        return;
                    }
                }
                modal.confirm_dialog = None;
                modal._dialog_sub = None;
                modal.execute_delete_or_leave(is_owner, cx);
            }
            DialogEvent::Dismissed => {
                modal.confirm_dialog = None;
                modal._dialog_sub = None;
                cx.notify();
            }
        });
        self.confirm_dialog = Some(dialog);
        self._dialog_sub = Some(sub);
        cx.notify();
    }

    fn execute_delete_or_leave(&mut self, is_owner: bool, cx: &mut Context<Self>) {
        let (core, rt) = {
            let b = self.bridge.read(cx);
            (Arc::clone(&b.core), b.rt.clone())
        };
        let guild_id = self.guild_id.clone();

        let task = rt.spawn(async move {
            if is_owner {
                core.api()
                    .delete_guild(&guild_id, None)
                    .await
                    .map_err(|e| e.to_string())?;
            } else {
                core.api()
                    .leave_guild(&guild_id)
                    .await
                    .map_err(|e| e.to_string())?;
            }
            let _ = core.hydrate().await;
            Ok::<(), String>(())
        });

        cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |modal, cx| {
                match res {
                    Ok(Ok(())) => {
                        modal.bridge.update(cx, |b, cx| {
                            b.refresh_snapshot(cx);
                            b.close_modal(cx);
                        });
                    }
                    Ok(Err(err)) => {
                        modal.status_message = Some((err, true));
                    }
                    Err(err) => {
                        modal.status_message = Some((err.to_string(), true));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn load_roles(&mut self, cx: &mut Context<Self>) {
        let (core, rt) = {
            let b = self.bridge.read(cx);
            (Arc::clone(&b.core), b.rt.clone())
        };
        let guild_id = self.guild_id.clone();
        self.is_loading_roles = true;
        cx.notify();

        let task = rt.spawn(async move {
            core.api()
                .list_roles(&guild_id)
                .await
                .map_err(|e| e.to_string())
        });

        cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |modal, cx| {
                modal.is_loading_roles = false;
                if let Ok(Ok(mut roles)) = res {
                    roles.sort_by(|a, b| b.position.cmp(&a.position));
                    modal.roles = roles;
                    let current = modal
                        .selected_role_id
                        .as_ref()
                        .and_then(|id| modal.roles.iter().find(|r| &r.id == id))
                        .cloned()
                        .or_else(|| modal.roles.first().cloned());
                    modal.apply_selected_role(current.as_ref());
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn create_role(&mut self, cx: &mut Context<Self>) {
        let name = self.new_role_name.trim().to_string();
        if name.is_empty() {
            self.status_message = Some(("Informe o nome do cargo.".to_string(), true));
            cx.notify();
            return;
        }
        let color = self.new_role_color.clone();
        let (core, rt) = {
            let b = self.bridge.read(cx);
            (Arc::clone(&b.core), b.rt.clone())
        };
        let guild_id = self.guild_id.clone();
        self.new_role_name.clear();

        let task = rt.spawn(async move {
            let role = core
                .api()
                .create_role(&guild_id, &name, &color, None)
                .await
                .map_err(|e| e.to_string())?;
            let _ = core.hydrate().await;
            Ok::<Role, String>(role)
        });

        cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |modal, cx| {
                match res {
                    Ok(Ok(role)) => {
                        modal.apply_selected_role(Some(&role));
                        modal.roles.push(role);
                        modal.roles.sort_by(|a, b| b.position.cmp(&a.position));
                        modal.status_message = Some(("Cargo criado com sucesso.".to_string(), false));
                        modal.bridge.update(cx, |b, cx| b.refresh_snapshot(cx));
                    }
                    Ok(Err(err)) => modal.status_message = Some((err, true)),
                    Err(err) => modal.status_message = Some((err.to_string(), true)),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn save_selected_role(&mut self, cx: &mut Context<Self>) {
        let Some(role_id) = self.selected_role_id.clone() else {
            return;
        };
        let is_everyone = self
            .roles
            .iter()
            .find(|r| r.id == role_id)
            .is_some_and(|r| r.name == "@everyone");
        let name = self.edit_role_name.trim().to_string();
        if !is_everyone && name.is_empty() {
            self.status_message = Some(("O nome do cargo não pode estar vazio.".to_string(), true));
            cx.notify();
            return;
        }
        let patch = if is_everyone {
            json!({
                "color": self.edit_role_color,
                "mentionable": self.edit_role_mentionable,
                "permissions": self.edit_role_permissions,
            })
        } else {
            json!({
                "name": name,
                "color": self.edit_role_color,
                "hoist": self.edit_role_hoist,
                "mentionable": self.edit_role_mentionable,
                "permissions": self.edit_role_permissions,
            })
        };

        let (core, rt) = {
            let b = self.bridge.read(cx);
            (Arc::clone(&b.core), b.rt.clone())
        };
        let guild_id = self.guild_id.clone();
        self.is_saving_role = true;
        self.status_message = None;
        cx.notify();

        let task = rt.spawn(async move {
            let role = core
                .api()
                .update_role(&guild_id, &role_id, &patch)
                .await
                .map_err(|e| e.to_string())?;
            let _ = core.hydrate().await;
            Ok::<Role, String>(role)
        });

        cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |modal, cx| {
                modal.is_saving_role = false;
                match res {
                    Ok(Ok(updated)) => {
                        if let Some(existing) =
                            modal.roles.iter_mut().find(|r| r.id == updated.id)
                        {
                            *existing = updated.clone();
                        }
                        modal.apply_selected_role(Some(&updated));
                        modal.status_message = Some(("Cargo atualizado.".to_string(), false));
                        modal.bridge.update(cx, |b, cx| b.refresh_snapshot(cx));
                    }
                    Ok(Err(err)) => modal.status_message = Some((err, true)),
                    Err(err) => modal.status_message = Some((err.to_string(), true)),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn confirm_delete_role(&mut self, role_id: String, role_name: String, cx: &mut Context<Self>) {
        let dialog = cx.new(|cx| {
            DialogView::confirm(
                format!("Excluir cargo @{role_name}"),
                "Membros com este cargo perderão suas permissões associadas.",
                "Excluir",
                true,
                cx,
            )
        });
        let sub = cx.subscribe(&dialog, move |modal, _, ev: &DialogEvent, cx| match ev {
            DialogEvent::Confirmed(_) => {
                modal.confirm_dialog = None;
                modal._dialog_sub = None;
                modal.delete_role(role_id.clone(), cx);
            }
            DialogEvent::Dismissed => {
                modal.confirm_dialog = None;
                modal._dialog_sub = None;
                cx.notify();
            }
        });
        self.confirm_dialog = Some(dialog);
        self._dialog_sub = Some(sub);
        cx.notify();
    }

    fn delete_role(&mut self, role_id: String, cx: &mut Context<Self>) {
        let (core, rt) = {
            let b = self.bridge.read(cx);
            (Arc::clone(&b.core), b.rt.clone())
        };
        let guild_id = self.guild_id.clone();

        let task = rt.spawn(async move {
            core.api()
                .delete_role(&guild_id, &role_id)
                .await
                .map_err(|e| e.to_string())?;
            let _ = core.hydrate().await;
            Ok::<String, String>(role_id)
        });

        cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |modal, cx| {
                match res {
                    Ok(Ok(deleted_id)) => {
                        modal.roles.retain(|r| r.id != deleted_id);
                        if modal.selected_role_id.as_deref() == Some(&deleted_id) {
                            let first = modal.roles.first().cloned();
                            modal.apply_selected_role(first.as_ref());
                        }
                        modal.status_message = Some(("Cargo removido.".to_string(), false));
                        modal.bridge.update(cx, |b, cx| b.refresh_snapshot(cx));
                    }
                    Ok(Err(err)) => modal.status_message = Some((err, true)),
                    Err(err) => modal.status_message = Some((err.to_string(), true)),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn confirm_member_moderation(
        &mut self,
        member: User,
        action: &'static str,
        cx: &mut Context<Self>,
    ) {
        let display = member
            .display_name
            .as_deref()
            .filter(|s| !s.is_empty())
            .unwrap_or(&member.username)
            .to_string();

        let dialog = match action {
            "kick" => cx.new(|cx| {
                DialogView::confirm(
                    format!("Expulsar {display}"),
                    format!("Expulsar @{} do servidor?", member.username),
                    "Expulsar",
                    true,
                    cx,
                )
            }),
            _ => cx.new(|cx| {
                DialogView::single_input(
                    format!("Banir {display}"),
                    format!("Informe o motivo do banimento para @{}:", member.username),
                    "Motivo (opcional)",
                    "",
                    "Banir",
                    cx,
                )
            }),
        };

        let sub = cx.subscribe(&dialog, move |modal, _, ev: &DialogEvent, cx| match ev {
            DialogEvent::Confirmed(reason) => {
                modal.confirm_dialog = None;
                modal._dialog_sub = None;
                modal.execute_member_moderation(&member, action, reason.as_deref(), cx);
            }
            DialogEvent::Dismissed => {
                modal.confirm_dialog = None;
                modal._dialog_sub = None;
                cx.notify();
            }
        });
        self.confirm_dialog = Some(dialog);
        self._dialog_sub = Some(sub);
        cx.notify();
    }

    fn execute_member_moderation(
        &mut self,
        member: &User,
        action: &str,
        reason: Option<&str>,
        cx: &mut Context<Self>,
    ) {
        let (core, rt) = {
            let b = self.bridge.read(cx);
            (Arc::clone(&b.core), b.rt.clone())
        };
        let guild_id = self.guild_id.clone();
        let user_id = member.id.clone();
        let username = member.username.clone();
        let action_owned = action.to_string();
        let reason_owned = reason.map(str::to_string);

        let task = rt.spawn(async move {
            let msg = match action_owned.as_str() {
                "kick" => {
                    core.api()
                        .kick_member(&guild_id, &user_id)
                        .await
                        .map_err(|e| e.to_string())?;
                    format!("@{username} foi expulso do servidor.")
                }
                _ => {
                    core.api()
                        .ban_member(&guild_id, &user_id, reason_owned.as_deref())
                        .await
                        .map_err(|e| e.to_string())?;
                    format!("@{username} foi banido do servidor.")
                }
            };
            let _ = core.hydrate().await;
            Ok::<String, String>(msg)
        });

        cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |modal, cx| {
                match res {
                    Ok(Ok(msg)) => {
                        modal.status_message = Some((msg, false));
                        modal.bridge.update(cx, |b, cx| b.refresh_snapshot(cx));
                    }
                    Ok(Err(err)) => modal.status_message = Some((err, true)),
                    Err(err) => modal.status_message = Some((err.to_string(), true)),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn execute_mute_member(
        &mut self,
        member: &User,
        duration_seconds: i64,
        cx: &mut Context<Self>,
    ) {
        let (core, rt) = {
            let b = self.bridge.read(cx);
            (Arc::clone(&b.core), b.rt.clone())
        };
        let guild_id = self.guild_id.clone();
        let user_id = member.id.clone();
        let username = member.username.clone();

        let task = rt.spawn(async move {
            core.api()
                .mute_member(&guild_id, &user_id, duration_seconds)
                .await
                .map_err(|e| e.to_string())?;
            let _ = core.hydrate().await;
            let msg = match duration_seconds {
                0 => format!("Silenciamento removido de @{username}."),
                s if s < 0 => format!("@{username} foi silenciado permanentemente."),
                900 => format!("@{username} foi silenciado por 15 minutos."),
                3600 => format!("@{username} foi silenciado por 1 hora."),
                86400 => format!("@{username} foi silenciado por 24 horas."),
                604800 => format!("@{username} foi silenciado por 7 dias."),
                s => format!("@{username} foi silenciado por {s}s."),
            };
            Ok::<String, String>(msg)
        });

        cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |modal, cx| {
                match res {
                    Ok(Ok(msg)) => {
                        modal.status_message = Some((msg, false));
                        modal.bridge.update(cx, |b, cx| b.refresh_snapshot(cx));
                    }
                    Ok(Err(err)) => modal.status_message = Some((err, true)),
                    Err(err) => modal.status_message = Some((err.to_string(), true)),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn load_invites(&mut self, cx: &mut Context<Self>) {
        let (core, rt) = {
            let b = self.bridge.read(cx);
            (Arc::clone(&b.core), b.rt.clone())
        };
        let guild_id = self.guild_id.clone();
        self.is_loading_invites = true;
        cx.notify();

        let task = rt.spawn(async move {
            core.api()
                .get_guild_invites(&guild_id)
                .await
                .map_err(|e| e.to_string())
        });

        cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |modal, cx| {
                modal.is_loading_invites = false;
                match res {
                    Ok(Ok(list)) => modal.invites = list,
                    Ok(Err(err)) => modal.status_message = Some((err, true)),
                    Err(err) => modal.status_message = Some((err.to_string(), true)),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn create_invite_now(&mut self, cx: &mut Context<Self>) {
        let (core, rt) = {
            let b = self.bridge.read(cx);
            (Arc::clone(&b.core), b.rt.clone())
        };
        let guild_id = self.guild_id.clone();

        let task = rt.spawn(async move {
            core.api()
                .create_invite(&guild_id, true, None, None)
                .await
                .map_err(|e| e.to_string())
        });

        cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |modal, cx| {
                match res {
                    Ok(Ok(inv)) => {
                        if !modal.invites.iter().any(|i| i.code == inv.code) {
                            modal.invites.insert(0, inv);
                        }
                        modal.status_message = Some(("Convite gerado.".to_string(), false));
                    }
                    Ok(Err(err)) => modal.status_message = Some((err, true)),
                    Err(err) => modal.status_message = Some((err.to_string(), true)),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn revoke_invite(&mut self, code: String, cx: &mut Context<Self>) {
        let (core, rt) = {
            let b = self.bridge.read(cx);
            (Arc::clone(&b.core), b.rt.clone())
        };
        let guild_id = self.guild_id.clone();

        let task = rt.spawn(async move {
            core.api()
                .delete_invite(&guild_id, &code)
                .await
                .map_err(|e| e.to_string())?;
            Ok::<String, String>(code)
        });

        cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |modal, cx| {
                match res {
                    Ok(Ok(revoked)) => {
                        modal.invites.retain(|i| i.code != revoked);
                        modal.status_message = Some(("Convite revogado.".to_string(), false));
                    }
                    Ok(Err(err)) => modal.status_message = Some((err, true)),
                    Err(err) => modal.status_message = Some((err.to_string(), true)),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn load_emojis(&mut self, cx: &mut Context<Self>) {
        let (core, rt) = {
            let b = self.bridge.read(cx);
            (Arc::clone(&b.core), b.rt.clone())
        };
        let guild_id = self.guild_id.clone();
        self.is_loading_emojis = true;
        cx.notify();

        let task = rt.spawn(async move {
            core.api()
                .get_guild_emojis(&guild_id)
                .await
                .map_err(|e| e.to_string())
        });

        cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |modal, cx| {
                modal.is_loading_emojis = false;
                match res {
                    Ok(Ok(list)) => modal.emojis = list,
                    Ok(Err(err)) => modal.status_message = Some((err, true)),
                    Err(err) => modal.status_message = Some((err.to_string(), true)),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn create_emoji(&mut self, cx: &mut Context<Self>) {
        let name = self.new_emoji_name.trim().replace(' ', "_");
        let url = self.new_emoji_url.trim().to_string();
        if name.is_empty() || url.is_empty() {
            self.status_message = Some(("Informe o nome e a URL da imagem do emoji.".to_string(), true));
            cx.notify();
            return;
        }
        let (core, rt) = {
            let b = self.bridge.read(cx);
            (Arc::clone(&b.core), b.rt.clone())
        };
        let guild_id = self.guild_id.clone();
        self.new_emoji_name.clear();
        self.new_emoji_url.clear();

        let task = rt.spawn(async move {
            let emoji = core
                .api()
                .create_emoji(&guild_id, &name, &url)
                .await
                .map_err(|e| e.to_string())?;
            let _ = core.hydrate().await;
            Ok::<ServerEmoji, String>(emoji)
        });

        cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |modal, cx| {
                match res {
                    Ok(Ok(emoji)) => {
                        modal.emojis.push(emoji);
                        modal.status_message = Some(("Emoji adicionado.".to_string(), false));
                        modal.bridge.update(cx, |b, cx| b.refresh_snapshot(cx));
                    }
                    Ok(Err(err)) => modal.status_message = Some((err, true)),
                    Err(err) => modal.status_message = Some((err.to_string(), true)),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn delete_emoji(&mut self, emoji_id: String, cx: &mut Context<Self>) {
        let (core, rt) = {
            let b = self.bridge.read(cx);
            (Arc::clone(&b.core), b.rt.clone())
        };
        let guild_id = self.guild_id.clone();

        let task = rt.spawn(async move {
            core.api()
                .delete_emoji(&guild_id, &emoji_id)
                .await
                .map_err(|e| e.to_string())?;
            let _ = core.hydrate().await;
            Ok::<String, String>(emoji_id)
        });

        cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |modal, cx| {
                match res {
                    Ok(Ok(id)) => {
                        modal.emojis.retain(|e| e.id != id);
                        modal.status_message = Some(("Emoji removido.".to_string(), false));
                        modal.bridge.update(cx, |b, cx| b.refresh_snapshot(cx));
                    }
                    Ok(Err(err)) => modal.status_message = Some((err, true)),
                    Err(err) => modal.status_message = Some((err.to_string(), true)),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn load_audit_logs(&mut self, cx: &mut Context<Self>) {
        let (core, rt) = {
            let b = self.bridge.read(cx);
            (Arc::clone(&b.core), b.rt.clone())
        };
        let guild_id = self.guild_id.clone();
        let filter = self.audit_filter.clone();
        self.audit_notice = None;
        cx.notify();

        let task = rt.spawn(async move {
            let entries = core
                .api()
                .get_audit_logs(&guild_id, Some(&filter), None)
                .await
                .map_err(|e| e.to_string())?;
            Ok::<(String, Vec<zerovc_core::api::AuditLogEntry>), String>((filter, entries))
        });

        cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |modal, cx| {
                match res {
                    Ok(Ok((requested_filter, entries))) => {
                        if modal.audit_filter == requested_filter {
                            modal.audit_notice = None;
                            modal.audit_logs = entries
                                .into_iter()
                                .map(|e| AuditLogEntry {
                                    id: e.id,
                                    action_type: e.action_type,
                                    actor_name: e
                                        .actor
                                        .as_ref()
                                        .map(audit_user_label)
                                        .unwrap_or(e.actor_id),
                                    target_name: e
                                        .target_user
                                        .as_ref()
                                        .map(audit_user_label)
                                        .or(e.target_id),
                                    detail: format_audit_detail(e.details.as_ref()),
                                    created_at: e.created_at,
                                })
                                .collect();
                        }
                    }
                    Ok(Err(err)) => {
                        modal.audit_logs.clear();
                        modal.audit_notice = Some(err);
                    }
                    Err(err) => {
                        modal.audit_logs.clear();
                        modal.audit_notice = Some(err.to_string());
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn render_sidebar_nav(&self, guild_name: &str, cx: &mut Context<Self>) -> Div {
        let tabs: &[(ServerSettingsTab, &str)] = &[
            (ServerSettingsTab::Perfil, "Perfil do Servidor"),
            (ServerSettingsTab::Cargos, "Cargos"),
            (ServerSettingsTab::Membros, "Membros"),
            (ServerSettingsTab::Convites, "Convites"),
            (ServerSettingsTab::Emojis, "Emojis"),
            (ServerSettingsTab::Auditoria, "Registro de Auditoria"),
        ];

        let mut nav = div()
            .w(px(210.0))
            .h_full()
            .p(px(14.0))
            .bg(rgb(BG_DARKER))
            .border_r_1()
            .border_color(rgba(BORDER_SUBTLE))
            .flex()
            .flex_col()
            .gap(px(4.0))
            .flex_shrink_0()
            .child(
                div()
                    .px(px(8.0))
                    .pb(px(8.0))
                    .text_color(rgb(TEXT_MUTED))
                    .text_xs()
                    .font_weight(FontWeight::BOLD)
                    .overflow_hidden()
                    .child(guild_name.to_uppercase()),
            );

        for (tab, label) in tabs {
            let tab = *tab;
            let active = self.active_tab == tab;
            nav = nav.child(
                div()
                    .id(SharedString::from(format!("srv-tab-{label}")))
                    .px(px(10.0))
                    .py(px(8.0))
                    .rounded(px(6.0))
                    .bg(if active { rgb(BG_ACTIVE) } else { rgba(0x00000000) })
                    .text_color(if active {
                        rgb(TEXT_PRIMARY)
                    } else {
                        rgb(TEXT_SECONDARY)
                    })
                    .text_sm()
                    .font_weight(if active {
                        FontWeight::SEMIBOLD
                    } else {
                        FontWeight::MEDIUM
                    })
                    .cursor_pointer()
                    .hover(|s| s.bg(rgb(BG_HOVER)).text_color(rgb(TEXT_PRIMARY)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.select_tab(tab, cx);
                    }))
                    .child(*label),
            );
        }

        nav
    }

    fn render_perfil_tab(
        &self,
        guild: &Guild,
        is_owner: bool,
        base_url: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let input_focused = self.input_focus.is_focused(window);
        let text_channels: Vec<_> = guild
            .channels
            .iter()
            .filter(|c| c.channel_type == ChannelType::Text)
            .collect();
        let online_count = guild
            .members
            .iter()
            .filter(|m| m.status != UserStatus::Offline)
            .count();

        let preview_name = if self.name_input.trim().is_empty() {
            guild.name.clone()
        } else {
            self.name_input.trim().to_string()
        };
        let preview_icon = if self.icon_url_input.trim().is_empty() {
            None
        } else {
            Some(resolve_media_url(base_url, self.icon_url_input.trim()))
        };
        let preview_banner = if self.banner_url_input.trim().is_empty() {
            None
        } else {
            Some(resolve_media_url(base_url, self.banner_url_input.trim()))
        };
        let has_icon = !self.icon_url_input.trim().is_empty();
        let has_banner = !self.banner_url_input.trim().is_empty();

        let left_col = div()
            .flex_1()
            .flex()
            .flex_col()
            .gap(px(14.0))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.0))
                    .child(
                        div()
                            .text_color(rgb(TEXT_SECONDARY))
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("NOME DO SERVIDOR"),
                    )
                    .child(render_input_box(
                        "srv-name-input",
                        &self.name_input,
                        "Nome do servidor",
                        self.input_focus.clone(),
                        input_focused && self.active_input == ActiveInput::GuildName,
                        cx.listener(|this, _, _, cx| {
                            this.active_input = ActiveInput::GuildName;
                            cx.notify();
                        }),
                        cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                            if ev.keystroke.key == "escape" {
                                this.close(cx);
                                return;
                            }
                            if handle_input_with_clipboard(&mut this.name_input, ev, cx) {
                                this.save_profile(cx);
                            } else {
                                cx.notify();
                            }
                            let _ = window;
                        }),
                    )),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.0))
                    .child(
                        div()
                            .text_color(rgb(TEXT_SECONDARY))
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("ÍCONE DO SERVIDOR"),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .child(div().flex_1().child(render_input_box(
                                "srv-icon-input",
                                &self.icon_url_input,
                                "https://... ou /assets/...",
                                self.input_focus.clone(),
                                input_focused && self.active_input == ActiveInput::GuildIconUrl,
                                cx.listener(|this, _, _, cx| {
                                    this.active_input = ActiveInput::GuildIconUrl;
                                    cx.notify();
                                }),
                                cx.listener(|this, ev: &KeyDownEvent, _, cx| {
                                    if ev.keystroke.key == "escape" {
                                        this.close(cx);
                                        return;
                                    }
                                    if handle_input_with_clipboard(&mut this.icon_url_input, ev, cx)
                                    {
                                        this.save_profile(cx);
                                    } else {
                                        cx.notify();
                                    }
                                }),
                            )))
                            .child(
                                div()
                                    .id("srv-pick-icon-btn")
                                    .h(px(38.0))
                                    .px(px(12.0))
                                    .rounded(px(8.0))
                                    .bg(rgb(BG_ELEVATED))
                                    .text_color(rgb(TEXT_PRIMARY))
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer()
                                    .hover(|s| s.bg(rgb(BG_HOVER)))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        if !this.is_uploading_icon {
                                            this.pick_and_upload_image(UploadTarget::GuildIcon, cx);
                                        }
                                    }))
                                    .child(if self.is_uploading_icon {
                                        "Enviando..."
                                    } else {
                                        "Arquivo"
                                    }),
                            )
                            .when(has_icon, |d| {
                                d.child(
                                    div()
                                        .id("srv-remove-icon-btn")
                                        .h(px(38.0))
                                        .px(px(10.0))
                                        .rounded(px(8.0))
                                        .bg(rgba(0xda373c22))
                                        .text_color(rgb(DND_RED))
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .flex()
                                        .items_center()
                                        .gap(px(4.0))
                                        .cursor_pointer()
                                        .hover(|s| s.bg(rgb(DND_RED)).text_color(rgb(TEXT_PRIMARY)))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.icon_url_input.clear();
                                            cx.notify();
                                        }))
                                        .child(svg_icon("icons/trash-2.svg", 13.0, rgb(DND_RED)))
                                        .child("Remover Ícone"),
                                )
                            }),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.0))
                    .child(
                        div()
                            .text_color(rgb(TEXT_SECONDARY))
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("BANNER DO SERVIDOR"),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .child(div().flex_1().child(render_input_box(
                                "srv-banner-input",
                                &self.banner_url_input,
                                "https://... (opcional)",
                                self.input_focus.clone(),
                                input_focused && self.active_input == ActiveInput::GuildBannerUrl,
                                cx.listener(|this, _, _, cx| {
                                    this.active_input = ActiveInput::GuildBannerUrl;
                                    cx.notify();
                                }),
                                cx.listener(|this, ev: &KeyDownEvent, _, cx| {
                                    if ev.keystroke.key == "escape" {
                                        this.close(cx);
                                        return;
                                    }
                                    if handle_input_with_clipboard(
                                        &mut this.banner_url_input,
                                        ev,
                                        cx,
                                    ) {
                                        this.save_profile(cx);
                                    } else {
                                        cx.notify();
                                    }
                                }),
                            )))
                            .child(
                                div()
                                    .id("srv-pick-banner-btn")
                                    .h(px(38.0))
                                    .px(px(12.0))
                                    .rounded(px(8.0))
                                    .bg(rgb(BG_ELEVATED))
                                    .text_color(rgb(TEXT_PRIMARY))
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer()
                                    .hover(|s| s.bg(rgb(BG_HOVER)))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        if !this.is_uploading_banner {
                                            this.pick_and_upload_image(
                                                UploadTarget::GuildBanner,
                                                cx,
                                            );
                                        }
                                    }))
                                    .child(if self.is_uploading_banner {
                                        "Enviando..."
                                    } else {
                                        "Arquivo"
                                    }),
                            )
                            .when(has_banner, |d| {
                                d.child(
                                    div()
                                        .id("srv-remove-banner-btn")
                                        .h(px(38.0))
                                        .px(px(10.0))
                                        .rounded(px(8.0))
                                        .bg(rgba(0xda373c22))
                                        .text_color(rgb(DND_RED))
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .flex()
                                        .items_center()
                                        .gap(px(4.0))
                                        .cursor_pointer()
                                        .hover(|s| s.bg(rgb(DND_RED)).text_color(rgb(TEXT_PRIMARY)))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.banner_url_input.clear();
                                            cx.notify();
                                        }))
                                        .child(svg_icon("icons/trash-2.svg", 13.0, rgb(DND_RED)))
                                        .child("Remover Banner"),
                                )
                            }),
                    ),
            )
            .child({
                let mut ch_list = div().flex().flex_wrap().gap(px(6.0));
                ch_list = ch_list.child(
                    div()
                        .id("srv-sysch-none")
                        .px(px(10.0))
                        .py(px(5.0))
                        .rounded(px(6.0))
                        .bg(if self.system_channel_id.is_empty() {
                            rgb(BRAND)
                        } else {
                            rgb(BG_DARKEST)
                        })
                        .text_color(rgb(TEXT_PRIMARY))
                        .text_xs()
                        .cursor_pointer()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.system_channel_id.clear();
                            cx.notify();
                        }))
                        .child("Nenhum"),
                );
                for ch in text_channels.into_iter().take(6) {
                    let cid = ch.id.clone();
                    let selected = self.system_channel_id == cid;
                    ch_list = ch_list.child(
                        div()
                            .id(SharedString::from(format!("srv-sysch-{}", ch.id)))
                            .px(px(10.0))
                            .py(px(5.0))
                            .rounded(px(6.0))
                            .bg(if selected { rgb(BRAND) } else { rgb(BG_DARKEST) })
                            .text_color(rgb(TEXT_PRIMARY))
                            .text_xs()
                            .flex()
                            .items_center()
                            .gap(px(4.0))
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.system_channel_id = cid.clone();
                                cx.notify();
                            }))
                            .child(svg_icon("icons/hash.svg", 12.0, rgb(TEXT_SECONDARY)))
                            .child(ch.name.clone()),
                    );
                }

                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.0))
                    .child(
                        div()
                            .text_color(rgb(TEXT_SECONDARY))
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("CANAL DE BOAS-VINDAS"),
                    )
                    .child(ch_list)
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .pt(px(6.0))
                    .child(
                        div()
                            .id("srv-save-profile")
                            .h(px(36.0))
                            .px(px(16.0))
                            .rounded(px(8.0))
                            .bg(rgb(BRAND))
                            .text_color(rgb(TEXT_PRIMARY))
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .hover(|s| s.bg(rgb(BRAND_HOVER)))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.save_profile(cx);
                            }))
                            .child(if self.is_saving_profile {
                                "Salvando..."
                            } else {
                                "Salvar Alterações"
                            }),
                    )
                    .child(
                        div()
                            .id("srv-danger-action")
                            .h(px(36.0))
                            .px(px(14.0))
                            .rounded(px(8.0))
                            .bg(rgba(0xda373c2e))
                            .text_color(rgb(DND_RED))
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .hover(|s| s.bg(rgb(DND_RED)).text_color(rgb(TEXT_PRIMARY)))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.open_delete_or_leave_confirm(is_owner, cx);
                            }))
                            .child(if is_owner {
                                "Excluir Servidor"
                            } else {
                                "Sair do Servidor"
                            }),
                    ),
            );

        let mut banner_box = div()
            .w_full()
            .h(px(96.0))
            .bg(rgb(BRAND))
            .overflow_hidden()
            .relative();
        if let Some(banner_url) = preview_banner {
            banner_box = banner_box.child(
                img(banner_url)
                    .size_full()
                    .object_fit(ObjectFit::Cover),
            );
        }

        let mut icon_box = div()
            .w(px(64.0))
            .h(px(64.0))
            .rounded(px(16.0))
            .bg(rgb(BG_DARKEST))
            .border_4()
            .border_color(rgb(BG_DARKER))
            .overflow_hidden()
            .flex()
            .items_center()
            .justify_center()
            .text_color(rgb(TEXT_PRIMARY))
            .text_lg()
            .font_weight(FontWeight::BOLD)
            .child(initials_for(&preview_name));
        if let Some(icon_url) = preview_icon {
            icon_box = icon_box.child(
                img(icon_url)
                    .size_full()
                    .object_fit(ObjectFit::Cover),
            );
        }

        let right_col = div()
            .w(px(250.0))
            .flex_shrink_0()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(
                div()
                    .text_color(rgb(TEXT_SECONDARY))
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("IDENTIDADE VISUAL"),
            )
            .child(
                div()
                    .rounded(px(12.0))
                    .bg(rgb(BG_DARKER))
                    .border_1()
                    .border_color(rgba(BORDER_SUBTLE))
                    .overflow_hidden()
                    .flex()
                    .flex_col()
                    .child(banner_box)
                    .child(
                        div()
                            .p(px(14.0))
                            .flex()
                            .flex_col()
                            .gap(px(8.0))
                            .child(div().mt(px(-44.0)).child(icon_box))
                            .child(
                                div()
                                    .text_color(rgb(TEXT_PRIMARY))
                                    .text_base()
                                    .font_weight(FontWeight::BOLD)
                                    .child(preview_name),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(12.0))
                                    .text_xs()
                                    .text_color(rgb(TEXT_MUTED))
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(5.0))
                                            .child(
                                                div()
                                                    .w(px(8.0))
                                                    .h(px(8.0))
                                                    .rounded_full()
                                                    .bg(rgb(SPEAKING_GREEN)),
                                            )
                                            .child(format!("{online_count} Online")),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(5.0))
                                            .child(svg_icon(
                                                "icons/users.svg",
                                                13.0,
                                                rgb(TEXT_MUTED),
                                            ))
                                            .child(format!("{} Membros", guild.members.len())),
                                    ),
                            ),
                    ),
            );

        div().flex().gap(px(20.0)).child(left_col).child(right_col)
    }

    fn render_cargos_tab(&self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let input_focused = self.input_focus.is_focused(window);

        let mut swatches = div().flex().flex_wrap().items_center().gap(px(6.0));
        for hex in ROLE_COLOR_PRESETS {
            let color_val = parse_hex_color(hex, BRAND);
            let selected = self.new_role_color.eq_ignore_ascii_case(hex);
            let hex_owned = (*hex).to_string();
            swatches = swatches.child(
                div()
                    .id(SharedString::from(format!("role-swatch-{hex}")))
                    .w(px(20.0))
                    .h(px(20.0))
                    .rounded_full()
                    .bg(rgb(color_val))
                    .border_2()
                    .border_color(if selected {
                        rgb(TEXT_PRIMARY)
                    } else {
                        rgba(0x00000000)
                    })
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.new_role_color = hex_owned.clone();
                        cx.notify();
                    })),
            );
        }

        let create_bar = div()
            .p(px(12.0))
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
                    .gap(px(10.0))
                    .child(div().flex_1().child(render_input_box(
                        "srv-new-role-input",
                        &self.new_role_name,
                        "Nome do novo cargo",
                        self.input_focus.clone(),
                        input_focused && self.active_input == ActiveInput::NewRoleName,
                        cx.listener(|this, _, _, cx| {
                            this.active_input = ActiveInput::NewRoleName;
                            cx.notify();
                        }),
                        cx.listener(|this, ev: &KeyDownEvent, _, cx| {
                            if ev.keystroke.key == "escape" {
                                this.close(cx);
                                return;
                            }
                            if handle_input_with_clipboard(&mut this.new_role_name, ev, cx) {
                                this.create_role(cx);
                            } else {
                                cx.notify();
                            }
                        }),
                    )))
                    .child(
                        div()
                            .id("srv-create-role-btn")
                            .h(px(38.0))
                            .px(px(14.0))
                            .rounded(px(8.0))
                            .bg(rgb(BRAND))
                            .text_color(rgb(TEXT_PRIMARY))
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .flex()
                            .items_center()
                            .justify_center()
                            .gap(px(5.0))
                            .cursor_pointer()
                            .hover(|s| s.bg(rgb(BRAND_HOVER)))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.create_role(cx);
                            }))
                            .child(svg_icon("icons/plus.svg", 13.0, rgb(TEXT_PRIMARY)))
                            .child("Criar Cargo"),
                    ),
            )
            .child(swatches);

        let mut list = div().flex().flex_col().gap(px(8.0));
        if self.is_loading_roles {
            list = list.child(
                div()
                    .text_color(rgb(TEXT_MUTED))
                    .text_sm()
                    .child("Carregando cargos..."),
            );
        } else if self.roles.is_empty() {
            list = list.child(
                div()
                    .text_color(rgb(TEXT_MUTED))
                    .text_sm()
                    .child("Nenhum cargo configurado neste servidor."),
            );
        } else {
            for role in &self.roles {
                let color_hex = parse_hex_color(&role.color, TEXT_MUTED);
                let is_selected = self.selected_role_id.as_deref() == Some(role.id.as_str());
                let role_cloned = role.clone();
                let rid_del = role.id.clone();
                let rname_del = role.name.clone();
                let perm_summary = if (role.permissions & PERM_ADMINISTRATOR) != 0 {
                    "Admin".to_string()
                } else {
                    format!("{} perms", role.permissions.count_ones())
                };

                let mut row = div()
                    .id(SharedString::from(format!("srv-role-{}", role.id)))
                    .p(px(10.0))
                    .rounded(px(8.0))
                    .bg(if is_selected {
                        rgb(BG_ACTIVE)
                    } else {
                        rgb(BG_DARKER)
                    })
                    .border_1()
                    .border_color(if is_selected {
                        rgb(BRAND)
                    } else {
                        rgba(BORDER_SUBTLE)
                    })
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(10.0))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.apply_selected_role(Some(&role_cloned));
                        cx.notify();
                    }))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(10.0))
                            .child(div().w(px(12.0)).h(px(12.0)).rounded_full().bg(rgb(color_hex)))
                            .child(
                                div()
                                    .text_color(rgb(TEXT_PRIMARY))
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(role.name.clone()),
                            )
                            .child(pill_badge(perm_summary, BG_DARKEST, TEXT_MUTED)),
                    );

                if role.name != "@everyone" {
                    row = row.child(
                        div()
                            .id(SharedString::from(format!("srv-del-role-{}", role.id)))
                            .px(px(10.0))
                            .py(px(5.0))
                            .rounded(px(6.0))
                            .bg(rgba(0xda373c22))
                            .text_color(rgb(DND_RED))
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .flex()
                            .items_center()
                            .gap(px(4.0))
                            .cursor_pointer()
                            .hover(|s| s.bg(rgb(DND_RED)).text_color(rgb(TEXT_PRIMARY)))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.confirm_delete_role(rid_del.clone(), rname_del.clone(), cx);
                            }))
                            .child(svg_icon("icons/trash-2.svg", 12.0, rgb(DND_RED)))
                            .child("Excluir"),
                    );
                }
                list = list.child(row);
            }
        }

        let mut container = div().flex().flex_col().gap(px(14.0)).child(create_bar).child(list);

        if let Some(selected_role) = self
            .roles
            .iter()
            .find(|r| self.selected_role_id.as_deref() == Some(r.id.as_str()))
            .cloned()
        {
            let is_everyone = selected_role.name == "@everyone";
            let is_admin = (self.edit_role_permissions & PERM_ADMINISTRATOR) != 0;
            let selected_color = parse_hex_color(&self.edit_role_color, BRAND);

            let mut edit_swatches = div().flex().flex_wrap().items_center().gap(px(6.0));
            for hex in ROLE_COLOR_PRESETS {
                let color_val = parse_hex_color(hex, BRAND);
                let selected = self.edit_role_color.eq_ignore_ascii_case(hex);
                let hex_owned = (*hex).to_string();
                edit_swatches = edit_swatches.child(
                    div()
                        .id(SharedString::from(format!("edit-role-swatch-{hex}")))
                        .w(px(22.0))
                        .h(px(22.0))
                        .rounded_full()
                        .bg(rgb(color_val))
                        .border_2()
                        .border_color(if selected {
                            rgb(TEXT_PRIMARY)
                        } else {
                            rgba(0x00000000)
                        })
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.edit_role_color = hex_owned.clone();
                            cx.notify();
                        })),
                );
            }

            let mut editor = div()
                .p(px(14.0))
                .rounded(px(10.0))
                .bg(rgb(BG_DARKER))
                .border_1()
                .border_color(rgba(BORDER_SUBTLE))
                .flex()
                .flex_col()
                .gap(px(14.0))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(10.0))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(8.0))
                                .child(
                                    div()
                                        .w(px(14.0))
                                        .h(px(14.0))
                                        .rounded_full()
                                        .bg(rgb(selected_color)),
                                )
                                .child(
                                    div()
                                        .text_color(rgb(TEXT_PRIMARY))
                                        .text_sm()
                                        .font_weight(FontWeight::BOLD)
                                        .child(format!("Editar Cargo: {}", selected_role.name)),
                                ),
                        )
                        .child(
                            div()
                                .id("srv-save-role-btn")
                                .h(px(34.0))
                                .px(px(14.0))
                                .rounded(px(8.0))
                                .bg(rgb(SPEAKING_GREEN))
                                .text_color(rgb(TEXT_PRIMARY))
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor_pointer()
                                .hover(|s| s.opacity(0.9))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    if !this.is_saving_role {
                                        this.save_selected_role(cx);
                                    }
                                }))
                                .child(if self.is_saving_role {
                                    "Salvando..."
                                } else {
                                    "Salvar Cargo"
                                }),
                        ),
                );

            // Name input
            editor = editor.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.0))
                    .child(
                        div()
                            .text_color(rgb(TEXT_SECONDARY))
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("NOME DO CARGO"),
                    )
                    .child(if is_everyone {
                        div()
                            .h(px(38.0))
                            .px(px(12.0))
                            .rounded(px(8.0))
                            .bg(rgb(BG_DARKEST))
                            .border_1()
                            .border_color(rgba(BORDER_SUBTLE))
                            .flex()
                            .items_center()
                            .text_sm()
                            .text_color(rgb(TEXT_MUTED))
                            .child("@everyone (cargo padrão não pode ser renomeado)")
                    } else {
                        render_input_box(
                            "srv-edit-role-input",
                            &self.edit_role_name,
                            "Nome do cargo",
                            self.input_focus.clone(),
                            input_focused && self.active_input == ActiveInput::EditRoleName,
                            cx.listener(|this, _, _, cx| {
                                this.active_input = ActiveInput::EditRoleName;
                                cx.notify();
                            }),
                            cx.listener(|this, ev: &KeyDownEvent, _, cx| {
                                if ev.keystroke.key == "escape" {
                                    this.close(cx);
                                    return;
                                }
                                if handle_input_with_clipboard(&mut this.edit_role_name, ev, cx) {
                                    this.save_selected_role(cx);
                                } else {
                                    cx.notify();
                                }
                            }),
                        )
                    }),
            );

            // Color swatches
            editor = editor.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.0))
                    .child(
                        div()
                            .text_color(rgb(TEXT_SECONDARY))
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("COR DO CARGO"),
                    )
                    .child(edit_swatches),
            );

            // Hoist & Mentionable toggles
            editor = editor.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .child(
                        div()
                            .p(px(10.0))
                            .rounded(px(8.0))
                            .bg(rgb(BG_DARKEST))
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
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child("Exibir separadamente"),
                                    )
                                    .child(
                                        div()
                                            .text_color(rgb(TEXT_MUTED))
                                            .text_xs()
                                            .child("Exibir membros deste cargo em categoria própria na lista lateral."),
                                    ),
                            )
                            .child(
                                render_toggle_pill(
                                    "srv-role-hoist-toggle",
                                    self.edit_role_hoist,
                                    is_everyone,
                                )
                                .when(!is_everyone, |d| {
                                    d.on_click(cx.listener(|this, _, _, cx| {
                                        this.edit_role_hoist = !this.edit_role_hoist;
                                        cx.notify();
                                    }))
                                }),
                            ),
                    )
                    .child(
                        div()
                            .p(px(10.0))
                            .rounded(px(8.0))
                            .bg(rgb(BG_DARKEST))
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
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child("Permitir menção"),
                                    )
                                    .child(
                                        div()
                                            .text_color(rgb(TEXT_MUTED))
                                            .text_xs()
                                            .child("Permite que membros usem @cargo no chat para notificar todos."),
                                    ),
                            )
                            .child(
                                render_toggle_pill(
                                    "srv-role-mentionable-toggle",
                                    self.edit_role_mentionable,
                                    false,
                                )
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.edit_role_mentionable = !this.edit_role_mentionable;
                                    cx.notify();
                                })),
                            ),
                    ),
            );

            // Permissions list
            let mut perms_section = div()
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
                                .text_color(rgb(TEXT_SECONDARY))
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .child("PERMISSÕES"),
                        )
                        .when(self.edit_role_permissions != 0 && !is_everyone, |d| {
                            d.child(
                                div()
                                    .id("srv-clear-role-perms")
                                    .px(px(8.0))
                                    .py(px(4.0))
                                    .rounded(px(6.0))
                                    .bg(rgb(BG_DARKEST))
                                    .text_color(rgb(TEXT_SECONDARY))
                                    .text_xs()
                                    .cursor_pointer()
                                    .hover(|s| s.bg(rgb(BG_HOVER)).text_color(rgb(TEXT_PRIMARY)))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.edit_role_permissions = 0;
                                        cx.notify();
                                    }))
                                    .child("Limpar Permissões"),
                            )
                        }),
                );

            for (category, perms) in PERMISSION_GROUPS {
                let mut cat_box = div().flex().flex_col().gap(px(6.0)).child(
                    div()
                        .text_color(rgb(TEXT_PRIMARY))
                        .text_xs()
                        .font_weight(FontWeight::BOLD)
                        .pt(px(4.0))
                        .child(*category),
                );
                for (flag, perm_name, perm_desc) in *perms {
                    let flag_val = *flag;
                    let checked = is_admin || (self.edit_role_permissions & flag_val) != 0;
                    let locked_by_admin = is_admin && flag_val != PERM_ADMINISTRATOR;
                    cat_box = cat_box.child(
                        div()
                            .id(SharedString::from(format!("srv-perm-row-{flag_val}")))
                            .p(px(9.0))
                            .rounded(px(8.0))
                            .bg(rgb(BG_DARKEST))
                            .border_1()
                            .border_color(rgba(BORDER_SUBTLE))
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(12.0))
                            .when(!locked_by_admin, |d| {
                                d.cursor_pointer().on_click(cx.listener(move |this, _, _, cx| {
                                    this.edit_role_permissions ^= flag_val;
                                    cx.notify();
                                }))
                            })
                            .child(
                                div()
                                    .flex_1()
                                    .flex()
                                    .flex_col()
                                    .gap(px(2.0))
                                    .child(
                                        div()
                                            .text_color(rgb(TEXT_PRIMARY))
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child(*perm_name),
                                    )
                                    .child(
                                        div()
                                            .text_color(rgb(TEXT_MUTED))
                                            .text_xs()
                                            .child(*perm_desc),
                                    ),
                            )
                            .child(render_toggle_pill(
                                format!("srv-perm-toggle-{flag_val}"),
                                checked,
                                locked_by_admin,
                            )),
                    );
                }
                perms_section = perms_section.child(cat_box);
            }

            editor = editor.child(perms_section).child(
                div().flex().justify_end().child(
                    div()
                        .id("srv-save-role-btn-bottom")
                        .h(px(36.0))
                        .px(px(16.0))
                        .rounded(px(8.0))
                        .bg(rgb(SPEAKING_GREEN))
                        .text_color(rgb(TEXT_PRIMARY))
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .hover(|s| s.opacity(0.9))
                        .on_click(cx.listener(|this, _, _, cx| {
                            if !this.is_saving_role {
                                this.save_selected_role(cx);
                            }
                        }))
                        .child(if self.is_saving_role {
                            "Salvando..."
                        } else {
                            "Salvar Cargo"
                        }),
                ),
            );

            container = container.child(editor);
        }

        container
    }

    fn render_membros_tab(
        &self,
        guild: &Guild,
        my_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let input_focused = self.input_focus.is_focused(window);
        let q = self.member_search.trim().to_lowercase();
        let everyone_id = guild
            .roles
            .iter()
            .find(|r| r.name == "@everyone")
            .map(|r| r.id.as_str());
        let filtered: Vec<&User> = guild
            .members
            .iter()
            .filter(|m| {
                if let Some(ref role_id) = self.member_role_filter {
                    let is_everyone_filter = everyone_id == Some(role_id.as_str());
                    if !is_everyone_filter {
                        let has_role = m
                            .roles
                            .as_ref()
                            .is_some_and(|rs| rs.iter().any(|r| r.id == *role_id));
                        if !has_role {
                            return false;
                        }
                    }
                }
                if q.is_empty() {
                    return true;
                }
                let dn = m.display_name.as_deref().unwrap_or("").to_lowercase();
                m.username.to_lowercase().contains(&q) || dn.contains(&q)
            })
            .collect();

        let mut role_filter_bar = div().flex().flex_wrap().items_center().gap(px(6.0)).child(
            div()
                .id("srv-member-role-filter-all")
                .px(px(10.0))
                .py(px(5.0))
                .rounded_full()
                .bg(if self.member_role_filter.is_none() {
                    rgb(BRAND)
                } else {
                    rgb(BG_DARKER)
                })
                .border_1()
                .border_color(rgba(BORDER_SUBTLE))
                .text_color(if self.member_role_filter.is_none() {
                    rgb(TEXT_PRIMARY)
                } else {
                    rgb(TEXT_SECONDARY)
                })
                .text_xs()
                .font_weight(FontWeight::SEMIBOLD)
                .cursor_pointer()
                .on_click(cx.listener(|this, _, _, cx| {
                    this.member_role_filter = None;
                    cx.notify();
                }))
                .child("Todos"),
        );

        let mut sorted_roles = guild.roles.clone();
        sorted_roles.sort_by(|a, b| b.position.cmp(&a.position));
        for role in sorted_roles {
            let rid = role.id.clone();
            let active = self.member_role_filter.as_deref() == Some(rid.as_str());
            let color_hex = parse_hex_color(&role.color, TEXT_MUTED);
            role_filter_bar = role_filter_bar.child(
                div()
                    .id(SharedString::from(format!("srv-member-role-filter-{}", role.id)))
                    .px(px(10.0))
                    .py(px(5.0))
                    .rounded_full()
                    .bg(if active { rgb(BRAND) } else { rgb(BG_DARKER) })
                    .border_1()
                    .border_color(rgba(BORDER_SUBTLE))
                    .text_color(if active {
                        rgb(TEXT_PRIMARY)
                    } else {
                        rgb(TEXT_SECONDARY)
                    })
                    .text_xs()
                    .font_weight(FontWeight::MEDIUM)
                    .flex()
                    .items_center()
                    .gap(px(5.0))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.member_role_filter = if active { None } else { Some(rid.clone()) };
                        cx.notify();
                    }))
                    .child(div().w(px(8.0)).h(px(8.0)).rounded_full().bg(rgb(color_hex)))
                    .child(role.name),
            );
        }

        let mut list = div().flex().flex_col().gap(px(8.0));
        for member in &filtered {
            let display = member
                .display_name
                .as_deref()
                .filter(|s| !s.is_empty())
                .unwrap_or(&member.username)
                .to_string();
            let is_owner = member.id == guild.owner_id;
            let is_self = member.id == my_id;

            let mut badges = div().flex().items_center().gap(px(6.0));
            if is_owner {
                badges = badges.child(
                    div()
                        .px(px(8.0))
                        .py(px(2.0))
                        .rounded_full()
                        .bg(rgb(BRAND))
                        .text_color(rgb(TEXT_PRIMARY))
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .flex()
                        .items_center()
                        .gap(px(4.0))
                        .child(svg_icon("icons/crown.svg", 11.0, rgb(TEXT_PRIMARY)))
                        .child("Dono"),
                );
            }
            if let Some(ref roles) = member.roles {
                for r in roles.iter().take(3) {
                    let c = parse_hex_color(&r.color, BG_ACTIVE);
                    badges = badges.child(pill_badge(r.name.clone(), c, TEXT_PRIMARY));
                }
            }

            let mut actions = div().flex().items_center().gap(px(6.0));
            if !is_owner && !is_self {
                let m_mute = (*member).clone();
                let m_kick = (*member).clone();
                let m_ban = (*member).clone();

                actions = actions
                    .child(
                        div()
                            .id(SharedString::from(format!("srv-mute-{}", member.id)))
                            .px(px(8.0))
                            .py(px(5.0))
                            .rounded(px(6.0))
                            .bg(rgb(BG_ELEVATED))
                            .text_color(rgb(TEXT_SECONDARY))
                            .text_xs()
                            .cursor_pointer()
                            .hover(|s| s.bg(rgb(BG_HOVER)).text_color(rgb(TEXT_PRIMARY)))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.mute_target = Some(m_mute.clone());
                                this.mute_duration_secs = 900;
                                cx.notify();
                            }))
                            .child("Silenciar"),
                    )
                    .child(
                        div()
                            .id(SharedString::from(format!("srv-kick-{}", member.id)))
                            .px(px(8.0))
                            .py(px(5.0))
                            .rounded(px(6.0))
                            .bg(rgba(0xda373c22))
                            .text_color(rgb(DND_RED))
                            .text_xs()
                            .cursor_pointer()
                            .hover(|s| s.bg(rgb(DND_RED)).text_color(rgb(TEXT_PRIMARY)))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.confirm_member_moderation(m_kick.clone(), "kick", cx);
                            }))
                            .child("Expulsar"),
                    )
                    .child(
                        div()
                            .id(SharedString::from(format!("srv-ban-{}", member.id)))
                            .px(px(8.0))
                            .py(px(5.0))
                            .rounded(px(6.0))
                            .bg(rgba(0xda373c33))
                            .text_color(rgb(DND_RED))
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .cursor_pointer()
                            .hover(|s| s.bg(rgb(DND_RED)).text_color(rgb(TEXT_PRIMARY)))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.confirm_member_moderation(m_ban.clone(), "ban", cx);
                            }))
                            .child("Banir"),
                    );
            }

            list = list.child(
                div()
                    .p(px(10.0))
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
                            .flex()
                            .items_center()
                            .gap(px(10.0))
                            .child(avatar_circle(
                                &display,
                                member.avatar_url.as_deref(),
                                36.0,
                                false,
                                Some(member.status),
                            ))
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(2.0))
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(8.0))
                                            .child(
                                                div()
                                                    .text_color(rgb(TEXT_PRIMARY))
                                                    .text_sm()
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .child(display),
                                            )
                                            .child(badges),
                                    )
                                    .child(
                                        div()
                                            .text_color(rgb(TEXT_MUTED))
                                            .text_xs()
                                            .child(format!(
                                                "@{} • {}",
                                                member.username,
                                                status_label(member.status)
                                            )),
                                    ),
                            ),
                    )
                    .child(actions),
            );
        }

        if filtered.is_empty() {
            list = list.child(
                div()
                    .p(px(16.0))
                    .rounded(px(8.0))
                    .bg(rgb(BG_DARKER))
                    .text_color(rgb(TEXT_MUTED))
                    .text_sm()
                    .child("Nenhum membro encontrado com os filtros atuais."),
            );
        }

        div()
            .flex()
            .flex_col()
            .gap(px(12.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(12.0))
                    .child(div().flex_1().child(render_input_box(
                        "srv-member-search",
                        &self.member_search,
                        "Buscar membro por nome ou @usuário",
                        self.input_focus.clone(),
                        input_focused && self.active_input == ActiveInput::MemberSearch,
                        cx.listener(|this, _, _, cx| {
                            this.active_input = ActiveInput::MemberSearch;
                            cx.notify();
                        }),
                        cx.listener(|this, ev: &KeyDownEvent, _, cx| {
                            if ev.keystroke.key == "escape" {
                                this.close(cx);
                                return;
                            }
                            handle_input_with_clipboard(&mut this.member_search, ev, cx);
                            cx.notify();
                        }),
                    )))
                    .child(pill_badge(
                        format!("{}/{} membros", filtered.len(), guild.members.len()),
                        BG_DARKER,
                        TEXT_SECONDARY,
                    )),
            )
            .child(role_filter_bar)
            .child(list)
    }

    fn render_convites_tab(
        &self,
        base_url: &str,
        streamer_mode: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let mut container = div()
            .flex()
            .flex_col()
            .gap(px(12.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_color(rgb(TEXT_SECONDARY))
                            .text_xs()
                            .child("Links de convite ativos para este servidor."),
                    )
                    .child(
                        div()
                            .id("srv-create-invite-btn")
                            .h(px(34.0))
                            .px(px(14.0))
                            .rounded(px(8.0))
                            .bg(rgb(BRAND))
                            .text_color(rgb(TEXT_PRIMARY))
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .flex()
                            .items_center()
                            .justify_center()
                            .gap(px(5.0))
                            .cursor_pointer()
                            .hover(|s| s.bg(rgb(BRAND_HOVER)))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.create_invite_now(cx);
                            }))
                            .child(svg_icon("icons/plus.svg", 13.0, rgb(TEXT_PRIMARY)))
                            .child("Gerar Novo Convite"),
                    ),
            );

        if self.is_loading_invites {
            return container.child(
                div()
                    .text_color(rgb(TEXT_MUTED))
                    .text_sm()
                    .child("Carregando convites..."),
            );
        }

        if self.invites.is_empty() {
            return container.child(
                div()
                    .p(px(16.0))
                    .rounded(px(10.0))
                    .bg(rgb(BG_DARKER))
                    .text_color(rgb(TEXT_MUTED))
                    .text_sm()
                    .child("Nenhum convite ativo encontrado."),
            );
        }

        let mut list = div().flex().flex_col().gap(px(8.0));
        for inv in &self.invites {
            let full_url = format_invite_url(base_url, &inv.code);
            let display_url = if streamer_mode {
                format_invite_url(base_url, "••••••••••")
            } else {
                full_url.clone()
            };
            let url_copy = full_url;
            let code_copy = inv.code.clone();
            let code_del = inv.code.clone();
            let copied = self.copied_invite_code.as_deref() == Some(inv.code.as_str());
            let creator_label = inv
                .creator
                .as_ref()
                .map(|u| format!("@{}", u.username))
                .unwrap_or_else(|| "Servidor".to_string());
            let uses_label = match inv.max_uses {
                Some(max) => format!("{}/{} usos", inv.uses, max),
                None => format!("{} usos", inv.uses),
            };

            list = list.child(
                div()
                    .p(px(12.0))
                    .rounded(px(8.0))
                    .bg(rgb(BG_DARKER))
                    .border_1()
                    .border_color(rgba(BORDER_SUBTLE))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(10.0))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(2.0))
                            .child(
                                div()
                                    .text_color(rgb(TEXT_PRIMARY))
                                    .text_sm()
                                    .font_weight(FontWeight::BOLD)
                                    .child(display_url),
                            )
                            .child(
                                div()
                                    .text_color(rgb(TEXT_MUTED))
                                    .text_xs()
                                    .child(format!("Criado por {creator_label} • {uses_label}")),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .child(
                                div()
                                    .id(SharedString::from(format!("srv-copy-inv-{}", inv.code)))
                                    .px(px(10.0))
                                    .py(px(6.0))
                                    .rounded(px(6.0))
                                    .bg(if copied {
                                        rgb(SPEAKING_GREEN)
                                    } else {
                                        rgb(BRAND)
                                    })
                                    .text_color(rgb(TEXT_PRIMARY))
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .flex()
                                    .items_center()
                                    .gap(px(4.0))
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        cx.write_to_clipboard(ClipboardItem::new_string(
                                            url_copy.clone(),
                                        ));
                                        this.copied_invite_code = Some(code_copy.clone());
                                        cx.notify();
                                    }))
                                    .child(svg_icon(
                                        if copied { "icons/check.svg" } else { "icons/copy.svg" },
                                        12.0,
                                        rgb(TEXT_PRIMARY),
                                    ))
                                    .child(if copied { "Copiado!" } else { "Copiar" }),
                            )
                            .child(
                                div()
                                    .id(SharedString::from(format!("srv-rev-inv-{}", inv.code)))
                                    .px(px(10.0))
                                    .py(px(6.0))
                                    .rounded(px(6.0))
                                    .bg(rgba(0xda373c22))
                                    .text_color(rgb(DND_RED))
                                    .text_xs()
                                    .flex()
                                    .items_center()
                                    .gap(px(4.0))
                                    .cursor_pointer()
                                    .hover(|s| s.bg(rgb(DND_RED)).text_color(rgb(TEXT_PRIMARY)))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.revoke_invite(code_del.clone(), cx);
                                    }))
                                    .child(svg_icon("icons/trash-2.svg", 12.0, rgb(DND_RED)))
                                    .child("Revogar"),
                            ),
                    ),
            );
        }

        container = container.child(list);
        container
    }

    fn render_emojis_tab(&self, base_url: &str, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let input_focused = self.input_focus.is_focused(window);

        let header_row = div()
            .flex()
            .items_center()
            .justify_between()
            .child(
                div()
                    .text_color(rgb(TEXT_SECONDARY))
                    .text_xs()
                    .child("Adicione até 50 emojis exclusivos para usar no chat com :nome:."),
            )
            .child(pill_badge(
                format!("{}/50", self.emojis.len()),
                BG_DARKER,
                TEXT_SECONDARY,
            ));

        let add_bar = div()
            .p(px(12.0))
            .rounded(px(10.0))
            .bg(rgb(BG_DARKER))
            .border_1()
            .border_color(rgba(BORDER_SUBTLE))
            .flex()
            .items_center()
            .gap(px(8.0))
            .child(div().w(px(140.0)).child(render_input_box(
                "srv-emoji-name",
                &self.new_emoji_name,
                "nome_emoji",
                self.input_focus.clone(),
                input_focused && self.active_input == ActiveInput::NewEmojiName,
                cx.listener(|this, _, _, cx| {
                    this.active_input = ActiveInput::NewEmojiName;
                    cx.notify();
                }),
                cx.listener(|this, ev: &KeyDownEvent, _, cx| {
                    if ev.keystroke.key == "escape" {
                        this.close(cx);
                        return;
                    }
                    if handle_input_with_clipboard(&mut this.new_emoji_name, ev, cx) {
                        this.create_emoji(cx);
                    } else {
                        cx.notify();
                    }
                }),
            )))
            .child(div().flex_1().child(render_input_box(
                "srv-emoji-url",
                &self.new_emoji_url,
                "URL da imagem do emoji",
                self.input_focus.clone(),
                input_focused && self.active_input == ActiveInput::NewEmojiUrl,
                cx.listener(|this, _, _, cx| {
                    this.active_input = ActiveInput::NewEmojiUrl;
                    cx.notify();
                }),
                cx.listener(|this, ev: &KeyDownEvent, _, cx| {
                    if ev.keystroke.key == "escape" {
                        this.close(cx);
                        return;
                    }
                    if handle_input_with_clipboard(&mut this.new_emoji_url, ev, cx) {
                        this.create_emoji(cx);
                    } else {
                        cx.notify();
                    }
                }),
            )))
            .child(
                div()
                    .id("srv-pick-emoji-btn")
                    .h(px(38.0))
                    .px(px(12.0))
                    .rounded(px(8.0))
                    .bg(rgb(BG_ELEVATED))
                    .text_color(rgb(TEXT_PRIMARY))
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .hover(|s| s.bg(rgb(BG_HOVER)))
                    .on_click(cx.listener(|this, _, _, cx| {
                        if !this.is_uploading_emoji {
                            this.pick_and_upload_image(UploadTarget::Emoji, cx);
                        }
                    }))
                    .child(if self.is_uploading_emoji {
                        "Enviando..."
                    } else {
                        "Arquivo"
                    }),
            )
            .child(
                div()
                    .id("srv-add-emoji-btn")
                    .h(px(38.0))
                    .px(px(14.0))
                    .rounded(px(8.0))
                    .bg(rgb(BRAND))
                    .text_color(rgb(TEXT_PRIMARY))
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap(px(5.0))
                    .cursor_pointer()
                    .hover(|s| s.bg(rgb(BRAND_HOVER)))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.create_emoji(cx);
                    }))
                    .child(svg_icon("icons/plus.svg", 13.0, rgb(TEXT_PRIMARY)))
                    .child("Adicionar"),
            );

        let mut list = div().flex().flex_col().gap(px(8.0));
        if self.is_loading_emojis {
            list = list.child(
                div()
                    .text_color(rgb(TEXT_MUTED))
                    .text_sm()
                    .child("Carregando emojis..."),
            );
        } else if self.emojis.is_empty() {
            list = list.child(
                div()
                    .p(px(16.0))
                    .rounded(px(10.0))
                    .bg(rgb(BG_DARKER))
                    .text_color(rgb(TEXT_MUTED))
                    .text_sm()
                    .child("Nenhum emoji personalizado cadastrado."),
            );
        } else {
            for emoji in &self.emojis {
                let resolved = resolve_media_url(base_url, &emoji.image_url);
                let eid = emoji.id.clone();
                list = list.child(
                    div()
                        .p(px(10.0))
                        .rounded(px(8.0))
                        .bg(rgb(BG_DARKER))
                        .border_1()
                        .border_color(rgba(BORDER_SUBTLE))
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(10.0))
                                .child(
                                    img(resolved)
                                        .w(px(32.0))
                                        .h(px(32.0))
                                        .rounded(px(6.0))
                                        .object_fit(ObjectFit::Contain),
                                )
                                .child(
                                    div()
                                        .text_color(rgb(TEXT_PRIMARY))
                                        .text_sm()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .child(format!(":{}:", emoji.name)),
                                ),
                        )
                        .child(
                            div()
                                .id(SharedString::from(format!("srv-del-emoji-{}", emoji.id)))
                                .px(px(10.0))
                                .py(px(5.0))
                                .rounded(px(6.0))
                                .bg(rgba(0xda373c22))
                                .text_color(rgb(DND_RED))
                                .text_xs()
                                .flex()
                                .items_center()
                                .gap(px(4.0))
                                .cursor_pointer()
                                .hover(|s| s.bg(rgb(DND_RED)).text_color(rgb(TEXT_PRIMARY)))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.delete_emoji(eid.clone(), cx);
                                }))
                                .child(svg_icon("icons/trash-2.svg", 12.0, rgb(DND_RED)))
                                .child("Remover"),
                        ),
                );
            }
        }

        div()
            .flex()
            .flex_col()
            .gap(px(12.0))
            .child(header_row)
            .child(add_bar)
            .child(list)
    }

    fn render_auditoria_tab(&self, cx: &mut Context<Self>) -> Div {
        let mut filters = div().flex().flex_wrap().gap(px(6.0));
        for (val, label) in AUDIT_FILTERS {
            let active = self.audit_filter == *val;
            let val_owned = (*val).to_string();
            filters = filters.child(
                div()
                    .id(SharedString::from(format!("srv-audit-filter-{val}")))
                    .px(px(10.0))
                    .py(px(5.0))
                    .rounded(px(6.0))
                    .bg(if active { rgb(BRAND) } else { rgb(BG_DARKER) })
                    .text_color(if active {
                        rgb(TEXT_PRIMARY)
                    } else {
                        rgb(TEXT_SECONDARY)
                    })
                    .text_xs()
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.audit_filter = val_owned.clone();
                        this.load_audit_logs(cx);
                    }))
                    .child(*label),
            );
        }

        let mut body = div()
            .flex()
            .flex_col()
            .gap(px(12.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(10.0))
                    .child(filters)
                    .child(
                        div()
                            .id("srv-audit-refresh")
                            .px(px(10.0))
                            .py(px(6.0))
                            .rounded(px(6.0))
                            .bg(rgb(BG_DARKER))
                            .text_color(rgb(TEXT_SECONDARY))
                            .text_xs()
                            .flex()
                            .items_center()
                            .gap(px(5.0))
                            .cursor_pointer()
                            .hover(|s| s.bg(rgb(BG_HOVER)).text_color(rgb(TEXT_PRIMARY)))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.load_audit_logs(cx);
                            }))
                            .child(svg_icon("icons/refresh-cw.svg", 12.0, rgb(TEXT_SECONDARY)))
                            .child("Atualizar"),
                    ),
            );

        if let Some(ref notice) = self.audit_notice {
            body = body.child(
                div()
                    .p(px(12.0))
                    .rounded(px(8.0))
                    .bg(rgb(BG_DARKER))
                    .border_1()
                    .border_color(rgba(BORDER_SUBTLE))
                    .text_color(rgb(TEXT_MUTED))
                    .text_xs()
                    .child(notice.clone()),
            );
        }

        if self.audit_logs.is_empty() {
            body = body.child(
                div()
                    .p(px(18.0))
                    .rounded(px(10.0))
                    .bg(rgb(BG_DARKER))
                    .text_color(rgb(TEXT_MUTED))
                    .text_sm()
                    .child("Nenhum registro de auditoria disponível."),
            );
        } else {
            let mut list = div().flex().flex_col().gap(px(8.0));
            for entry in &self.audit_logs {
                let target = entry
                    .target_name
                    .as_deref()
                    .map(|t| format!(" → {t}"))
                    .unwrap_or_default();
                list = list.child(
                    div()
                        .p(px(10.0))
                        .rounded(px(8.0))
                        .bg(rgb(BG_DARKER))
                        .border_1()
                        .border_color(rgba(BORDER_SUBTLE))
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
                                        .text_color(rgb(TEXT_PRIMARY))
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .child(format!("{}{} ({})", entry.actor_name, target, entry.action_type)),
                                )
                                .child(
                                    div()
                                        .text_color(rgb(TEXT_SECONDARY))
                                        .text_xs()
                                        .child(entry.detail.clone()),
                                ),
                        )
                        .child(
                            div()
                                .text_color(rgb(TEXT_MUTED))
                                .text_xs()
                                .child(entry.created_at.clone()),
                        ),
                );
            }
            body = body.child(list);
        }

        body
    }
}

impl Render for ServerSettingsModal {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (base_url, my_id, streamer_mode) = {
            let b = self.bridge.read(cx);
            (
                b.base_url.clone(),
                b.snapshot
                    .current_user
                    .as_ref()
                    .map(|u| u.id.clone())
                    .unwrap_or_default(),
                b.is_streamer_mode(),
            )
        };
        let guild = self.current_guild(cx);

        let guild_name = guild
            .as_ref()
            .map(|g| g.name.clone())
            .unwrap_or_else(|| "Servidor".to_string());
        let is_owner = guild
            .as_ref()
            .map(|g| g.owner_id == my_id)
            .unwrap_or(false);

        let tab_title = match self.active_tab {
            ServerSettingsTab::Perfil => "Perfil do Servidor",
            ServerSettingsTab::Cargos => "Cargos",
            ServerSettingsTab::Membros => "Membros",
            ServerSettingsTab::Convites => "Convites",
            ServerSettingsTab::Emojis => "Emojis",
            ServerSettingsTab::Auditoria => "Registro de Auditoria",
        };

        let content_body = match (self.active_tab, guild.as_ref()) {
            (_, None) => div()
                .text_color(rgb(TEXT_MUTED))
                .text_sm()
                .child("Nenhum servidor selecionado."),
            (ServerSettingsTab::Perfil, Some(g)) => {
                self.render_perfil_tab(g, is_owner, &base_url, window, cx)
            }
            (ServerSettingsTab::Cargos, Some(_)) => self.render_cargos_tab(window, cx),
            (ServerSettingsTab::Membros, Some(g)) => {
                self.render_membros_tab(g, &my_id, window, cx)
            }
            (ServerSettingsTab::Convites, Some(_)) => {
                self.render_convites_tab(&base_url, streamer_mode, cx)
            }
            (ServerSettingsTab::Emojis, Some(_)) => self.render_emojis_tab(&base_url, window, cx),
            (ServerSettingsTab::Auditoria, Some(_)) => self.render_auditoria_tab(cx),
        };

        let mut right_pane = div()
            .flex_1()
            .h_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(
                div()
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
                            .child(tab_title),
                    )
                    .child(
                        div()
                            .id("srv-settings-close")
                            .w(px(30.0))
                            .h(px(30.0))
                            .rounded(px(6.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_color(rgb(TEXT_MUTED))
                            .cursor_pointer()
                            .hover(|s| s.bg(rgb(BG_HOVER)).text_color(rgb(TEXT_PRIMARY)))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.close(cx);
                            }))
                            .child(svg_icon("icons/x.svg", 15.0, rgb(TEXT_MUTED))),
                    ),
            );

        if let Some((ref msg, is_err)) = self.status_message {
            right_pane = right_pane.child(
                div()
                    .mx(px(20.0))
                    .mt(px(12.0))
                    .p(px(10.0))
                    .rounded(px(8.0))
                    .bg(if is_err {
                        rgba(0xda373c22)
                    } else {
                        rgba(0x23a55a22)
                    })
                    .text_color(if is_err {
                        rgb(DND_RED)
                    } else {
                        rgb(SPEAKING_GREEN)
                    })
                    .text_xs()
                    .child(msg.clone()),
            );
        }

        right_pane = right_pane.child(
            div()
                .id("srv-settings-scroll")
                .flex_1()
                .p(px(20.0))
                .overflow_y_scroll()
                .child(content_body),
        );

        let mut card = div()
            .id("srv-settings-card")
            .track_focus(&self.modal_focus)
            .relative()
            .w(px(900.0))
            .max_w(px(960.0))
            .h(px(620.0))
            .rounded(px(14.0))
            .bg(rgb(BG_DARK))
            .border_1()
            .border_color(rgba(BORDER_SUBTLE))
            .overflow_hidden()
            .flex()
            .flex_row()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, _, cx| {
                if ev.keystroke.key == "escape" {
                    cx.stop_propagation();
                    if this.mute_target.is_some() {
                        this.mute_target = None;
                        cx.notify();
                    } else if this.confirm_dialog.is_none() {
                        this.close(cx);
                    }
                } else if this.confirm_dialog.is_none() && this.mute_target.is_none() {
                    if let Some(buf) = this.active_input_buf_mut() {
                        handle_input_with_clipboard(buf, ev, cx);
                        cx.notify();
                    }
                }
            }))
            .child(self.render_sidebar_nav(&guild_name, cx))
            .child(right_pane);

        if let Some(ref target) = self.mute_target {
            let member = target.clone();
            let username = member.username.clone();
            let selected_secs = self.mute_duration_secs;

            let mut duration_grid = div().flex().flex_wrap().gap(px(8.0));
            for (label, secs) in MUTE_DURATIONS {
                let secs_val = *secs;
                let selected = selected_secs == secs_val;
                let is_perm = secs_val < 0;
                duration_grid = duration_grid.child(
                    div()
                        .id(SharedString::from(format!("srv-mute-dur-{secs_val}")))
                        .px(px(12.0))
                        .py(px(8.0))
                        .rounded(px(8.0))
                        .bg(if selected {
                            if is_perm {
                                rgb(DND_RED)
                            } else {
                                rgb(BRAND)
                            }
                        } else {
                            rgb(BG_DARKER)
                        })
                        .border_1()
                        .border_color(if selected {
                            rgb(TEXT_PRIMARY)
                        } else {
                            rgba(BORDER_SUBTLE)
                        })
                        .text_color(if is_perm && !selected {
                            rgb(DND_RED)
                        } else {
                            rgb(TEXT_PRIMARY)
                        })
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.mute_duration_secs = secs_val;
                            cx.notify();
                        }))
                        .child(*label),
                );
            }

            let mute_overlay = div()
                .id("srv-mute-overlay")
                .absolute()
                .inset_0()
                .occlude()
                .bg(rgba(0x0000009e))
                .flex()
                .items_center()
                .justify_center()
                .on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                    cx.stop_propagation();
                    this.mute_target = None;
                    cx.notify();
                }))
                .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                .child(
                    div()
                        .id("srv-mute-card")
                        .w(px(400.0))
                        .p(px(20.0))
                        .rounded(px(12.0))
                        .bg(rgb(BG_DARK))
                        .border_1()
                        .border_color(rgba(BORDER_SUBTLE))
                        .flex()
                        .flex_col()
                        .gap(px(14.0))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .child(
                                    div()
                                        .text_color(rgb(TEXT_PRIMARY))
                                        .text_base()
                                        .font_weight(FontWeight::BOLD)
                                        .child(format!("Silenciar @{username}")),
                                )
                                .child(
                                    div()
                                        .id("srv-mute-close")
                                        .w(px(28.0))
                                        .h(px(28.0))
                                        .rounded(px(6.0))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .cursor_pointer()
                                        .hover(|s| s.bg(rgb(BG_HOVER)))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.mute_target = None;
                                            cx.notify();
                                        }))
                                        .child(svg_icon("icons/x.svg", 14.0, rgb(TEXT_MUTED))),
                                ),
                        )
                        .child(
                            div()
                                .text_color(rgb(TEXT_MUTED))
                                .text_xs()
                                .child("Escolha a duração do silenciamento:"),
                        )
                        .child(duration_grid)
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_end()
                                .gap(px(8.0))
                                .child(
                                    div()
                                        .id("srv-mute-cancel")
                                        .h(px(36.0))
                                        .px(px(14.0))
                                        .rounded(px(8.0))
                                        .bg(rgb(BG_DARKER))
                                        .text_color(rgb(TEXT_SECONDARY))
                                        .text_xs()
                                        .font_weight(FontWeight::MEDIUM)
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .cursor_pointer()
                                        .hover(|s| s.bg(rgb(BG_HOVER)).text_color(rgb(TEXT_PRIMARY)))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.mute_target = None;
                                            cx.notify();
                                        }))
                                        .child("Cancelar"),
                                )
                                .child(
                                    div()
                                        .id("srv-mute-confirm")
                                        .h(px(36.0))
                                        .px(px(16.0))
                                        .rounded(px(8.0))
                                        .bg(if selected_secs == 0 {
                                            rgb(SPEAKING_GREEN)
                                        } else {
                                            rgb(DND_RED)
                                        })
                                        .text_color(rgb(TEXT_PRIMARY))
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .cursor_pointer()
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            let m = member.clone();
                                            let dur = this.mute_duration_secs;
                                            this.mute_target = None;
                                            this.execute_mute_member(&m, dur, cx);
                                        }))
                                        .child(if selected_secs == 0 {
                                            "Remover Mute"
                                        } else {
                                            "Confirmar"
                                        }),
                                ),
                        ),
                );
            card = card.child(mute_overlay);
        }

        if let Some(ref dialog) = self.confirm_dialog {
            card = card.child(dialog.clone());
        }

        card
    }
}

// ============================================================================
// CreateServerModal
// ============================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CreateServerTab {
    Create,
    Join,
}

pub struct CreateServerModal {
    bridge: Entity<AppBridge>,
    mode: CreateServerTab,
    name_input: String,
    invite_input: String,
    is_joining: bool,
    local_error: Option<String>,
    focus: FocusHandle,
    _sub: Subscription,
}

impl Focusable for CreateServerModal {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl CreateServerModal {
    pub fn new(bridge: Entity<AppBridge>, cx: &mut Context<Self>) -> Self {
        let _sub = cx.observe(&bridge, |_, _, cx| cx.notify());
        Self {
            bridge,
            mode: CreateServerTab::Create,
            name_input: String::new(),
            invite_input: String::new(),
            is_joining: false,
            local_error: None,
            focus: cx.focus_handle(),
            _sub,
        }
    }

    fn submit_create(&mut self, cx: &mut Context<Self>) {
        self.local_error = None;
        let name = self.name_input.clone();
        self.bridge.update(cx, |b, cx| b.create_guild(name, cx));
    }

    fn submit_join(&mut self, cx: &mut Context<Self>) {
        if self.is_joining {
            return;
        }
        let code = extract_invite_code(&self.invite_input);
        if code.is_empty() {
            self.local_error = Some("Informe o código ou link do convite.".to_string());
            cx.notify();
            return;
        }
        self.local_error = None;
        self.is_joining = true;
        cx.notify();

        let (core, rt) = {
            let b = self.bridge.read(cx);
            (Arc::clone(&b.core), b.rt.clone())
        };

        let task = rt.spawn(async move {
            let guild_id = core
                .api()
                .join_invite(&code)
                .await
                .map_err(|e| e.to_string())?;
            let _ = core.hydrate().await;
            Ok::<String, String>(guild_id)
        });

        cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |modal, cx| {
                modal.is_joining = false;
                match res {
                    Ok(Ok(guild_id)) => {
                        modal.bridge.update(cx, |b, cx| {
                            b.modal_error = None;
                            b.refresh_snapshot(cx);
                            if !guild_id.is_empty() {
                                b.select_guild(guild_id, cx);
                            }
                            b.close_modal(cx);
                        });
                    }
                    Ok(Err(err)) => {
                        modal.local_error = Some(err);
                    }
                    Err(err) => {
                        modal.local_error = Some(err.to_string());
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn close(&self, cx: &mut Context<Self>) {
        self.bridge.update(cx, |b, cx| b.close_modal(cx));
    }
}

impl Render for CreateServerModal {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let modal_err = self.local_error.clone().or_else(|| self.bridge.read(cx).modal_error.clone());
        let focused = self.focus.is_focused(window);
        let is_create = self.mode == CreateServerTab::Create;

        let mut card = div()
            .id("create-server-card")
            .track_focus(&self.focus)
            .w(px(440.0))
            .p(px(20.0))
            .rounded(px(12.0))
            .bg(rgb(BG_DARK))
            .border_1()
            .border_color(rgba(BORDER_SUBTLE))
            .flex()
            .flex_col()
            .gap(px(14.0))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, _, cx| {
                if ev.keystroke.key == "escape" {
                    this.close(cx);
                }
            }))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_color(rgb(TEXT_PRIMARY))
                            .text_base()
                            .font_weight(FontWeight::BOLD)
                            .child(if is_create {
                                "Criar Servidor"
                            } else {
                                "Entrar com Convite"
                            }),
                    )
                    .child(
                        div()
                            .id("create-server-close")
                            .w(px(28.0))
                            .h(px(28.0))
                            .rounded(px(6.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_color(rgb(TEXT_MUTED))
                            .cursor_pointer()
                            .hover(|s| s.bg(rgb(BG_HOVER)).text_color(rgb(TEXT_PRIMARY)))
                            .on_click(cx.listener(|this, _, _, cx| this.close(cx)))
                            .child(svg_icon("icons/x.svg", 15.0, rgb(TEXT_MUTED))),
                    ),
            )
            .child(
                div()
                    .flex()
                    .gap(px(8.0))
                    .child(
                        div()
                            .id("create-server-tab-create")
                            .flex_1()
                            .h(px(34.0))
                            .rounded(px(8.0))
                            .bg(if is_create { rgb(BRAND) } else { rgb(BG_DARKER) })
                            .text_color(if is_create {
                                rgb(TEXT_PRIMARY)
                            } else {
                                rgb(TEXT_SECONDARY)
                            })
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.mode = CreateServerTab::Create;
                                this.local_error = None;
                                cx.notify();
                            }))
                            .child("Criar Servidor"),
                    )
                    .child(
                        div()
                            .id("create-server-tab-join")
                            .flex_1()
                            .h(px(34.0))
                            .rounded(px(8.0))
                            .bg(if !is_create { rgb(BRAND) } else { rgb(BG_DARKER) })
                            .text_color(if !is_create {
                                rgb(TEXT_PRIMARY)
                            } else {
                                rgb(TEXT_SECONDARY)
                            })
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.mode = CreateServerTab::Join;
                                this.local_error = None;
                                cx.notify();
                            }))
                            .child("Entrar com Convite"),
                    ),
            );

        if is_create {
            card = card
                .child(
                    div()
                        .text_color(rgb(TEXT_MUTED))
                        .text_xs()
                        .child("Dê um nome ao seu novo servidor ZeroVC."),
                )
                .child(render_input_box(
                    "create-server-input",
                    &self.name_input,
                    "Nome do servidor",
                    self.focus.clone(),
                    focused,
                    |_, _, _| {},
                    cx.listener(|this, ev: &KeyDownEvent, _, cx| {
                        if ev.keystroke.key == "escape" {
                            this.close(cx);
                            return;
                        }
                        if handle_input_with_clipboard(&mut this.name_input, ev, cx) {
                            this.submit_create(cx);
                        } else {
                            cx.notify();
                        }
                    }),
                ))
                .child(
                    div()
                        .id("create-server-submit")
                        .h(px(38.0))
                        .rounded(px(8.0))
                        .bg(rgb(BRAND))
                        .text_color(rgb(TEXT_PRIMARY))
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .hover(|s| s.bg(rgb(BRAND_HOVER)))
                        .on_click(cx.listener(|this, _, _, cx| this.submit_create(cx)))
                        .child("Criar Servidor"),
                );
        } else {
            card = card
                .child(
                    div()
                        .text_color(rgb(TEXT_MUTED))
                        .text_xs()
                        .child("Cole um código ou link de convite (ex: https://.../invite/abc123)."),
                )
                .child(render_input_box(
                    "join-server-input",
                    &self.invite_input,
                    "Código ou URL do convite",
                    self.focus.clone(),
                    focused,
                    |_, _, _| {},
                    cx.listener(|this, ev: &KeyDownEvent, _, cx| {
                        if ev.keystroke.key == "escape" {
                            this.close(cx);
                            return;
                        }
                        if handle_input_with_clipboard(&mut this.invite_input, ev, cx) {
                            this.submit_join(cx);
                        } else {
                            cx.notify();
                        }
                    }),
                ))
                .child(
                    div()
                        .id("join-server-submit")
                        .h(px(38.0))
                        .rounded(px(8.0))
                        .bg(rgb(SPEAKING_GREEN))
                        .text_color(rgb(TEXT_PRIMARY))
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .hover(|s| s.opacity(0.9))
                        .on_click(cx.listener(|this, _, _, cx| this.submit_join(cx)))
                        .child(if self.is_joining {
                            "Entrando..."
                        } else {
                            "Entrar no Servidor"
                        }),
                );
        }

        if let Some(err) = modal_err {
            card = card.child(
                div()
                    .p(px(10.0))
                    .rounded(px(6.0))
                    .bg(rgba(0xda373c22))
                    .text_color(rgb(DND_RED))
                    .text_xs()
                    .child(err),
            );
        }

        card
    }
}

// ============================================================================
// CreateChannelModal
// ============================================================================

pub struct CreateChannelModal {
    bridge: Entity<AppBridge>,
    guild_id: String,
    channel_type: ChannelType,
    name_input: String,
    is_private: bool,
    is_submitting: bool,
    local_error: Option<String>,
    focus: FocusHandle,
    _sub: Subscription,
}

impl Focusable for CreateChannelModal {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl CreateChannelModal {
    pub fn new(bridge: Entity<AppBridge>, guild_id: String, cx: &mut Context<Self>) -> Self {
        let _sub = cx.observe(&bridge, |_, _, cx| cx.notify());
        Self {
            bridge,
            guild_id,
            channel_type: ChannelType::Text,
            name_input: String::new(),
            is_private: false,
            is_submitting: false,
            local_error: None,
            focus: cx.focus_handle(),
            _sub,
        }
    }

    #[allow(dead_code)]
    pub fn set_guild_id(&mut self, guild_id: String) {
        self.guild_id = guild_id;
    }

    fn submit(&mut self, cx: &mut Context<Self>) {
        if self.is_submitting {
            return;
        }
        let gid = if self.guild_id.is_empty() {
            self.bridge
                .read(cx)
                .active_guild()
                .map(|g| g.id.clone())
                .unwrap_or_default()
        } else {
            self.guild_id.clone()
        };
        let name = self.name_input.clone();
        let ctype = self.channel_type;

        if !self.is_private {
            self.local_error = None;
            self.bridge
                .update(cx, |b, cx| b.create_channel(gid, name, ctype, cx));
            return;
        }

        let trimmed = name.trim().to_string();
        if trimmed.is_empty() {
            self.local_error = Some("Informe o nome do canal.".to_string());
            cx.notify();
            return;
        }

        self.local_error = None;
        self.is_submitting = true;
        cx.notify();

        let (core, rt) = {
            let b = self.bridge.read(cx);
            (Arc::clone(&b.core), b.rt.clone())
        };

        let task = rt.spawn(async move {
            let ch = core
                .api()
                .create_channel(&gid, &trimmed, ctype, None, None)
                .await
                .map_err(|e| e.to_string())?;
            let updated = core
                .api()
                .update_channel(&ch.id, &json!({ "is_private": true }))
                .await
                .map_err(|e| e.to_string())?;
            let _ = core.hydrate().await;
            Ok::<_, String>((gid, updated))
        });

        cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |modal, cx| {
                modal.is_submitting = false;
                match res {
                    Ok(Ok((guild_id, ch))) => {
                        modal.bridge.update(cx, |b, cx| {
                            b.active_modal = None;
                            b.modal_error = None;
                            if ch.channel_type == ChannelType::Text {
                                b.active_view = ActiveView::GuildChannel {
                                    guild_id,
                                    channel_id: ch.id,
                                };
                            }
                            b.refresh_snapshot(cx);
                        });
                    }
                    Ok(Err(err)) => {
                        modal.local_error = Some(err);
                    }
                    Err(err) => {
                        modal.local_error = Some(err.to_string());
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn close(&self, cx: &mut Context<Self>) {
        self.bridge.update(cx, |b, cx| b.close_modal(cx));
    }
}

impl Render for CreateChannelModal {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let modal_err = self.local_error.clone().or_else(|| self.bridge.read(cx).modal_error.clone());
        let focused = self.focus.is_focused(window);
        let is_voice = self.channel_type == ChannelType::Voice;

        let mut card = div()
            .id("create-channel-card")
            .track_focus(&self.focus)
            .w(px(420.0))
            .p(px(20.0))
            .rounded(px(12.0))
            .bg(rgb(BG_DARK))
            .border_1()
            .border_color(rgba(BORDER_SUBTLE))
            .flex()
            .flex_col()
            .gap(px(14.0))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, _, cx| {
                if ev.keystroke.key == "escape" {
                    this.close(cx);
                }
            }))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_color(rgb(TEXT_PRIMARY))
                            .text_base()
                            .font_weight(FontWeight::BOLD)
                            .child("Criar Canal"),
                    )
                    .child(
                        div()
                            .id("create-channel-close")
                            .w(px(28.0))
                            .h(px(28.0))
                            .rounded(px(6.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_color(rgb(TEXT_MUTED))
                            .cursor_pointer()
                            .hover(|s| s.bg(rgb(BG_HOVER)).text_color(rgb(TEXT_PRIMARY)))
                            .on_click(cx.listener(|this, _, _, cx| this.close(cx)))
                            .child(svg_icon("icons/x.svg", 15.0, rgb(TEXT_MUTED))),
                    ),
            )
            .child(
                div()
                    .flex()
                    .gap(px(8.0))
                    .child(
                        div()
                            .id("create-ch-type-text")
                            .flex_1()
                            .h(px(36.0))
                            .rounded(px(6.0))
                            .bg(if !is_voice {
                                rgb(BG_ACTIVE)
                            } else {
                                rgb(BG_DARKER)
                            })
                            .text_color(rgb(TEXT_PRIMARY))
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .flex()
                            .items_center()
                            .justify_center()
                            .gap(px(6.0))
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.channel_type = ChannelType::Text;
                                cx.notify();
                            }))
                            .child(svg_icon("icons/hash.svg", 14.0, rgb(TEXT_PRIMARY)))
                            .child("Texto"),
                    )
                    .child(
                        div()
                            .id("create-ch-type-voice")
                            .flex_1()
                            .h(px(36.0))
                            .rounded(px(6.0))
                            .bg(if is_voice {
                                rgb(BG_ACTIVE)
                            } else {
                                rgb(BG_DARKER)
                            })
                            .text_color(rgb(TEXT_PRIMARY))
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .flex()
                            .items_center()
                            .justify_center()
                            .gap(px(6.0))
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.channel_type = ChannelType::Voice;
                                cx.notify();
                            }))
                            .child(svg_icon("icons/volume.svg", 14.0, rgb(TEXT_PRIMARY)))
                            .child("Voz"),
                    ),
            )
            .child(render_input_box(
                "create-channel-input",
                &self.name_input,
                "novo-canal",
                self.focus.clone(),
                focused,
                |_, _, _| {},
                cx.listener(|this, ev: &KeyDownEvent, _, cx| {
                    if ev.keystroke.key == "escape" {
                        this.close(cx);
                        return;
                    }
                    if handle_input_with_clipboard(&mut this.name_input, ev, cx) {
                        this.submit(cx);
                    } else {
                        cx.notify();
                    }
                }),
            ))
            .child(
                div()
                    .id("create-ch-private-row")
                    .p(px(10.0))
                    .rounded(px(8.0))
                    .bg(rgb(BG_DARKER))
                    .border_1()
                    .border_color(rgba(BORDER_SUBTLE))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(10.0))
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.is_private = !this.is_private;
                        cx.notify();
                    }))
                    .child(
                        div()
                            .flex_1()
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .child(svg_icon("icons/lock.svg", 15.0, rgb(TEXT_SECONDARY)))
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(2.0))
                                    .child(
                                        div()
                                            .text_color(rgb(TEXT_PRIMARY))
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child("Canal Privado"),
                                    )
                                    .child(
                                        div()
                                            .text_color(rgb(TEXT_MUTED))
                                            .text_xs()
                                            .child("Apenas cargos autorizados poderão acessar."),
                                    ),
                            ),
                    )
                    .child(render_toggle_pill(
                        "create-ch-private-toggle",
                        self.is_private,
                        false,
                    )),
            )
            .child(
                div()
                    .id("create-channel-submit")
                    .h(px(38.0))
                    .rounded(px(8.0))
                    .bg(rgb(BRAND))
                    .text_color(rgb(TEXT_PRIMARY))
                    .text_sm()
                    .font_weight(FontWeight::SEMIBOLD)
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .hover(|s| s.bg(rgb(BRAND_HOVER)))
                    .on_click(cx.listener(|this, _, _, cx| this.submit(cx)))
                    .child(if self.is_submitting {
                        "Criando..."
                    } else {
                        "Criar Canal"
                    }),
            );

        if let Some(err) = modal_err {
            card = card.child(
                div()
                    .p(px(10.0))
                    .rounded(px(6.0))
                    .bg(rgba(0xda373c22))
                    .text_color(rgb(DND_RED))
                    .text_xs()
                    .child(err),
            );
        }

        card
    }
}

// ============================================================================
// InviteModal
// ============================================================================

pub struct InviteModal {
    bridge: Entity<AppBridge>,
    guild_id: String,
    copied_url: bool,
    copied_code: bool,
    focus: FocusHandle,
    _sub: Subscription,
}

impl Focusable for InviteModal {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl InviteModal {
    pub fn new(bridge: Entity<AppBridge>, guild_id: String, cx: &mut Context<Self>) -> Self {
        let _sub = cx.observe(&bridge, |_, _, cx| cx.notify());
        let gid = guild_id.clone();
        bridge.update(cx, |b, cx| {
            if b.invite_code_preview.is_none() && !gid.is_empty() {
                b.generate_invite(gid, cx);
            }
        });
        Self {
            bridge,
            guild_id,
            copied_url: false,
            copied_code: false,
            focus: cx.focus_handle(),
            _sub,
        }
    }

    #[allow(dead_code)]
    pub fn set_guild_id(&mut self, guild_id: String, cx: &mut Context<Self>) {
        self.guild_id = guild_id.clone();
        self.copied_url = false;
        self.copied_code = false;
        self.bridge.update(cx, |b, cx| {
            if b.invite_code_preview.is_none() && !guild_id.is_empty() {
                b.generate_invite(guild_id, cx);
            }
        });
    }

    fn close(&self, cx: &mut Context<Self>) {
        self.bridge.update(cx, |b, cx| b.close_modal(cx));
    }

    fn generate_new(&mut self, cx: &mut Context<Self>) {
        self.copied_url = false;
        self.copied_code = false;
        let gid = if self.guild_id.is_empty() {
            self.bridge
                .read(cx)
                .active_guild()
                .map(|g| g.id.clone())
                .unwrap_or_default()
        } else {
            self.guild_id.clone()
        };
        self.bridge.update(cx, |b, cx| b.generate_invite(gid, cx));
    }
}

impl Render for InviteModal {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (base_url, invite_code, modal_err, guild_name, streamer_mode) = {
            let b = self.bridge.read(cx);
            (
                b.base_url.clone(),
                b.invite_code_preview.clone(),
                b.modal_error.clone(),
                b.active_guild()
                    .map(|g| g.name.clone())
                    .unwrap_or_else(|| "Servidor".to_string()),
                b.is_streamer_mode(),
            )
        };

        let mut card = div()
            .id("invite-modal-card")
            .track_focus(&self.focus)
            .w(px(460.0))
            .p(px(20.0))
            .rounded(px(12.0))
            .bg(rgb(BG_DARK))
            .border_1()
            .border_color(rgba(BORDER_SUBTLE))
            .flex()
            .flex_col()
            .gap(px(14.0))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, _, cx| {
                if ev.keystroke.key == "escape" {
                    this.close(cx);
                }
            }))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_color(rgb(TEXT_PRIMARY))
                            .text_base()
                            .font_weight(FontWeight::BOLD)
                            .child(format!("Convidar para {guild_name}")),
                    )
                    .child(
                        div()
                            .id("invite-modal-close")
                            .w(px(28.0))
                            .h(px(28.0))
                            .rounded(px(6.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_color(rgb(TEXT_MUTED))
                            .cursor_pointer()
                            .hover(|s| s.bg(rgb(BG_HOVER)).text_color(rgb(TEXT_PRIMARY)))
                            .on_click(cx.listener(|this, _, _, cx| this.close(cx)))
                            .child(svg_icon("icons/x.svg", 15.0, rgb(TEXT_MUTED))),
                    ),
            )
            .child(
                div()
                    .text_color(rgb(TEXT_MUTED))
                    .text_xs()
                    .child("Envie o código ou link de convite para convidar amigos ao servidor."),
            );

        if let Some(code) = invite_code {
            let invite_url = format_invite_url(&base_url, &code);
            let display_code = if streamer_mode {
                "••••••••••".to_string()
            } else {
                code.clone()
            };
            let display_url = if streamer_mode {
                format_invite_url(&base_url, "••••••••••")
            } else {
                invite_url.clone()
            };
            let code_for_copy = code;
            let url_for_copy = invite_url;
            let copied_code = self.copied_code;
            let copied_url = self.copied_url;

            card = card
                .child(
                    div()
                        .p(px(10.0))
                        .rounded(px(8.0))
                        .bg(rgb(BG_DARKEST))
                        .border_1()
                        .border_color(if copied_code {
                            rgb(SPEAKING_GREEN)
                        } else {
                            rgba(BORDER_SUBTLE)
                        })
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(10.0))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(8.0))
                                .child(
                                    div()
                                        .text_color(rgb(TEXT_MUTED))
                                        .text_xs()
                                        .child("Código:"),
                                )
                                .child(pill_badge(display_code, BG_DARKER, TEXT_PRIMARY)),
                        )
                        .child(
                            div()
                                .id("invite-copy-code-btn")
                                .px(px(10.0))
                                .py(px(6.0))
                                .rounded(px(6.0))
                                .bg(if copied_code {
                                    rgb(SPEAKING_GREEN)
                                } else {
                                    rgb(BG_ELEVATED)
                                })
                                .text_color(rgb(TEXT_PRIMARY))
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .flex()
                                .items_center()
                                .gap(px(4.0))
                                .cursor_pointer()
                                .hover(|s| s.opacity(0.9))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    cx.write_to_clipboard(ClipboardItem::new_string(
                                        code_for_copy.clone(),
                                    ));
                                    this.copied_code = true;
                                    cx.notify();
                                }))
                                .child(svg_icon(
                                    if copied_code {
                                        "icons/check.svg"
                                    } else {
                                        "icons/copy.svg"
                                    },
                                    12.0,
                                    rgb(TEXT_PRIMARY),
                                ))
                                .child(if copied_code {
                                    "Código Copiado"
                                } else {
                                    "Copiar Código"
                                }),
                        ),
                )
                .child(
                    div()
                        .p(px(10.0))
                        .rounded(px(8.0))
                        .bg(rgb(BG_DARKEST))
                        .border_1()
                        .border_color(if copied_url {
                            rgb(SPEAKING_GREEN)
                        } else {
                            rgba(BORDER_SUBTLE)
                        })
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(10.0))
                        .child(
                            div()
                                .flex_1()
                                .text_color(rgb(TEXT_PRIMARY))
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .overflow_hidden()
                                .child(display_url),
                        )
                        .child(
                            div()
                                .id("invite-copy-btn")
                                .px(px(12.0))
                                .py(px(6.0))
                                .rounded(px(6.0))
                                .bg(if copied_url {
                                    rgb(SPEAKING_GREEN)
                                } else {
                                    rgb(BRAND)
                                })
                                .text_color(rgb(TEXT_PRIMARY))
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .flex()
                                .items_center()
                                .gap(px(4.0))
                                .cursor_pointer()
                                .hover(|s| s.opacity(0.9))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    cx.write_to_clipboard(ClipboardItem::new_string(
                                        url_for_copy.clone(),
                                    ));
                                    this.copied_url = true;
                                    cx.notify();
                                }))
                                .child(svg_icon(
                                    if copied_url {
                                        "icons/check.svg"
                                    } else {
                                        "icons/copy.svg"
                                    },
                                    12.0,
                                    rgb(TEXT_PRIMARY),
                                ))
                                .child(if copied_url { "Copiado!" } else { "Copiar" }),
                        ),
                );
        } else {
            card = card.child(
                div()
                    .p(px(12.0))
                    .rounded(px(8.0))
                    .bg(rgb(BG_DARKEST))
                    .text_color(rgb(TEXT_MUTED))
                    .text_xs()
                    .child("Gerando link de convite..."),
            );
        }

        card = card.child(
            div()
                .id("invite-regen-btn")
                .h(px(36.0))
                .rounded(px(8.0))
                .bg(rgb(BG_DARKER))
                .border_1()
                .border_color(rgba(BORDER_SUBTLE))
                .text_color(rgb(TEXT_PRIMARY))
                .text_xs()
                .font_weight(FontWeight::SEMIBOLD)
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .hover(|s| s.bg(rgb(BG_HOVER)))
                .on_click(cx.listener(|this, _, _, cx| this.generate_new(cx)))
                .child("Gerar Novo Convite"),
        );

        if let Some(err) = modal_err {
            card = card.child(
                div()
                    .p(px(10.0))
                    .rounded(px(6.0))
                    .bg(rgba(0xda373c22))
                    .text_color(rgb(DND_RED))
                    .text_xs()
                    .child(err),
            );
        }

        card
    }
}

// ============================================================================
// ImageLightboxModal
// ============================================================================

pub struct ImageLightboxModal {
    bridge: Entity<AppBridge>,
    image_url: String,
    filename: Option<String>,
    copied: bool,
    focus: FocusHandle,
}

impl Focusable for ImageLightboxModal {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl ImageLightboxModal {
    pub fn new(
        bridge: Entity<AppBridge>,
        image_url: String,
        filename: Option<String>,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            bridge,
            image_url,
            filename,
            copied: false,
            focus: cx.focus_handle(),
        }
    }

    fn close(&self, cx: &mut Context<Self>) {
        self.bridge.update(cx, |b, cx| b.close_modal(cx));
    }
}

impl Render for ImageLightboxModal {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let base_url = self.bridge.read(cx).base_url.clone();
        let resolved = resolve_media_url(&base_url, &self.image_url);
        let url_for_copy = resolved.clone();
        let title = self
            .filename
            .clone()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| "Visualização de Imagem".to_string());

        div()
            .id("image-lightbox-card")
            .track_focus(&self.focus)
            .max_w(px(1140.0))
            .max_h(px(820.0))
            .p(px(18.0))
            .rounded(px(14.0))
            .bg(rgb(BG_DARK))
            .border_1()
            .border_color(rgba(BORDER_SUBTLE))
            .flex()
            .flex_col()
            .items_center()
            .gap(px(14.0))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, _, cx| {
                if ev.keystroke.key == "escape" {
                    this.close(cx);
                }
            }))
            .child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(16.0))
                    .child(
                        div()
                            .text_color(rgb(TEXT_PRIMARY))
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(title),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .id("lightbox-copy-url")
                                    .px(px(12.0))
                                    .py(px(6.0))
                                    .rounded(px(6.0))
                                    .bg(if self.copied {
                                        rgb(SPEAKING_GREEN)
                                    } else {
                                        rgb(BG_DARKER)
                                    })
                                    .text_color(rgb(TEXT_PRIMARY))
                                    .text_xs()
                                    .flex()
                                    .items_center()
                                    .gap(px(5.0))
                                    .cursor_pointer()
                                    .hover(|s| s.bg(rgb(BG_HOVER)))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        cx.write_to_clipboard(ClipboardItem::new_string(
                                            url_for_copy.clone(),
                                        ));
                                        this.copied = true;
                                        cx.notify();
                                    }))
                                    .child(svg_icon(
                                        if self.copied {
                                            "icons/check.svg"
                                        } else {
                                            "icons/copy.svg"
                                        },
                                        13.0,
                                        rgb(TEXT_PRIMARY),
                                    ))
                                    .child(if self.copied {
                                        "Link Copiado!"
                                    } else {
                                        "Copiar URL"
                                    }),
                            )
                            .child(
                                div()
                                    .id("lightbox-close-btn")
                                    .px(px(12.0))
                                    .py(px(6.0))
                                    .rounded(px(6.0))
                                    .bg(rgb(BG_DARKER))
                                    .text_color(rgb(TEXT_PRIMARY))
                                    .text_xs()
                                    .flex()
                                    .items_center()
                                    .gap(px(5.0))
                                    .cursor_pointer()
                                    .hover(|s| s.bg(rgb(DND_RED)))
                                    .on_click(cx.listener(|this, _, _, cx| this.close(cx)))
                                    .child(svg_icon("icons/x.svg", 13.0, rgb(TEXT_PRIMARY)))
                                    .child("Fechar"),
                            ),
                    ),
            )
            .child(
                div()
                    .max_w_full()
                    .max_h(px(720.0))
                    .rounded(px(10.0))
                    .overflow_hidden()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        img(resolved)
                            .max_w(px(1100.0))
                            .max_h(px(700.0))
                            .object_fit(ObjectFit::Contain),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extract_invite_code_strips_url_and_query() {
        assert_eq!(extract_invite_code("AbCdEf1234"), "AbCdEf1234");
        assert_eq!(
            extract_invite_code("https://zerovc.app/invite/AbCdEf1234"),
            "AbCdEf1234"
        );
        assert_eq!(
            extract_invite_code("http://localhost:8080/invite/AbCdEf1234/?src=1#frag"),
            "AbCdEf1234"
        );
        assert_eq!(extract_invite_code("  /invite/xyz987  "), "xyz987");
    }

    #[test]
    fn guess_image_mime_accepts_supported_extensions() {
        assert_eq!(guess_image_mime(Path::new("icon.PNG")), Some("image/png"));
        assert_eq!(guess_image_mime(Path::new("banner.jpg")), Some("image/jpeg"));
        assert_eq!(guess_image_mime(Path::new("anim.gif")), Some("image/gif"));
        assert_eq!(guess_image_mime(Path::new("pic.webp")), Some("image/webp"));
        assert_eq!(guess_image_mime(Path::new("script.sh")), None);
    }

    #[test]
    fn permission_groups_have_unique_power_of_two_flags() {
        let mut seen = 0_i64;
        let mut count = 0usize;
        for (_, perms) in PERMISSION_GROUPS {
            for (flag, _, _) in *perms {
                assert_eq!(flag.count_ones(), 1);
                assert_eq!(seen & *flag, 0);
                seen |= *flag;
                count += 1;
            }
        }
        assert_eq!(count, 20);
        assert_eq!(ROLE_COLOR_PRESETS.len(), 12);
    }
}
