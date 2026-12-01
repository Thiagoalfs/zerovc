use std::sync::Arc;

use gpui::{
    div, img, px, rgb, rgba, App, AppContext, ClipboardItem, Context, Div, Entity, FocusHandle,
    Focusable, FontWeight, InteractiveElement, IntoElement, KeyDownEvent, MouseButton, ObjectFit,
    ParentElement, Render, SharedString, StatefulInteractiveElement, Styled, StyledImage,
    Subscription, Window,
};
use serde_json::json;
use zerovc_core::types::{ChannelType, Guild, Invite, Role, ServerEmoji, User, UserStatus};

use crate::bridge::AppBridge;
use crate::modals::dialog::{DialogEvent, DialogView};
use crate::theme::{
    avatar_circle, handle_text_input_key, initials_for, pill_badge, resolve_media_url,
    status_label, BG_ACTIVE, BG_DARK, BG_DARKER, BG_DARKEST, BG_ELEVATED, BG_HOVER,
    BORDER_SUBTLE, BRAND, BRAND_HOVER, DND_RED, SPEAKING_GREEN, TEXT_MUTED, TEXT_PRIMARY,
    TEXT_SECONDARY,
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
    "#5865f2", "#23a55a", "#f0b232", "#da373c", "#e67e22", "#9b59b6", "#1abc9c", "#3498db",
];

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
            .on_key_down(move |ev, window, cx| on_key(ev, window, cx))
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
    // Roles state
    roles: Vec<Role>,
    selected_role_id: Option<String>,
    new_role_name: String,
    new_role_color: String,
    edit_role_name: String,
    is_loading_roles: bool,
    // Members state
    member_search: String,
    // Invites state
    invites: Vec<Invite>,
    is_loading_invites: bool,
    copied_invite_code: Option<String>,
    // Emojis state
    emojis: Vec<ServerEmoji>,
    new_emoji_name: String,
    new_emoji_url: String,
    is_loading_emojis: bool,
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
            roles: Vec::new(),
            selected_role_id: None,
            new_role_name: String::new(),
            new_role_color: ROLE_COLOR_PRESETS[0].to_string(),
            edit_role_name: String::new(),
            is_loading_roles: false,
            member_search: String::new(),
            invites: Vec::new(),
            is_loading_invites: false,
            copied_invite_code: None,
            emojis: Vec::new(),
            new_emoji_name: String::new(),
            new_emoji_url: String::new(),
            is_loading_emojis: false,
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

    fn hydrate_from_guild(&mut self, cx: &mut Context<Self>) {
        if let Some(g) = self.current_guild(cx) {
            self.name_input = g.name.clone();
            self.icon_url_input = g.icon_url.clone().unwrap_or_default();
            self.banner_url_input = g.banner_url.clone().unwrap_or_default();
            self.system_channel_id = g.system_channel_id.clone().unwrap_or_default();
            self.roles = g.roles.clone();
            self.roles.sort_by(|a, b| b.position.cmp(&a.position));
            self.selected_role_id = self.roles.first().map(|r| r.id.clone());
            self.edit_role_name = self
                .roles
                .first()
                .map(|r| r.name.clone())
                .unwrap_or_default();
            self.emojis = g.emojis.clone();
        }
    }

    fn sync_guild_defaults_if_clean(&mut self, cx: &App) {
        if let Some(g) = self.current_guild(cx) {
            if self.roles.is_empty() && !g.roles.is_empty() {
                self.roles = g.roles.clone();
                self.roles.sort_by(|a, b| b.position.cmp(&a.position));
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
        let (title, msg, btn_label) = if is_owner {
            (
                format!("Excluir {guild_name}"),
                "Tem certeza que deseja excluir este servidor permanentemente? Esta ação não pode ser desfeita.".to_string(),
                "Excluir Servidor",
            )
        } else {
            (
                format!("Sair de {guild_name}"),
                "Você deixará de participar dos canais deste servidor.".to_string(),
                "Sair do Servidor",
            )
        };

        let dialog = cx.new(|cx| DialogView::confirm(title, msg, btn_label, true, cx));
        let sub = cx.subscribe(&dialog, move |modal, _, ev: &DialogEvent, cx| match ev {
            DialogEvent::Confirmed(_) => {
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
                    if modal.selected_role_id.is_none() {
                        modal.selected_role_id = modal.roles.first().map(|r| r.id.clone());
                        modal.edit_role_name = modal
                            .roles
                            .first()
                            .map(|r| r.name.clone())
                            .unwrap_or_default();
                    }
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
                        modal.selected_role_id = Some(role.id.clone());
                        modal.edit_role_name = role.name.clone();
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

    fn rename_selected_role(&mut self, cx: &mut Context<Self>) {
        let Some(role_id) = self.selected_role_id.clone() else {
            return;
        };
        let name = self.edit_role_name.trim().to_string();
        if name.is_empty() {
            self.status_message = Some(("O nome do cargo não pode estar vazio.".to_string(), true));
            cx.notify();
            return;
        }
        let (core, rt) = {
            let b = self.bridge.read(cx);
            (Arc::clone(&b.core), b.rt.clone())
        };
        let guild_id = self.guild_id.clone();
        let task = rt.spawn(async move {
            let role = core
                .api()
                .update_role(&guild_id, &role_id, &json!({ "name": name }))
                .await
                .map_err(|e| e.to_string())?;
            let _ = core.hydrate().await;
            Ok::<Role, String>(role)
        });

        cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |modal, cx| {
                match res {
                    Ok(Ok(updated)) => {
                        if let Some(existing) =
                            modal.roles.iter_mut().find(|r| r.id == updated.id)
                        {
                            *existing = updated;
                        }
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
                            modal.selected_role_id = modal.roles.first().map(|r| r.id.clone());
                            modal.edit_role_name = modal
                                .roles
                                .first()
                                .map(|r| r.name.clone())
                                .unwrap_or_default();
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
            "ban" => cx.new(|cx| {
                DialogView::single_input(
                    format!("Banir {display}"),
                    format!("Informe o motivo do banimento para @{}:", member.username),
                    "Motivo (opcional)",
                    "",
                    "Banir",
                    cx,
                )
            }),
            _ => cx.new(|cx| {
                DialogView::confirm(
                    format!("Silenciar {display}"),
                    format!("Silenciar @{} temporariamente no servidor?", member.username),
                    "Silenciar",
                    true,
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
                "ban" => {
                    core.api()
                        .ban_member(&guild_id, &user_id, reason_owned.as_deref())
                        .await
                        .map_err(|e| e.to_string())?;
                    format!("@{username} foi banido do servidor.")
                }
                _ => {
                    core.api()
                        .mute_member(&guild_id, &user_id, 300)
                        .await
                        .map_err(|e| e.to_string())?;
                    format!("@{username} foi silenciado por 5 minutos.")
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
                            if handle_text_input_key(&mut this.name_input, ev) {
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
                            .child("URL DO ÍCONE"),
                    )
                    .child(render_input_box(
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
                            if handle_text_input_key(&mut this.icon_url_input, ev) {
                                this.save_profile(cx);
                            } else {
                                cx.notify();
                            }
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
                            .child("URL DO BANNER"),
                    )
                    .child(render_input_box(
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
                            if handle_text_input_key(&mut this.banner_url_input, ev) {
                                this.save_profile(cx);
                            } else {
                                cx.notify();
                            }
                        }),
                    )),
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
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.system_channel_id = cid.clone();
                                cx.notify();
                            }))
                            .child(format!("# {}", ch.name)),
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
            .w(px(270.0))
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
                                    .child(format!("🟢 {online_count} Online"))
                                    .child(format!("👥 {} Membros", guild.members.len())),
                            ),
                    ),
            );

        div().flex().gap(px(20.0)).child(left_col).child(right_col)
    }

    fn render_cargos_tab(&self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let input_focused = self.input_focus.is_focused(window);

        let mut swatches = div().flex().items_center().gap(px(6.0));
        for hex in ROLE_COLOR_PRESETS {
            let color_val = parse_hex_color(hex, BRAND);
            let selected = self.new_role_color == *hex;
            let hex_owned = (*hex).to_string();
            swatches = swatches.child(
                div()
                    .id(SharedString::from(format!("role-swatch-{hex}")))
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
                            if handle_text_input_key(&mut this.new_role_name, ev) {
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
                            .cursor_pointer()
                            .hover(|s| s.bg(rgb(BRAND_HOVER)))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.create_role(cx);
                            }))
                            .child("+ Criar Cargo"),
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
                let rid = role.id.clone();
                let rname = role.name.clone();
                let rid_del = role.id.clone();
                let rname_del = role.name.clone();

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
                    .border_color(rgba(BORDER_SUBTLE))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(10.0))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.selected_role_id = Some(rid.clone());
                        this.edit_role_name = rname.clone();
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
                            .child(pill_badge(
                                format!("Perms: 0x{:x}", role.permissions),
                                BG_DARKEST,
                                TEXT_MUTED,
                            )),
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
                            .cursor_pointer()
                            .hover(|s| s.bg(rgb(DND_RED)).text_color(rgb(TEXT_PRIMARY)))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.confirm_delete_role(rid_del.clone(), rname_del.clone(), cx);
                            }))
                            .child("Excluir"),
                    );
                }
                list = list.child(row);
            }
        }

        let mut container = div().flex().flex_col().gap(px(14.0)).child(create_bar).child(list);

        if self.selected_role_id.is_some() {
            container = container.child(
                div()
                    .p(px(12.0))
                    .rounded(px(10.0))
                    .bg(rgb(BG_DARKER))
                    .border_1()
                    .border_color(rgba(BORDER_SUBTLE))
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .child(div().flex_1().child(render_input_box(
                        "srv-edit-role-input",
                        &self.edit_role_name,
                        "Renomear cargo selecionado",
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
                            if handle_text_input_key(&mut this.edit_role_name, ev) {
                                this.rename_selected_role(cx);
                            } else {
                                cx.notify();
                            }
                        }),
                    )))
                    .child(
                        div()
                            .id("srv-rename-role-btn")
                            .h(px(38.0))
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
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.rename_selected_role(cx);
                            }))
                            .child("Salvar Nome"),
                    ),
            );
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
        let filtered: Vec<&User> = guild
            .members
            .iter()
            .filter(|m| {
                if q.is_empty() {
                    return true;
                }
                let dn = m.display_name.as_deref().unwrap_or("").to_lowercase();
                m.username.to_lowercase().contains(&q) || dn.contains(&q)
            })
            .collect();

        let mut list = div().flex().flex_col().gap(px(8.0));
        for member in filtered {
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
                badges = badges.child(pill_badge("👑 Dono", BRAND, TEXT_PRIMARY));
            }
            if let Some(ref roles) = member.roles {
                for r in roles.iter().take(3) {
                    let c = parse_hex_color(&r.color, BG_ACTIVE);
                    badges = badges.child(pill_badge(r.name.clone(), c, TEXT_PRIMARY));
                }
            }

            let mut actions = div().flex().items_center().gap(px(6.0));
            if !is_owner && !is_self {
                let m_mute = member.clone();
                let m_kick = member.clone();
                let m_ban = member.clone();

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
                                this.confirm_member_moderation(m_mute.clone(), "mute", cx);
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
                            handle_text_input_key(&mut this.member_search, ev);
                            cx.notify();
                        }),
                    )))
                    .child(pill_badge(
                        format!("{} membros", guild.members.len()),
                        BG_DARKER,
                        TEXT_SECONDARY,
                    )),
            )
            .child(list)
    }

    fn render_convites_tab(&self, base_url: &str, cx: &mut Context<Self>) -> Div {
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
                            .cursor_pointer()
                            .hover(|s| s.bg(rgb(BRAND_HOVER)))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.create_invite_now(cx);
                            }))
                            .child("+ Gerar Novo Convite"),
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
            let url_copy = full_url.clone();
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
                                    .child(full_url),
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
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        cx.write_to_clipboard(ClipboardItem::new_string(
                                            url_copy.clone(),
                                        ));
                                        this.copied_invite_code = Some(code_copy.clone());
                                        cx.notify();
                                    }))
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
                                    .cursor_pointer()
                                    .hover(|s| s.bg(rgb(DND_RED)).text_color(rgb(TEXT_PRIMARY)))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.revoke_invite(code_del.clone(), cx);
                                    }))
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

        let add_bar = div()
            .p(px(12.0))
            .rounded(px(10.0))
            .bg(rgb(BG_DARKER))
            .border_1()
            .border_color(rgba(BORDER_SUBTLE))
            .flex()
            .items_center()
            .gap(px(8.0))
            .child(div().w(px(160.0)).child(render_input_box(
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
                    if handle_text_input_key(&mut this.new_emoji_name, ev) {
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
                    if handle_text_input_key(&mut this.new_emoji_url, ev) {
                        this.create_emoji(cx);
                    } else {
                        cx.notify();
                    }
                }),
            )))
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
                    .cursor_pointer()
                    .hover(|s| s.bg(rgb(BRAND_HOVER)))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.create_emoji(cx);
                    }))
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
                                .cursor_pointer()
                                .hover(|s| s.bg(rgb(DND_RED)).text_color(rgb(TEXT_PRIMARY)))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.delete_emoji(eid.clone(), cx);
                                }))
                                .child("Remover"),
                        ),
                );
            }
        }

        div().flex().flex_col().gap(px(12.0)).child(add_bar).child(list)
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
                            .cursor_pointer()
                            .hover(|s| s.bg(rgb(BG_HOVER)).text_color(rgb(TEXT_PRIMARY)))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.load_audit_logs(cx);
                            }))
                            .child("↻ Atualizar"),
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
        let (base_url, my_id) = {
            let b = self.bridge.read(cx);
            (
                b.base_url.clone(),
                b.snapshot
                    .current_user
                    .as_ref()
                    .map(|u| u.id.clone())
                    .unwrap_or_default(),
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
            (ServerSettingsTab::Convites, Some(_)) => self.render_convites_tab(&base_url, cx),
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
                            .child("✕"),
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

        let card = div()
            .id("srv-settings-card")
            .track_focus(&self.modal_focus)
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
                if ev.keystroke.key == "escape" && this.confirm_dialog.is_none() {
                    this.close(cx);
                } else if let Some(buf) = this.active_input_buf_mut() {
                    handle_text_input_key(buf, ev);
                    cx.notify();
                }
            }))
            .child(self.render_sidebar_nav(&guild_name, cx))
            .child(right_pane);

        let mut overlay = div()
            .id("srv-settings-backdrop")
            .absolute()
            .inset_0()
            .bg(rgba(0x0000009e))
            .flex()
            .items_center()
            .justify_center()
            .on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                if this.confirm_dialog.is_none() {
                    this.close(cx);
                }
            }))
            .child(card);

        if let Some(ref dialog) = self.confirm_dialog {
            overlay = overlay.child(dialog.clone());
        }

        overlay
    }
}

