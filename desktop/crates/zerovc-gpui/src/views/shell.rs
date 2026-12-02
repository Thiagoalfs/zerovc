#[cfg(not(target_os = "linux"))]
use gpui::FontFallbacks;
use gpui::{
    div, px, rgb, rgba, AnyElement, AppContext, Context, Div, Entity, FocusHandle, FontWeight,
    InteractiveElement, IntoElement, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent,
    ParentElement, Render, StatefulInteractiveElement, Styled, Subscription, Window,
};

use crate::bridge::{ActiveModal, ActiveView, AppBridge};
use crate::modals::channel_settings::ChannelSettingsModal;
use crate::modals::context_menu::render_context_menu;
use crate::modals::dialog::DialogView;
use crate::modals::dm_group::CreateDMGroupModal;
use crate::modals::recovery_key::RecoveryKeyModal;
use crate::modals::screenshare::ScreenShareModal;
use crate::modals::server_settings::{
    CreateChannelModal, CreateServerModal, ImageLightboxModal, InviteModal, ServerSettingsModal,
};
use crate::modals::settings::SettingsModal;
use crate::modals::user_profile::UserProfileModal;
#[cfg(not(target_os = "linux"))]
use crate::theme::emoji_font_family;
use crate::theme::{svg_icon, DND_RED, IDLE_YELLOW};
use crate::views::auth::AuthView;
use crate::views::chat::video_player::VideoFullscreenModal;
use crate::views::chat::ConversationView;
use crate::views::friends::FriendsView;
use crate::views::sidebar::{ChannelList, DMChannelList, MemberList, ServerList, UserBar};
use crate::views::titlebar::TitleBar;
use crate::views::voice::{IncomingCallOverlay, VoiceFloatingPiP, VoiceStageView};

const KEYBIND_MUTE_KEY: &str = "zerovc_keybind_mute";
const KEYBIND_MUTE_DEFAULT: &str = "Control+Shift+M";
const KEYBIND_DEAFEN_KEY: &str = "zerovc_keybind_deafen";
const KEYBIND_DEAFEN_DEFAULT: &str = "Control+Shift+D";
const KEYBIND_SCREENSHARE_KEY: &str = "zerovc_keybind_screenshare";
const KEYBIND_SCREENSHARE_DEFAULT: &str = "Control+Shift+S";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum VoiceKeybindAction {
    ToggleMute,
    ToggleDeafen,
    OpenScreenShare,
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

fn normalize_combo(combo: &str) -> String {
    combo
        .split('+')
        .map(|part| {
            let trimmed = part.trim();
            if trimmed.eq_ignore_ascii_case("ctrl") {
                "control".to_string()
            } else {
                trimmed.to_ascii_lowercase()
            }
        })
        .collect::<Vec<_>>()
        .join("+")
}

fn read_keybind(bridge: &AppBridge, storage_key: &str, default_combo: &str) -> String {
    bridge
        .core
        .store()
        .get_setting(storage_key)
        .ok()
        .flatten()
        .and_then(|v| v.as_str().map(str::to_string))
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| default_combo.to_string())
}

