use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use gpui::prelude::FluentBuilder;
use gpui::{
    div, px, rgb, rgba, App, AppContext, Context, ElementId, Entity, FontWeight,
    InteractiveElement, IntoElement, KeyDownEvent, ParentElement, Render, ScrollHandle,
    SharedString, StatefulInteractiveElement, Styled, Subscription, Task, Window,
};
use tokio::sync::mpsc;
use zerovc_core::api::{SendMessageRequest, UpdateProfileRequest};
use zerovc_core::events::CoreEvent;
use zerovc_core::types::{Attachment, Message, User, UserStatus, VoiceJoinResponse};
use zerovc_media::AudioInputConfig;

use crate::bridge::{ActiveModal, ActiveView, AppBridge};
use crate::theme::{
    avatar_circle, handle_text_input_key, icon_button, BG_ACTIVE, BG_DARK, BG_DARKER, BG_DARKEST,
    BG_ELEVATED, BG_HOVER, BORDER_SUBTLE, BRAND, BRAND_HOVER, DND_RED, IDLE_YELLOW,
    SPEAKING_GREEN, TEXT_MUTED, TEXT_PRIMARY, TEXT_SECONDARY,
};

use super::emoji_gif_picker::{EmojiGifPickerView, PickerEvent, PickerTab};
use super::message_input::{ComposerEvent, MessageInputView};
use super::message_item::{format_timestamp, MessageAction, MessageItemView};
use super::voice_note::{
    cache_voice_note_bytes, format_duration_ms, VoiceNotePlayerView, VoiceNoteRecorderState,
};

#[derive(Debug, Clone, PartialEq, Eq)]
enum ConversationTarget {
    Channel { guild_id: String, channel_id: String },
    Dm { room_id: String },
    DmGroup { group_id: String },
}

impl ConversationTarget {
    fn from_active_view(view: &ActiveView) -> Option<Self> {
        match view {
            ActiveView::GuildChannel {
                guild_id,
                channel_id,
            } if !channel_id.is_empty() => Some(Self::Channel {
                guild_id: guild_id.clone(),
                channel_id: channel_id.clone(),
            }),
            ActiveView::Dm { room_id } if !room_id.is_empty() => Some(Self::Dm {
                room_id: room_id.clone(),
            }),
            ActiveView::DmGroup { group_id } if !group_id.is_empty() => Some(Self::DmGroup {
                group_id: group_id.clone(),
            }),
            _ => None,
        }
    }

    fn key(&self) -> String {
        match self {
            Self::Channel { channel_id, .. } => format!("ch:{channel_id}"),
            Self::Dm { room_id } => format!("dm:{room_id}"),
            Self::DmGroup { group_id } => format!("grp:{group_id}"),
        }
    }

    fn raw_id(&self) -> &str {
        match self {
            Self::Channel { channel_id, .. } => channel_id,
            Self::Dm { room_id } => room_id,
            Self::DmGroup { group_id } => group_id,
        }
    }
}

pub struct ConversationView {
    bridge: Entity<AppBridge>,
    composer: Entity<MessageInputView>,
    picker: Entity<EmojiGifPickerView>,
    scroll_handle: ScrollHandle,
    last_user_id: Option<String>,
    active_key: Option<String>,
    fetched_history: HashMap<String, Vec<Message>>,
    pinned_by_key: HashMap<String, Vec<Message>>,
    voice_players: HashMap<String, Entity<VoiceNotePlayerView>>,
    typing_by_channel: HashMap<String, HashMap<String, Instant>>,
    _typing_prune_task: Option<Task<()>>,
    loading_history: bool,
    loading_more: bool,
    show_pinned: bool,
    loading_pins: bool,
    show_search: bool,
    search_query: String,
    search_results: Vec<Message>,
    has_searched: bool,
    is_searching: bool,
    search_focus: gpui::FocusHandle,
    picker_open: bool,
    pending_reaction_message_id: Option<String>,
    status_notice: Option<String>,
    last_message_count: usize,
    _subs: Vec<Subscription>,
}

