use gpui::{
    div, px, rgb, rgba, AnyElement, AppContext, Context, Div, Entity, FocusHandle, FontWeight,
    InteractiveElement, IntoElement, KeyDownEvent, MouseButton, ParentElement, Render, Styled,
    Subscription, Window,
};

use crate::bridge::{ActiveModal, ActiveView, AppBridge};
use crate::modals::recovery_key::RecoveryKeyModal;
use crate::modals::screenshare::ScreenShareModal;
use crate::modals::server_settings::{
    CreateChannelModal, CreateServerModal, InviteModal, ServerSettingsModal,
};
use crate::modals::settings::SettingsModal;
use crate::modals::user_profile::UserProfileModal;
use crate::theme::{
    pill_badge, BG_DARKER, BG_DARKEST, BORDER_SUBTLE, STREAMER_PURPLE, TEXT_PRIMARY,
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
    RecoveryKey(Entity<RecoveryKeyModal>),
    CreateServer(Entity<CreateServerModal>),
    CreateChannel(Entity<CreateChannelModal>),
    Invite(Entity<InviteModal>),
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
        self.pending_backdrop_focus = matches!(
            active_modal,
            Some(
                ActiveModal::ScreenShare
                    | ActiveModal::Settings
                    | ActiveModal::UserProfile(_)
                    | ActiveModal::RecoveryKey
            )
        );
        self.cached_modal = active_modal.map(|modal| match modal {
            ActiveModal::ScreenShare => {
                CachedModalEntity::ScreenShare(cx.new(|cx| {
                    ScreenShareModal::new(self.bridge.clone(), cx)
                }))
            }
            ActiveModal::Settings => {
                CachedModalEntity::Settings(cx.new(|cx| {
                    SettingsModal::new(self.bridge.clone(), cx)
                }))
            }
            ActiveModal::ServerSettings => {
                let gid = active_guild_id.clone();
                CachedModalEntity::ServerSettings(cx.new(|cx| {
                    ServerSettingsModal::new(self.bridge.clone(), gid, cx)
                }))
            }
            ActiveModal::UserProfile(user) => {
                CachedModalEntity::UserProfile(cx.new(|cx| {
                    UserProfileModal::new(self.bridge.clone(), user, cx)
                }))
            }
            ActiveModal::RecoveryKey => {
                CachedModalEntity::RecoveryKey(cx.new(|cx| {
                    RecoveryKeyModal::new(self.bridge.clone(), cx)
                }))
            }
            ActiveModal::CreateServer => {
                CachedModalEntity::CreateServer(cx.new(|cx| {
                    CreateServerModal::new(self.bridge.clone(), cx)
                }))
            }
            ActiveModal::CreateChannel => {
                let gid = active_guild_id.clone();
                CachedModalEntity::CreateChannel(cx.new(|cx| {
                    CreateChannelModal::new(self.bridge.clone(), gid, cx)
                }))
            }
            ActiveModal::Invite => {
                let gid = active_guild_id.clone();
                CachedModalEntity::Invite(cx.new(|cx| {
                    InviteModal::new(self.bridge.clone(), gid, cx)
                }))
            }
        });
    }

    fn render_streamer_banner(apps: &[String]) -> Div {
        let joined = apps.join(", ");
        div()
            .w_full()
            .px(px(16.0))
            .py(px(6.0))
            .bg(rgb(STREAMER_PURPLE))
            .border_b_1()
            .border_color(rgba(BORDER_SUBTLE))
            .flex()
            .items_center()
            .justify_between()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(pill_badge("STREAMER", BG_DARKEST, TEXT_PRIMARY))
                    .child(
                        div()
                            .text_color(rgb(TEXT_PRIMARY))
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .child(format!(
                                "Modo Streamer ativado automaticamente ({joined}). Dados sensíveis ocultos."
                            )),
                    ),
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
            .bg(rgba(0x00000099))
            .flex()
            .items_center()
            .justify_center()
            .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                bridge_close.update(cx, |b, cx| b.close_modal(cx));
            })
            .on_key_down(move |ev: &KeyDownEvent, _, cx| {
                if ev.keystroke.key == "escape" {
                    bridge_esc.update(cx, |b, cx| b.close_modal(cx));
                }
            })
            .child(card)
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
        Some(match modal {
            CachedModalEntity::ScreenShare(entity) => {
                self.wrap_card_backdrop(entity.clone().into_any_element(), cx)
            }
            CachedModalEntity::Settings(entity) => {
                self.wrap_card_backdrop(entity.clone().into_any_element(), cx)
            }
            CachedModalEntity::UserProfile(entity) => {
                self.wrap_card_backdrop(entity.clone().into_any_element(), cx)
            }
            CachedModalEntity::RecoveryKey(entity) => {
                self.wrap_card_backdrop(entity.clone().into_any_element(), cx)
            }
            CachedModalEntity::ServerSettings(entity) => entity.clone().into_any_element(),
            CachedModalEntity::CreateServer(entity) => entity.clone().into_any_element(),
            CachedModalEntity::CreateChannel(entity) => entity.clone().into_any_element(),
            CachedModalEntity::Invite(entity) => entity.clone().into_any_element(),
        })
    }
}

impl Render for MainShell {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (
            is_authenticated,
            active_view,
            in_voice,
            streamer_apps,
            channel_width,
            member_width,
        ) = {
            let b = self.bridge.read(cx);
            (
                b.snapshot.current_user.is_some(),
                b.active_view.clone(),
                b.snapshot.active_voice_channel_id.is_some(),
                b.streamer_apps.clone(),
                (b.snapshot.settings.channel_list_width as f32).clamp(200.0, 340.0),
                (b.snapshot.settings.member_list_width as f32).clamp(200.0, 320.0),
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
            .child(if is_guild_view {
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

        if is_guild_view {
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

        if !streamer_apps.is_empty() {
            root = root.child(Self::render_streamer_banner(&streamer_apps));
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

        root
    }
}