enum CachedModalEntity {
    ScreenShare(Entity<ScreenShareModal>),
    Settings(Entity<SettingsModal>),
    ServerSettings(Entity<ServerSettingsModal>),
    UserProfile(Entity<UserProfileModal>),
    UserProfileFocus(Entity<UserProfileModal>),
    RecoveryKey(Entity<RecoveryKeyModal>),
    CreateServer(Entity<CreateServerModal>),
    CreateChannel(Entity<CreateChannelModal>),
    Invite(Entity<InviteModal>),
    ImageLightbox(Entity<ImageLightboxModal>),
    VideoFullscreen(Entity<VideoFullscreenModal>),
    ChannelSettings(Entity<ChannelSettingsModal>),
    CreateDMGroup(Entity<CreateDMGroupModal>),
    GlobalConfirm(Entity<DialogView>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ResizerTarget {
    Channel,
    Member,
}

pub struct MainShell {
    bridge: Entity<AppBridge>,
    auth_view: Entity<AuthView>,
    titlebar: Entity<TitleBar>,
    server_list: Entity<ServerList>,
    channel_list: Entity<ChannelList>,
    dm_list: Entity<DMChannelList>,
    member_list: Entity<MemberList>,
    user_bar: Entity<UserBar>,
    friends_view: Entity<FriendsView>,
    conversation_view: Entity<ConversationView>,
    voice_stage_view: Entity<VoiceStageView>,
    voice_floating_pip: Entity<VoiceFloatingPiP>,
    incoming_call_overlay: Entity<IncomingCallOverlay>,
    cached_modal_key: Option<ActiveModal>,
    cached_modal: Option<CachedModalEntity>,
    shell_focus: FocusHandle,
    backdrop_focus: FocusHandle,
    pending_backdrop_focus: bool,
    resizer_drag: Option<(ResizerTarget, f32, f32)>,
    drag_channel_width: Option<f32>,
    drag_member_width: Option<f32>,
    _sub: Subscription,
}

impl MainShell {
    pub fn new(bridge: Entity<AppBridge>, cx: &mut Context<Self>) -> Self {
        let auth_view = cx.new(|cx| AuthView::new(bridge.clone(), cx));
        let titlebar = cx.new(|cx| TitleBar::new(bridge.clone(), cx));
        let server_list = cx.new(|cx| ServerList::new(bridge.clone(), cx));
        let channel_list = cx.new(|cx| ChannelList::new(bridge.clone(), cx));
        let dm_list = cx.new(|cx| DMChannelList::new(bridge.clone(), cx));
        let member_list = cx.new(|cx| MemberList::new(bridge.clone(), cx));
        let user_bar = cx.new(|cx| UserBar::new(bridge.clone(), cx));
        let friends_view = cx.new(|cx| FriendsView::new(bridge.clone(), cx));
        let conversation_view = cx.new(|cx| ConversationView::new(bridge.clone(), cx));
        let voice_stage_view = cx.new(|cx| VoiceStageView::new(bridge.clone(), cx));
        let voice_floating_pip = cx.new(|cx| VoiceFloatingPiP::new(bridge.clone(), cx));
        let incoming_call_overlay = cx.new(|cx| IncomingCallOverlay::new(bridge.clone(), cx));

        let sub = cx.observe(&bridge, |this, _, cx| {
            this.sync_active_modal(cx);
            cx.notify();
        });

        Self {
            bridge,
            auth_view,
            titlebar,
            server_list,
            channel_list,
            dm_list,
            member_list,
            user_bar,
            friends_view,
            conversation_view,
            voice_stage_view,
            voice_floating_pip,
            incoming_call_overlay,
            cached_modal_key: None,
            cached_modal: None,
            shell_focus: cx.focus_handle(),
            backdrop_focus: cx.focus_handle(),
            pending_backdrop_focus: false,
            resizer_drag: None,
            drag_channel_width: None,
            drag_member_width: None,
            _sub: sub,
        }
    }

    fn persist_sidebar_widths(
        &mut self,
        channel_w: Option<f32>,
        member_w: Option<f32>,
        cx: &mut Context<Self>,
    ) {
        let mut next = self.bridge.read(cx).snapshot.settings.clone();
        if let Some(w) = channel_w {
            next.channel_list_width = w.clamp(200.0, 340.0).round() as u32;
        }
        if let Some(w) = member_w {
            next.member_list_width = w.clamp(200.0, 320.0).round() as u32;
        }
        self.bridge.update(cx, |b, cx| {
            b.update_settings(next, cx);
        });
    }

    fn sync_active_modal(&mut self, cx: &mut Context<Self>) {
        let (active_modal, active_guild_id) = {
            let b = self.bridge.read(cx);
            (
                b.active_modal.clone(),
                b.active_guild().map(|g| g.id.clone()).unwrap_or_default(),
            )
        };

        if self.cached_modal_key == active_modal {
            return;
        }

        self.cached_modal_key = active_modal.clone();
        self.cached_modal = active_modal.and_then(|modal| match modal {
            ActiveModal::ScreenShare => Some(CachedModalEntity::ScreenShare(cx.new(|cx| {
                ScreenShareModal::new(self.bridge.clone(), cx)
            }))),
            ActiveModal::Settings => Some(CachedModalEntity::Settings(cx.new(|cx| {
                SettingsModal::new(self.bridge.clone(), cx)
            }))),
            ActiveModal::ServerSettings => {
                let gid = active_guild_id.clone();
                Some(CachedModalEntity::ServerSettings(cx.new(|cx| {
                    ServerSettingsModal::new(self.bridge.clone(), gid, cx)
                })))
            }
            ActiveModal::UserProfile(user) => {
                Some(CachedModalEntity::UserProfile(cx.new(|cx| {
                    UserProfileModal::new(self.bridge.clone(), user, cx)
                })))
            }
            ActiveModal::UserProfileFocus(user) => {
                Some(CachedModalEntity::UserProfileFocus(cx.new(|cx| {
                    UserProfileModal::new_focus(self.bridge.clone(), user, cx)
                })))
            }
            ActiveModal::RecoveryKey => Some(CachedModalEntity::RecoveryKey(cx.new(|cx| {
                RecoveryKeyModal::new(self.bridge.clone(), cx)
            }))),
            ActiveModal::CreateServer => Some(CachedModalEntity::CreateServer(cx.new(|cx| {
                CreateServerModal::new(self.bridge.clone(), cx)
            }))),
            ActiveModal::CreateChannel => {
                let gid = active_guild_id.clone();
                Some(CachedModalEntity::CreateChannel(cx.new(|cx| {
                    CreateChannelModal::new(self.bridge.clone(), gid, cx)
                })))
            }
            ActiveModal::Invite => {
                let gid = active_guild_id.clone();
                Some(CachedModalEntity::Invite(cx.new(|cx| {
                    InviteModal::new(self.bridge.clone(), gid, cx)
                })))
            }
            ActiveModal::ImageLightbox(url) => {
                Some(CachedModalEntity::ImageLightbox(cx.new(|cx| {
                    ImageLightboxModal::new(self.bridge.clone(), url, None, cx)
                })))
            }
            ActiveModal::VideoFullscreen(player) => {
                Some(CachedModalEntity::VideoFullscreen(cx.new(|cx| {
                    VideoFullscreenModal::new(self.bridge.clone(), player, cx)
                })))
            }
            ActiveModal::GlobalConfirm {
                title,
                message,
                confirm_label,
                destructive,
                action,
            } => {
                let b_confirm = self.bridge.clone();
                let b_dismiss = self.bridge.clone();
                Some(CachedModalEntity::GlobalConfirm(cx.new(|cx| {
                    DialogView::confirm(title, message, confirm_label, destructive, cx)
                        .with_on_confirm(move |_, _, cx| {
                            let act = action.clone();
                            b_confirm.update(cx, |b, cx| {
                                b.execute_context_menu_action(act, cx);
                                b.close_modal(cx);
                            });
                        })
                        .with_on_dismiss(move |_, cx| {
                            b_dismiss.update(cx, |b, cx| b.close_modal(cx));
                        })
                })))
            }
            ActiveModal::ChannelSettings(channel_id) => {
                Some(CachedModalEntity::ChannelSettings(cx.new(|cx| {
                    ChannelSettingsModal::new(self.bridge.clone(), channel_id, cx)
                })))
            }
            ActiveModal::CreateDMGroup => {
                Some(CachedModalEntity::CreateDMGroup(cx.new(|cx| {
                    CreateDMGroupModal::new(self.bridge.clone(), cx)
                })))
            }
        });
        self.pending_backdrop_focus = self.cached_modal.is_some();
    }

    fn render_streamer_banner(&self) -> Div {
        let bridge_settings = self.bridge.clone();
        let bridge_dismiss = self.bridge.clone();

        div()
            .w_full()
            .px(px(16.0))
            .py(px(6.0))
            .bg(rgba(0x1e1b4be6))
            .border_b_1()
            .border_color(rgba(0x6366f166))
            .flex()
            .items_center()
            .justify_center()
            .gap(px(12.0))
            .child(
                div()
                    .id("streamer-banner-label")
                    .text_color(rgb(crate::theme::active_palette().text_primary))
                    .text_xs()
                    .font_weight(FontWeight::MEDIUM)
                    .cursor_pointer()
                    .on_click(move |_, _, cx| {
                        bridge_settings.update(cx, |b, cx| {
                            b.open_modal(ActiveModal::Settings, cx);
                        });
                    })
                    .child("Modo Streamer Ativado"),
            )
            .child(
                div()
                    .id("streamer-banner-dismiss")
                    .px(px(8.0))
                    .py(px(3.0))
                    .rounded(px(6.0))
                    .bg(rgba(0xffffff1a))
                    .border_1()
                    .border_color(rgba(0xffffff26))
                    .text_color(rgb(crate::theme::active_palette().text_primary))
                    .text_xs()
                    .font_weight(FontWeight::MEDIUM)
                    .flex()
                    .items_center()
                    .gap(px(4.0))
                    .cursor_pointer()
                    .hover(|s| s.bg(rgba(0xffffff2e)))
                    .on_click(move |_, _, cx| {
                        bridge_dismiss.update(cx, |b, cx| b.dismiss_streamer_mode(cx));
                    })
                    .child(svg_icon("icons/x.svg", 12.0, rgb(crate::theme::active_palette().text_primary)))
                    .child("Desativar"),
            )
    }

    fn render_reconnecting_banner(&self) -> Div {
        div()
            .w_full()
            .px(px(16.0))
            .py(px(5.0))
            .bg(rgba(0x451a03e6))
            .border_b_1()
            .border_color(rgba((IDLE_YELLOW << 8) | 0x66))
            .flex()
            .items_center()
            .justify_center()
            .gap(px(8.0))
            .child(svg_icon("icons/refresh-cw.svg", 13.0, rgb(IDLE_YELLOW)))
            .child(
                div()
                    .text_color(rgb(IDLE_YELLOW))
                    .text_xs()
                    .font_weight(FontWeight::MEDIUM)
                    .child("Reconectando ao servidor..."),
            )
    }

    fn render_error_toast(
        &self,
        id: &'static str,
        dismiss_id: &'static str,
        title: &'static str,
        message: String,
        clear_voice: bool,
    ) -> impl IntoElement {
        let bridge = self.bridge.clone();
        div()
            .id(id)
            .w(px(340.0))
            .max_w(px(380.0))
            .rounded(px(10.0))
            .bg(rgb(crate::theme::active_palette().bg_darkest))
            .border_1()
            .border_color(rgba((DND_RED << 8) | 0x88))
            .shadow_lg()
            .px(px(14.0))
            .py(px(10.0))
            .flex()
            .items_start()
            .gap(px(10.0))
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .mt(px(4.0))
                    .w(px(8.0))
                    .h(px(8.0))
                    .rounded_full()
                    .bg(rgb(DND_RED))
                    .flex_shrink_0(),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    .child(
                        div()
                            .text_color(rgb(crate::theme::active_palette().text_primary))
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(title),
                    )
                    .child(
                        div()
                            .text_color(rgb(crate::theme::active_palette().text_secondary))
                            .text_xs()
                            .child(message),
                    ),
            )
            .child(
                div()
                    .id(dismiss_id)
                    .p(px(4.0))
                    .rounded(px(6.0))
                    .cursor_pointer()
                    .flex_shrink_0()
                    .hover(|s| s.bg(rgba(0xffffff1a)))
                    .on_click(move |_, _, cx| {
                        cx.stop_propagation();
                        bridge.update(cx, |b, cx| {
                            if clear_voice {
                                b.voice_error = None;
                            } else {
                                b.modal_error = None;
                            }
                            cx.notify();
                        });
                    })
                    .child(svg_icon("icons/x.svg", 13.0, rgb(crate::theme::active_palette().text_secondary))),
            )
    }

    fn handle_key_down(&mut self, ev: &KeyDownEvent, cx: &mut Context<Self>) {
        let mods = &ev.keystroke.modifiers;
        if !(mods.control || mods.alt || mods.shift || mods.platform) {
            return;
        }

        let Some(pressed) = format_keystroke_combo(ev) else {
            return;
        };
        let pressed_norm = normalize_combo(&pressed);

        let action = {
            let b = self.bridge.read(cx);
            if b.snapshot.active_voice_channel_id.is_none() {
                return;
            }
            let mute_kb = normalize_combo(&read_keybind(
                b,
                KEYBIND_MUTE_KEY,
                KEYBIND_MUTE_DEFAULT,
            ));
            let deafen_kb = normalize_combo(&read_keybind(
                b,
                KEYBIND_DEAFEN_KEY,
                KEYBIND_DEAFEN_DEFAULT,
            ));
            let ss_kb = normalize_combo(&read_keybind(
                b,
                KEYBIND_SCREENSHARE_KEY,
                KEYBIND_SCREENSHARE_DEFAULT,
            ));

            if pressed_norm == mute_kb {
                Some(VoiceKeybindAction::ToggleMute)
            } else if pressed_norm == deafen_kb {
                Some(VoiceKeybindAction::ToggleDeafen)
            } else if pressed_norm == ss_kb {
                Some(VoiceKeybindAction::OpenScreenShare)
            } else {
                None
            }
        };

        if let Some(action) = action {
            cx.stop_propagation();
            self.bridge.update(cx, |b, cx| match action {
                VoiceKeybindAction::ToggleMute => b.toggle_mute(cx),
                VoiceKeybindAction::ToggleDeafen => b.toggle_deafen(cx),
                VoiceKeybindAction::OpenScreenShare => b.open_modal(ActiveModal::ScreenShare, cx),
            });
        }
    }

    fn attempt_close_active_modal(&mut self, cx: &mut Context<Self>) {
        match self.cached_modal.as_ref() {
            Some(CachedModalEntity::Settings(entity)) => {
                let entity = entity.clone();
                entity.update(cx, |m, cx| m.attempt_close(cx));
            }
            Some(CachedModalEntity::ServerSettings(entity)) => {
                let entity = entity.clone();
                entity.update(cx, |m, cx| m.attempt_close(cx));
            }
            Some(CachedModalEntity::ChannelSettings(entity)) => {
                let entity = entity.clone();
                entity.update(cx, |m, cx| m.attempt_close(cx));
            }
            _ => {
                self.bridge.update(cx, |b, cx| b.close_modal(cx));
            }
        }
    }

    fn wrap_card_backdrop(&self, card: AnyElement, cx: &mut Context<Self>) -> AnyElement {
        div()
            .id("modal-backdrop")
            .track_focus(&self.backdrop_focus)
            .absolute()
            .inset_0()
            .occlude()
            .bg(rgba(0x000000bf))
            .flex()
            .items_center()
            .justify_center()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    cx.stop_propagation();
                    this.attempt_close_active_modal(cx);
                }),
            )
            .on_mouse_down(MouseButton::Right, |_, _, cx| {
                cx.stop_propagation();
            })
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, _, cx| {
                if ev.keystroke.key == "escape" {
                    this.attempt_close_active_modal(cx);
                }
            }))
            .child(card)
            .into_any_element()
    }

    fn wrap_anchored_popout(
        &self,
        card: AnyElement,
        anchor: (f32, f32),
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let bridge_close = self.bridge.clone();
        let bridge_close_right = self.bridge.clone();
        let bridge_esc = self.bridge.clone();
        let vp = window.viewport_size();
        let vp_w = f32::from(vp.width).max(640.0);
        let vp_h = f32::from(vp.height).max(480.0);
        let member_w = (self.bridge.read(cx).snapshot.settings.member_list_width as f32)
            .clamp(200.0, 320.0);
        let popout_w = 340.0_f32;
        let popout_h_est = 380.0_f32;

        let (ax, ay) = anchor;
        // If clicked inside the right MemberList, place popout cleanly to the left of the MemberList;
        // otherwise place it to the right of the clicked element.
        let left = if ax >= vp_w - member_w - 24.0 {
            (vp_w - member_w - popout_w - 12.0).max(12.0)
        } else {
            (ax + 16.0).min((vp_w - popout_w - 12.0).max(12.0))
        };
        let top = (ay - 36.0).clamp(48.0, (vp_h - popout_h_est - 16.0).max(48.0));

        div()
            .id("modal-popout-backdrop")
            .track_focus(&self.backdrop_focus)
            .absolute()
            .inset_0()
            .occlude()
            .bg(rgba(0x00000000))
            .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                cx.stop_propagation();
                bridge_close.update(cx, |b, cx| b.close_modal(cx));
            })
            .on_mouse_down(MouseButton::Right, move |_, _, cx| {
                cx.stop_propagation();
                bridge_close_right.update(cx, |b, cx| b.close_modal(cx));
            })
            .on_key_down(move |ev: &KeyDownEvent, _, cx| {
                if ev.keystroke.key == "escape" {
                    bridge_esc.update(cx, |b, cx| b.close_modal(cx));
                }
            })
            .child(
                div()
                    .absolute()
                    .left(px(left))
                    .top(px(top))
                    .occlude()
                    .child(card),
            )
            .into_any_element()
    }

    fn render_active_modal(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        self.sync_active_modal(cx);
        let modal = self.cached_modal.as_ref()?;
        if self.pending_backdrop_focus {
            self.pending_backdrop_focus = false;
            window.focus(&self.backdrop_focus);
        }
        let anchor = self.bridge.read(cx).modal_anchor;
        Some(match modal {
            CachedModalEntity::UserProfile(entity) => {
                if let Some(pos) = anchor {
                    self.wrap_anchored_popout(entity.clone().into_any_element(), pos, window, cx)
                } else {
                    self.wrap_card_backdrop(entity.clone().into_any_element(), cx)
                }
            }
            CachedModalEntity::ScreenShare(entity) => {
                self.wrap_card_backdrop(entity.clone().into_any_element(), cx)
            }
            CachedModalEntity::Settings(entity) => {
                self.wrap_card_backdrop(entity.clone().into_any_element(), cx)
            }
            CachedModalEntity::ServerSettings(entity) => {
                self.wrap_card_backdrop(entity.clone().into_any_element(), cx)
            }
            CachedModalEntity::CreateServer(entity) => {
                self.wrap_card_backdrop(entity.clone().into_any_element(), cx)
            }
            CachedModalEntity::CreateChannel(entity) => {
                self.wrap_card_backdrop(entity.clone().into_any_element(), cx)
            }
            CachedModalEntity::Invite(entity) => {
                self.wrap_card_backdrop(entity.clone().into_any_element(), cx)
            }
            CachedModalEntity::RecoveryKey(entity) => {
                self.wrap_card_backdrop(entity.clone().into_any_element(), cx)
            }
            CachedModalEntity::UserProfileFocus(entity) => {
                self.wrap_card_backdrop(entity.clone().into_any_element(), cx)
            }
            CachedModalEntity::ImageLightbox(entity) => {
                self.wrap_card_backdrop(entity.clone().into_any_element(), cx)
            }
            CachedModalEntity::VideoFullscreen(entity) => {
                self.wrap_card_backdrop(entity.clone().into_any_element(), cx)
            }
            CachedModalEntity::ChannelSettings(entity) => {
                self.wrap_card_backdrop(entity.clone().into_any_element(), cx)
            }
            CachedModalEntity::CreateDMGroup(entity) => {
                self.wrap_card_backdrop(entity.clone().into_any_element(), cx)
            }
            CachedModalEntity::GlobalConfirm(entity) => {
                self.wrap_card_backdrop(entity.clone().into_any_element(), cx)
            }
        })
    }
}