// ============================================================================
// CreateServerModal
// ============================================================================

pub struct CreateServerModal {
    bridge: Entity<AppBridge>,
    name_input: String,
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
            name_input: String::new(),
            focus: cx.focus_handle(),
            _sub,
        }
    }

    fn submit(&mut self, cx: &mut Context<Self>) {
        let name = self.name_input.clone();
        self.bridge.update(cx, |b, cx| b.create_guild(name, cx));
    }

    fn close(&self, cx: &mut Context<Self>) {
        self.bridge.update(cx, |b, cx| b.close_modal(cx));
    }
}

impl Render for CreateServerModal {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let modal_err = self.bridge.read(cx).modal_error.clone();
        let focused = self.focus.is_focused(window);

        let mut card = div()
            .id("create-server-card")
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
                            .child("Criar Servidor"),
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
                            .child("✕"),
                    ),
            )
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
                    if handle_text_input_key(&mut this.name_input, ev) {
                        this.submit(cx);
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
                    .on_click(cx.listener(|this, _, _, cx| this.submit(cx)))
                    .child("Criar Servidor"),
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

        div()
            .id("create-server-backdrop")
            .absolute()
            .inset_0()
            .bg(rgba(0x00000099))
            .flex()
            .items_center()
            .justify_center()
            .on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| this.close(cx)))
            .child(card)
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
            focus: cx.focus_handle(),
            _sub,
        }
    }

    #[allow(dead_code)]
    pub fn set_guild_id(&mut self, guild_id: String) {
        self.guild_id = guild_id;
    }

    fn submit(&mut self, cx: &mut Context<Self>) {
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
        self.bridge
            .update(cx, |b, cx| b.create_channel(gid, name, ctype, cx));
    }

    fn close(&self, cx: &mut Context<Self>) {
        self.bridge.update(cx, |b, cx| b.close_modal(cx));
    }
}

