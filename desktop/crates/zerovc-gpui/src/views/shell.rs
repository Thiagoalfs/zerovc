use gpui::{
    div, px, rgb, rgba, AnyElement, AppContext, Context, Div, Entity, FocusHandle, FontFallbacks,
    FontWeight, InteractiveElement, IntoElement, KeyDownEvent, MouseButton, ParentElement, Render,
    StatefulInteractiveElement, Styled, Subscription, Window,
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
use crate::theme::{
    emoji_font_family, svg_icon, BG_DARKER, BG_DARKEST, BORDER_SUBTLE, TEXT_PRIMARY,
};
use crate::views::auth::AuthView;
use crate::views::chat::ConversationView;
use crate::views::friends::FriendsView;
use crate::views::sidebar::{ChannelList, DMChannelList, MemberList, ServerList, UserBar};
use crate::views::titlebar::TitleBar;
use crate::views::voice::{IncomingCallOverlay, VoiceFloatingPiP, VoiceStageView};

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
    ChannelSettings(Entity<ChannelSettingsModal>),
    CreateDMGroup(Entity<CreateDMGroupModal>),
    GlobalConfirm(Entity<DialogView>),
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
    backdrop_focus: FocusHandle,
    pending_backdrop_focus: bool,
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
            backdrop_focus: cx.focus_handle(),
            pending_backdrop_focus: false,
            _sub: sub,
        }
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
                    .text_color(rgb(TEXT_PRIMARY))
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
                    .text_color(rgb(TEXT_PRIMARY))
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
                    .child(svg_icon("icons/x.svg", 12.0, rgb(TEXT_PRIMARY)))
                    .child("Desativar"),
            )
    }

    fn wrap_card_backdrop(&self, card: AnyElement, _cx: &mut Context<Self>) -> AnyElement {
        let bridge_close = self.bridge.clone();
        let bridge_esc = self.bridge.clone();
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
            .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                cx.stop_propagation();
                bridge_close.update(cx, |b, cx| b.close_modal(cx));
            })
            .on_mouse_down(MouseButton::Right, |_, _, cx| {
                cx.stop_propagation();
            })
            .on_key_down(move |ev: &KeyDownEvent, _, cx| {
                if ev.keystroke.key == "escape" {
                    bridge_esc.update(cx, |b, cx| b.close_modal(cx));
                }
            })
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
            is_authenticated,
            active_view,
            has_selected_guild,
            in_voice,
            streamer_active,
            channel_width,
            member_width,
            show_member_list,
            context_menu,
        ) = {
            let b = self.bridge.read(cx);
            (
                b.snapshot.current_user.is_some(),
                b.active_view.clone(),
                b.selected_guild_id.is_some(),
                b.snapshot.active_voice_channel_id.is_some(),
                b.is_streamer_mode(),
                (b.snapshot.settings.channel_list_width as f32).clamp(200.0, 340.0),
                (b.snapshot.settings.member_list_width as f32).clamp(200.0, 320.0),
                b.show_member_list,
                b.context_menu.clone(),
            )
        };

        if !is_authenticated {
            return div()
                .size_full()
                .bg(rgb(BG_DARKEST))
                .flex()
                .flex_col()
                .overflow_hidden()
                .child(self.titlebar.clone())
                .child(div().flex_1().overflow_hidden().child(self.auth_view.clone()));
        }

        let is_guild_view = matches!(active_view, ActiveView::GuildChannel { .. });
        let is_voice_stage = matches!(active_view, ActiveView::VoiceStage);
        let show_guild_channels = is_guild_view || (is_voice_stage && has_selected_guild);

        let center_pane: Div = match active_view {
            ActiveView::Home => div()
                .flex_1()
                .h_full()
                .overflow_hidden()
                .child(self.friends_view.clone()),
            ActiveView::VoiceStage => div()
                .flex_1()
                .h_full()
                .overflow_hidden()
                .child(self.voice_stage_view.clone()),
            ActiveView::GuildChannel { .. }
            | ActiveView::Dm { .. }
            | ActiveView::DmGroup { .. } => div()
                .flex_1()
                .h_full()
                .overflow_hidden()
                .child(self.conversation_view.clone()),
        };

        let left_sidebar = div()
            .w(px(channel_width))
            .h_full()
            .bg(rgb(BG_DARKER))
            .border_r_1()
            .border_color(rgba(BORDER_SUBTLE))
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(if show_guild_channels {
                div()
                    .flex_1()
                    .w_full()
                    .overflow_hidden()
                    .flex()
                    .flex_col()
                    .child(self.channel_list.clone())
            } else {
                div()
                    .flex_1()
                    .w_full()
                    .overflow_hidden()
                    .flex()
                    .flex_col()
                    .child(self.dm_list.clone())
            })
            .child(self.user_bar.clone());

        let mut workspace_row = div()
            .flex_1()
            .w_full()
            .flex()
            .flex_row()
            .overflow_hidden()
            .child(self.server_list.clone())
            .child(left_sidebar)
            .child(center_pane);

        if (is_guild_view || matches!(active_view, ActiveView::DmGroup { .. })) && show_member_list
        {
            workspace_row = workspace_row.child(
                div()
                    .w(px(member_width))
                    .h_full()
                    .overflow_hidden()
                    .child(self.member_list.clone()),
            );
        }

        let mut root = div()
            .relative()
            .size_full()
            .bg(rgb(BG_DARKEST))
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(self.titlebar.clone());
        root.text_style()
            .get_or_insert_with(Default::default)
            .font_fallbacks =
            Some(FontFallbacks::from_fonts(vec![emoji_font_family().to_string()]));

        if streamer_active {
            root = root.child(self.render_streamer_banner());
        }

        root = root.child(workspace_row);

        if in_voice && !is_voice_stage {
            root = root.child(
                div()
                    .absolute()
                    .bottom(px(16.0))
                    .right(px(16.0))
                    .child(self.voice_floating_pip.clone()),
            );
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

        if let Some(ref menu_state) = context_menu {
            root = root.child(render_context_menu(
                menu_state,
                self.bridge.clone(),
                window,
            ));
        }

        root
    }
}