impl Render for MainShell {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (
            palette,
            is_authenticated,
            ws_connected,
            active_view,
            has_selected_guild,
            in_voice,
            voice_fullscreen,
            streamer_active,
            channel_width,
            member_width,
            show_member_list,
            context_menu,
            voice_error,
            modal_error,
        ) = {
            let b = self.bridge.read(cx);
            (
                b.palette(),
                b.snapshot.current_user.is_some(),
                b.snapshot.ws_connected,
                b.active_view.clone(),
                b.selected_guild_id.is_some(),
                b.snapshot.active_voice_channel_id.is_some(),
                b.voice_fullscreen,
                b.is_streamer_mode(),
                self.drag_channel_width
                    .unwrap_or(b.snapshot.settings.channel_list_width as f32)
                    .clamp(200.0, 340.0),
                self.drag_member_width
                    .unwrap_or(b.snapshot.settings.member_list_width as f32)
                    .clamp(200.0, 320.0),
                b.show_member_list,
                b.context_menu.clone(),
                b.voice_error.clone(),
                if b.active_modal.is_none() {
                    b.modal_error.clone()
                } else {
                    None
                },
            )
        };

        if !is_authenticated {
            return div()
                .size_full()
                .bg(rgb(palette.bg_darkest))
                .flex()
                .flex_col()
                .overflow_hidden()
                .child(self.titlebar.clone())
                .child(div().flex_1().overflow_hidden().child(self.auth_view.clone()))
                .into_any_element();
        }