impl Render for CreateChannelModal {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let modal_err = self.bridge.read(cx).modal_error.clone();
        let focused = self.focus.is_focused(window);
        let is_voice = self.channel_type == ChannelType::Voice;

        let mut card = div()
            .id("create-channel-card")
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
                            .child("✕"),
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
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.channel_type = ChannelType::Text;
                                cx.notify();
                            }))
                            .child("# Texto"),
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
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.channel_type = ChannelType::Voice;
                                cx.notify();
                            }))
                            .child("🔊 Voz"),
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
                    if handle_text_input_key(&mut this.name_input, ev) {
                        this.submit(cx);
                    } else {
                        cx.notify();
                    }
                }),
            ))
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
                    .child("Criar Canal"),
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

        div()
            .id("create-channel-backdrop")
            .absolute()
            .inset_0()
            .bg(rgba(0x00000099))
            .flex()
            .items_center()
            .justify_center()
            .on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| this.close(cx)))
            .child(card)
    }
}

// ============================================================================
// InviteModal
// ============================================================================

pub struct InviteModal {
    bridge: Entity<AppBridge>,
    guild_id: String,
    copied: bool,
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
            copied: false,
            focus: cx.focus_handle(),
            _sub,
        }
    }

    #[allow(dead_code)]
    pub fn set_guild_id(&mut self, guild_id: String, cx: &mut Context<Self>) {
        self.guild_id = guild_id.clone();
        self.copied = false;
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
        self.copied = false;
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
        let (base_url, invite_code, modal_err, guild_name) = {
            let b = self.bridge.read(cx);
            (
                b.base_url.clone(),
                b.invite_code_preview.clone(),
                b.modal_error.clone(),
                b.active_guild()
                    .map(|g| g.name.clone())
                    .unwrap_or_else(|| "Servidor".to_string()),
            )
        };

        let mut card = div()
            .id("invite-modal-card")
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
                            .child("✕"),
                    ),
            )
            .child(
                div()
                    .text_color(rgb(TEXT_MUTED))
                    .text_xs()
                    .child("Envie este link de convite para convidar amigos ao servidor."),
            );

        if let Some(code) = invite_code {
            let invite_url = format_invite_url(&base_url, &code);
            let url_for_copy = invite_url.clone();
            let copied = self.copied;

            card = card.child(
                div()
                    .p(px(10.0))
                    .rounded(px(8.0))
                    .bg(rgb(BG_DARKEST))
                    .border_1()
                    .border_color(if copied {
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
                            .child(invite_url),
                    )
                    .child(
                        div()
                            .id("invite-copy-btn")
                            .px(px(12.0))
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
                            .cursor_pointer()
                            .hover(|s| s.opacity(0.9))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(
                                    url_for_copy.clone(),
                                ));
                                this.copied = true;
                                cx.notify();
                            }))
                            .child(if copied { "Copiado!" } else { "Copiar" }),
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

        div()
            .id("invite-modal-backdrop")
            .absolute()
            .inset_0()
            .bg(rgba(0x00000099))
            .flex()
            .items_center()
            .justify_center()
            .on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| this.close(cx)))
            .child(card)
    }
}