impl ConversationView {
    pub fn new(bridge: Entity<AppBridge>, cx: &mut Context<Self>) -> Self {
        let recorder = cx.new(|cx| VoiceNoteRecorderState::new(bridge.clone(), cx));
        let composer =
            cx.new(|cx| MessageInputView::new(bridge.clone(), recorder.clone(), cx));
        let picker = cx.new(|cx| EmojiGifPickerView::new(bridge.clone(), cx));

        let mut subs = Vec::new();
        subs.push(cx.observe(&bridge, |this, _, cx| {
            this.on_bridge_updated(cx);
        }));

        subs.push(cx.subscribe(&composer, |this, _, ev, cx| {
            this.handle_composer_event(ev.clone(), cx);
        }));

        subs.push(cx.subscribe(&picker, |this, _, ev, cx| {
            this.handle_picker_event(ev.clone(), cx);
        }));

        // Listen to CoreEvent stream for TypingStarted and live messages/edits/deletions.
        let (core, rt) = {
            let b = bridge.read(cx);
            (Arc::clone(&b.core), b.rt.clone())
        };
        let (ev_tx, mut ev_rx) = mpsc::unbounded_channel::<CoreEvent>();
        rt.spawn(async move {
            let mut rx = core.subscribe();
            loop {
                match rx.recv().await {
                    Ok(ev) => {
                        let interested = matches!(
                            ev,
                            CoreEvent::TypingStarted { .. }
                                | CoreEvent::MessageReceived { .. }
                                | CoreEvent::DmMessageReceived { .. }
                                | CoreEvent::DmMessageUpdated { .. }
                                | CoreEvent::DmMessageDeleted { .. }
                                | CoreEvent::GroupMessageReceived { .. }
                                | CoreEvent::GroupMessageUpdated { .. }
                                | CoreEvent::GroupMessageDeleted { .. }
                                | CoreEvent::MessageUpdated { .. }
                                | CoreEvent::MessageDeleted { .. }
                        );
                        if interested && ev_tx.send(ev).is_err() {
                            break;
                        }
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                }
            }
        });

        cx.spawn(async move |this, cx| {
            while let Some(ev) = ev_rx.recv().await {
                if this
                    .update(cx, |view, cx| {
                        view.handle_core_event(ev, cx);
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();

        let mut view = Self {
            bridge,
            composer,
            picker,
            scroll_handle: ScrollHandle::new(),
            last_user_id: None,
            active_key: None,
            fetched_history: HashMap::new(),
            pinned_by_key: HashMap::new(),
            voice_players: HashMap::new(),
            typing_by_channel: HashMap::new(),
            _typing_prune_task: None,
            loading_history: false,
            loading_more: false,
            show_pinned: false,
            loading_pins: false,
            show_search: false,
            search_query: String::new(),
            search_results: Vec::new(),
            has_searched: false,
            is_searching: false,
            search_focus: cx.focus_handle(),
            picker_open: false,
            pending_reaction_message_id: None,
            status_notice: None,
            last_message_count: 0,
            _subs: subs,
        };
        view.on_bridge_updated(cx);
        view
    }

    fn current_target(&self, cx: &gpui::App) -> Option<ConversationTarget> {
        ConversationTarget::from_active_view(&self.bridge.read(cx).active_view)
    }

    fn clear_voice_players(&mut self, cx: &mut Context<Self>) {
        for player in self.voice_players.values() {
            player.update(cx, |p, cx| p.stop(cx));
        }
        self.voice_players.clear();
    }

    fn clear_session_state(&mut self, cx: &mut Context<Self>) {
        self.active_key = None;
        self.fetched_history.clear();
        self.pinned_by_key.clear();
        self.clear_voice_players(cx);
        self.typing_by_channel.clear();
        self._typing_prune_task = None;
        self.loading_history = false;
        self.loading_more = false;
        self.show_pinned = false;
        self.loading_pins = false;
        self.show_search = false;
        self.search_query.clear();
        self.search_results.clear();
        self.has_searched = false;
        self.is_searching = false;
        self.picker_open = false;
        self.pending_reaction_message_id = None;
        self.status_notice = None;
        self.last_message_count = 0;
        self.composer.update(cx, |c, cx| {
            c.clear_modes(cx);
            c.set_picker_open(false, cx);
        });
    }

    fn ensure_typing_prune_task(&mut self, cx: &mut Context<Self>) {
        if self._typing_prune_task.is_some() || self.typing_by_channel.is_empty() {
            return;
        }
        let task = cx.spawn(async move |this, cx| loop {
            cx.background_executor()
                .timer(Duration::from_millis(1500))
                .await;
            let Ok(keep_going) = this.update(cx, |view, cx| {
                let mut changed = false;
                let now = Instant::now();
                for map in view.typing_by_channel.values_mut() {
                    let before = map.len();
                    map.retain(|_, ts| now.duration_since(*ts) < Duration::from_secs(5));
                    if map.len() != before {
                        changed = true;
                    }
                }
                let prev_channels = view.typing_by_channel.len();
                view.typing_by_channel.retain(|_, map| !map.is_empty());
                if view.typing_by_channel.len() != prev_channels {
                    changed = true;
                }
                if changed {
                    cx.notify();
                }
                if view.typing_by_channel.is_empty() {
                    view._typing_prune_task = None;
                    false
                } else {
                    true
                }
            }) else {
                break;
            };
            if !keep_going {
                break;
            }
        });
        self._typing_prune_task = Some(task);
    }

    fn on_bridge_updated(&mut self, cx: &mut Context<Self>) {
        let current_user_id = self
            .bridge
            .read(cx)
            .snapshot
            .current_user
            .as_ref()
            .map(|u| u.id.clone());

        if current_user_id.is_none()
            || (self.last_user_id.is_some() && self.last_user_id != current_user_id)
        {
            self.clear_session_state(cx);
            self.last_user_id = current_user_id.clone();
            if current_user_id.is_none() {
                cx.notify();
                return;
            }
        } else {
            self.last_user_id = current_user_id;
        }

        let target = self.current_target(cx);
        let next_key = target.as_ref().map(ConversationTarget::key);

        if next_key != self.active_key {
            self.active_key = next_key;
            self.clear_voice_players(cx);
            self.loading_history = false;
            self.loading_more = false;
            self.show_pinned = false;
            self.loading_pins = false;
            self.show_search = false;
            self.search_query.clear();
            self.search_results.clear();
            self.has_searched = false;
            self.is_searching = false;
            self.picker_open = false;
            self.pending_reaction_message_id = None;
            self.status_notice = None;
            self.last_message_count = 0;

            let placeholder = self.compute_placeholder(cx);
            self.composer.update(cx, |c, cx| {
                c.clear_modes(cx);
                c.set_picker_open(false, cx);
                c.set_placeholder(placeholder, cx);
            });

            if let Some(t) = target {
                let existing = self.collect_messages(&t, cx);
                self.sync_voice_players(&existing, cx);
                self.load_messages_for_target(t, None, cx);
            }
            self.scroll_handle.scroll_to_bottom();
        } else if let Some(ref t) = target {
            let msgs = self.collect_messages(t, cx);
            self.sync_voice_players(&msgs, cx);
            let count = msgs.len();
            if count > self.last_message_count {
                self.last_message_count = count;
                self.scroll_handle.scroll_to_bottom();
            }
        }
        cx.notify();
    }

    fn compute_placeholder(&self, cx: &gpui::App) -> String {
        let b = self.bridge.read(cx);
        match &b.active_view {
            ActiveView::GuildChannel {
                guild_id,
                channel_id,
            } => {
                let ch_name = b
                    .snapshot
                    .guilds
                    .iter()
                    .find(|g| &g.id == guild_id)
                    .and_then(|g| g.channels.iter().find(|c| &c.id == channel_id))
                    .map(|c| c.name.as_str())
                    .unwrap_or("canal");
                format!("Conversar em #{ch_name}")
            }
            ActiveView::Dm { room_id } => {
                let name = b
                    .snapshot
                    .dm_rooms
                    .iter()
                    .find(|r| &r.id == room_id)
                    .map(|r| {
                        r.recipient
                            .display_name
                            .as_deref()
                            .unwrap_or(&r.recipient.username)
                    })
                    .unwrap_or("DM");
                format!("Conversar com @{name}")
            }
            ActiveView::DmGroup { group_id } => {
                let name = b
                    .snapshot
                    .dm_groups
                    .iter()
                    .find(|g| &g.id == group_id)
                    .and_then(|g| g.name.as_deref())
                    .unwrap_or("Grupo");
                format!("Conversar em {name}")
            }
            _ => "Conversar...".to_string(),
        }
    }

    fn handle_core_event(&mut self, ev: CoreEvent, cx: &mut Context<Self>) {
        match ev {
            CoreEvent::TypingStarted {
                channel_id,
                user_id,
            } => {
                let me_id = self
                    .bridge
                    .read(cx)
                    .snapshot
                    .current_user
                    .as_ref()
                    .map(|u| u.id.clone())
                    .unwrap_or_default();
                if user_id != me_id {
                    self.typing_by_channel
                        .entry(channel_id)
                        .or_default()
                        .insert(user_id, Instant::now());
                    self.ensure_typing_prune_task(cx);
                    cx.notify();
                }
            }
            CoreEvent::MessageReceived {
                channel_id,
                message,
            }
            | CoreEvent::MessageUpdated {
                channel_id,
                message,
            } => {
                let key = format!("ch:{channel_id}");
                if self.active_key.as_deref() == Some(key.as_str()) {
                    self.sync_voice_players(std::slice::from_ref(&message), cx);
                }
                cx.notify();
            }
            CoreEvent::DmMessageReceived { room_id, message }
            | CoreEvent::DmMessageUpdated { room_id, message } => {
                let key = format!("dm:{room_id}");
                if self.active_key.as_deref() == Some(key.as_str()) {
                    self.sync_voice_players(std::slice::from_ref(&message), cx);
                }
                if let Some(list) = self.fetched_history.get_mut(&key) {
                    upsert_msg(list, message);
                }
                cx.notify();
            }
            CoreEvent::DmMessageDeleted {
                room_id,
                message_id,
            } => {
                let key = format!("dm:{room_id}");
                if let Some(list) = self.fetched_history.get_mut(&key) {
                    list.retain(|m| m.id != message_id);
                }
                cx.notify();
            }
            CoreEvent::GroupMessageReceived { group_id, message }
            | CoreEvent::GroupMessageUpdated { group_id, message } => {
                let key = format!("grp:{group_id}");
                if self.active_key.as_deref() == Some(key.as_str()) {
                    self.sync_voice_players(std::slice::from_ref(&message), cx);
                }
                if let Some(list) = self.fetched_history.get_mut(&key) {
                    upsert_msg(list, message);
                }
                cx.notify();
            }
            CoreEvent::GroupMessageDeleted {
                group_id,
                message_id,
            } => {
                let key = format!("grp:{group_id}");
                if let Some(list) = self.fetched_history.get_mut(&key) {
                    list.retain(|m| m.id != message_id);
                }
                cx.notify();
            }
            _ => {}
        }
    }

    fn collect_messages(&self, target: &ConversationTarget, cx: &gpui::App) -> Vec<Message> {
        let b = self.bridge.read(cx);
        let key = target.key();
        match target {
            ConversationTarget::Channel { channel_id, .. } => {
                let mut list = b
                    .snapshot
                    .messages_by_channel
                    .get(channel_id)
                    .cloned()
                    .unwrap_or_default();
                list.sort_by(|a, b| a.created_at.cmp(&b.created_at));
                list
            }
            ConversationTarget::Dm { room_id } => {
                let mut merged = self.fetched_history.get(&key).cloned().unwrap_or_default();
                if let Some(live) = b.snapshot.dm_messages_by_room.get(room_id) {
                    for m in live {
                        upsert_msg(&mut merged, m.clone());
                    }
                }
                merged.sort_by(|a, b| a.created_at.cmp(&b.created_at));
                merged
            }
            ConversationTarget::DmGroup { group_id } => {
                let mut merged = self.fetched_history.get(&key).cloned().unwrap_or_default();
                if let Some(live) = b.snapshot.group_messages_by_group.get(group_id) {
                    for m in live {
                        upsert_msg(&mut merged, m.clone());
                    }
                }
                merged.sort_by(|a, b| a.created_at.cmp(&b.created_at));
                merged
            }
        }
    }

    fn load_messages_for_target(
        &mut self,
        target: ConversationTarget,
        before: Option<String>,
        cx: &mut Context<Self>,
    ) {
        if before.is_none() {
            self.loading_history = true;
        } else {
            self.loading_more = true;
        }
        cx.notify();

        let (core, rt) = {
            let b = self.bridge.read(cx);
            (Arc::clone(&b.core), b.rt.clone())
        };
        let key = target.key();
        let target_clone = target.clone();
        let before_clone = before.clone();

        let task = rt.spawn(async move {
            match target_clone {
                ConversationTarget::Channel { channel_id, .. } => core
                    .load_channel_messages(&channel_id, 50, before_clone.as_deref())
                    .await
                    .map_err(|e| e.to_string()),
                ConversationTarget::Dm { room_id } => core
                    .api()
                    .get_dm_messages(&room_id, 50, before_clone.as_deref())
                    .await
                    .map_err(|e| e.to_string()),
                ConversationTarget::DmGroup { group_id } => core
                    .api()
                    .get_dm_group_messages(&group_id, 50, before_clone.as_deref())
                    .await
                    .map_err(|e| e.to_string()),
            }
        });

        cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |view, cx| {
                let is_active = view.active_key.as_deref() == Some(key.as_str());
                if is_active {
                    if before.is_none() {
                        view.loading_history = false;
                    } else {
                        view.loading_more = false;
                    }
                }
                match res {
                    Ok(Ok(msgs)) => {
                        if !matches!(target, ConversationTarget::Channel { .. }) {
                            let entry = view.fetched_history.entry(key.clone()).or_default();
                            if before.is_none() {
                                *entry = msgs;
                            } else {
                                let mut combined = msgs;
                                for m in entry.drain(..) {
                                    if !combined.iter().any(|x| x.id == m.id) {
                                        combined.push(m);
                                    }
                                }
                                *entry = combined;
                            }
                        }
                        if is_active {
                            let all_msgs = view.collect_messages(&target, cx);
                            view.sync_voice_players(&all_msgs, cx);
                            if before.is_none() {
                                view.last_message_count = all_msgs.len();
                                view.scroll_handle.scroll_to_bottom();
                            }
                        }
                        view.bridge.update(cx, |b, cx| b.refresh_snapshot(cx));
                    }
                    Ok(Err(err)) => {
                        if is_active {
                            view.status_notice = Some(format!("Erro ao carregar mensagens: {err}"));
                        }
                    }
                    Err(err) => {
                        if is_active {
                            view.status_notice = Some(format!("Erro interno: {err}"));
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn sync_voice_players(&mut self, messages: &[Message], cx: &mut Context<Self>) {
        for msg in messages {
            for att in &msg.attachments {
                if MessageItemView::is_audio_attachment(att)
                    && !self.voice_players.contains_key(&att.url)
                {
                    let bridge = self.bridge.clone();
                    let attachment = att.clone();
                    let entity = cx.new(|cx| VoiceNotePlayerView::new(bridge, attachment, cx));
                    self.voice_players.insert(att.url.clone(), entity);
                }
            }
        }
    }

    fn handle_composer_event(&mut self, ev: ComposerEvent, cx: &mut Context<Self>) {
        match ev {
            ComposerEvent::SendMessage {
                content,
                reply_to_id,
                is_tts,
            } => self.send_text_message(content, reply_to_id, is_tts, cx),
            ComposerEvent::SaveEdit {
                message_id,
                content,
            } => self.save_message_edit(message_id, content, cx),
            ComposerEvent::SlashCommand { name, args } => {
                self.execute_slash_command(name, args, cx);
            }
            ComposerEvent::TogglePicker(tab) => {
                if self.picker_open && self.picker.read(cx).tab() == tab {
                    self.picker_open = false;
                } else {
                    self.pending_reaction_message_id = None;
                    self.picker_open = true;
                    self.picker.update(cx, |p, cx| p.set_tab(tab, cx));
                }
                let open = self.picker_open;
                self.composer.update(cx, |c, cx| c.set_picker_open(open, cx));
                cx.notify();
            }
            ComposerEvent::SendVoiceNote {
                wav_bytes,
                duration_ms,
                reply_to_id,
            } => self.upload_and_send_voice_note(wav_bytes, duration_ms, reply_to_id, cx),
            ComposerEvent::Typing => {
                // Gateway typing emission handled server-side / CoreEngine when available.
            }
        }
    }

    fn handle_picker_event(&mut self, ev: PickerEvent, cx: &mut Context<Self>) {
        match ev {
            PickerEvent::SelectEmoji(emoji) => {
                if let Some(target_msg_id) = self.pending_reaction_message_id.take() {
                    self.picker_open = false;
                    self.composer.update(cx, |c, cx| c.set_picker_open(false, cx));
                    self.toggle_reaction(target_msg_id, emoji, cx);
                } else {
                    self.composer.update(cx, |c, cx| c.insert_text(&emoji, cx));
                }
                cx.notify();
            }
            PickerEvent::SelectGif(gif_url) => {
                self.picker_open = false;
                self.pending_reaction_message_id = None;
                self.composer.update(cx, |c, cx| c.set_picker_open(false, cx));
                self.send_text_message(gif_url, None, false, cx);
            }
            PickerEvent::Close => {
                self.picker_open = false;
                self.pending_reaction_message_id = None;
                self.composer.update(cx, |c, cx| c.set_picker_open(false, cx));
                cx.notify();
            }
        }
    }

    fn send_text_message(
        &mut self,
        content: String,
        reply_to_id: Option<String>,
        is_tts: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(target) = self.current_target(cx) else {
            return;
        };
        let (core, rt) = {
            let b = self.bridge.read(cx);
            (Arc::clone(&b.core), b.rt.clone())
        };
        let key = target.key();

        let task = rt.spawn(async move {
            if is_tts {
                if let ConversationTarget::Channel { channel_id, .. } = &target {
                    let req = SendMessageRequest {
                        content,
                        reply_to_id,
                        is_tts: Some(true),
                        ..Default::default()
                    };
                    return core
                        .api()
                        .send_channel_message(channel_id, &req)
                        .await
                        .map_err(|e| e.to_string());
                }
            }
            match target {
                ConversationTarget::Channel { channel_id, .. } => core
                    .send_channel_message(&channel_id, &content, reply_to_id)
                    .await
                    .map_err(|e| e.to_string()),
                ConversationTarget::Dm { room_id } => core
                    .send_dm_message(&room_id, &content, reply_to_id)
                    .await
                    .map_err(|e| e.to_string()),
                ConversationTarget::DmGroup { group_id } => core
                    .send_group_message(&group_id, &content, reply_to_id)
                    .await
                    .map_err(|e| e.to_string()),
            }
        });

        cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |view, cx| {
                match res {
                    Ok(Ok(msg)) => {
                        if let Some(list) = view.fetched_history.get_mut(&key) {
                            upsert_msg(list, msg);
                        }
                        view.status_notice = None;
                        view.bridge.update(cx, |b, cx| b.refresh_snapshot(cx));
                        view.scroll_handle.scroll_to_bottom();
                    }
                    Ok(Err(err)) => {
                        view.status_notice = Some(format!("Falha ao enviar: {err}"));
                    }
                    Err(err) => {
                        view.status_notice = Some(format!("Erro interno: {err}"));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn upload_and_send_voice_note(
        &mut self,
        wav_bytes: Vec<u8>,
        duration_ms: u64,
        reply_to_id: Option<String>,
        cx: &mut Context<Self>,
    ) {
        if wav_bytes.len() <= 44 {
            self.status_notice = Some("Gravação vazia descartada.".to_string());
            cx.notify();
            return;
        }
        let Some(target) = self.current_target(cx) else {
            return;
        };
        let (core, rt) = {
            let b = self.bridge.read(cx);
            (Arc::clone(&b.core), b.rt.clone())
        };
        let key = target.key();
        let ts = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0);
        let filename = format!("voice-note-{ts}.wav");

        self.status_notice = Some(format!(
            "Enviando nota de voz ({})...",
            format_duration_ms(duration_ms)
        ));
        cx.notify();

        let task = rt.spawn(async move {
            let upload = core
                .api()
                .upload_attachment(wav_bytes.clone(), &filename, "audio/wav", false)
                .await
                .map_err(|e| e.to_string())?;

            cache_voice_note_bytes(&upload.url, wav_bytes);

            let att = Attachment {
                url: upload.url,
                filename: if upload.filename.is_empty() {
                    filename
                } else {
                    upload.filename
                },
                size: upload.size,
                content_type: "audio/wav".to_string(),
            };
            let req = SendMessageRequest {
                content: String::new(),
                attachments: Some(vec![serde_json::to_value(&att).map_err(|e| e.to_string())?]),
                reply_to_id,
                ..Default::default()
            };

            let msg = match target {
                ConversationTarget::Channel { channel_id, .. } => {
                    core.api().send_channel_message(&channel_id, &req).await
                }
                ConversationTarget::Dm { room_id } => {
                    core.api().send_dm_message(&room_id, &req).await
                }
                ConversationTarget::DmGroup { group_id } => {
                    core.api().send_dm_group_message(&group_id, &req).await
                }
            }
            .map_err(|e| e.to_string())?;
            Ok::<Message, String>(msg)
        });

        cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |view, cx| {
                match res {
                    Ok(Ok(msg)) => {
                        view.sync_voice_players(std::slice::from_ref(&msg), cx);
                        if let Some(list) = view.fetched_history.get_mut(&key) {
                            upsert_msg(list, msg);
                        }
                        view.status_notice = None;
                        view.bridge.update(cx, |b, cx| b.refresh_snapshot(cx));
                        view.scroll_handle.scroll_to_bottom();
                    }
                    Ok(Err(err)) => {
                        view.status_notice = Some(format!("Erro ao enviar áudio: {err}"));
                    }
                    Err(err) => {
                        view.status_notice = Some(format!("Erro interno: {err}"));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn save_message_edit(
        &mut self,
        message_id: String,
        content: String,
        cx: &mut Context<Self>,
    ) {
        let Some(target) = self.current_target(cx) else {
            return;
        };
        let (core, rt) = {
            let b = self.bridge.read(cx);
            (Arc::clone(&b.core), b.rt.clone())
        };
        let key = target.key();
        let target_clone = target.clone();

        let task = rt.spawn(async move {
            match target_clone {
                ConversationTarget::Channel { channel_id, .. } => core
                    .api()
                    .update_channel_message(&channel_id, &message_id, &content)
                    .await
                    .map_err(|e| e.to_string()),
                ConversationTarget::Dm { room_id } => core
                    .api()
                    .update_dm_message(&room_id, &message_id, &content)
                    .await
                    .map_err(|e| e.to_string()),
                ConversationTarget::DmGroup { group_id } => core
                    .api()
                    .update_dm_group_message(&group_id, &message_id, &content)
                    .await
                    .map_err(|e| e.to_string()),
            }
        });

        cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |view, cx| {
                match res {
                    Ok(Ok(updated)) => {
                        if let Some(list) = view.fetched_history.get_mut(&key) {
                            upsert_msg(list, updated);
                        }
                        view.load_messages_for_target(target, None, cx);
                    }
                    Ok(Err(err)) => {
                        view.status_notice = Some(format!("Erro ao editar: {err}"));
                    }
                    Err(err) => {
                        view.status_notice = Some(format!("Erro interno: {err}"));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn delete_message(&mut self, message_id: String, cx: &mut Context<Self>) {
        let Some(target) = self.current_target(cx) else {
            return;
        };
        let (core, rt) = {
            let b = self.bridge.read(cx);
            (Arc::clone(&b.core), b.rt.clone())
        };
        let key = target.key();
        let mid_clone = message_id.clone();
        let target_clone = target.clone();

        let task = rt.spawn(async move {
            match target_clone {
                ConversationTarget::Channel { channel_id, .. } => core
                    .api()
                    .delete_channel_message(&channel_id, &mid_clone)
                    .await
                    .map_err(|e| e.to_string()),
                ConversationTarget::Dm { room_id } => core
                    .api()
                    .delete_dm_message(&room_id, &mid_clone)
                    .await
                    .map_err(|e| e.to_string()),
                ConversationTarget::DmGroup { group_id } => core
                    .api()
                    .delete_dm_group_message(&group_id, &mid_clone)
                    .await
                    .map_err(|e| e.to_string()),
            }
        });

        cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |view, cx| {
                match res {
                    Ok(Ok(())) => {
                        if let Some(list) = view.fetched_history.get_mut(&key) {
                            list.retain(|m| m.id != message_id);
                        }
                        view.load_messages_for_target(target, None, cx);
                    }
                    Ok(Err(err)) => {
                        view.status_notice = Some(format!("Erro ao excluir: {err}"));
                    }
                    Err(err) => {
                        view.status_notice = Some(format!("Erro interno: {err}"));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn toggle_reaction(&mut self, message_id: String, emoji: String, cx: &mut Context<Self>) {
        let Some(target) = self.current_target(cx) else {
            return;
        };
        if matches!(target, ConversationTarget::DmGroup { .. }) {
            return;
        }
        let me_id = self
            .bridge
            .read(cx)
            .snapshot
            .current_user
            .as_ref()
            .map(|u| u.id.clone())
            .unwrap_or_default();
        let already_reacted = self
            .collect_messages(&target, cx)
            .iter()
            .find(|m| m.id == message_id)
            .and_then(|m| m.reactions.iter().find(|r| r.emoji == emoji))
            .is_some_and(|r| r.user_ids.iter().any(|uid| uid == &me_id));

        let (core, rt) = {
            let b = self.bridge.read(cx);
            (Arc::clone(&b.core), b.rt.clone())
        };
        let target_clone = target.clone();
        let task = rt.spawn(async move {
            match target_clone {
                ConversationTarget::Channel { channel_id, .. } => {
                    if already_reacted {
                        core.api()
                            .remove_channel_reaction(&channel_id, &message_id, &emoji)
                            .await
                    } else {
                        core.api()
                            .add_channel_reaction(&channel_id, &message_id, &emoji)
                            .await
                    }
                }
                ConversationTarget::Dm { room_id } => {
                    if already_reacted {
                        core.api()
                            .remove_dm_reaction(&room_id, &message_id, &emoji)
                            .await
                    } else {
                        core.api()
                            .add_dm_reaction(&room_id, &message_id, &emoji)
                            .await
                    }
                }
                ConversationTarget::DmGroup { .. } => Ok(()),
            }
            .map_err(|e| e.to_string())
        });

        cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |view, cx| {
                if let Ok(Err(err)) = res {
                    view.status_notice = Some(format!("Erro na reação: {err}"));
                } else {
                    view.load_messages_for_target(target, None, cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn toggle_pin(&mut self, message_id: String, cx: &mut Context<Self>) {
        let Some(target) = self.current_target(cx) else {
            return;
        };
        let (core, rt) = {
            let b = self.bridge.read(cx);
            (Arc::clone(&b.core), b.rt.clone())
        };
        let target_clone = target.clone();

        let task = rt.spawn(async move {
            match target_clone {
                ConversationTarget::Channel { channel_id, .. } => {
                    core.api().toggle_channel_pin(&channel_id, &message_id).await
                }
                ConversationTarget::Dm { room_id } => {
                    core.api().toggle_dm_pin(&room_id, &message_id).await
                }
                ConversationTarget::DmGroup { group_id } => {
                    core.api().toggle_dm_group_pin(&group_id, &message_id).await
                }
            }
            .map_err(|e| e.to_string())
        });

        cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |view, cx| {
                if let Ok(Err(err)) = res {
                    view.status_notice = Some(format!("Erro ao fixar: {err}"));
                } else {
                    view.load_messages_for_target(target.clone(), None, cx);
                    if view.show_pinned {
                        view.load_pins(cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn load_pins(&mut self, cx: &mut Context<Self>) {
        let Some(target) = self.current_target(cx) else {
            return;
        };
        self.loading_pins = true;
        cx.notify();

        let (core, rt) = {
            let b = self.bridge.read(cx);
            (Arc::clone(&b.core), b.rt.clone())
        };
        let key = target.key();

        let task = rt.spawn(async move {
            match target {
                ConversationTarget::Channel { channel_id, .. } => {
                    core.api().get_channel_pins(&channel_id).await
                }
                ConversationTarget::Dm { room_id } => core.api().get_dm_pins(&room_id).await,
                ConversationTarget::DmGroup { group_id } => {
                    core.api().get_dm_group_pins(&group_id).await
                }
            }
            .map_err(|e| e.to_string())
        });

        cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |view, cx| {
                view.loading_pins = false;
                if let Ok(Ok(pins)) = res {
                    view.pinned_by_key.insert(key, pins);
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn submit_search(&mut self, cx: &mut Context<Self>) {
        let query = self.search_query.trim().to_string();
        if query.is_empty() {
            self.search_results.clear();
            self.has_searched = false;
            cx.notify();
            return;
        }
        let Some(target) = self.current_target(cx) else {
            return;
        };
        self.has_searched = true;

        match target {
            ConversationTarget::Channel { channel_id, .. } => {
                self.is_searching = true;
                cx.notify();

                let (core, rt) = {
                    let b = self.bridge.read(cx);
                    (Arc::clone(&b.core), b.rt.clone())
                };
                let task = rt.spawn(async move {
                    core.api()
                        .search_channel_messages(&channel_id, &query)
                        .await
                        .map_err(|e| e.to_string())
                });

                cx.spawn(async move |this, cx| {
                    let res = task.await;
                    let _ = this.update(cx, |view, cx| {
                        view.is_searching = false;
                        match res {
                            Ok(Ok(results)) => view.search_results = results,
                            Ok(Err(err)) => {
                                view.status_notice = Some(format!("Erro na busca: {err}"));
                            }
                            Err(err) => {
                                view.status_notice = Some(format!("Erro interno: {err}"));
                            }
                        }
                        cx.notify();
                    });
                })
                .detach();
            }
            _ => {
                let q = query.to_lowercase();
                let msgs = self.collect_messages(&target, cx);
                self.search_results = msgs
                    .into_iter()
                    .filter(|m| {
                        let author = m
                            .author
                            .display_name
                            .as_deref()
                            .unwrap_or(&m.author.username)
                            .to_lowercase();
                        m.content.to_lowercase().contains(&q) || author.contains(&q)
                    })
                    .collect();
                cx.notify();
            }
        }
    }

    fn execute_slash_command(&mut self, name: String, args: String, cx: &mut Context<Self>) {
        let Some(target) = self.current_target(cx) else {
            return;
        };
        let (core, rt) = {
            let b = self.bridge.read(cx);
            (Arc::clone(&b.core), b.rt.clone())
        };

        match name.as_str() {
            "nick" => {
                let new_name = args.trim().to_string();
                if new_name.is_empty() {
                    self.status_notice = Some("Uso: /nick <novo_apelido>".to_string());
                    cx.notify();
                    return;
                }
                let task = rt.spawn(async move {
                    let req = UpdateProfileRequest {
                        display_name: Some(new_name.clone()),
                        ..Default::default()
                    };
                    core.api()
                        .update_profile(&req)
                        .await
                        .map_err(|e| e.to_string())?;
                    let _ = core.hydrate().await;
                    Ok::<String, String>(new_name)
                });
                cx.spawn(async move |this, cx| {
                    let res = task.await;
                    let _ = this.update(cx, |view, cx| {
                        match res {
                            Ok(Ok(n)) => {
                                view.status_notice =
                                    Some(format!("Apelido atualizado para {n}."));
                                view.bridge.update(cx, |b, cx| b.refresh_snapshot(cx));
                            }
                            Ok(Err(err)) => {
                                view.status_notice = Some(format!("Erro em /nick: {err}"));
                            }
                            Err(err) => {
                                view.status_notice = Some(format!("Erro interno: {err}"));
                            }
                        }
                        cx.notify();
                    });
                })
                .detach();
            }
            "clear" => {
                let ConversationTarget::Channel { channel_id, .. } = target.clone() else {
                    self.status_notice =
                        Some("/clear está disponível apenas em canais de servidor.".to_string());
                    cx.notify();
                    return;
                };
                let count = args
                    .split_whitespace()
                    .next()
                    .and_then(|s| s.parse::<usize>().ok())
                    .unwrap_or(10)
                    .clamp(1, 100);
                let msgs = self.collect_messages(&target, cx);
                let ids: Vec<String> = msgs.iter().rev().take(count).map(|m| m.id.clone()).collect();
                if ids.is_empty() {
                    return;
                }
                self.status_notice = Some(format!("Apagando {} mensagens...", ids.len()));
                cx.notify();

                let task = rt.spawn(async move {
                    let mut deleted = 0usize;
                    for mid in ids {
                        if core
                            .api()
                            .delete_channel_message(&channel_id, &mid)
                            .await
                            .is_ok()
                        {
                            deleted += 1;
                        }
                    }
                    deleted
                });

                cx.spawn(async move |this, cx| {
                    if let Ok(deleted) = task.await {
                        let _ = this.update(cx, |view, cx| {
                            view.status_notice =
                                Some(format!("{deleted} mensagens apagadas."));
                            view.load_messages_for_target(target, None, cx);
                            cx.notify();
                        });
                    }
                })
                .detach();
            }
            "tts" => {
                let text = args.trim().to_string();
                if text.is_empty() {
                    self.status_notice = Some("Uso: /tts <mensagem>".to_string());
                    cx.notify();
                    return;
                }
                self.send_text_message(text, None, true, cx);
            }
            "server" => {
                if let Some(g) = self.bridge.read(cx).active_guild() {
                    self.status_notice = Some(format!(
                        "Servidor: {} • {} membros • {} canais",
                        g.name,
                        g.members.len(),
                        g.channels.len()
                    ));
                } else {
                    self.status_notice =
                        Some("/server só funciona dentro de um servidor.".to_string());
                }
                cx.notify();
            }
            "user" => {
                if let Some(me) = self.bridge.read(cx).snapshot.current_user.as_ref() {
                    let dn = me.display_name.as_deref().unwrap_or(&me.username);
                    self.status_notice = Some(format!("Usuário: {dn} (@{})", me.username));
                }
                cx.notify();
            }
            _ => {
                self.status_notice =
                    Some(format!("Comando /{name} ainda não suporta execução direta aqui."));
                cx.notify();
            }
        }
    }

    fn start_dm_or_group_call(&mut self, cx: &mut Context<Self>) {
        let Some(target) = self.current_target(cx) else {
            return;
        };
        let (core, media, rt, settings) = {
            let b = self.bridge.read(cx);
            (
                Arc::clone(&b.core),
                Arc::clone(&b.media),
                b.rt.clone(),
                b.snapshot.settings.clone(),
            )
        };

        self.status_notice = Some("Iniciando chamada de voz...".to_string());
        cx.notify();

        let task = rt.spawn(async move {
            let join_resp: VoiceJoinResponse = match target {
                ConversationTarget::Dm { room_id } => {
                    let val = core
                        .api()
                        .invite_dm_call(&room_id)
                        .await
                        .map_err(|e| e.to_string())?;
                    if let Ok(parsed) = serde_json::from_value::<VoiceJoinResponse>(val.clone()) {
                        parsed
                    } else {
                        core.api()
                            .accept_dm_call(&room_id)
                            .await
                            .map_err(|e| e.to_string())?
                    }
                }
                ConversationTarget::DmGroup { group_id } => core
                    .api()
                    .get_dm_group_voice_token(&group_id)
                    .await
                    .map_err(|e| e.to_string())?,
                ConversationTarget::Channel { .. } => {
                    return Err("Use a lista de canais para entrar em canais de voz.".to_string());
                }
            };

            let audio_cfg = AudioInputConfig {
                mode: settings.audio_processing_mode,
                rnnoise_level: settings.rnnoise_level,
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
                Some(settings.audio_input_device_id)
            };
            let out_dev = if settings.audio_output_device_id.is_empty() {
                None
            } else {
                Some(settings.audio_output_device_id)
            };

            media
                .connect(
                    join_resp.livekit_url,
                    join_resp.token,
                    true,
                    join_resp.e2ee_enabled.unwrap_or(false),
                    audio_cfg,
                    in_dev,
                    out_dev,
                )
                .await?;
            Ok::<String, String>(join_resp.room_name)
        });

        cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |view, cx| {
                match res {
                    Ok(Ok(_room)) => {
                        view.status_notice = Some("Conectado à chamada de voz.".to_string());
                    }
                    Ok(Err(err)) => {
                        view.status_notice = Some(format!("Erro na chamada: {err}"));
                    }
                    Err(err) => {
                        view.status_notice = Some(format!("Erro interno: {err}"));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn handle_message_action(
        &mut self,
        action: MessageAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match action {
            MessageAction::Reply(msg) => {
                self.composer
                    .update(cx, |c, cx| c.set_replying_to(Some(msg), Some(window), cx));
            }
            MessageAction::OpenReactionPicker(msg_id) => {
                self.pending_reaction_message_id = Some(msg_id);
                self.picker_open = true;
                self.picker
                    .update(cx, |p, cx| p.set_tab(PickerTab::Emojis, cx));
                self.composer.update(cx, |c, cx| c.set_picker_open(true, cx));
                cx.notify();
            }
            MessageAction::ToggleReaction { message_id, emoji } => {
                self.toggle_reaction(message_id, emoji, cx);
            }
            MessageAction::TogglePin(msg_id) => {
                self.toggle_pin(msg_id, cx);
            }
            MessageAction::StartEdit(msg) => {
                self.composer
                    .update(cx, |c, cx| c.set_editing(Some(msg), Some(window), cx));
            }
            MessageAction::Delete(msg_id) => {
                self.delete_message(msg_id, cx);
            }
            MessageAction::OpenProfile(user) => {
                self.bridge
                    .update(cx, |b, cx| b.open_modal(ActiveModal::UserProfile(user), cx));
            }
        }
    }

    fn resolve_header_info(&self, cx: &gpui::App) -> (String, Option<String>, Option<User>, bool) {
        let b = self.bridge.read(cx);
        match &b.active_view {
            ActiveView::GuildChannel {
                guild_id,
                channel_id,
            } => {
                let ch = b
                    .snapshot
                    .guilds
                    .iter()
                    .find(|g| &g.id == guild_id)
                    .and_then(|g| g.channels.iter().find(|c| &c.id == channel_id));
                let title = ch
                    .map(|c| format!("# {}", c.name))
                    .unwrap_or_else(|| "# canal".to_string());
                let topic = ch.and_then(|c| c.topic.clone()).filter(|t| !t.trim().is_empty());
                (title, topic, None, false)
            }
            ActiveView::Dm { room_id } => {
                let room = b.snapshot.dm_rooms.iter().find(|r| &r.id == room_id);
                let recipient = room.map(|r| r.recipient.clone());
                let title = recipient
                    .as_ref()
                    .map(|u| {
                        u.display_name
                            .as_deref()
                            .filter(|s| !s.trim().is_empty())
                            .unwrap_or(&u.username)
                            .to_string()
                    })
                    .unwrap_or_else(|| "Mensagem Direta".to_string());
                let sub = recipient.as_ref().and_then(|u| {
                    if u.status != UserStatus::Offline {
                        u.custom_status.clone().filter(|s| !s.trim().is_empty())
                    } else {
                        None
                    }
                });
                (title, sub, recipient, true)
            }
            ActiveView::DmGroup { group_id } => {
                let grp = b.snapshot.dm_groups.iter().find(|g| &g.id == group_id);
                let title = grp
                    .and_then(|g| g.name.clone())
                    .filter(|n| !n.trim().is_empty())
                    .unwrap_or_else(|| "Grupo DM".to_string());
                let sub = grp.map(|g| format!("{} membros", g.members.len()));
                (title, sub, None, true)
            }
            _ => ("Conversa".to_string(), None, None, false),
        }
    }

    fn resolve_typing_names(&self, target: &ConversationTarget, cx: &gpui::App) -> Vec<String> {
        let Some(map) = self.typing_by_channel.get(target.raw_id()) else {
            return Vec::new();
        };
        let now = Instant::now();
        let active_ids: Vec<&String> = map
            .iter()
            .filter(|(_, ts)| now.duration_since(**ts) < Duration::from_secs(5))
            .map(|(uid, _)| uid)
            .collect();
        if active_ids.is_empty() {
            return Vec::new();
        }
        let b = self.bridge.read(cx);
        active_ids
            .into_iter()
            .map(|uid| {
                let found = match target {
                    ConversationTarget::Channel { guild_id, .. } => b
                        .snapshot
                        .guilds
                        .iter()
                        .find(|g| &g.id == guild_id)
                        .and_then(|g| g.members.iter().find(|m| &m.id == uid)),
                    ConversationTarget::Dm { room_id } => b
                        .snapshot
                        .dm_rooms
                        .iter()
                        .find(|r| &r.id == room_id)
                        .map(|r| &r.recipient)
                        .filter(|u| &u.id == uid),
                    ConversationTarget::DmGroup { group_id } => b
                        .snapshot
                        .dm_groups
                        .iter()
                        .find(|g| &g.id == group_id)
                        .and_then(|g| g.members.iter().find(|m| &m.id == uid)),
                };
                found
                    .map(|u| {
                        u.display_name
                            .as_deref()
                            .filter(|s| !s.trim().is_empty())
                            .unwrap_or(&u.username)
                            .to_string()
                    })
                    .unwrap_or_else(|| "Alguém".to_string())
            })
            .collect()
    }
}

impl Render for ConversationView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(target) = self.current_target(cx) else {
            return div()
                .size_full()
                .bg(rgb(BG_DARK))
                .flex()
                .items_center()
                .justify_center()
                .child(
                    div()
                        .text_sm()
                        .text_color(rgb(TEXT_MUTED))
                        .child("Selecione um canal ou conversa para começar."),
                )
                .into_any_element();
        };

        let key = target.key();
        let messages = self.collect_messages(&target, cx);
        let pinned_messages = self.pinned_by_key.get(&key).cloned().unwrap_or_else(|| {
            messages
                .iter()
                .filter(|m| m.is_pinned)
                .cloned()
                .collect()
        });

        let (header_title, header_subtitle, dm_recipient, show_call_btn) =
            self.resolve_header_info(cx);
        let typing_names = self.resolve_typing_names(&target, cx);

        let (current_user_id, speaking_ids) = {
            let b = self.bridge.read(cx);
            (
                b.snapshot
                    .current_user
                    .as_ref()
                    .map(|u| u.id.clone())
                    .unwrap_or_default(),
                b.speaking_user_ids.clone(),
            )
        };
        let reactions_enabled = !matches!(target, ConversationTarget::DmGroup { .. });
        let view_entity = cx.entity().clone();
        let search_focused = self.search_focus.is_focused(window);

        let on_action: Rc<dyn Fn(MessageAction, &mut Window, &mut App)> = {
            let entity = view_entity.clone();
            Rc::new(move |action, window, cx| {
                entity.update(cx, |this, cx| {
                    this.handle_message_action(action, window, cx);
                });
            })
        };

        // Build message list elements
        let mut msg_elements = Vec::with_capacity(messages.len());
        let mut prev_author: Option<String> = None;
        for msg in &messages {
            let grouped = prev_author.as_deref() == Some(msg.author_id.as_str())
                && msg.reply_to.is_none();
            prev_author = Some(msg.author_id.clone());

            let voice_players: Vec<(String, Entity<VoiceNotePlayerView>)> = msg
                .attachments
                .iter()
                .filter_map(|att| {
                    self.voice_players
                        .get(&att.url)
                        .map(|e| (att.url.clone(), e.clone()))
                })
                .collect();

            let is_speaking = speaking_ids.iter().any(|id| id == &msg.author_id);

            msg_elements.push(MessageItemView {
                message: msg.clone(),
                current_user_id: current_user_id.clone(),
                is_speaking,
                grouped_with_prev: grouped,
                reactions_enabled,
                voice_players,
                on_action: Rc::clone(&on_action),
            });
        }

        let oldest_msg_id = messages.first().map(|m| m.id.clone());

        div()
            .size_full()
            .bg(rgb(BG_DARK))
            .relative()
            .flex()
            .flex_col()
            .overflow_hidden()
            // 1. ChatHeader
            .child(
                div()
                    .h(px(48.0))
                    .px(px(16.0))
                    .bg(rgb(BG_DARK))
                    .border_b_1()
                    .border_color(rgba(BORDER_SUBTLE))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(12.0))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(10.0))
                            .min_w_0()
                            .when_some(dm_recipient, |el, user| {
                                el.child(avatar_circle(
                                    user.display_name.as_deref().unwrap_or(&user.username),
                                    user.avatar_url.as_deref(),
                                    26.0,
                                    false,
                                    Some(user.status),
                                ))
                            })
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(rgb(TEXT_PRIMARY))
                                    .truncate()
                                    .child(header_title),
                            )
                            .when_some(header_subtitle, |el, sub| {
                                el.child(div().w(px(1.0)).h(px(14.0)).bg(rgba(BORDER_SUBTLE)))
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(rgb(TEXT_MUTED))
                                            .truncate()
                                            .child(sub),
                                    )
                            }),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .flex_shrink_0()
                            .when(show_call_btn, |el| {
                                el.child(
                                    icon_button("chat-dm-call-btn", "📞", false, false)
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.start_dm_or_group_call(cx);
                                        })),
                                )
                            })
                            .child(
                                icon_button("chat-pins-toggle", "📌", self.show_pinned, false)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.show_pinned = !this.show_pinned;
                                        if this.show_pinned {
                                            this.load_pins(cx);
                                        }
                                        cx.notify();
                                    })),
                            )
                            .child(
                                icon_button("chat-search-toggle", "🔍", self.show_search, false)
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.show_search = !this.show_search;
                                        if this.show_search {
                                            window.focus(&this.search_focus);
                                        } else {
                                            this.search_query.clear();
                                            this.search_results.clear();
                                            this.has_searched = false;
                                        }
                                        cx.notify();
                                    })),
                            ),
                    ),
            )
            // 2. Collapsible PinnedMessagesBanner
            .when(self.show_pinned, |el| {
                let count = pinned_messages.len();
                el.child(
                    div()
                        .w_full()
                        .max_h(px(220.0))
                        .bg(rgb(BG_DARKER))
                        .border_b_1()
                        .border_color(rgba(BORDER_SUBTLE))
                        .flex()
                        .flex_col()
                        .child(
                            div()
                                .px(px(16.0))
                                .py(px(8.0))
                                .flex()
                                .items_center()
                                .justify_between()
                                .text_xs()
                                .child(
                                    div()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(TEXT_PRIMARY))
                                        .child(format!("📌 {count} mensagens fixadas")),
                                )
                                .child(
                                    div()
                                        .id("pins-close-btn")
                                        .text_color(rgb(BRAND))
                                        .hover(|s| s.underline())
                                        .cursor_pointer()
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.show_pinned = false;
                                            cx.notify();
                                        }))
                                        .child("Fechar"),
                                ),
                        )
                        .when(self.loading_pins, |p| {
                            p.child(
                                div()
                                    .px(px(16.0))
                                    .pb(px(10.0))
                                    .text_xs()
                                    .text_color(rgb(TEXT_MUTED))
                                    .child("Carregando mensagens fixadas..."),
                            )
                        })
                        .when(!self.loading_pins && pinned_messages.is_empty(), |p| {
                            p.child(
                                div()
                                    .px(px(16.0))
                                    .pb(px(10.0))
                                    .text_xs()
                                    .text_color(rgb(TEXT_MUTED))
                                    .child("Nenhuma mensagem fixada nesta conversa."),
                            )
                        })
                        .when(!pinned_messages.is_empty(), |p| {
                            p.child(
                                div()
                                    .id("pins-list-scroll")
                                    .overflow_y_scroll()
                                    .px(px(16.0))
                                    .pb(px(10.0))
                                    .flex()
                                    .flex_col()
                                    .gap(px(6.0))
                                    .children(pinned_messages.into_iter().enumerate().map(
                                        |(idx, pm)| {
                                            let author = pm
                                                .author
                                                .display_name
                                                .as_deref()
                                                .unwrap_or(&pm.author.username)
                                                .to_string();
                                            let pid_unpin = pm.id.clone();
                                            let ubtn_id: ElementId =
                                                SharedString::from(format!("unpin-{idx}")).into();
                                            div()
                                                .px(px(10.0))
                                                .py(px(6.0))
                                                .rounded(px(6.0))
                                                .bg(rgb(BG_ELEVATED))
                                                .flex()
                                                .items_center()
                                                .justify_between()
                                                .gap(px(8.0))
                                                .child(
                                                    div()
                                                        .min_w_0()
                                                        .flex_1()
                                                        .text_xs()
                                                        .child(
                                                            div()
                                                                .font_weight(FontWeight::SEMIBOLD)
                                                                .text_color(rgb(TEXT_PRIMARY))
                                                                .child(format!(
                                                                    "{author}  •  {}",
                                                                    format_timestamp(&pm.created_at)
                                                                )),
                                                        )
                                                        .child(
                                                            div()
                                                                .text_color(rgb(TEXT_SECONDARY))
                                                                .truncate()
                                                                .child(if pm.content.is_empty() {
                                                                    "[anexo]".to_string()
                                                                } else {
                                                                    pm.content
                                                                }),
                                                        ),
                                                )
                                                .child(
                                                    div()
                                                        .id(ubtn_id)
                                                        .px(px(6.0))
                                                        .py(px(3.0))
                                                        .rounded(px(4.0))
                                                        .text_xs()
                                                        .text_color(rgb(IDLE_YELLOW))
                                                        .hover(|s| s.bg(rgb(BG_HOVER)))
                                                        .cursor_pointer()
                                                        .on_click(cx.listener(
                                                            move |this, _, _, cx| {
                                                                this.toggle_pin(
                                                                    pid_unpin.clone(),
                                                                    cx,
                                                                );
                                                            },
                                                        ))
                                                        .child("Desafixar"),
                                                )
                                        },
                                    )),
                            )
                        }),
                )
            })
            // 3. SearchResultsPanel (when search active)
            .when(self.show_search, |el| {
                el.child(
                    div()
                        .w_full()
                        .max_h(px(260.0))
                        .bg(rgb(BG_DARKER))
                        .border_b_1()
                        .border_color(rgba(BORDER_SUBTLE))
                        .flex()
                        .flex_col()
                        .child(
                            div()
                                .px(px(16.0))
                                .py(px(8.0))
                                .flex()
                                .items_center()
                                .gap(px(8.0))
                                .child(
                                    div()
                                        .id("chat-search-input")
                                        .track_focus(&self.search_focus)
                                        .flex_1()
                                        .h(px(32.0))
                                        .px(px(10.0))
                                        .rounded(px(6.0))
                                        .bg(rgb(BG_DARKEST))
                                        .border_1()
                                        .border_color(if search_focused {
                                            rgb(BRAND)
                                        } else {
                                            rgba(BORDER_SUBTLE)
                                        })
                                        .flex()
                                        .items_center()
                                        .text_xs()
                                        .text_color(if self.search_query.is_empty() {
                                            rgb(TEXT_MUTED)
                                        } else {
                                            rgb(TEXT_PRIMARY)
                                        })
                                        .cursor_text()
                                        .on_click(cx.listener(|this, _, window, _| {
                                            window.focus(&this.search_focus);
                                        }))
                                        .on_key_down(cx.listener(|this, ev: &KeyDownEvent, _, cx| {
                                            if ev.keystroke.key == "escape" {
                                                this.show_search = false;
                                                this.search_query.clear();
                                                this.search_results.clear();
                                                this.has_searched = false;
                                                cx.notify();
                                                return;
                                            }
                                            if handle_text_input_key(&mut this.search_query, ev) {
                                                this.submit_search(cx);
                                            } else {
                                                cx.notify();
                                            }
                                        }))
                                        .child(if self.search_query.is_empty() {
                                            "Buscar mensagens (Enter)...".to_string()
                                        } else {
                                            self.search_query.clone()
                                        }),
                                )
                                .child(
                                    div()
                                        .id("chat-search-submit")
                                        .px(px(12.0))
                                        .h(px(32.0))
                                        .rounded(px(6.0))
                                        .bg(rgb(BRAND))
                                        .hover(|s| s.bg(rgb(BRAND_HOVER)))
                                        .flex()
                                        .items_center()
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(TEXT_PRIMARY))
                                        .cursor_pointer()
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.submit_search(cx);
                                        }))
                                        .child("Buscar"),
                                )
                                .child(
                                    div()
                                        .id("chat-search-clear")
                                        .px(px(8.0))
                                        .h(px(32.0))
                                        .rounded(px(6.0))
                                        .bg(rgb(BG_ELEVATED))
                                        .hover(|s| s.bg(rgb(BG_HOVER)))
                                        .flex()
                                        .items_center()
                                        .text_xs()
                                        .text_color(rgb(TEXT_SECONDARY))
                                        .cursor_pointer()
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.show_search = false;
                                            this.search_query.clear();
                                            this.search_results.clear();
                                            this.has_searched = false;
                                            cx.notify();
                                        }))
                                        .child("Limpar"),
                                ),
                        )
                        .when(self.is_searching, |s| {
                            s.child(
                                div()
                                    .px(px(16.0))
                                    .pb(px(10.0))
                                    .text_xs()
                                    .text_color(rgb(TEXT_MUTED))
                                    .child("Buscando..."),
                            )
                        })
                        .when(self.has_searched && !self.is_searching, |s| {
                            let count = self.search_results.len();
                            s.child(
                                div()
                                    .id("search-results-scroll")
                                    .overflow_y_scroll()
                                    .px(px(16.0))
                                    .pb(px(10.0))
                                    .flex()
                                    .flex_col()
                                    .gap(px(6.0))
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(rgb(TEXT_MUTED))
                                            .child(format!("{count} resultados encontrados")),
                                    )
                                    .children(self.search_results.iter().map(|rm| {
                                        let author = rm
                                            .author
                                            .display_name
                                            .as_deref()
                                            .unwrap_or(&rm.author.username)
                                            .to_string();
                                        div()
                                            .px(px(10.0))
                                            .py(px(6.0))
                                            .rounded(px(6.0))
                                            .bg(rgb(BG_ELEVATED))
                                            .text_xs()
                                            .child(
                                                div()
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(rgb(TEXT_PRIMARY))
                                                    .child(format!(
                                                        "{author}  •  {}",
                                                        format_timestamp(&rm.created_at)
                                                    )),
                                            )
                                            .child(
                                                div()
                                                    .text_color(rgb(TEXT_SECONDARY))
                                                    .child(rm.content.clone()),
                                            )
                                    })),
                            )
                        }),
                )
            })
            // Optional status / slash command notice banner
            .when_some(self.status_notice.clone(), |el, notice| {
                el.child(
                    div()
                        .px(px(16.0))
                        .py(px(6.0))
                        .bg(rgb(BG_DARKER))
                        .border_b_1()
                        .border_color(rgba(BORDER_SUBTLE))
                        .flex()
                        .items_center()
                        .justify_between()
                        .text_xs()
                        .child(div().text_color(rgb(TEXT_SECONDARY)).child(notice))
                        .child(
                            div()
                                .id("notice-dismiss")
                                .text_color(rgb(TEXT_MUTED))
                                .hover(|s| s.text_color(rgb(TEXT_PRIMARY)))
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.status_notice = None;
                                    cx.notify();
                                }))
                                .child("✕"),
                        ),
                )
            })
            // 4. Scrollable Message List
            .child(
                div()
                    .id("conversation-messages-scroll")
                    .track_scroll(&self.scroll_handle)
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .py(px(12.0))
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    .when_some(oldest_msg_id, |el, before_id| {
                        let target_for_more = target.clone();
                        el.child(
                            div()
                                .px(px(16.0))
                                .pb(px(8.0))
                                .flex()
                                .justify_center()
                                .child(
                                    div()
                                        .id("load-more-messages")
                                        .px(px(12.0))
                                        .py(px(4.0))
                                        .rounded(px(6.0))
                                        .bg(rgb(BG_DARKER))
                                        .hover(|s| s.bg(rgb(BG_HOVER)))
                                        .text_xs()
                                        .text_color(rgb(TEXT_SECONDARY))
                                        .cursor_pointer()
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            if !this.loading_more {
                                                this.load_messages_for_target(
                                                    target_for_more.clone(),
                                                    Some(before_id.clone()),
                                                    cx,
                                                );
                                            }
                                        }))
                                        .child(if self.loading_more {
                                            "Carregando anteriores..."
                                        } else {
                                            "Carregar mensagens anteriores"
                                        }),
                                ),
                        )
                    })
                    .when(self.loading_history && msg_elements.is_empty(), |el| {
                        el.child(
                            div()
                                .py(px(32.0))
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_xs()
                                .text_color(rgb(TEXT_MUTED))
                                .child("Carregando mensagens..."),
                        )
                    })
                    .when(!self.loading_history && msg_elements.is_empty(), |el| {
                        el.child(
                            div()
                                .px(px(24.0))
                                .py(px(36.0))
                                .flex()
                                .flex_col()
                                .gap(px(6.0))
                                .child(
                                    div()
                                        .text_lg()
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(rgb(TEXT_PRIMARY))
                                        .child("Nenhuma mensagem ainda"),
                                )
                                .child(
                                    div()
                                        .text_sm()
                                        .text_color(rgb(TEXT_MUTED))
                                        .child("Envie a primeira mensagem, uma nota de voz ou um GIF!"),
                                ),
                        )
                    })
                    .children(msg_elements),
            )
            // 5. TypingIndicator
            .child(render_typing_indicator(&typing_names))
            // 6. Floating EmojiGifPickerView popover
            .when(self.picker_open, |el| {
                el.child(
                    div()
                        .absolute()
                        .bottom(px(74.0))
                        .right(px(20.0))
                        .child(self.picker.clone()),
                )
            })
            // 7. MessageInput
            .child(self.composer.clone())
            .into_any_element()
    }
}

fn render_typing_indicator(names: &[String]) -> impl IntoElement {
    let text = match names.len() {
        0 => String::new(),
        1 => format!("{} está digitando...", names[0]),
        2 => format!("{} e {} estão digitando...", names[0], names[1]),
        3 => format!(
            "{}, {} e {} estão digitando...",
            names[0], names[1], names[2]
        ),
        _ => "Várias pessoas estão digitando...".to_string(),
    };

    div()
        .h(px(20.0))
        .px(px(16.0))
        .flex_shrink_0()
        .flex()
        .items_center()
        .gap(px(6.0))
        .when(!names.is_empty(), |el| {
            el.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(2.0))
                    .child(div().w(px(5.0)).h(px(5.0)).rounded_full().bg(rgb(SPEAKING_GREEN)))
                    .child(div().w(px(5.0)).h(px(5.0)).rounded_full().bg(rgb(BRAND)))
                    .child(div().w(px(5.0)).h(px(5.0)).rounded_full().bg(rgb(SPEAKING_GREEN))),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(rgb(TEXT_SECONDARY))
                    .truncate()
                    .child(text),
            )
        })
}

fn upsert_msg(list: &mut Vec<Message>, msg: Message) {
    if let Some(existing) = list.iter_mut().find(|m| m.id == msg.id) {
        *existing = msg;
    } else {
        list.push(msg);
    }
}

#[allow(dead_code)]
fn _unused_color_anchor() -> u32 {
    DND_RED ^ BG_ACTIVE
}