        let is_guild_view = matches!(active_view, ActiveView::GuildChannel { .. });
        let is_voice_stage = matches!(active_view, ActiveView::VoiceStage);
        let show_guild_channels = is_guild_view || (is_voice_stage && has_selected_guild);

        let center_pane: Div = match active_view {
            ActiveView::Home => div()
                .flex_1()
                .h_full()
                .bg(rgb(palette.bg_dark))
                .overflow_hidden()
                .child(self.friends_view.clone()),
            ActiveView::VoiceStage => div()
                .flex_1()
                .h_full()
                .bg(rgb(palette.bg_dark))
                .overflow_hidden()
                .child(self.voice_stage_view.clone()),
            ActiveView::GuildChannel { .. }
            | ActiveView::Dm { .. }
            | ActiveView::DmGroup { .. } => div()
                .flex_1()
                .h_full()
                .bg(rgb(palette.bg_dark))
                .overflow_hidden()
                .child(self.conversation_view.clone()),
        };

        let left_column = div()
            .relative()
            .w(px(72.0 + channel_width))
            .h_full()
            .border_r_1()
            .border_color(rgba(palette.border_subtle))
            .flex()
            .flex_row()
            .child(self.server_list.clone())
            .child(
                div()
                    .flex_1()
                    .h_full()
                    .bg(rgb(palette.bg_darker))
                    .overflow_hidden()
                    .flex()
                    .flex_col()
                    .child(if show_guild_channels {
                        self.channel_list.clone().into_any_element()
                    } else {
                        self.dm_list.clone().into_any_element()
                    }),
            )
            .child(
                div()
                    .absolute()
                    .bottom_0()
                    .left_0()
                    .right_0()
                    .child(self.user_bar.clone()),
            );

