use std::sync::Arc;

use gpui::Context;
use tokio::sync::mpsc;
use zerovc_core::events::CoreEvent;
use zerovc_core::state::{CoreEngine, CoreSnapshot};
use zerovc_core::types::{ChannelType, User};
use zerovc_media::{AudioInputConfig, DetectedActivity, MediaBridge, MediaEvent};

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
    RecoveryKey,
    CreateServer,
    CreateChannel,
    Invite,
}

enum BridgeSignal {
    Snapshot(CoreSnapshot),
    Media(MediaEvent),
    BlockedUsers(Vec<User>),
    RefreshFriendsRequested,
}

pub struct AppBridge {
    pub core: Arc<CoreEngine>,
    pub media: Arc<MediaBridge>,
    pub rt: tokio::runtime::Handle,
    pub snapshot: CoreSnapshot,
    pub speaking_user_ids: Vec<String>,
    pub active_view: ActiveView,
    pub active_modal: Option<ActiveModal>,
    pub update_available: Option<String>,
    pub is_loading_auth: bool,
    pub auth_error: Option<String>,
    pub selected_guild_id: Option<String>,
    pub streamer_apps: Vec<String>,
    pub detected_activity: Option<DetectedActivity>,
    pub blocked_users: Vec<User>,
    pub friend_action_error: Option<String>,
    pub friend_action_status: Option<String>,
    pub modal_error: Option<String>,
    pub invite_code_preview: Option<String>,
    pub voice_camera_on: bool,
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
            let initial = core_for_events.snapshot().await;
            let _ = tx_core.send(BridgeSignal::Snapshot(initial));

            let mut core_rx = core_for_events.subscribe();
            loop {
                match core_rx.recv().await {
                    Ok(ev) => {
                        let snap = core_for_events.snapshot().await;
                        let _ = tx_core.send(BridgeSignal::Snapshot(snap));
                        if matches!(ev, CoreEvent::FriendUpdated | CoreEvent::Hydrated) {
                            let _ = tx_core.send(BridgeSignal::RefreshFriendsRequested);
                        }
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                        let snap = core_for_events.snapshot().await;
                        let _ = tx_core.send(BridgeSignal::Snapshot(snap));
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
                        let _ = tx_media.send(BridgeSignal::Media(ev));
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                }
            }
        });

        cx.spawn(async move |this, cx| {
            while let Some(signal) = rx.recv().await {
                let should_refresh_friends = matches!(signal, BridgeSignal::RefreshFriendsRequested);
                let _ = this.update(cx, |bridge, cx| {
                    match signal {
                        BridgeSignal::Snapshot(snap) => {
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
                });
            }
        })
        .detach();

        Self {
            core,
            media,
            rt,
            snapshot: CoreSnapshot::default(),
            speaking_user_ids: Vec::new(),
            active_view: ActiveView::Home,
            active_modal: None,
            update_available: None,
            is_loading_auth: false,
            auth_error: None,
            selected_guild_id: None,
            streamer_apps: Vec::new(),
            detected_activity: None,
            blocked_users: Vec::new(),
            friend_action_error: None,
            friend_action_status: None,
            modal_error: None,
            invite_code_preview: None,
            voice_camera_on: false,
        }
    }

    fn apply_snapshot(&mut self, snap: CoreSnapshot) {
        if snap.current_user.is_none() {
            self.active_view = ActiveView::Home;
            self.selected_guild_id = None;
            self.speaking_user_ids.clear();
            self.blocked_users.clear();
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
        !self.streamer_apps.is_empty()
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
                    guild_id,
                    channel_id: first.id.clone(),
                };
            } else {
                self.active_view = ActiveView::GuildChannel {
                    guild_id,
                    channel_id: String::new(),
                };
            }
        }
        cx.notify();
    }

    pub fn open_modal(&mut self, modal: ActiveModal, cx: &mut Context<Self>) {
        self.modal_error = None;
        self.invite_code_preview = None;
        self.active_modal = Some(modal);
        cx.notify();
    }

    pub fn close_modal(&mut self, cx: &mut Context<Self>) {
        self.modal_error = None;
        self.invite_code_preview = None;
        self.active_modal = None;
        cx.notify();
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
            if is_deafened {
                let _ = media.set_deafened(true).await;
            }
            Ok::<(), String>(())
        });

        cx.spawn(async move |this, cx| {
            let res = task.await;
            let snap = {
                let core_opt = this.read_with(cx, |b, _| Arc::clone(&b.core)).ok();
                core_opt
            };
            let _ = (res, snap);
            let _ = this.update(cx, |bridge, cx| {
                bridge.refresh_snapshot(cx);
                cx.notify();
            });
        })
        .detach();
    }

    pub fn leave_voice(&mut self, cx: &mut Context<Self>) {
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
            let blocks = core.api().list_blocks().await.unwrap_or_default();
            let _ = core.hydrate().await;
            blocks
        });

        cx.spawn(async move |this, cx| {
            if let Ok(blocks) = task.await {
                let _ = this.update(cx, |bridge, cx| {
                    bridge.blocked_users = blocks;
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
}
