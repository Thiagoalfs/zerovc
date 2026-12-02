use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use gpui::{ClipboardItem, Context};
use tokio::sync::mpsc;
use zerovc_core::api::{FriendsListResponse, KeyRequestPayload, DEFAULT_SERVER_URL};
use zerovc_core::events::CoreEvent;
use zerovc_core::state::{CoreEngine, CoreSnapshot};
use zerovc_core::types::{ChannelType, FavoriteGif, LinkPreview, Message, User};
use zerovc_core::updater::{self, AvailableUpdate, UpdateProgress};
use zerovc_media::{AudioInputConfig, DetectedActivity, MediaBridge, MediaEvent};
use zeroize::Zeroizing;

use crate::modals::context_menu::{ContextMenuAction, ContextMenuEntry, ContextMenuState};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ActiveView {
    Home,
    GuildChannel {
        guild_id: String,
        channel_id: String,
    },
    Dm {
        room_id: String,
    },
    DmGroup {
        group_id: String,
    },
    VoiceStage,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ActiveModal {
    ScreenShare,
    Settings,
    ServerSettings,
    UserProfile(User),
    UserProfileFocus(User),
    RecoveryKey,
    CreateServer,
    CreateChannel,
    Invite,
    ImageLightbox(String),
    ChannelSettings(String),
    CreateDMGroup,
    GlobalConfirm {
        title: String,
        message: String,
        confirm_label: String,
        destructive: bool,
        action: ContextMenuAction,
    },
}

enum BridgeSignal {
    BaseUrl(String),
    Snapshot {
        snap: CoreSnapshot,
        clear_friends_override: bool,
    },
    Media(MediaEvent),
    BlockedUsers(Vec<User>),
    RefreshFriendsRequested,
}

pub struct AppBridge {
    pub core: Arc<CoreEngine>,
    pub media: Arc<MediaBridge>,
    pub rt: tokio::runtime::Handle,
    pub base_url: String,
    pub snapshot: CoreSnapshot,
    pub speaking_user_ids: Vec<String>,
    pub active_view: ActiveView,
    pub active_modal: Option<ActiveModal>,
    pub modal_anchor: Option<(f32, f32)>,
    pub update_available: Option<AvailableUpdate>,
    pub is_updating: bool,
    pub update_progress: Option<UpdateProgress>,
    pub update_error: Option<String>,
    pub is_loading_auth: bool,
    pub auth_error: Option<String>,
    pub voice_error: Option<String>,
    pub selected_guild_id: Option<String>,
    pub streamer_apps: Vec<String>,
    pub streamer_dismissed: bool,
    pub detected_activity: Option<DetectedActivity>,
    pub blocked_users: Vec<User>,
    pub friend_action_error: Option<String>,
    pub friend_action_status: Option<String>,
    pub modal_error: Option<String>,
    pub invite_code_preview: Option<String>,
    pub voice_camera_on: bool,
    pub context_menu: Option<ContextMenuState>,
    pub show_member_list: bool,
    pub link_previews: HashMap<String, Option<LinkPreview>>,
    link_preview_inflight: HashSet<String>,
    pub key_request_feedback: HashMap<String, String>,
    pub favorite_gifs: Vec<FavoriteGif>,
    pub pending_reply_message_id: Option<String>,
    pub pending_edit_message_id: Option<String>,
    friends_override: Option<FriendsListResponse>,
    voice_join_seq: Arc<AtomicU64>,
}

impl AppBridge {
    pub fn new(
        core: Arc<CoreEngine>,
        media: Arc<MediaBridge>,
        rt: tokio::runtime::Handle,
        cx: &mut Context<Self>,
    ) -> Self {
        let (tx, mut rx) = mpsc::unbounded_channel::<BridgeSignal>();

        // Subscribe to CoreEngine and MediaBridge events inside Tokio runtime.
        let core_for_events = Arc::clone(&core);
        let media_for_events = Arc::clone(&media);
        let tx_core = tx.clone();
        let tx_media = tx.clone();

        rt.spawn(async move {
            let base = core_for_events.api().base_url().await;
            if tx_core.send(BridgeSignal::BaseUrl(base)).is_err() {
                return;
            }
            let initial = core_for_events.snapshot().await;
            if tx_core
                .send(BridgeSignal::Snapshot {
                    snap: initial,
                    clear_friends_override: false,
                })
                .is_err()
            {
                return;
            }

            let mut core_rx = core_for_events.subscribe();
            loop {
                match core_rx.recv().await {
                    Ok(ev) => {
                        let is_hydrated = matches!(ev, CoreEvent::Hydrated);
                        let is_friend_updated = matches!(ev, CoreEvent::FriendUpdated);
                        let snap = core_for_events.snapshot().await;
                        if tx_core
                            .send(BridgeSignal::Snapshot {
                                snap,
                                clear_friends_override: is_hydrated,
                            })
                            .is_err()
                        {
                            break;
                        }
                        // Only trigger friend refresh on FriendUpdated (never on Hydrated) to avoid loops.
                        if is_friend_updated
                            && tx_core.send(BridgeSignal::RefreshFriendsRequested).is_err()
                        {
                            break;
                        }
                        if is_hydrated {
                            let blocks = core_for_events
                                .api()
                                .list_blocks()
                                .await
                                .unwrap_or_default();
                            if tx_core.send(BridgeSignal::BlockedUsers(blocks)).is_err() {
                                break;
                            }
                        }
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                        let snap = core_for_events.snapshot().await;
                        if tx_core
                            .send(BridgeSignal::Snapshot {
                                snap,
                                clear_friends_override: false,
                            })
                            .is_err()
                        {
                            break;
                        }
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                }
            }
        });

        rt.spawn(async move {
            let mut media_rx = media_for_events.subscribe_events();
            loop {
                match media_rx.recv().await {
                    Ok(ev) => {
                        if tx_media.send(BridgeSignal::Media(ev)).is_err() {
                            break;
                        }
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                }
            }
        });

        cx.spawn(async move |this, cx| {
            while let Some(signal) = rx.recv().await {
                let should_refresh_friends = matches!(signal, BridgeSignal::RefreshFriendsRequested);
                if this
                    .update(cx, |bridge, cx| {
                        match signal {
                            BridgeSignal::BaseUrl(url) => {
                                if !url.trim().is_empty() {
                                    bridge.base_url = url;
                                }
                            }
                            BridgeSignal::Snapshot {
                                snap,
                                clear_friends_override,
                            } => {
                                if clear_friends_override {
                                    bridge.friends_override = None;
                                }
                                bridge.apply_snapshot(snap);
                            }
                            BridgeSignal::Media(ev) => {
                                bridge.apply_media_event(ev);
                            }
                            BridgeSignal::BlockedUsers(users) => {
                                bridge.blocked_users = users;
                            }
                            BridgeSignal::RefreshFriendsRequested => {}
                        }
                        if should_refresh_friends {
                            bridge.refresh_friends(cx);
                        }
                        cx.notify();
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();

        Self {
            core,
            media,
            rt,
            base_url: DEFAULT_SERVER_URL.to_string(),
            snapshot: CoreSnapshot::default(),
            speaking_user_ids: Vec::new(),
            active_view: ActiveView::Home,
            active_modal: None,
            modal_anchor: None,
            update_available: None,
            is_updating: false,
            update_progress: None,
            update_error: None,
            is_loading_auth: false,
            auth_error: None,
            voice_error: None,
            selected_guild_id: None,
            streamer_apps: Vec::new(),
            streamer_dismissed: false,
            detected_activity: None,
            blocked_users: Vec::new(),
            friend_action_error: None,
            friend_action_status: None,
            modal_error: None,
            invite_code_preview: None,
            voice_camera_on: false,
            context_menu: None,
            show_member_list: true,
            link_previews: HashMap::new(),
            link_preview_inflight: HashSet::new(),
            key_request_feedback: HashMap::new(),
            favorite_gifs: Vec::new(),
            pending_reply_message_id: None,
            pending_edit_message_id: None,
            friends_override: None,
            voice_join_seq: Arc::new(AtomicU64::new(0)),
        }
    }

    fn apply_snapshot(&mut self, mut snap: CoreSnapshot) {
        if snap.current_user.is_none() {
            self.active_view = ActiveView::Home;
            self.selected_guild_id = None;
            self.speaking_user_ids.clear();
            self.blocked_users.clear();
            self.voice_error = None;
            self.context_menu = None;
            self.friends_override = None;
        } else if let Some(ref f) = self.friends_override {
            snap.friends = f.friends.clone();
            snap.pending_friends = f.pending.clone();
            snap.incoming_friends = f.incoming.clone();
        }
        // Keep selected_guild_id valid if current guild was deleted.
        if let Some(ref gid) = self.selected_guild_id {
            if !snap.guilds.iter().any(|g| &g.id == gid) {
                self.selected_guild_id = None;
                if matches!(self.active_view, ActiveView::GuildChannel { .. }) {
                    self.active_view = ActiveView::Home;
                }
            }
        }
        self.snapshot = snap;
    }

    pub fn set_available_update(
        &mut self,
        update: Option<AvailableUpdate>,
        cx: &mut Context<Self>,
    ) {
        self.update_available = update;
        if self.update_available.is_some() {
            self.update_error = None;
        }
        cx.notify();
    }

    pub fn apply_available_update(&mut self, cx: &mut Context<Self>) {
        if self.is_updating {
            return;
        }
        let Some(update) = self.update_available.clone() else {
            return;
        };

        self.is_updating = true;
        self.update_error = None;
        self.update_progress = Some(UpdateProgress {
            percent: 0.0,
            transferred: 0,
            total: 0,
            installing: false,
        });
        cx.notify();

        let (prog_tx, mut prog_rx) = mpsc::unbounded_channel::<UpdateProgress>();
        let mut last_pct: i32 = -1;
        let mut last_installing = false;
        let task = self.rt.spawn(async move {
            updater::download_and_apply_update(&update, move |progress| {
                let pct = progress.percent.round() as i32;
                if pct != last_pct || progress.installing != last_installing {
                    last_pct = pct;
                    last_installing = progress.installing;
                    let _ = prog_tx.send(progress);
                }
            })
            .await
        });

        cx.spawn(async move |this, cx| {
            while let Some(progress) = prog_rx.recv().await {
                if this
                    .update(cx, |bridge, cx| {
                        bridge.update_progress = Some(progress);
                        cx.notify();
                    })
                    .is_err()
                {
                    return;
                }
            }

            let res = task.await;
            let _ = this.update(cx, |bridge, cx| {
                bridge.is_updating = false;
                bridge.update_progress = None;
                match res {
                    Ok(Ok(())) => {
                        bridge.update_available = None;
                        bridge.update_error = None;
                    }
                    Ok(Err(err)) => {
                        bridge.update_error = Some(err);
                    }
                    Err(join_err) => {
                        bridge.update_error = Some(format!("Falha na atualização: {join_err}"));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn apply_media_event(&mut self, ev: MediaEvent) {
        match ev {
            MediaEvent::SpeakingChanged(ids) => {
                self.speaking_user_ids = ids;
            }
            MediaEvent::ParticipantsChanged(list) => {
                if let Some(local) = list.iter().find(|p| p.is_local) {
                    self.voice_camera_on = local.is_camera_enabled;
                }
            }
            MediaEvent::ActivityDetected(activity) => {
                self.detected_activity = activity;
            }
            MediaEvent::StreamerAppsChanged(apps) => {
                if apps.is_empty() {
                    self.streamer_dismissed = false;
                }
                self.streamer_apps = apps;
            }
            MediaEvent::Disconnected { .. } => {
                self.speaking_user_ids.clear();
                self.voice_camera_on = false;
            }
            _ => {}
        }
    }

    pub fn is_streamer_mode(&self) -> bool {
        !self.streamer_apps.is_empty() && !self.streamer_dismissed
    }

    pub fn dismiss_streamer_mode(&mut self, cx: &mut Context<Self>) {
        self.streamer_dismissed = true;
        cx.notify();
    }

    pub fn is_user_speaking(&self, user_id: &str) -> bool {
        self.speaking_user_ids.iter().any(|id| id == user_id)
    }

    pub fn active_guild(&self) -> Option<&zerovc_core::types::Guild> {
        let gid = match &self.active_view {
            ActiveView::GuildChannel { guild_id, .. } => Some(guild_id.as_str()),
            _ => self.selected_guild_id.as_deref(),
        }?;
        self.snapshot.guilds.iter().find(|g| g.id == gid)
    }

    pub fn set_active_view(&mut self, view: ActiveView, cx: &mut Context<Self>) {
        if let ActiveView::GuildChannel { ref guild_id, .. } = view {
            self.selected_guild_id = Some(guild_id.clone());
        } else if matches!(
            view,
            ActiveView::Home | ActiveView::Dm { .. } | ActiveView::DmGroup { .. }
        ) {
            self.selected_guild_id = None;
        }
        self.active_view = view;
        cx.notify();
    }

    pub fn select_guild(&mut self, guild_id: String, cx: &mut Context<Self>) {
        self.selected_guild_id = Some(guild_id.clone());
        if let Some(guild) = self.snapshot.guilds.iter().find(|g| g.id == guild_id) {
            let mut text_channels: Vec<_> = guild
                .channels
                .iter()
                .filter(|c| c.channel_type == ChannelType::Text)
                .collect();
            text_channels.sort_by_key(|c| c.position);
            if let Some(first) = text_channels.first() {
                self.active_view = ActiveView::GuildChannel {
                    guild_id: guild_id.clone(),
                    channel_id: first.id.clone(),
                };
            } else {
                self.active_view = ActiveView::GuildChannel {
                    guild_id: guild_id.clone(),
                    channel_id: String::new(),
                };
            }
        }
        cx.notify();

        let core = Arc::clone(&self.core);
        let gid = guild_id;
        let task = self
            .rt
            .spawn(async move { core.fetch_guild_details(&gid).await });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(_)) = task.await {
                let _ = this.update(cx, |b, cx| {
                    b.refresh_snapshot(cx);
                });
            }
        })
        .detach();
    }

    pub fn open_modal(&mut self, modal: ActiveModal, cx: &mut Context<Self>) {
        self.modal_error = None;
        self.invite_code_preview = None;
        self.modal_anchor = None;
        self.active_modal = Some(modal);
        cx.notify();
    }

    pub fn open_user_profile(
        &mut self,
        user: User,
        anchor: Option<(f32, f32)>,
        cx: &mut Context<Self>,
    ) {
        self.modal_error = None;
        self.invite_code_preview = None;
        self.modal_anchor = anchor;
        self.active_modal = Some(ActiveModal::UserProfile(user));
        cx.notify();
    }

    pub fn open_user_profile_focus(&mut self, user: User, cx: &mut Context<Self>) {
        self.modal_error = None;
        self.invite_code_preview = None;
        self.modal_anchor = None;
        self.active_modal = Some(ActiveModal::UserProfileFocus(user));
        cx.notify();
    }

    pub fn close_modal(&mut self, cx: &mut Context<Self>) {
        self.modal_error = None;
        self.invite_code_preview = None;
        self.modal_anchor = None;
        self.active_modal = None;
        cx.notify();
    }

    pub fn open_context_menu(
        &mut self,
        position: (f32, f32),
        entries: Vec<ContextMenuEntry>,
        cx: &mut Context<Self>,
    ) {
        self.context_menu = Some(ContextMenuState { position, entries });
        cx.notify();
    }

    pub fn close_context_menu(&mut self, cx: &mut Context<Self>) {
        if self.context_menu.take().is_some() {
            cx.notify();
        }
    }

    pub fn toggle_member_list(&mut self, cx: &mut Context<Self>) {
        self.show_member_list = !self.show_member_list;
        cx.notify();
    }

    pub fn open_global_confirm(
        &mut self,
        title: impl Into<String>,
        message: impl Into<String>,
        confirm_label: impl Into<String>,
        destructive: bool,
        action: ContextMenuAction,
        cx: &mut Context<Self>,
    ) {
        self.open_modal(
            ActiveModal::GlobalConfirm {
                title: title.into(),
                message: message.into(),
                confirm_label: confirm_label.into(),
                destructive,
                action,
            },
            cx,
        );
    }

    pub fn execute_context_menu_action(
        &mut self,
        action: ContextMenuAction,
        cx: &mut Context<Self>,
    ) {
        match action {
            ContextMenuAction::CopyText(text) => {
                cx.write_to_clipboard(ClipboardItem::new_string(text));
            }
            ContextMenuAction::OpenUserProfile(user) => {
                self.open_user_profile(user, None, cx);
            }
            ContextMenuAction::OpenDmWithUser(user_id) => {
                self.open_dm_with_user(user_id, cx);
            }
            ContextMenuAction::LeaveGuild(guild_id) => {
                if self.selected_guild_id.as_deref() == Some(guild_id.as_str()) {
                    self.selected_guild_id = None;
                    if matches!(self.active_view, ActiveView::GuildChannel { .. }) {
                        self.active_view = ActiveView::Home;
                    }
                    cx.notify();
                }
                let core = Arc::clone(&self.core);
                let task = self.rt.spawn(async move {
                    core.api()
                        .leave_guild(&guild_id)
                        .await
                        .map_err(|e| e.to_string())?;
                    let _ = core.hydrate().await;
                    Ok::<_, String>(())
                });
                cx.spawn(async move |this, cx| {
                    match task.await {
                        Ok(Ok(())) => {
                            let _ = this.update(cx, |b, cx| b.refresh_snapshot(cx));
                        }
                        Ok(Err(err)) => tracing::warn!("leave_guild failed: {err}"),
                        Err(err) => tracing::warn!("leave_guild join failed: {err}"),
                    }
                })
                .detach();
            }
            ContextMenuAction::OpenChannelSettings(channel_id) => {
                self.open_modal(ActiveModal::ChannelSettings(channel_id), cx);
            }
            ContextMenuAction::DeleteChannel {
                guild_id,
                channel_id,
            } => {
                let core = Arc::clone(&self.core);
                let gid = guild_id.clone();
                let cid = channel_id.clone();
                let task = self.rt.spawn(async move {
                    core.api()
                        .delete_channel(&channel_id)
                        .await
                        .map_err(|e| e.to_string())?;
                    let _ = core.fetch_guild_details(&guild_id).await;
                    Ok::<_, String>(core.snapshot().await)
                });
                cx.spawn(async move |this, cx| match task.await {
                    Ok(Ok(snap)) => {
                        let _ = this.update(cx, |b, cx| {
                            b.apply_snapshot(snap);
                            if matches!(
                                &b.active_view,
                                ActiveView::GuildChannel { channel_id, .. } if channel_id == &cid
                            ) {
                                b.select_guild(gid, cx);
                            } else {
                                cx.notify();
                            }
                        });
                    }
                    Ok(Err(err)) => tracing::warn!("delete_channel failed: {err}"),
                    Err(err) => tracing::warn!("delete_channel join failed: {err}"),
                })
                .detach();
            }
            ContextMenuAction::OpenCreateChannel(guild_id) => {
                self.selected_guild_id = Some(guild_id);
                self.open_modal(ActiveModal::CreateChannel, cx);
            }
            ContextMenuAction::OpenServerSettings(guild_id) => {
                self.selected_guild_id = Some(guild_id);
                self.open_modal(ActiveModal::ServerSettings, cx);
            }
            ContextMenuAction::OpenInvite(guild_id) => {
                self.selected_guild_id = Some(guild_id);
                self.open_modal(ActiveModal::Invite, cx);
            }
            ContextMenuAction::KickMember { guild_id, user_id } => {
                let core = Arc::clone(&self.core);
                let task = self.rt.spawn(async move {
                    core.api()
                        .kick_member(&guild_id, &user_id)
                        .await
                        .map_err(|e| e.to_string())?;
                    let _ = core.fetch_guild_details(&guild_id).await;
                    Ok::<_, String>(())
                });
                cx.spawn(async move |this, cx| match task.await {
                    Ok(Ok(())) => {
                        let _ = this.update(cx, |b, cx| b.refresh_snapshot(cx));
                    }
                    Ok(Err(err)) => tracing::warn!("kick_member failed: {err}"),
                    Err(err) => tracing::warn!("kick_member join failed: {err}"),
                })
                .detach();
            }
            ContextMenuAction::MuteMember {
                guild_id,
                user_id,
                duration_secs,
            } => {
                let core = Arc::clone(&self.core);
                let task = self.rt.spawn(async move {
                    core.api()
                        .mute_member(&guild_id, &user_id, duration_secs)
                        .await
                        .map_err(|e| e.to_string())?;
                    let _ = core.fetch_guild_details(&guild_id).await;
                    Ok::<_, String>(())
                });
                cx.spawn(async move |this, cx| match task.await {
                    Ok(Ok(())) => {
                        let _ = this.update(cx, |b, cx| b.refresh_snapshot(cx));
                    }
                    Ok(Err(err)) => tracing::warn!("mute_member failed: {err}"),
                    Err(err) => tracing::warn!("mute_member join failed: {err}"),
                })
                .detach();
            }
            ContextMenuAction::BanMember { guild_id, user_id } => {
                let core = Arc::clone(&self.core);
                let task = self.rt.spawn(async move {
                    core.api()
                        .ban_member(&guild_id, &user_id, None)
                        .await
                        .map_err(|e| e.to_string())?;
                    let _ = core.fetch_guild_details(&guild_id).await;
                    Ok::<_, String>(())
                });
                cx.spawn(async move |this, cx| match task.await {
                    Ok(Ok(())) => {
                        let _ = this.update(cx, |b, cx| b.refresh_snapshot(cx));
                    }
                    Ok(Err(err)) => tracing::warn!("ban_member failed: {err}"),
                    Err(err) => tracing::warn!("ban_member join failed: {err}"),
                })
                .detach();
            }
            ContextMenuAction::PinMessage {
                channel_id,
                message_id,
                currently_pinned: _,
            } => {
                let core = Arc::clone(&self.core);
                let is_dm =
                    matches!(&self.active_view, ActiveView::Dm { room_id } if room_id == &channel_id);
                let is_group = matches!(
                    &self.active_view,
                    ActiveView::DmGroup { group_id } if group_id == &channel_id
                );
                let task = self.rt.spawn(async move {
                    if is_dm {
                        core.api()
                            .toggle_dm_pin(&channel_id, &message_id)
                            .await
                            .map_err(|e| e.to_string())?;
                    } else if is_group {
                        core.api()
                            .toggle_dm_group_pin(&channel_id, &message_id)
                            .await
                            .map_err(|e| e.to_string())?;
                    } else {
                        core.api()
                            .toggle_channel_pin(&channel_id, &message_id)
                            .await
                            .map_err(|e| e.to_string())?;
                        let _ = core.load_channel_messages(&channel_id, 50, None).await;
                    }
                    Ok::<_, String>(())
                });
                cx.spawn(async move |this, cx| match task.await {
                    Ok(Ok(())) => {
                        let _ = this.update(cx, |b, cx| b.refresh_snapshot(cx));
                    }
                    Ok(Err(err)) => tracing::warn!("toggle_pin failed: {err}"),
                    Err(err) => tracing::warn!("toggle_pin join failed: {err}"),
                })
                .detach();
            }
            ContextMenuAction::ReplyMessage(message_id) => {
                self.pending_reply_message_id = Some(message_id);
                cx.notify();
            }
            ContextMenuAction::EditMessage(message_id) => {
                self.pending_edit_message_id = Some(message_id);
                cx.notify();
            }
            ContextMenuAction::DeleteMessage {
                channel_id,
                message_id,
            } => {
                let core = Arc::clone(&self.core);
                let is_dm =
                    matches!(&self.active_view, ActiveView::Dm { room_id } if room_id == &channel_id);
                let is_group = matches!(
                    &self.active_view,
                    ActiveView::DmGroup { group_id } if group_id == &channel_id
                );
                let task = self.rt.spawn(async move {
                    if is_dm {
                        core.api()
                            .delete_dm_message(&channel_id, &message_id)
                            .await
                            .map_err(|e| e.to_string())?;
                    } else if is_group {
                        core.api()
                            .delete_dm_group_message(&channel_id, &message_id)
                            .await
                            .map_err(|e| e.to_string())?;
                    } else {
                        core.api()
                            .delete_channel_message(&channel_id, &message_id)
                            .await
                            .map_err(|e| e.to_string())?;
                        let _ = core.load_channel_messages(&channel_id, 50, None).await;
                    }
                    Ok::<_, String>(())
                });
                cx.spawn(async move |this, cx| match task.await {
                    Ok(Ok(())) => {
                        let _ = this.update(cx, |b, cx| b.refresh_snapshot(cx));
                    }
                    Ok(Err(err)) => tracing::warn!("delete_message failed: {err}"),
                    Err(err) => tracing::warn!("delete_message join failed: {err}"),
                })
                .detach();
            }
        }
    }

    pub fn login_with_browser(&mut self, mode: Option<&'static str>, cx: &mut Context<Self>) {
        if self.is_loading_auth {
            return;
        }
        self.is_loading_auth = true;
        self.auth_error = None;
        cx.notify();

        let core = Arc::clone(&self.core);
        let task = self
            .rt
            .spawn(async move { core.login_with_browser(mode).await });

        cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |bridge, cx| {
                bridge.is_loading_auth = false;
                match res {
                    Ok(Ok(_user)) => {
                        bridge.auth_error = None;
                    }
                    Ok(Err(err)) => {
                        bridge.auth_error = Some(err);
                    }
                    Err(join_err) => {
                        bridge.auth_error = Some(format!("Erro interno de autenticação: {join_err}"));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn logout(&mut self, cx: &mut Context<Self>) {
        let core = Arc::clone(&self.core);
        let media = Arc::clone(&self.media);
        let task = self.rt.spawn(async move {
            media.disconnect().await;
            core.logout().await
        });

        cx.spawn(async move |this, cx| {
            let _ = task.await;
            let _ = this.update(cx, |bridge, cx| {
                bridge.active_modal = None;
                bridge.active_view = ActiveView::Home;
                bridge.selected_guild_id = None;
                cx.notify();
            });
        })
        .detach();
    }

    pub fn join_voice_channel(&mut self, channel_id: String, cx: &mut Context<Self>) {
        if self.snapshot.active_voice_channel_id.as_deref() == Some(channel_id.as_str()) {
            self.active_view = ActiveView::VoiceStage;
            cx.notify();
            return;
        }
        self.voice_error = None;
        self.active_view = ActiveView::VoiceStage;
        cx.notify();

        let seq = self.voice_join_seq.fetch_add(1, Ordering::SeqCst) + 1;
        let voice_join_seq = Arc::clone(&self.voice_join_seq);

        let core = Arc::clone(&self.core);
        let media = Arc::clone(&self.media);
        let is_muted = self.snapshot.voice_muted;
        let is_deafened = self.snapshot.voice_deafened;
        let settings = self.snapshot.settings.clone();

        let task = self.rt.spawn(async move {
            let join_resp = core
                .join_voice(&channel_id, is_muted, is_deafened)
                .await
                .map_err(|e| e.to_string())?;

            if voice_join_seq.load(Ordering::SeqCst) != seq {
                core.rollback_voice_join(&channel_id).await;
                return Ok::<bool, String>(false);
            }

            let audio_cfg = AudioInputConfig {
                mode: settings.audio_processing_mode.clone(),
                rnnoise_level: settings.rnnoise_level.clone(),
                vad_auto_sensitivity: settings.vad_auto_sensitivity,
                vad_sensitivity: settings.vad_sensitivity,
                vad_hangover: settings.vad_hangover as u64,
                echo_cancellation: settings.echo_cancellation,
                noise_suppression: settings.noise_suppression,
                auto_gain_control: settings.auto_gain_control,
                volume: settings.input_volume as f32,
            };
            let in_dev = if settings.audio_input_device_id.is_empty() {
                None
            } else {
                Some(settings.audio_input_device_id.clone())
            };
            let out_dev = if settings.audio_output_device_id.is_empty() {
                None
            } else {
                Some(settings.audio_output_device_id.clone())
            };

            if let Err(err) = media
                .connect(
                    join_resp.livekit_url,
                    join_resp.token,
                    !is_muted,
                    join_resp.e2ee_enabled.unwrap_or(false),
                    audio_cfg,
                    in_dev,
                    out_dev,
                )
                .await
            {
                core.rollback_voice_join(&channel_id).await;
                return Err(err);
            }

            if voice_join_seq.load(Ordering::SeqCst) != seq {
                let active_after = core.snapshot().await.active_voice_channel_id;
                if active_after.is_none() || active_after.as_deref() == Some(channel_id.as_str()) {
                    media.disconnect().await;
                }
                core.rollback_voice_join(&channel_id).await;
                return Ok::<bool, String>(false);
            }

            if is_deafened {
                let _ = media.set_deafened(true).await;
            }
            Ok::<bool, String>(true)
        });

        cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |bridge, cx| {
                if bridge.voice_join_seq.load(Ordering::SeqCst) != seq {
                    bridge.refresh_snapshot(cx);
                    return;
                }
                match res {
                    Ok(Ok(true)) => {
                        bridge.voice_error = None;
                    }
                    Ok(Ok(false)) => {}
                    Ok(Err(err)) => {
                        bridge.voice_error = Some(err);
                    }
                    Err(join_err) => {
                        bridge.voice_error =
                            Some(format!("Erro ao conectar ao canal de voz: {join_err}"));
                    }
                }
                bridge.refresh_snapshot(cx);
                cx.notify();
            });
        })
        .detach();
    }

    pub fn leave_voice(&mut self, cx: &mut Context<Self>) {
        self.voice_join_seq.fetch_add(1, Ordering::SeqCst);
        self.voice_error = None;
        if matches!(self.active_view, ActiveView::VoiceStage) {
            if let Some(gid) = self.selected_guild_id.clone() {
                self.select_guild(gid, cx);
            } else {
                self.active_view = ActiveView::Home;
            }
        }
        cx.notify();
        let core = Arc::clone(&self.core);
        let media = Arc::clone(&self.media);
        let task = self.rt.spawn(async move {
            media.disconnect().await;
            let _ = core.leave_voice().await;
        });

        cx.spawn(async move |this, cx| {
            let _ = task.await;
            let _ = this.update(cx, |bridge, cx| {
                bridge.speaking_user_ids.clear();
                bridge.voice_error = None;
                bridge.refresh_snapshot(cx);
                cx.notify();
            });
        })
        .detach();
    }

    pub fn toggle_mute(&mut self, cx: &mut Context<Self>) {
        let next_muted = !self.snapshot.voice_muted;
        let core = Arc::clone(&self.core);
        let media = Arc::clone(&self.media);
        let in_call = self.snapshot.active_voice_channel_id.is_some();

        let task = self.rt.spawn(async move {
            if in_call {
                let _ = media.set_muted(next_muted).await;
                let _ = core.update_voice_state(Some(next_muted), None, None).await;
            }
        });

        self.snapshot.voice_muted = next_muted;
        cx.notify();

        cx.spawn(async move |this, cx| {
            let _ = task.await;
            let _ = this.update(cx, |bridge, cx| {
                bridge.refresh_snapshot(cx);
            });
        })
        .detach();
    }

    pub fn toggle_deafen(&mut self, cx: &mut Context<Self>) {
        let next_deaf = !self.snapshot.voice_deafened;
        let next_muted = if next_deaf {
            Some(true)
        } else {
            None
        };
        let core = Arc::clone(&self.core);
        let media = Arc::clone(&self.media);
        let in_call = self.snapshot.active_voice_channel_id.is_some();

        let task = self.rt.spawn(async move {
            if in_call {
                let _ = media.set_deafened(next_deaf).await;
                let _ = core
                    .update_voice_state(next_muted, Some(next_deaf), None)
                    .await;
            }
        });

        self.snapshot.voice_deafened = next_deaf;
        if next_deaf {
            self.snapshot.voice_muted = true;
        }
        cx.notify();

        cx.spawn(async move |this, cx| {
            let _ = task.await;
            let _ = this.update(cx, |bridge, cx| {
                bridge.refresh_snapshot(cx);
            });
        })
        .detach();
    }

    pub fn toggle_camera(&mut self, enable: bool, cx: &mut Context<Self>) {
        self.voice_camera_on = enable;
        cx.notify();

        let media = Arc::clone(&self.media);
        let task = self
            .rt
            .spawn(async move { media.set_camera_enabled(enable, None).await });

        cx.spawn(async move |this, cx| {
            let _ = task.await;
            let _ = this.update(cx, |_, cx| cx.notify());
        })
        .detach();
    }

    pub fn refresh_snapshot(&self, cx: &mut Context<Self>) {
        let core = Arc::clone(&self.core);
        let task = self.rt.spawn(async move { core.snapshot().await });
        cx.spawn(async move |this, cx| {
            if let Ok(snap) = task.await {
                let _ = this.update(cx, |bridge, cx| {
                    bridge.apply_snapshot(snap);
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub fn refresh_friends(&self, cx: &mut Context<Self>) {
        let core = Arc::clone(&self.core);
        let task = self.rt.spawn(async move {
            let (friends_res, blocks_res) =
                tokio::join!(core.api().list_friends(), core.api().list_blocks());
            (friends_res.ok(), blocks_res.ok())
        });

        cx.spawn(async move |this, cx| {
            if let Ok((friends_opt, blocks_opt)) = task.await {
                let _ = this.update(cx, |bridge, cx| {
                    if let Some(friends_resp) = friends_opt {
                        bridge.snapshot.friends = friends_resp.friends.clone();
                        bridge.snapshot.pending_friends = friends_resp.pending.clone();
                        bridge.snapshot.incoming_friends = friends_resp.incoming.clone();
                        bridge.friends_override = Some(friends_resp);
                    }
                    if let Some(blocks) = blocks_opt {
                        bridge.blocked_users = blocks;
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub fn refresh_blocked_users(&self, cx: &mut Context<Self>) {
        let core = Arc::clone(&self.core);
        let task = self
            .rt
            .spawn(async move { core.api().list_blocks().await.unwrap_or_default() });
        cx.spawn(async move |this, cx| {
            if let Ok(users) = task.await {
                let _ = this.update(cx, |bridge, cx| {
                    bridge.blocked_users = users;
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub fn send_friend_request(&mut self, username: String, cx: &mut Context<Self>) {
        let trimmed = username.trim().to_string();
        if trimmed.is_empty() {
            return;
        }
        self.friend_action_error = None;
        self.friend_action_status = None;
        cx.notify();

        let core = Arc::clone(&self.core);
        let task = self.rt.spawn(async move {
            core.api()
                .send_friend_request(&trimmed)
                .await
                .map_err(|e| e.to_string())?;
            let _ = core.hydrate().await;
            Ok::<_, String>(trimmed)
        });

        cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |bridge, cx| {
                match res {
                    Ok(Ok(name)) => {
                        bridge.friend_action_status =
                            Some(format!("Pedido de amizade enviado para @{name}."));
                        bridge.friend_action_error = None;
                    }
                    Ok(Err(err)) => {
                        bridge.friend_action_error = Some(err);
                    }
                    Err(err) => {
                        bridge.friend_action_error = Some(err.to_string());
                    }
                }
                bridge.refresh_snapshot(cx);
                cx.notify();
            });
        })
        .detach();
    }

    pub fn accept_friend_request(&mut self, friendship_id: String, cx: &mut Context<Self>) {
        let core = Arc::clone(&self.core);
        let task = self.rt.spawn(async move {
            let res = core
                .api()
                .accept_friend_request(&friendship_id)
                .await
                .map_err(|e| e.to_string());
            let _ = core.hydrate().await;
            res
        });

        cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |bridge, cx| {
                if let Ok(Err(err)) = res {
                    bridge.friend_action_error = Some(err);
                }
                bridge.refresh_snapshot(cx);
                cx.notify();
            });
        })
        .detach();
    }

    pub fn remove_friend(&mut self, friendship_id: String, cx: &mut Context<Self>) {
        let core = Arc::clone(&self.core);
        let task = self.rt.spawn(async move {
            let res = core
                .api()
                .remove_friend(&friendship_id)
                .await
                .map_err(|e| e.to_string());
            let _ = core.hydrate().await;
            res
        });

        cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |bridge, cx| {
                if let Ok(Err(err)) = res {
                    bridge.friend_action_error = Some(err);
                }
                bridge.refresh_snapshot(cx);
                cx.notify();
            });
        })
        .detach();
    }

    pub fn unblock_user(&mut self, user_id: String, cx: &mut Context<Self>) {
        let core = Arc::clone(&self.core);
        let task = self.rt.spawn(async move {
            core.api()
                .unblock_user(&user_id)
                .await
                .map_err(|e| e.to_string())?;
            Ok::<Vec<User>, String>(core.api().list_blocks().await.unwrap_or_default())
        });

        cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |bridge, cx| {
                match res {
                    Ok(Ok(blocks)) => {
                        bridge.blocked_users = blocks;
                        bridge.friend_action_error = None;
                    }
                    Ok(Err(err)) => {
                        bridge.friend_action_error = Some(err);
                    }
                    Err(err) => {
                        bridge.friend_action_error = Some(err.to_string());
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn open_dm_with_user(&mut self, user_id: String, cx: &mut Context<Self>) {
        let core = Arc::clone(&self.core);
        let task = self.rt.spawn(async move {
            let room = core
                .api()
                .create_or_get_dm(&user_id)
                .await
                .map_err(|e| e.to_string())?;
            let _ = core.hydrate().await;
            Ok::<String, String>(room.id)
        });

        cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |bridge, cx| {
                if let Ok(Ok(room_id)) = res {
                    bridge.selected_guild_id = None;
                    bridge.active_view = ActiveView::Dm { room_id };
                    bridge.active_modal = None;
                    bridge.refresh_snapshot(cx);
                } else if let Ok(Err(err)) = res {
                    bridge.friend_action_error = Some(err);
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn create_guild(&mut self, name: String, cx: &mut Context<Self>) {
        let trimmed = name.trim().to_string();
        if trimmed.is_empty() {
            self.modal_error = Some("Informe o nome do servidor.".to_string());
            cx.notify();
            return;
        }
        let core = Arc::clone(&self.core);
        let task = self.rt.spawn(async move {
            let guild = core
                .api()
                .create_guild(&trimmed, None)
                .await
                .map_err(|e| e.to_string())?;
            let _ = core.hydrate().await;
            Ok::<String, String>(guild.id)
        });

        cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |bridge, cx| {
                match res {
                    Ok(Ok(guild_id)) => {
                        bridge.active_modal = None;
                        bridge.modal_error = None;
                        bridge.refresh_snapshot(cx);
                        bridge.select_guild(guild_id, cx);
                    }
                    Ok(Err(err)) => {
                        bridge.modal_error = Some(err);
                    }
                    Err(err) => {
                        bridge.modal_error = Some(err.to_string());
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn create_channel(
        &mut self,
        guild_id: String,
        name: String,
        channel_type: ChannelType,
        cx: &mut Context<Self>,
    ) {
        let trimmed = name.trim().to_string();
        if trimmed.is_empty() {
            self.modal_error = Some("Informe o nome do canal.".to_string());
            cx.notify();
            return;
        }
        let core = Arc::clone(&self.core);
        let task = self.rt.spawn(async move {
            let ch = core
                .api()
                .create_channel(&guild_id, &trimmed, channel_type, None, None)
                .await
                .map_err(|e| e.to_string())?;
            let _ = core.hydrate().await;
            Ok::<_, String>((guild_id, ch))
        });

        cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |bridge, cx| {
                match res {
                    Ok(Ok((guild_id, ch))) => {
                        bridge.active_modal = None;
                        bridge.modal_error = None;
                        if ch.channel_type == ChannelType::Text {
                            bridge.active_view = ActiveView::GuildChannel {
                                guild_id,
                                channel_id: ch.id,
                            };
                        }
                        bridge.refresh_snapshot(cx);
                    }
                    Ok(Err(err)) => {
                        bridge.modal_error = Some(err);
                    }
                    Err(err) => {
                        bridge.modal_error = Some(err.to_string());
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn generate_invite(&mut self, guild_id: String, cx: &mut Context<Self>) {
        let core = Arc::clone(&self.core);
        let task = self.rt.spawn(async move {
            core.api()
                .create_invite(&guild_id, false, None, None)
                .await
                .map_err(|e| e.to_string())
        });

        cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |bridge, cx| {
                match res {
                    Ok(Ok(inv)) => {
                        bridge.invite_code_preview = Some(inv.code);
                        bridge.modal_error = None;
                    }
                    Ok(Err(err)) => {
                        bridge.modal_error = Some(err);
                    }
                    Err(err) => {
                        bridge.modal_error = Some(err.to_string());
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn should_censor_usernames(&self) -> bool {
        if !self.is_streamer_mode() {
            return false;
        }
        self.core
            .store()
            .get_setting("streamerMode")
            .ok()
            .flatten()
            .and_then(|v| v.get("censorUsernames").and_then(|b| b.as_bool()))
            .unwrap_or(self.snapshot.settings.censor_usernames)
    }

    pub fn fetch_link_preview(&mut self, url: String, cx: &mut Context<Self>) {
        let trimmed = url.trim().to_string();
        if trimmed.is_empty()
            || self.link_previews.contains_key(&trimmed)
            || self.link_preview_inflight.contains(&trimmed)
        {
            return;
        }
        self.link_preview_inflight.insert(trimmed.clone());

        let core = Arc::clone(&self.core);
        let target = trimmed.clone();
        let task = self
            .rt
            .spawn(async move { core.get_link_preview(&target).await.ok() });

        cx.spawn(async move |this, cx| {
            let res = task.await.ok().flatten();
            let _ = this.update(cx, |bridge, cx| {
                bridge.link_preview_inflight.remove(&trimmed);
                bridge.link_previews.insert(trimmed, res);
                cx.notify();
            });
        })
        .detach();
    }

    pub fn request_e2ee_key(&mut self, message: Message, cx: &mut Context<Self>) {
        let message_id = message.id.clone();
        let session_id = message
            .e2ee_meta
            .as_ref()
            .and_then(|m| m.get("session_id"))
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);

        let Some(session_id) = session_id else {
            self.key_request_feedback.insert(
                message_id,
                "Chave indisponível para esta mensagem".to_string(),
            );
            cx.notify();
            return;
        };

        let epoch = message
            .e2ee_meta
            .as_ref()
            .and_then(|m| m.get("epoch"))
            .and_then(|v| v.as_i64())
            .unwrap_or(0) as i32;

        let (conversation_id, conversation_type) = if let Some(dm_id) = message.dm_room_id.as_deref() {
            (dm_id.to_string(), "dm".to_string())
        } else if let Some(group_id) = message.group_id.as_deref() {
            (group_id.to_string(), "dm_group".to_string())
        } else if let Some(ch_id) = message.channel_id.as_deref() {
            (ch_id.to_string(), "channel".to_string())
        } else {
            self.key_request_feedback.insert(
                message_id,
                "Conversa indisponível para solicitação".to_string(),
            );
            cx.notify();
            return;
        };

        self.key_request_feedback
            .insert(message_id.clone(), "Solicitando...".to_string());
        cx.notify();

        let core = Arc::clone(&self.core);
        let task = self.rt.spawn(async move {
            // 1. Try syncing conversation room keys and all user room keys first.
            let mut found_in_sync = false;
            if let Ok(keys) = core
                .api()
                .e2ee_get_conversation_room_keys(&conversation_id)
                .await
            {
                for item in &keys {
                    if item.session_id == session_id {
                        found_in_sync = true;
                    }
                    if let Ok(bytes) = serde_json::to_vec(item).map(Zeroizing::new) {
                        let _ = core
                            .store()
                            .e2ee_set("megolm_inbound", &item.session_id, &bytes);
                    }
                }
            }
            if !found_in_sync {
                if let Ok(keys) = core.api().e2ee_get_my_room_keys().await {
                    for item in &keys {
                        if item.session_id == session_id {
                            found_in_sync = true;
                        }
                        if let Ok(bytes) = serde_json::to_vec(item).map(Zeroizing::new) {
                            let _ = core
                                .store()
                                .e2ee_set("megolm_inbound", &item.session_id, &bytes);
                        }
                    }
                }
            }
            if found_in_sync {
                return Ok::<_, String>("Chave recuperada!".to_string());
            }

            // 2. Dispatch key request to other active devices in the conversation.
            let requester_device_id = core
                .store()
                .get_setting("zerovc_device_id")
                .ok()
                .flatten()
                .and_then(|v| v.as_str().map(str::to_string))
                .filter(|s| !s.trim().is_empty())
                .ok_or_else(|| "Dispositivo E2EE não registrado".to_string())?;

            let payload = KeyRequestPayload {
                conversation_id,
                conversation_type,
                session_id,
                epoch,
                requester_device_id,
            };
            core.api()
                .e2ee_request_key(&payload)
                .await
                .map_err(|e| e.to_string())?;
            Ok("Chave solicitada".to_string())
        });

        cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |bridge, cx| {
                let msg = match res {
                    Ok(Ok(status)) => status,
                    Ok(Err(_)) | Err(_) => "Não foi possível solicitar a chave agora".to_string(),
                };
                bridge.key_request_feedback.insert(message_id, msg);
                cx.notify();
            });
        })
        .detach();
    }

    pub fn is_favorite_gif(&self, gif_url: &str) -> bool {
        self.favorite_gifs.iter().any(|g| g.gif_url == gif_url)
    }

    pub fn refresh_favorite_gifs(&mut self, cx: &mut Context<Self>) {
        let core = Arc::clone(&self.core);
        let task = self
            .rt
            .spawn(async move { core.api().get_favorite_gifs().await.ok() });
        cx.spawn(async move |this, cx| {
            if let Ok(Some(favs)) = task.await {
                let _ = this.update(cx, |bridge, cx| {
                    bridge.favorite_gifs = favs;
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub fn toggle_favorite_gif(
        &mut self,
        gif_url: String,
        preview_url: Option<String>,
        title: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let is_fav = self.is_favorite_gif(&gif_url);
        if is_fav {
            self.favorite_gifs.retain(|g| g.gif_url != gif_url);
        } else {
            self.favorite_gifs.insert(
                0,
                FavoriteGif {
                    id: String::new(),
                    user_id: self
                        .snapshot
                        .current_user
                        .as_ref()
                        .map(|u| u.id.clone())
                        .unwrap_or_default(),
                    gif_url: gif_url.clone(),
                    preview_url: preview_url.clone(),
                    title: title.clone(),
                    created_at: String::new(),
                },
            );
        }
        cx.notify();

        let core = Arc::clone(&self.core);
        let task = self.rt.spawn(async move {
            if is_fav {
                let _ = core.api().remove_favorite_gif(&gif_url).await;
            } else {
                let _ = core
                    .api()
                    .add_favorite_gif(&gif_url, preview_url.as_deref(), title.as_deref())
                    .await;
            }
            core.api().get_favorite_gifs().await.ok()
        });

        cx.spawn(async move |this, cx| {
            if let Ok(Some(favs)) = task.await {
                let _ = this.update(cx, |bridge, cx| {
                    bridge.favorite_gifs = favs;
                    cx.notify();
                });
            }
        })
        .detach();
    }
}