        let is_dragging_channel = matches!(self.resizer_drag, Some((ResizerTarget::Channel, _, _)));
        let channel_resizer = div()
            .id("channel-sidebar-resizer")
            .absolute()
            .top_0()
            .bottom_0()
            .right(px(-2.0))
            .w(px(5.0))
            .cursor_col_resize()
            .flex()
            .justify_center()
            .group("ch-resizer")
            .child(
                div()
                    .w(px(2.0))
                    .h_full()
                    .bg(if is_dragging_channel {
                        rgba((palette.brand << 8) | 0xcc)
                    } else {
                        rgba(0x00000000)
                    })
                    .group_hover("ch-resizer", move |s| {
                        s.bg(rgba((palette.brand << 8) | 0x88))
                    }),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    if ev.click_count == 2 {
                        this.resizer_drag = None;
                        this.drag_channel_width = None;
                        this.persist_sidebar_widths(Some(240.0), None, cx);
                    } else {
                        this.resizer_drag =
                            Some((ResizerTarget::Channel, f32::from(ev.position.x), channel_width));
                    }
                }),
            );

        let left_column_wrap = div()
            .relative()
            .h_full()
            .flex_shrink_0()
            .child(left_column)
            .child(channel_resizer);

        let mut workspace_row = div()
            .flex_1()
            .w_full()
            .flex()
            .flex_row()
            .overflow_hidden()
            .child(left_column_wrap)
            .child(center_pane);

        if (is_guild_view || matches!(active_view, ActiveView::DmGroup { .. })) && show_member_list
        {
            let is_dragging_member =
                matches!(self.resizer_drag, Some((ResizerTarget::Member, _, _)));
            let member_resizer = div()
                .id("member-sidebar-resizer")
                .absolute()
                .top_0()
                .bottom_0()
                .left(px(-2.0))
                .w(px(5.0))
                .cursor_col_resize()
                .flex()
                .justify_center()
                .group("mem-resizer")
                .child(
                    div()
                        .w(px(2.0))
                        .h_full()
                        .bg(if is_dragging_member {
                            rgba((palette.brand << 8) | 0xcc)
                        } else {
                            rgba(0x00000000)
                        })
                        .group_hover("mem-resizer", move |s| {
                            s.bg(rgba((palette.brand << 8) | 0x88))
                        }),
                )
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        if ev.click_count == 2 {
                            this.resizer_drag = None;
                            this.drag_member_width = None;
                            this.persist_sidebar_widths(None, Some(240.0), cx);
                        } else {
                            this.resizer_drag = Some((
                                ResizerTarget::Member,
                                f32::from(ev.position.x),
                                member_width,
                            ));
                        }
                    }),
                );
            workspace_row = workspace_row.child(
                div()
                    .relative()
                    .w(px(member_width))
                    .h_full()
                    .flex_shrink_0()
                    .child(
                        div()
                            .size_full()
                            .overflow_hidden()
                            .child(self.member_list.clone()),
                    )
                    .child(member_resizer),
            );
        }

        if window.focused(cx).is_none() && self.cached_modal.is_none() {
            window.focus(&self.shell_focus);
        }

        let mut root = div()
            .id("main-shell-root")
            .track_focus(&self.shell_focus)
            .relative()
            .size_full()
            .bg(rgb(palette.bg_darkest))
            .flex()
            .flex_col()
            .overflow_hidden()
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, _, cx| {
                this.handle_key_down(ev, cx);
            }))
            .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _, cx| {
                let Some((target, start_x, start_w)) = this.resizer_drag else {
                    return;
                };
                let dx = f32::from(ev.position.x) - start_x;
                match target {
                    ResizerTarget::Channel => {
                        this.drag_channel_width = Some((start_w + dx).clamp(200.0, 340.0));
                    }
                    ResizerTarget::Member => {
                        this.drag_member_width = Some((start_w - dx).clamp(200.0, 320.0));
                    }
                }
                cx.notify();
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    if this.resizer_drag.take().is_some() {
                        let cw = this.drag_channel_width.take();
                        let mw = this.drag_member_width.take();
                        this.persist_sidebar_widths(cw, mw, cx);
                    }
                }),
            )
            .child(self.titlebar.clone());
        #[cfg(not(target_os = "linux"))]
        {
            root.text_style()
                .get_or_insert_with(Default::default)
                .font_fallbacks =
                Some(FontFallbacks::from_fonts(vec![emoji_font_family().to_string()]));
        }

        if !ws_connected {
            root = root.child(self.render_reconnecting_banner());
        }

        if streamer_active {
            root = root.child(self.render_streamer_banner());
        }

        root = root.child(workspace_row);

        if voice_fullscreen && (is_voice_stage || in_voice) {
            root = root.child(
                div()
                    .absolute()
                    .top(px(36.0))
                    .left_0()
                    .right_0()
                    .bottom_0()
                    .occlude()
                    .child(self.voice_stage_view.clone()),
            );
        } else if in_voice && !is_voice_stage {
            root = root.child(self.voice_floating_pip.clone());
        }

        root = root.child(
            div()
                .absolute()
                .top(px(48.0))
                .right(px(16.0))
                .child(self.incoming_call_overlay.clone()),
        );

        if let Some(modal_el) = self.render_active_modal(window, cx) {
            root = root.child(modal_el);
        }

        if voice_error.is_some() || modal_error.is_some() {
            let mut toast_stack = div()
                .absolute()
                .bottom(px(16.0))
                .right(px(16.0))
                .flex()
                .flex_col()
                .gap(px(8.0));
            if let Some(err) = voice_error {
                toast_stack = toast_stack.child(self.render_error_toast(
                    "global-voice-error-toast",
                    "global-voice-error-dismiss",
                    "Erro de voz",
                    err,
                    true,
                ));
            }
            if let Some(err) = modal_error {
                toast_stack = toast_stack.child(self.render_error_toast(
                    "global-modal-error-toast",
                    "global-modal-error-dismiss",
                    "Erro",
                    err,
                    false,
                ));
            }
            root = root.child(toast_stack);
        }

        if let Some(ref menu_state) = context_menu {
            root = root.child(render_context_menu(
                menu_state,
                self.bridge.clone(),
                window,
            ));
        }

        root.into_any_element()
    }
}