// ============================================================================
// ImageLightboxModal
// ============================================================================

#[allow(dead_code)]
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

#[allow(dead_code)]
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
            .id("image-lightbox-backdrop")
            .track_focus(&self.focus)
            .absolute()
            .inset_0()
            .bg(rgba(0x000000dc))
            .p(px(28.0))
            .flex()
            .flex_col()
            .items_center()
            .justify_between()
            .on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| this.close(cx)))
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
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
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
                                        rgb(BG_DARK)
                                    })
                                    .text_color(rgb(TEXT_PRIMARY))
                                    .text_xs()
                                    .cursor_pointer()
                                    .hover(|s| s.bg(rgb(BG_HOVER)))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        cx.write_to_clipboard(ClipboardItem::new_string(
                                            url_for_copy.clone(),
                                        ));
                                        this.copied = true;
                                        cx.notify();
                                    }))
                                    .child(if self.copied { "Link Copiado!" } else { "Copiar URL" }),
                            )
                            .child(
                                div()
                                    .id("lightbox-close-btn")
                                    .px(px(12.0))
                                    .py(px(6.0))
                                    .rounded(px(6.0))
                                    .bg(rgb(BG_DARK))
                                    .text_color(rgb(TEXT_PRIMARY))
                                    .text_xs()
                                    .cursor_pointer()
                                    .hover(|s| s.bg(rgb(DND_RED)))
                                    .on_click(cx.listener(|this, _, _, cx| this.close(cx)))
                                    .child("✕ Fechar"),
                            ),
                    ),
            )
            .child(
                div()
                    .flex_1()
                    .w_full()
                    .py(px(16.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .overflow_hidden()
                    .child(
                        div()
                            .max_w_full()
                            .max_h_full()
                            .rounded(px(10.0))
                            .overflow_hidden()
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .child(
                                img(resolved)
                                    .max_w(px(1100.0))
                                    .max_h(px(720.0))
                                    .object_fit(ObjectFit::Contain),
                            ),
                    ),
            )
    }
}
