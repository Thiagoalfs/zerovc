use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use gpui::prelude::FluentBuilder;
use gpui::{
    anchored, deferred, div, px, rgb, rgba, App, AppContext, Context, Corner, ElementId, Entity,
    Focusable, FontWeight, InteractiveElement, IntoElement, KeyDownEvent, MouseButton,
    MouseDownEvent, MouseMoveEvent, ParentElement, Render, ScrollHandle, SharedString,
    StatefulInteractiveElement, Styled, Subscription, Task, Window,
};
use tokio::sync::mpsc;
use zerovc_core::api::{SendMessageRequest, UpdateProfileRequest};
use zerovc_core::crypto::{decrypt_attachment, encrypt_attachment, EnvelopeAttachment};
use zerovc_core::events::CoreEvent;
use zerovc_core::state::CoreEngine;
use zerovc_core::types::{
    Attachment, Channel, ChannelType, LinkPreview, Message, MessageReplyInfo, Role, User,
    UserStatus, VoiceJoinResponse,
};
use zerovc_media::AudioInputConfig;

use crate::bridge::{ActiveModal, ActiveView, AppBridge};
use crate::modals::context_menu::{
    build_member_context_menu, ContextMenuAction, ContextMenuEntry,
};
use crate::theme::{
    avatar_circle, handle_text_input_key_with_clipboard, icon_circle_button, resolve_media_url,
    svg_icon, svg_icon_button, SmoothScroller, DND_RED, IDLE_YELLOW, SPEAKING_GREEN,
};
use crate::views::sidebar::MemberList;
use crate::views::text_input::{TextInput, TextInputEvent};

use super::emoji_gif_picker::{EmojiGifPickerView, PickerEvent, PickerTab};
use super::markdown::{
    classify_gif_or_video_url, extract_previewable_urls, parse_message_blocks, InlineSegment,
    MediaUrlKind, MessageBlock,
};
use super::message_input::{ComposerEvent, MessageInputView};
use super::message_item::{
    cache_decrypted_attachment_bytes, encode_e2ee_attachment_url, extract_attachment_filename,
    format_relative_timestamp, format_timestamp, get_decrypted_attachment_state,
    get_video_preview_state, parse_e2ee_attachment, set_decrypted_attachment_state,
    set_video_preview_state, DecryptedAttachmentState, E2eeAttachmentParams, InlineEditProps,
    MentionChannelInfo, MentionRoleInfo, MentionUserInfo, MessageAction, MessageItemView,
    MessageMentionContext, MessageTextSelection, VideoPreviewState,
};
use super::search_filters::{
    apply_search_suggestion, compute_search_suggestions, filter_messages, parse_search_query,
    sort_filtered_messages, SearchSortOption,
};
use super::search_panel::{render_search_results_panel, SearchPanelProps, SEARCH_PAGE_SIZE};
use super::video_player::VideoPlayerView;
use super::voice_note::{
    cache_voice_note_bytes, format_duration_ms, get_cached_voice_note_bytes, VoiceNotePlayerView,
    VoiceNoteRecorderState,
};

#[derive(Debug, Clone, PartialEq, Eq)]
enum ConversationTarget {
    Channel { guild_id: String, channel_id: String },
    Dm { room_id: String },
    DmGroup { group_id: String },
}

#[derive(Clone)]
enum ChatHeaderKind {
    Channel {
        name: String,
        topic: Option<String>,
    },
    Dm {
        recipient: Option<User>,
    },
    DmGroup {
        name: String,
        icon_url: Option<String>,
        member_count: usize,
    },
    Other,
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

const PERM_ADMINISTRATOR: i64 = 1 << 0;
const PERM_MANAGE_MESSAGES: i64 = 1 << 8;

fn evaluate_can_manage_messages(bridge: &AppBridge, target: &ConversationTarget) -> bool {
    let ConversationTarget::Channel {
        guild_id,
        channel_id,
    } = target
    else {
        return false;
    };

    let Some(current_user) = bridge.snapshot.current_user.as_ref() else {
        return false;
    };
    let Some(guild) = bridge.snapshot.guilds.iter().find(|g| &g.id == guild_id) else {
        return false;
    };

    if !guild.owner_id.is_empty() && guild.owner_id.eq_ignore_ascii_case(&current_user.id) {
        return true;
    }

    let member = guild
        .members
        .iter()
        .find(|m| m.id.eq_ignore_ascii_case(&current_user.id));
    let raw_roles = member
        .and_then(|m| m.roles.as_ref())
        .filter(|r| !r.is_empty())
        .or(current_user.roles.as_ref());

    let everyone_role = guild.roles.iter().find(|r| r.name == "@everyone");
    let everyone_role_id = everyone_role.map(|r| r.id.as_str());
    let mut user_perms: i64 = everyone_role.map(|r| r.permissions).unwrap_or(0);

    let mut user_role_ids: Vec<String> = Vec::new();
    let mut seen_role_ids: HashSet<String> = HashSet::new();
    if let Some(roles) = raw_roles {
        for r in roles {
            if r.id.is_empty() || !seen_role_ids.insert(r.id.clone()) {
                continue;
            }
            let live_perms = guild
                .roles
                .iter()
                .find(|gr| gr.id == r.id)
                .map(|gr| gr.permissions)
                .unwrap_or(r.permissions);
            user_perms |= live_perms;
            user_role_ids.push(r.id.clone());
        }
    }

    if (user_perms & PERM_ADMINISTRATOR) != 0 {
        return true;
    }

    let mut has_perm = (user_perms & PERM_MANAGE_MESSAGES) != 0;

    let Some(channel) = guild.channels.iter().find(|c| &c.id == channel_id) else {
        return has_perm;
    };

    let apply_overwrites = |target_ch: &Channel, mut current: bool| -> bool {
        let Some(overwrites) = target_ch.permission_overwrites.as_deref() else {
            return current;
        };
        if overwrites.is_empty() {
            return current;
        }

        if let Some(ev_id) = everyone_role_id {
            if let Some(ow) = overwrites.iter().find(|o| o.role_id == ev_id) {
                if (ow.deny & PERM_MANAGE_MESSAGES) != 0 {
                    current = false;
                }
                if (ow.allow & PERM_MANAGE_MESSAGES) != 0 {
                    current = true;
                }
            }
        }

        let mut role_deny = false;
        let mut role_allow = false;
        for rid in &user_role_ids {
            if everyone_role_id.is_some_and(|ev| ev == rid) {
                continue;
            }
            if let Some(ow) = overwrites.iter().find(|o| &o.role_id == rid) {
                if (ow.deny & PERM_MANAGE_MESSAGES) != 0 {
                    role_deny = true;
                }
                if (ow.allow & PERM_MANAGE_MESSAGES) != 0 {
                    role_allow = true;
                }
            }
        }
        if role_deny {
            current = false;
        }
        if role_allow {
            current = true;
        }

        // Member-specific overwrite (if present as user id in role_id)
        if let Some(ow) = overwrites
            .iter()
            .find(|o| o.role_id.eq_ignore_ascii_case(&current_user.id))
        {
            if (ow.deny & PERM_MANAGE_MESSAGES) != 0 {
                current = false;
            }
            if (ow.allow & PERM_MANAGE_MESSAGES) != 0 {
                current = true;
            }
        }

        current
    };

    if let Some(cat_id) = channel.category_id.as_deref() {
        if let Some(category_ch) = guild.channels.iter().find(|c| c.id == cat_id) {
            has_perm = apply_overwrites(category_ch, has_perm);
        }
    }

    has_perm = apply_overwrites(channel, has_perm);
    has_perm
}

fn build_custom_emoji_map(
    bridge: &AppBridge,
    target: &ConversationTarget,
) -> HashMap<String, String> {
    let active_guild_id = match target {
        ConversationTarget::Channel { guild_id, .. } => Some(guild_id.as_str()),
        _ => None,
    };
    let mut map = HashMap::new();
    let ordered_guilds = bridge
        .snapshot
        .guilds
        .iter()
        .filter(|g| active_guild_id != Some(g.id.as_str()))
        .chain(
            active_guild_id
                .and_then(|gid| bridge.snapshot.guilds.iter().find(|g| g.id == gid)),
        );
    for guild in ordered_guilds {
        for emoji in &guild.emojis {
            if !emoji.name.is_empty() && !emoji.image_url.is_empty() {
                map.insert(
                    emoji.name.to_ascii_lowercase(),
                    resolve_media_url(&bridge.base_url, &emoji.image_url),
                );
            }
        }
    }
    map
}

fn normalize_reaction_emoji(raw: &str) -> String {
    let trimmed = raw.trim();
    if let Some(inner) = trimmed.strip_prefix(':').and_then(|s| s.strip_suffix(':')) {
        let inner = inner.trim();
        if !inner.is_empty() && !inner.contains(':') {
            return inner.to_string();
        }
    }
    trimmed.to_string()
}

fn parse_role_hex_color(raw: &str) -> Option<u32> {
    let hex = raw.trim().trim_start_matches('#');
    if hex.len() != 6 {
        return None;
    }
    let val = u32::from_str_radix(hex, 16).ok()?;
    if val == 0 || val == 0x99aab5 {
        return None;
    }
    Some(val)
}

fn resolve_member_role_color(member: &User, role_map: &HashMap<&str, &Role>) -> Option<u32> {
    let mut roles: Vec<Role> = member
        .roles
        .as_deref()
        .unwrap_or(&[])
        .iter()
        .map(|r| {
            role_map
                .get(r.id.as_str())
                .copied()
                .cloned()
                .unwrap_or_else(|| r.clone())
        })
        .filter(|r| r.name != "@everyone")
        .collect();
    roles.sort_by(|a, b| b.position.cmp(&a.position));
    roles
        .into_iter()
        .find_map(|r| parse_role_hex_color(&r.color))
}

fn insert_mention_user(
    ctx: &mut MessageMentionContext,
    user: &User,
    role_color: Option<u32>,
) {
    let display_name = user
        .display_name
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(&user.username)
        .to_string();
    let info = MentionUserInfo {
        user: user.clone(),
        display_name: display_name.clone(),
        role_color,
    };
    if !user.id.is_empty() {
        ctx.users_by_key
            .insert(user.id.to_ascii_lowercase(), info.clone());
    }
    if !user.username.is_empty() {
        ctx.users_by_key
            .insert(user.username.to_ascii_lowercase(), info.clone());
    }
    if !display_name.is_empty() {
        ctx.users_by_key
            .entry(display_name.to_ascii_lowercase())
            .or_insert(info);
    }
}

fn build_mention_context(bridge: &AppBridge, target: &ConversationTarget) -> MessageMentionContext {
    let mut ctx = MessageMentionContext::default();
    if let Some(me) = bridge.snapshot.current_user.as_ref() {
        ctx.current_user_id = me.id.clone();
        ctx.current_username_lower = me.username.to_ascii_lowercase();
        ctx.current_display_name_lower = me
            .display_name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| s.to_ascii_lowercase());
    }

    match target {
        ConversationTarget::Channel { guild_id, .. } => {
            if let Some(guild) = bridge.snapshot.guilds.iter().find(|g| &g.id == guild_id) {
                let role_map: HashMap<&str, &Role> =
                    guild.roles.iter().map(|r| (r.id.as_str(), r)).collect();

                for role in &guild.roles {
                    if role.name == "@everyone" {
                        continue;
                    }
                    let info = MentionRoleInfo {
                        name: role.name.clone(),
                        color: parse_role_hex_color(&role.color),
                    };
                    if !role.id.is_empty() {
                        ctx.roles_by_key
                            .insert(role.id.to_ascii_lowercase(), info.clone());
                    }
                    if !role.name.is_empty() {
                        ctx.roles_by_key
                            .insert(role.name.to_ascii_lowercase(), info);
                    }
                }

                for ch in &guild.channels {
                    if ch.channel_type == ChannelType::Category {
                        continue;
                    }
                    let info = MentionChannelInfo {
                        id: ch.id.clone(),
                        name: ch.name.clone(),
                        is_voice: ch.channel_type == ChannelType::Voice,
                    };
                    if !ch.id.is_empty() {
                        ctx.channels_by_key
                            .insert(ch.id.to_ascii_lowercase(), info.clone());
                    }
                    if !ch.name.is_empty() {
                        ctx.channels_by_key
                            .insert(ch.name.to_ascii_lowercase(), info);
                    }
                }

                for member in &guild.members {
                    let color = resolve_member_role_color(member, &role_map);
                    insert_mention_user(&mut ctx, member, color);
                    if !ctx.current_user_id.is_empty() && member.id == ctx.current_user_id {
                        if let Some(ref roles) = member.roles {
                            for r in roles {
                                if r.name == "@everyone" {
                                    continue;
                                }
                                if !r.id.is_empty() {
                                    ctx.current_user_role_keys
                                        .insert(r.id.to_ascii_lowercase());
                                }
                                if !r.name.is_empty() {
                                    ctx.current_user_role_keys
                                        .insert(r.name.to_ascii_lowercase());
                                }
                            }
                        }
                    }
                }
            }
        }
        ConversationTarget::Dm { room_id } => {
            if let Some(me) = bridge.snapshot.current_user.as_ref() {
                insert_mention_user(&mut ctx, me, None);
            }
            if let Some(room) = bridge.snapshot.dm_rooms.iter().find(|r| &r.id == room_id) {
                insert_mention_user(&mut ctx, &room.recipient, None);
            }
        }
        ConversationTarget::DmGroup { group_id } => {
            if let Some(me) = bridge.snapshot.current_user.as_ref() {
                insert_mention_user(&mut ctx, me, None);
            }
            if let Some(grp) = bridge.snapshot.dm_groups.iter().find(|g| &g.id == group_id) {
                for m in &grp.members {
                    insert_mention_user(&mut ctx, m, None);
                }
            }
        }
    }

    ctx
}

#[derive(Debug, Clone)]
enum PendingSendStatus {
    Sending,
    Uploading { progress_pct: Option<u8> },
    Failed(String),
}

#[derive(Debug, Clone)]
enum PendingSendPayload {
    Text {
        content: String,
        is_tts: bool,
    },
    Attachment {
        path: PathBuf,
    },
    VoiceNote {
        wav_bytes: Vec<u8>,
    },
}

#[derive(Debug, Clone)]
struct PendingLocalMessage {
    local_id: String,
    channel_id: String,
    content: String,
    attachment_names: Vec<String>,
    reply_to: Option<MessageReplyInfo>,
    created_at: String,
    status: PendingSendStatus,
    payload: PendingSendPayload,
}

struct CachedMessageParse {
    content: String,
    created_at: String,
    blocks: Rc<Vec<MessageBlock>>,
    preview_urls: Vec<String>,
    header_ts: String,
    gutter_ts: String,
}

struct InlineEditState {
    message_id: String,
    draft: String,
    input: Entity<TextInput>,
    _sub: Subscription,
}

struct HeaderTooltip {
    text: &'static str,
    palette: crate::theme::ThemePalette,
}

impl Render for HeaderTooltip {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .px(px(10.0))
            .py(px(6.0))
            .rounded(px(6.0))
            .bg(rgb(self.palette.bg_darkest))
            .border_1()
            .border_color(rgba(self.palette.border_subtle))
            .shadow_md()
            .text_color(rgb(self.palette.text_primary))
            .text_xs()
            .font_weight(FontWeight::SEMIBOLD)
            .child(self.text)
    }
}

pub struct ConversationView {
    bridge: Entity<AppBridge>,
    member_list: Entity<MemberList>,
    composer: Entity<MessageInputView>,
    picker: Entity<EmojiGifPickerView>,
    list_state: gpui::ListState,
    list_active_key: Option<String>,
    list_msg_ids: Vec<String>,
    list_total_items: usize,
    smooth_scroll: SmoothScroller,
    last_user_id: Option<String>,
    active_key: Option<String>,
    fetched_history: HashMap<String, Vec<Message>>,
    pinned_by_key: HashMap<String, Vec<Message>>,
    voice_players: HashMap<String, Entity<VoiceNotePlayerView>>,
    video_players: HashMap<String, Entity<VideoPlayerView>>,
    inflight_e2ee_audio: HashSet<String>,
    typing_by_channel: HashMap<String, HashMap<String, Instant>>,
    _typing_prune_task: Option<Task<()>>,
    revealed_spoilers: HashSet<(String, usize)>,
    highlighted_message_id: Option<String>,
    _highlight_clear_task: Option<Task<()>>,
    requested_preview_urls: HashSet<String>,
    favorite_gifs_requested: bool,
    loading_history: bool,
    loading_more: bool,
    reached_beginning: HashSet<String>,
    pending_prepend_anchor: Option<(f32, f32, u8)>,
    scrollbar_drag: Option<(f32, f32)>,
    scrollbar_hovered: bool,
    show_pinned: bool,
    loading_pins: bool,
    search_query: String,
    applied_search_query: String,
    search_results: Vec<Message>,
    search_results_open: bool,
    search_autocomplete_open: bool,
    search_autocomplete_idx: usize,
    search_autocomplete_navigated: bool,
    search_caret_visible: bool,
    _search_caret_task: Option<Task<()>>,
    search_sort: SearchSortOption,
    search_page: usize,
    search_scroll_handle: ScrollHandle,
    is_searching: bool,
    search_focus: gpui::FocusHandle,
    member_resizer_drag: Option<(f32, f32)>,
    drag_member_width: Option<f32>,
    picker_open: bool,
    pending_reaction_message_id: Option<String>,
    quick_react_message_id: Option<String>,
    hovered_message_id: Option<String>,
    text_selection: Rc<RefCell<MessageTextSelection>>,
    messages_focus: gpui::FocusHandle,
    parsed_cache: HashMap<String, CachedMessageParse>,
    editing_message: Option<InlineEditState>,
    pending_focus_inline_edit: bool,
    pending_focus_composer: bool,
    pending_focus_search: bool,
    last_search_toggle_seq: u64,
    pending_messages: Vec<PendingLocalMessage>,
    next_local_msg_seq: u64,
    status_notice: Option<String>,
    last_message_count: usize,
    last_typing_sent: Option<Instant>,
    active_dm_call_key: Option<String>,
    _subs: Vec<Subscription>,
}

impl ConversationView {
    pub fn new(
        bridge: Entity<AppBridge>,
        member_list: Entity<MemberList>,
        cx: &mut Context<Self>,
    ) -> Self {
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

        let initial_search_toggle_seq = bridge.read(cx).search_toggle_seq;
        let mut view = Self {
            bridge,
            member_list,
            composer,
            picker,
            list_state: gpui::ListState::new(0, gpui::ListAlignment::Top, px(1200.0)).measure_all(),
            list_active_key: None,
            list_msg_ids: Vec::new(),
            list_total_items: 0,
            smooth_scroll: SmoothScroller::default(),
            last_user_id: None,
            active_key: None,
            fetched_history: HashMap::new(),
            pinned_by_key: HashMap::new(),
            voice_players: HashMap::new(),
            video_players: HashMap::new(),
            inflight_e2ee_audio: HashSet::new(),
            typing_by_channel: HashMap::new(),
            _typing_prune_task: None,
            revealed_spoilers: HashSet::new(),
            highlighted_message_id: None,
            _highlight_clear_task: None,
            requested_preview_urls: HashSet::new(),
            favorite_gifs_requested: false,
            loading_history: false,
            loading_more: false,
            reached_beginning: HashSet::new(),
            pending_prepend_anchor: None,
            scrollbar_drag: None,
            scrollbar_hovered: false,
            show_pinned: false,
            loading_pins: false,
            search_query: String::new(),
            applied_search_query: String::new(),
            search_results: Vec::new(),
            search_results_open: false,
            search_autocomplete_open: false,
            search_autocomplete_idx: 0,
            search_autocomplete_navigated: false,
            search_caret_visible: true,
            _search_caret_task: None,
            search_sort: SearchSortOption::Newest,
            search_page: 1,
            search_scroll_handle: ScrollHandle::new(),
            is_searching: false,
            search_focus: cx.focus_handle(),
            member_resizer_drag: None,
            drag_member_width: None,
            picker_open: false,
            pending_reaction_message_id: None,
            quick_react_message_id: None,
            hovered_message_id: None,
            text_selection: Rc::new(RefCell::new(MessageTextSelection::default())),
            messages_focus: cx.focus_handle(),
            parsed_cache: HashMap::new(),
            editing_message: None,
            pending_focus_inline_edit: false,
            pending_focus_composer: false,
            pending_focus_search: false,
            last_search_toggle_seq: initial_search_toggle_seq,
            pending_messages: Vec::new(),
            next_local_msg_seq: 0,
            status_notice: None,
            last_message_count: 0,
            last_typing_sent: None,
            active_dm_call_key: None,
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
        for player in self.video_players.values() {
            player.update(cx, |p, cx| p.stop(cx));
        }
        self.video_players.clear();
    }

    fn clear_session_state(&mut self, cx: &mut Context<Self>) {
        self.active_key = None;
        self.fetched_history.clear();
        self.pinned_by_key.clear();
        self.clear_voice_players(cx);
        self.inflight_e2ee_audio.clear();
        self.typing_by_channel.clear();
        self._typing_prune_task = None;
        self.loading_history = false;
        self.loading_more = false;
        self.reached_beginning.clear();
        self.pending_prepend_anchor = None;
        self.scrollbar_drag = None;
        self.scrollbar_hovered = false;
        self.show_pinned = false;
        self.loading_pins = false;
        self.search_query.clear();
        self.applied_search_query.clear();
        self.search_results.clear();
        self.search_results_open = false;
        self.search_autocomplete_open = false;
        self.search_sort = SearchSortOption::Newest;
        self.search_page = 1;
        self.is_searching = false;
        self.member_resizer_drag = None;
        self.drag_member_width = None;
        self.picker_open = false;
        self.pending_reaction_message_id = None;
        self.quick_react_message_id = None;
        self.editing_message = None;
        self.pending_focus_inline_edit = false;
        self.pending_focus_composer = false;
        self.pending_messages.clear();
        self.status_notice = None;
        self.last_message_count = 0;
        self.last_typing_sent = None;
        self.active_dm_call_key = None;
        self.composer.update(cx, |c, cx| {
            c.clear_modes(cx);
            c.set_picker_open(false, cx);
        });
    }

    fn start_inline_edit(
        &mut self,
        msg_id: String,
        content: String,
        window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) {
        let input = cx.new(|cx| {
            TextInput::new(cx, "Digite a mensagem editada...")
                .with_height(36.0)
                .with_max_len(2000)
                .with_content(content.clone())
        });
        let msg_id_for_sub = msg_id.clone();
        let sub = cx.subscribe(&input, move |this, input, ev: &TextInputEvent, cx| match ev {
            TextInputEvent::Submit => {
                let text = input.read(cx).content().trim().to_string();
                if !text.is_empty() {
                    this.save_message_edit(msg_id_for_sub.clone(), text, cx);
                }
                this.editing_message = None;
                this.pending_focus_composer = true;
                cx.notify();
            }
            TextInputEvent::Cancel => {
                this.editing_message = None;
                this.pending_focus_composer = true;
                cx.notify();
            }
            TextInputEvent::Changed => {
                let next = input.read(cx).content();
                if let Some(ref mut edit) = this.editing_message {
                    if edit.message_id == msg_id_for_sub {
                        edit.draft = next;
                    }
                }
            }
            TextInputEvent::FocusNext | TextInputEvent::FocusPrev => {}
        });
        if let Some(window) = window {
            let fh = input.read(cx).focus_handle();
            window.focus(&fh);
            self.pending_focus_inline_edit = false;
        } else {
            self.pending_focus_inline_edit = true;
        }
        self.editing_message = Some(InlineEditState {
            message_id: msg_id,
            draft: content,
            input,
            _sub: sub,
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

    fn scroll_to_bottom(&mut self) {
        self.smooth_scroll.cancel();
        let count = self.list_state.item_count();
        self.list_state.scroll_to(gpui::ListOffset {
            item_ix: count,
            offset_in_item: px(0.0),
        });
    }

    fn sync_list_state(&mut self, key: &str, messages: &[Message], pending_count: usize) {
        // Index 0 = top banner (loading/beginning), 1..=messages.len() = messages, rest = pending.
        let total_items = 1 + messages.len() + pending_count;
        let next_ids: Vec<String> = messages.iter().map(|m| m.id.clone()).collect();
        if self.list_active_key.as_deref() != Some(key) {
            self.list_active_key = Some(key.to_string());
            self.list_msg_ids = next_ids;
            self.list_total_items = total_items;
            self.smooth_scroll.cancel();
            self.list_state.reset(total_items);
            return;
        }

        if total_items == self.list_total_items && next_ids == self.list_msg_ids {
            return;
        }

        let prepended = self
            .list_msg_ids
            .first()
            .and_then(|old_first| next_ids.iter().position(|id| id == old_first))
            .unwrap_or(0);

        if prepended > 0 {
            self.list_state.splice(1..1, prepended);
            let shifted_total = self.list_total_items + prepended;
            if total_items > shifted_total {
                self.list_state
                    .splice(shifted_total..shifted_total, total_items - shifted_total);
            } else if total_items < shifted_total {
                self.list_state.splice(total_items..shifted_total, 0);
            }
        } else if next_ids.len() + 1 == self.list_msg_ids.len() {
            // Single message deleted: splice out its exact row so remaining measured heights stay aligned.
            if let Some(del_ix) = self
                .list_msg_ids
                .iter()
                .enumerate()
                .position(|(i, id)| next_ids.get(i) != Some(id))
            {
                self.list_state.splice(1 + del_ix..1 + del_ix + 1, 0);
                let after_del = self.list_total_items - 1;
                if total_items > after_del {
                    self.list_state
                        .splice(after_del..after_del, total_items - after_del);
                } else if total_items < after_del {
                    self.list_state.splice(total_items..after_del, 0);
                }
            } else {
                self.list_state.reset(total_items);
            }
        } else if total_items > self.list_total_items
            && next_ids.starts_with(&self.list_msg_ids)
        {
            self.list_state.splice(
                self.list_total_items..self.list_total_items,
                total_items - self.list_total_items,
            );
        } else if next_ids == self.list_msg_ids && total_items < self.list_total_items {
            self.list_state.splice(total_items..self.list_total_items, 0);
        } else {
            self.list_state.reset(total_items);
        }

        self.list_msg_ids = next_ids;
        self.list_total_items = total_items;
    }

    fn is_near_bottom(&self) -> bool {
        let max_y = f32::from(self.list_state.max_offset_for_scrollbar().height);
        let cur_y = f32::from(self.list_state.scroll_px_offset_for_scrollbar().y);
        // `y` is 0 at top and `-max_y` at bottom.
        (max_y + cur_y).max(0.0) <= 120.0
    }

    fn is_near_top(&self) -> bool {
        let count = self.list_state.item_count();
        if count <= 1 {
            return false;
        }
        if self.list_state.logical_scroll_top().item_ix <= 2 {
            return true;
        }
        let max_y = f32::from(self.list_state.max_offset_for_scrollbar().height);
        let scroll_y = -f32::from(self.list_state.scroll_px_offset_for_scrollbar().y);
        max_y > 1.0 && scroll_y <= 120.0
    }

    fn maybe_load_more_at_top(&mut self, cx: &mut Context<Self>) {
        if self.loading_history || self.loading_more || !self.is_near_top() {
            return;
        }
        let Some(target) = self.current_target(cx) else {
            return;
        };
        let key = target.key();
        if self.reached_beginning.contains(&key) {
            return;
        }
        let oldest_id = self
            .collect_messages(&target, cx)
            .first()
            .map(|m| m.id.clone());
        if let Some(before_id) = oldest_id {
            self.load_messages_for_target(target, Some(before_id), cx);
        }
    }

    fn apply_scrollbar_drag(&mut self, mouse_y: f32, cx: &mut Context<Self>) {
        let Some((start_mouse_y, start_scroll_y)) = self.scrollbar_drag else {
            return;
        };
        let max_y = f32::from(self.list_state.max_offset_for_scrollbar().height);
        let view_h = f32::from(self.list_state.viewport_bounds().size.height);
        if max_y <= 1.0 || view_h <= 1.0 {
            return;
        }
        let pad = 4.0_f32;
        let track_h = (view_h - pad * 2.0).max(1.0);
        let content_h = view_h + max_y;
        let thumb_h = ((view_h / content_h) * track_h).clamp(28.0, track_h);
        let travel = (track_h - thumb_h).max(1.0);
        let dy = mouse_y - start_mouse_y;
        let next_scroll = (start_scroll_y + dy * (max_y / travel)).clamp(0.0, max_y);
        self.smooth_scroll.cancel();
        self.list_state
            .set_offset_from_scrollbar(gpui::point(px(0.0), px(-next_scroll)));
        self.maybe_load_more_at_top(cx);
        cx.notify();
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

        let (pending_reply_id, pending_edit_id, pending_composer_insert, search_toggle_seq) =
            self.bridge.update(cx, |b, _| {
                (
                    b.pending_reply_message_id.take(),
                    b.pending_edit_message_id.take(),
                    b.pending_composer_insert.take(),
                    b.search_toggle_seq,
                )
            });

        if let Some(insert_text) = pending_composer_insert {
            self.composer.update(cx, |c, cx| c.insert_text(&insert_text, cx));
            self.pending_focus_composer = true;
        }

        if search_toggle_seq != self.last_search_toggle_seq {
            self.last_search_toggle_seq = search_toggle_seq;
            self.pending_focus_search = true;
        }

        let target = self.current_target(cx);
        let next_key = target.as_ref().map(ConversationTarget::key);

        if next_key != self.active_key {
            let same_guild = match (self.active_key.as_deref(), next_key.as_deref()) {
                (Some(old_k), Some(new_k))
                    if old_k.starts_with("channel:") && new_k.starts_with("channel:") =>
                {
                    let old_gid = old_k.split(':').nth(1);
                    let new_gid = new_k.split(':').nth(1);
                    old_gid.is_some() && old_gid == new_gid
                }
                _ => false,
            };
            self.active_key = next_key;
            self.clear_voice_players(cx);
            self.loading_history = false;
            self.loading_more = false;
            self.pending_prepend_anchor = None;
            self.scrollbar_drag = None;
            self.show_pinned = false;
            self.loading_pins = false;
            self.search_autocomplete_open = false;
            if !same_guild {
                self.search_query.clear();
                self.applied_search_query.clear();
                self.search_results.clear();
                self.search_results_open = false;
                self.search_sort = SearchSortOption::Newest;
                self.search_page = 1;
                self.is_searching = false;
            }
            self.picker_open = false;
            self.pending_reaction_message_id = None;
            self.quick_react_message_id = None;
            self.hovered_message_id = None;
            self.parsed_cache.clear();
            self.editing_message = None;
            self.pending_focus_inline_edit = false;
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
                if let ConversationTarget::Channel { channel_id, .. } = &t {
                    let has_unread = self
                        .bridge
                        .read(cx)
                        .snapshot
                        .read_states
                        .get(channel_id)
                        .is_some_and(|r| r.unread_count > 0);
                    if has_unread {
                        let last_msg_id = existing.last().map(|m| m.id.clone());
                        let (core, rt) = {
                            let b = self.bridge.read(cx);
                            (Arc::clone(&b.core), b.rt.clone())
                        };
                        let cid = channel_id.clone();
                        rt.spawn(async move {
                            let _ = core.api().ack_channel(&cid, last_msg_id.as_deref()).await;
                        });
                    }
                }
                self.load_messages_for_target(t, None, cx);
            }
            self.scroll_to_bottom();
        } else if let Some(ref t) = target {
            let msgs = self.collect_messages(t, cx);
            self.sync_voice_players(&msgs, cx);
            let count = msgs.len();
            if count > self.last_message_count {
                let should_scroll = self.is_near_bottom();
                self.last_message_count = count;
                if should_scroll {
                    self.scroll_to_bottom();
                }
            }
        }
        if let Some(ref tgt) = self.current_target(cx) {
            if let Some(reply_id) = pending_reply_id {
                let msgs = self.collect_messages(tgt, cx);
                if let Some(msg) = msgs.into_iter().find(|m| m.id == reply_id) {
                    self.composer
                        .update(cx, |c, cx| c.set_replying_to(Some(msg), None, cx));
                    self.pending_focus_composer = true;
                }
            }
            if let Some(edit_id) = pending_edit_id {
                let msgs = self.collect_messages(tgt, cx);
                if let Some(msg) = msgs.into_iter().find(|m| m.id == edit_id) {
                    self.start_inline_edit(msg.id, msg.content, None, cx);
                }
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
            CoreEvent::MessageDeleted {
                channel_id,
                message_id,
            } => {
                let key = format!("ch:{channel_id}");
                self.remove_deleted_message_state(&key, &message_id, cx);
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
                self.remove_deleted_message_state(&key, &message_id, cx);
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
                self.remove_deleted_message_state(&key, &message_id, cx);
            }
            _ => {}
        }
    }

    fn collect_messages(&self, target: &ConversationTarget, cx: &gpui::App) -> Vec<Message> {
        let b = self.bridge.read(cx);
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
                let mut list = b
                    .snapshot
                    .dm_messages_by_room
                    .get(room_id)
                    .cloned()
                    .unwrap_or_default();
                list.sort_by(|a, b| a.created_at.cmp(&b.created_at));
                list
            }
            ConversationTarget::DmGroup { group_id } => {
                let mut list = b
                    .snapshot
                    .group_messages_by_group
                    .get(group_id)
                    .cloned()
                    .unwrap_or_default();
                list.sort_by(|a, b| a.created_at.cmp(&b.created_at));
                list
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
            let fetch_page = |before_arg: Option<String>| {
                let core = Arc::clone(&core);
                let target_clone = target_clone.clone();
                async move {
                    match target_clone {
                        ConversationTarget::Channel { channel_id, .. } => core
                            .load_channel_messages(&channel_id, 50, before_arg.as_deref())
                            .await
                            .map_err(|e| e.to_string()),
                        ConversationTarget::Dm { room_id } => core
                            .load_dm_messages(&room_id, 50, before_arg.as_deref())
                            .await
                            .map_err(|e| e.to_string()),
                        ConversationTarget::DmGroup { group_id } => core
                            .load_group_messages(&group_id, 50, before_arg.as_deref())
                            .await
                            .map_err(|e| e.to_string()),
                    }
                }
            };

            let batch1 = fetch_page(before_clone.clone()).await?;
            if before_clone.is_none() {
                let reached = batch1.len() < 50;
                return Ok::<(Vec<Message>, bool), String>((batch1, reached));
            }

            // When paginating older history, fetch up to 100 messages (2 pages of 50)
            if batch1.len() < 50 {
                return Ok((batch1, true));
            }
            let next_before = batch1
                .iter()
                .min_by(|a, b| a.created_at.cmp(&b.created_at))
                .map(|m| m.id.clone());
            if next_before.is_none() || next_before == before_clone {
                return Ok((batch1, true));
            }

            let batch2 = fetch_page(next_before).await?;
            let reached = batch2.len() < 50;
            let mut combined = batch2;
            for m in batch1 {
                if !combined.iter().any(|x| x.id == m.id) {
                    combined.push(m);
                }
            }
            Ok((combined, reached))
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
                    Ok(Ok((msgs, reached))) => {
                        let had_new_older = before.is_some() && !msgs.is_empty();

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
                        if reached {
                            view.reached_beginning.insert(key.clone());
                        }
                        if is_active {
                            let all_msgs = view.collect_messages(&target, cx);
                            view.sync_voice_players(&all_msgs, cx);
                            let pending_count = view
                                .pending_messages
                                .iter()
                                .filter(|p| p.channel_id == target.raw_id())
                                .count();
                            view.sync_list_state(&key, &all_msgs, pending_count);
                            if before.is_none() {
                                view.last_message_count = all_msgs.len();
                                view.pending_prepend_anchor = None;
                                view.scroll_to_bottom();
                            } else if had_new_older {
                                view.last_message_count = all_msgs.len();
                                view.pending_prepend_anchor = None;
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

    fn scroll_and_highlight_message(
        &mut self,
        target_id: String,
        idx: usize,
        cx: &mut Context<Self>,
    ) {
        // Index 0 is the top banner; messages start at index 1.
        let scroll_idx = idx + 1;
        self.smooth_scroll.cancel();
        self.list_state.scroll_to_reveal_item(scroll_idx);
        self.highlighted_message_id = Some(target_id.clone());
        self._highlight_clear_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs(2)).await;
            let _ = this.update(cx, |view, cx| {
                if view.highlighted_message_id.as_deref() == Some(target_id.as_str()) {
                    view.highlighted_message_id = None;
                    cx.notify();
                }
            });
        }));
        cx.notify();
    }

    fn jump_to_message(&mut self, target_id: String, cx: &mut Context<Self>) {
        let Some(target) = self.current_target(cx) else {
            return;
        };
        let messages = self.collect_messages(&target, cx);
        if let Some(idx) = messages.iter().position(|m| m.id == target_id) {
            self.scroll_and_highlight_message(target_id, idx, cx);
            return;
        }

        let key = target.key();
        let (core, rt) = {
            let b = self.bridge.read(cx);
            (Arc::clone(&b.core), b.rt.clone())
        };
        self.loading_more = true;
        cx.notify();

        let initial_before = messages.first().map(|m| m.id.clone());
        let target_clone = target.clone();
        let target_id_bg = target_id.clone();
        let task = rt.spawn(async move {
            let mut before = initial_before;
            for _ in 0..3 {
                let res = match &target_clone {
                    ConversationTarget::Channel { channel_id, .. } => {
                        core.load_channel_messages(channel_id, 50, before.as_deref())
                            .await
                    }
                    ConversationTarget::Dm { room_id } => {
                        core.load_dm_messages(room_id, 50, before.as_deref())
                            .await
                    }
                    ConversationTarget::DmGroup { group_id } => {
                        core.load_group_messages(group_id, 50, before.as_deref())
                            .await
                    }
                }
                .map_err(|e| e.to_string())?;

                if res.is_empty() || res.iter().any(|m| m.id == target_id_bg) {
                    break;
                }
                let next_before = res
                    .iter()
                    .min_by(|a, b| a.created_at.cmp(&b.created_at))
                    .map(|m| m.id.clone());
                if next_before.is_none() || next_before == before {
                    break;
                }
                before = next_before;
            }
            Ok::<_, String>(core.snapshot().await)
        });

        cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |view, cx| {
                let is_active = view.active_key.as_deref() == Some(key.as_str());
                if is_active {
                    view.loading_more = false;
                }
                match res {
                    Ok(Ok(mut snap)) => {
                        let target_for_snap = target.clone();
                        view.bridge.update(cx, |b, cx| {
                            match target_for_snap {
                                ConversationTarget::Channel { channel_id, .. } => {
                                    if let Some(msgs) = snap.messages_by_channel.remove(&channel_id)
                                    {
                                        b.snapshot.messages_by_channel.insert(channel_id, msgs);
                                    }
                                }
                                ConversationTarget::Dm { room_id } => {
                                    if let Some(msgs) = snap.dm_messages_by_room.remove(&room_id) {
                                        b.snapshot.dm_messages_by_room.insert(room_id, msgs);
                                    }
                                }
                                ConversationTarget::DmGroup { group_id } => {
                                    if let Some(msgs) =
                                        snap.group_messages_by_group.remove(&group_id)
                                    {
                                        b.snapshot.group_messages_by_group.insert(group_id, msgs);
                                    }
                                }
                            }
                            cx.notify();
                        });
                        if is_active {
                            let all_msgs = view.collect_messages(&target, cx);
                            view.sync_voice_players(&all_msgs, cx);
                            view.last_message_count = all_msgs.len();
                            if let Some(idx) = all_msgs.iter().position(|m| m.id == target_id) {
                                view.scroll_and_highlight_message(target_id, idx, cx);
                                return;
                            }
                            view.status_notice =
                                Some("Mensagem não encontrada no histórico recente.".to_string());
                        }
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

    fn remove_deleted_message_state(
        &mut self,
        key: &str,
        message_id: &str,
        cx: &mut Context<Self>,
    ) {
        if let Some(list) = self.fetched_history.get_mut(key) {
            list.retain(|m| m.id != message_id);
        }
        if let Some(pins) = self.pinned_by_key.get_mut(key) {
            pins.retain(|m| m.id != message_id);
        }
        self.search_results.retain(|m| m.id != message_id);
        self.parsed_cache.remove(message_id);
        if self
            .editing_message
            .as_ref()
            .is_some_and(|e| e.message_id == message_id)
        {
            self.editing_message = None;
        }
        let still_in_snapshot = {
            let snap = &self.bridge.read(cx).snapshot;
            if let Some(cid) = key.strip_prefix("ch:") {
                snap.messages_by_channel
                    .get(cid)
                    .is_some_and(|list| list.iter().any(|m| m.id == message_id))
            } else if let Some(rid) = key.strip_prefix("dm:") {
                snap.dm_messages_by_room
                    .get(rid)
                    .is_some_and(|list| list.iter().any(|m| m.id == message_id))
            } else if let Some(gid) = key.strip_prefix("grp:") {
                snap.group_messages_by_group
                    .get(gid)
                    .is_some_and(|list| list.iter().any(|m| m.id == message_id))
            } else {
                false
            }
        };
        if still_in_snapshot {
            self.bridge.update(cx, |b, cx| b.refresh_snapshot(cx));
        }
        cx.notify();
    }

    fn sync_voice_players(&mut self, messages: &[Message], cx: &mut Context<Self>) {
        let base_url = self.bridge.read(cx).base_url.clone();
        for msg in messages {
            for att in &msg.attachments {
                if MessageItemView::is_video_attachment(att) {
                    if let Some(params) = parse_e2ee_attachment(&att.url) {
                        if !self.video_players.contains_key(&att.url) {
                            let bridge = self.bridge.clone();
                            let raw_url = att.url.clone();
                            let preview_key = att.url.clone();
                            let filename = att.filename.clone();
                            let size = att.size;
                            let entity = cx.new(|cx| {
                                VideoPlayerView::new(
                                    bridge,
                                    raw_url,
                                    preview_key,
                                    filename,
                                    size,
                                    true,
                                    cx,
                                )
                            });
                            self.video_players.insert(att.url.clone(), entity);
                        }
                        if get_video_preview_state(&att.url).is_none() {
                            set_video_preview_state(&att.url, VideoPreviewState::Loading);
                            let (core, rt) = {
                                let b = self.bridge.read(cx);
                                (Arc::clone(&b.core), b.rt.clone())
                            };
                            let att_url = att.url.clone();
                            let filename = att.filename.clone();
                            let cached_path = match get_decrypted_attachment_state(&att.url) {
                                Some(DecryptedAttachmentState::Ready(p)) if p.is_file() => Some(p),
                                _ => None,
                            };
                            let task = rt.spawn(async move {
                                let local_path = match cached_path {
                                    Some(p) => p,
                                    None => {
                                        fetch_and_decrypt_e2ee_attachment(
                                            &core,
                                            &att_url,
                                            &filename,
                                            params,
                                        )
                                        .await?
                                    }
                                };
                                let input = local_path.to_string_lossy().to_string();
                                extract_video_preview(&input, &att_url).await
                            });
                            let preview_key = att.url.clone();
                            cx.spawn(async move |this, cx| {
                                let res = task.await;
                                let _ = this.update(cx, |_, cx| {
                                    match res {
                                        Ok(Ok((thumb_path, width, height))) => {
                                            set_video_preview_state(
                                                &preview_key,
                                                VideoPreviewState::Ready {
                                                    thumb_path,
                                                    width,
                                                    height,
                                                },
                                            );
                                        }
                                        _ => {
                                            set_video_preview_state(
                                                &preview_key,
                                                VideoPreviewState::Failed,
                                            );
                                        }
                                    }
                                    cx.notify();
                                });
                            })
                            .detach();
                        }
                    } else {
                        let resolved = resolve_media_url(&base_url, &att.url);
                        if !resolved.is_empty() && !self.video_players.contains_key(&resolved) {
                            let bridge = self.bridge.clone();
                            let raw_url = att.url.clone();
                            let preview_key = resolved.clone();
                            let filename = att.filename.clone();
                            let size = att.size;
                            let entity = cx.new(|cx| {
                                VideoPlayerView::new(
                                    bridge,
                                    raw_url,
                                    preview_key,
                                    filename,
                                    size,
                                    false,
                                    cx,
                                )
                            });
                            self.video_players.insert(resolved.clone(), entity);
                        }
                        if !resolved.is_empty() && get_video_preview_state(&resolved).is_none() {
                            set_video_preview_state(&resolved, VideoPreviewState::Loading);
                            let rt = self.bridge.read(cx).rt.clone();
                            let key = resolved.clone();
                            let task = rt.spawn(async move {
                                extract_video_preview(&resolved, &resolved).await
                            });
                            cx.spawn(async move |this, cx| {
                                let res = task.await;
                                let _ = this.update(cx, |_, cx| {
                                    match res {
                                        Ok(Ok((thumb_path, width, height))) => {
                                            set_video_preview_state(
                                                &key,
                                                VideoPreviewState::Ready {
                                                    thumb_path,
                                                    width,
                                                    height,
                                                },
                                            );
                                        }
                                        _ => {
                                            set_video_preview_state(
                                                &key,
                                                VideoPreviewState::Failed,
                                            );
                                        }
                                    }
                                    cx.notify();
                                });
                            })
                            .detach();
                        }
                    }
                } else if MessageItemView::is_audio_attachment(att) {
                    if !self.voice_players.contains_key(&att.url) {
                        let bridge = self.bridge.clone();
                        let attachment = att.clone();
                        let entity =
                            cx.new(|cx| VoiceNotePlayerView::new(bridge, attachment, cx));
                        self.voice_players.insert(att.url.clone(), entity);
                    }
                    if let Some(params) = parse_e2ee_attachment(&att.url) {
                        if get_cached_voice_note_bytes(&att.url).is_none()
                            && self.inflight_e2ee_audio.insert(att.url.clone())
                        {
                            let (core, rt) = {
                                let b = self.bridge.read(cx);
                                (Arc::clone(&b.core), b.rt.clone())
                            };
                            let att_url = att.url.clone();
                            let task = rt.spawn(async move {
                                let ciphertext = core
                                    .api()
                                    .e2ee_download_attachment(&params.attachment_id)
                                    .await
                                    .map_err(|e| e.to_string())?;
                                decrypt_attachment(
                                    &ciphertext,
                                    &params.key,
                                    &params.iv,
                                    &params.sha256,
                                )
                                .map_err(|e| e.to_string())
                            });
                            cx.spawn(async move |this, cx| {
                                let res = task.await;
                                let _ = this.update(cx, |view, cx| {
                                    view.inflight_e2ee_audio.remove(&att_url);
                                    if let Ok(Ok(wav_bytes)) = res {
                                        cache_voice_note_bytes(&att_url, wav_bytes.clone());
                                        if let Some(player) = view.voice_players.get(&att_url) {
                                            player.update(cx, |p, cx| p.set_wav_bytes(wav_bytes, cx));
                                        }
                                    }
                                });
                            })
                            .detach();
                        }
                    }
                } else if MessageItemView::is_image_attachment(att) {
                    if let Some(params) = parse_e2ee_attachment(&att.url) {
                        if get_decrypted_attachment_state(&att.url).is_none() {
                            set_decrypted_attachment_state(
                                &att.url,
                                DecryptedAttachmentState::Loading,
                            );
                            let (core, rt) = {
                                let b = self.bridge.read(cx);
                                (Arc::clone(&b.core), b.rt.clone())
                            };
                            let att_url = att.url.clone();
                            let filename = att.filename.clone();
                            let task = rt.spawn(async move {
                                fetch_and_decrypt_e2ee_attachment(
                                    &core,
                                    &att_url,
                                    &filename,
                                    params,
                                )
                                .await
                            });
                            let att_url_err = att.url.clone();
                            cx.spawn(async move |this, cx| {
                                let res = task.await;
                                let _ = this.update(cx, |_, cx| {
                                    match res {
                                        Ok(Ok(_path)) => {}
                                        Ok(Err(err)) => {
                                            set_decrypted_attachment_state(
                                                &att_url_err,
                                                DecryptedAttachmentState::Failed(err),
                                            );
                                        }
                                        Err(err) => {
                                            set_decrypted_attachment_state(
                                                &att_url_err,
                                                DecryptedAttachmentState::Failed(format!(
                                                    "Erro interno: {err}"
                                                )),
                                            );
                                        }
                                    }
                                    cx.notify();
                                });
                            })
                            .detach();
                        }
                    }
                }
            }

            let content_lower = msg.content.to_ascii_lowercase();
            if content_lower.contains(".mp4")
                || content_lower.contains(".webm")
                || content_lower.contains(".mov")
                || content_lower.contains(".mkv")
                || content_lower.contains(".m4v")
            {
                for block in parse_message_blocks(&msg.content) {
                    let MessageBlock::Paragraph(segments) = block else {
                        continue;
                    };
                    for seg in segments {
                        let InlineSegment::InlineAttachmentUrl(url) = seg else {
                            continue;
                        };
                        if classify_gif_or_video_url(&url) != Some(MediaUrlKind::DirectVideo) {
                            continue;
                        }
                        let resolved = resolve_media_url(&base_url, &url);
                        if !resolved.is_empty() && !self.video_players.contains_key(&resolved) {
                            let bridge = self.bridge.clone();
                            let raw_url = url.clone();
                            let preview_key = resolved.clone();
                            let filename = extract_attachment_filename(&url, "Vídeo");
                            let entity = cx.new(|cx| {
                                VideoPlayerView::new(
                                    bridge,
                                    raw_url,
                                    preview_key,
                                    filename,
                                    0,
                                    false,
                                    cx,
                                )
                            });
                            self.video_players.insert(resolved.clone(), entity);
                        }
                        if resolved.is_empty() || get_video_preview_state(&resolved).is_some() {
                            continue;
                        }
                        set_video_preview_state(&resolved, VideoPreviewState::Loading);
                        let rt = self.bridge.read(cx).rt.clone();
                        let key = resolved.clone();
                        let task = rt.spawn(async move {
                            extract_video_preview(&resolved, &resolved).await
                        });
                        cx.spawn(async move |this, cx| {
                            let res = task.await;
                            let _ = this.update(cx, |_, cx| {
                                match res {
                                    Ok(Ok((thumb_path, width, height))) => {
                                        set_video_preview_state(
                                            &key,
                                            VideoPreviewState::Ready {
                                                thumb_path,
                                                width,
                                                height,
                                            },
                                        );
                                    }
                                    _ => {
                                        set_video_preview_state(&key, VideoPreviewState::Failed);
                                    }
                                }
                                cx.notify();
                            });
                        })
                        .detach();
                    }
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
                if self.picker_open && self.picker.read(cx).tab() == tab && self.pending_reaction_message_id.is_none() {
                    self.picker_open = false;
                } else {
                    self.pending_reaction_message_id = None;
                    self.picker_open = true;
                    self.picker.update(cx, |p, cx| {
                        p.set_reaction_mode(false, cx);
                        p.set_tab(tab, cx);
                    });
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
            ComposerEvent::SendAttachment { path, reply_to_id } => {
                self.upload_and_send_attachment(path, reply_to_id, cx);
            }
            ComposerEvent::EditLastMessage => {
                if let Some(target) = self.current_target(cx) {
                    let current_user_id = self
                        .bridge
                        .read(cx)
                        .snapshot
                        .current_user
                        .as_ref()
                        .map(|u| u.id.clone())
                        .unwrap_or_default();
                    if !current_user_id.is_empty() {
                        let msgs = self.collect_messages(&target, cx);
                        if let Some(last_own) =
                            msgs.into_iter().rev().find(|m| m.author_id == current_user_id)
                        {
                            self.start_inline_edit(last_own.id, last_own.content, None, cx);
                            cx.notify();
                        }
                    }
                }
            }
            ComposerEvent::Typing => {
                let should_send = self
                    .last_typing_sent
                    .is_none_or(|t| t.elapsed() >= Duration::from_secs(2));
                if should_send {
                    if let Some(target) = self.current_target(cx) {
                        self.last_typing_sent = Some(Instant::now());
                        let (core, rt) = {
                            let b = self.bridge.read(cx);
                            (Arc::clone(&b.core), b.rt.clone())
                        };
                        let (channel_id, guild_id) = match target {
                            ConversationTarget::Channel {
                                guild_id,
                                channel_id,
                            } => (channel_id, Some(guild_id)),
                            ConversationTarget::Dm { room_id } => (room_id, None),
                            ConversationTarget::DmGroup { group_id } => (group_id, None),
                        };
                        rt.spawn(async move {
                            let _ = core
                                .gateway()
                                .send_typing_start(&channel_id, guild_id.as_deref())
                                .await;
                        });
                    }
                }
            }
        }
    }

    fn handle_picker_event(&mut self, ev: PickerEvent, cx: &mut Context<Self>) {
        match ev {
            PickerEvent::SelectEmoji(raw) => {
                if let Some(target_msg_id) = self.pending_reaction_message_id.take() {
                    self.picker_open = false;
                    self.composer.update(cx, |c, cx| c.set_picker_open(false, cx));
                    let emoji = normalize_reaction_emoji(&raw);
                    if !emoji.is_empty() {
                        self.toggle_reaction(target_msg_id, emoji, cx);
                    }
                } else {
                    self.composer.update(cx, |c, cx| c.insert_text(&raw, cx));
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

    fn resolve_reply_info(
        &self,
        target: &ConversationTarget,
        reply_to_id: Option<&str>,
        cx: &gpui::App,
    ) -> Option<MessageReplyInfo> {
        let rid = reply_to_id?;
        self.collect_messages(target, cx)
            .into_iter()
            .find(|m| m.id == rid)
            .map(|m| MessageReplyInfo {
                id: m.id,
                author: m.author,
                content: m.content,
            })
    }

    fn next_local_message_id(&mut self) -> String {
        self.next_local_msg_seq += 1;
        format!("local-{}", self.next_local_msg_seq)
    }

    fn spawn_pending_send(
        &mut self,
        local_id: String,
        target: ConversationTarget,
        payload: PendingSendPayload,
        reply_to_id: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let (core, rt) = {
            let b = self.bridge.read(cx);
            (Arc::clone(&b.core), b.rt.clone())
        };
        let key = target.key();

        let task = rt.spawn(async move {
            let (conv_type, conv_id) = match &target {
                ConversationTarget::Channel { channel_id, .. } => ("channel", channel_id.clone()),
                ConversationTarget::Dm { room_id } => ("dm", room_id.clone()),
                ConversationTarget::DmGroup { group_id } => ("dm_group", group_id.clone()),
            };
            let (mut msg, local_att): (Message, Option<Attachment>) = match payload {
                PendingSendPayload::Text { content, is_tts } => {
                    let req = SendMessageRequest {
                        content,
                        reply_to_id,
                        is_tts: if is_tts && conv_type == "channel" {
                            Some(true)
                        } else {
                            None
                        },
                        ..Default::default()
                    };
                    let sent = core
                        .send_conversation_message(conv_type, &conv_id, req)
                        .await
                        .map_err(|e| e.to_string())?;
                    (sent, None)
                }
                PendingSendPayload::VoiceNote { wav_bytes } => {
                    let ts = SystemTime::now()
                        .duration_since(UNIX_EPOCH)
                        .map(|d| d.as_millis())
                        .unwrap_or(0);
                    let filename = format!("voice-note-{ts}.wav");
                    let e2ee_enabled = is_e2ee_target(&core, conv_type, &conv_id).await;
                    let (req_att, local_att) = if e2ee_enabled {
                        let enc = encrypt_attachment(&wav_bytes, &filename, "audio/wav")
                            .map_err(|e| e.to_string())?;
                        let upload = core
                            .api()
                            .e2ee_upload_attachment(
                                enc.ciphertext,
                                Some(conv_type),
                                Some(&conv_id),
                            )
                            .await
                            .map_err(|e| e.to_string())?;
                        let att_url = encode_e2ee_attachment_url(
                            &upload.url,
                            &enc.key,
                            &enc.iv,
                            &enc.sha256,
                        );
                        cache_voice_note_bytes(&upload.url, wav_bytes.clone());
                        cache_voice_note_bytes(&att_url, wav_bytes);
                        let env_att = EnvelopeAttachment {
                            url: upload.url,
                            id: upload.id,
                            name: filename.clone(),
                            mime: enc.mime.clone(),
                            size: enc.size as u64,
                            key: enc.key,
                            iv: enc.iv,
                            sha256: enc.sha256,
                            w: None,
                            h: None,
                            thumbnail: None,
                        };
                        let local = Attachment {
                            url: att_url,
                            filename,
                            size: enc.size as u64,
                            content_type: enc.mime,
                        };
                        (serde_json::to_value(&env_att).map_err(|e| e.to_string())?, Some(local))
                    } else {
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
                        (serde_json::to_value(&att).map_err(|e| e.to_string())?, None)
                    };
                    let req = SendMessageRequest {
                        content: String::new(),
                        attachments: Some(vec![req_att]),
                        reply_to_id,
                        ..Default::default()
                    };
                    let sent = core
                        .send_conversation_message(conv_type, &conv_id, req)
                        .await
                        .map_err(|e| e.to_string())?;
                    (sent, local_att)
                }
                PendingSendPayload::Attachment { path } => {
                    let filename = path
                        .file_name()
                        .and_then(|n| n.to_str())
                        .filter(|s| !s.is_empty())
                        .unwrap_or("anexo")
                        .to_string();
                    let mime = guess_mime_type(&path);
                    let bytes = tokio::fs::read(&path)
                        .await
                        .map_err(|e| format!("Falha ao ler arquivo: {e}"))?;
                    if bytes.is_empty() {
                        return Err("Arquivo vazio descartado.".to_string());
                    }
                    let e2ee_enabled = is_e2ee_target(&core, conv_type, &conv_id).await;
                    let (req_att, local_att) = if e2ee_enabled {
                        let enc = encrypt_attachment(&bytes, &filename, mime)
                            .map_err(|e| e.to_string())?;
                        let upload = core
                            .api()
                            .e2ee_upload_attachment(
                                enc.ciphertext,
                                Some(conv_type),
                                Some(&conv_id),
                            )
                            .await
                            .map_err(|e| e.to_string())?;
                        let att_url = encode_e2ee_attachment_url(
                            &upload.url,
                            &enc.key,
                            &enc.iv,
                            &enc.sha256,
                        );
                        let cache_id = upload.id.as_deref().unwrap_or(&enc.sha256);
                        let _ = cache_decrypted_attachment_bytes(
                            &att_url,
                            cache_id,
                            &filename,
                            &bytes,
                        );
                        let env_att = EnvelopeAttachment {
                            url: upload.url,
                            id: upload.id,
                            name: filename.clone(),
                            mime: enc.mime.clone(),
                            size: enc.size as u64,
                            key: enc.key,
                            iv: enc.iv,
                            sha256: enc.sha256,
                            w: None,
                            h: None,
                            thumbnail: None,
                        };
                        let local = Attachment {
                            url: att_url,
                            filename,
                            size: enc.size as u64,
                            content_type: enc.mime,
                        };
                        (serde_json::to_value(&env_att).map_err(|e| e.to_string())?, Some(local))
                    } else {
                        let upload = core
                            .api()
                            .upload_attachment(bytes, &filename, mime, false)
                            .await
                            .map_err(|e| e.to_string())?;
                        let att = Attachment {
                            url: upload.url,
                            filename: if upload.filename.is_empty() {
                                filename
                            } else {
                                upload.filename
                            },
                            size: upload.size,
                            content_type: mime.to_string(),
                        };
                        (serde_json::to_value(&att).map_err(|e| e.to_string())?, None)
                    };
                    let req = SendMessageRequest {
                        content: String::new(),
                        attachments: Some(vec![req_att]),
                        reply_to_id,
                        ..Default::default()
                    };
                    let sent = core
                        .send_conversation_message(conv_type, &conv_id, req)
                        .await
                        .map_err(|e| e.to_string())?;
                    (sent, local_att)
                }
            };
            if conv_type == "channel" {
                let _ = core.api().ack_channel(&conv_id, Some(&msg.id)).await;
            }
            if msg.attachments.is_empty() {
                if let Some(att) = local_att {
                    msg.attachments.push(att);
                }
            }
            Ok::<Message, String>(msg)
        });

        cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |view, cx| {
                match res {
                    Ok(Ok(msg)) => {
                        view.pending_messages.retain(|p| p.local_id != local_id);
                        view.sync_voice_players(std::slice::from_ref(&msg), cx);
                        if let Some(list) = view.fetched_history.get_mut(&key) {
                            upsert_msg(list, msg);
                        }
                        view.status_notice = None;
                        view.bridge.update(cx, |b, cx| b.refresh_snapshot(cx));
                        view.scroll_to_bottom();
                    }
                    Ok(Err(err)) => {
                        if let Some(pending) = view
                            .pending_messages
                            .iter_mut()
                            .find(|p| p.local_id == local_id)
                        {
                            pending.status = PendingSendStatus::Failed(err);
                        }
                    }
                    Err(err) => {
                        if let Some(pending) = view
                            .pending_messages
                            .iter_mut()
                            .find(|p| p.local_id == local_id)
                        {
                            pending.status = PendingSendStatus::Failed(format!("Erro interno: {err}"));
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn retry_pending_message(&mut self, local_id: String, cx: &mut Context<Self>) {
        let Some(target) = self.current_target(cx) else {
            return;
        };
        let Some(pending) = self
            .pending_messages
            .iter_mut()
            .find(|p| p.local_id == local_id)
        else {
            return;
        };
        if pending.channel_id != target.raw_id() {
            return;
        }
        pending.status = match &pending.payload {
            PendingSendPayload::Text { .. } => PendingSendStatus::Sending,
            PendingSendPayload::Attachment { .. } | PendingSendPayload::VoiceNote { .. } => {
                PendingSendStatus::Uploading { progress_pct: None }
            }
        };
        let payload = pending.payload.clone();
        let reply_to_id = pending.reply_to.as_ref().map(|r| r.id.clone());
        self.spawn_pending_send(local_id, target, payload, reply_to_id, cx);
        cx.notify();
    }

    fn discard_pending_message(&mut self, local_id: &str, cx: &mut Context<Self>) {
        self.pending_messages.retain(|p| p.local_id != local_id);
        cx.notify();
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
        let local_id = self.next_local_message_id();
        let reply_to = self.resolve_reply_info(&target, reply_to_id.as_deref(), cx);
        let payload = PendingSendPayload::Text {
            content: content.clone(),
            is_tts,
        };
        self.pending_messages.push(PendingLocalMessage {
            local_id: local_id.clone(),
            channel_id: target.raw_id().to_string(),
            content,
            attachment_names: Vec::new(),
            reply_to,
            created_at: chrono::Utc::now().to_rfc3339(),
            status: PendingSendStatus::Sending,
            payload: payload.clone(),
        });
        self.scroll_to_bottom();
        cx.notify();
        self.spawn_pending_send(local_id, target, payload, reply_to_id, cx);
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
        let local_id = self.next_local_message_id();
        let reply_to = self.resolve_reply_info(&target, reply_to_id.as_deref(), cx);
        let payload = PendingSendPayload::VoiceNote { wav_bytes };
        self.pending_messages.push(PendingLocalMessage {
            local_id: local_id.clone(),
            channel_id: target.raw_id().to_string(),
            content: String::new(),
            attachment_names: vec![format!("Nota de voz ({})", format_duration_ms(duration_ms))],
            reply_to,
            created_at: chrono::Utc::now().to_rfc3339(),
            status: PendingSendStatus::Uploading { progress_pct: None },
            payload: payload.clone(),
        });
        self.scroll_to_bottom();
        cx.notify();
        self.spawn_pending_send(local_id, target, payload, reply_to_id, cx);
    }

    fn upload_and_send_attachment(
        &mut self,
        path: PathBuf,
        reply_to_id: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let Some(target) = self.current_target(cx) else {
            return;
        };
        let filename = path
            .file_name()
            .and_then(|n| n.to_str())
            .filter(|s| !s.is_empty())
            .unwrap_or("anexo")
            .to_string();
        let local_id = self.next_local_message_id();
        let reply_to = self.resolve_reply_info(&target, reply_to_id.as_deref(), cx);
        let payload = PendingSendPayload::Attachment { path };
        self.pending_messages.push(PendingLocalMessage {
            local_id: local_id.clone(),
            channel_id: target.raw_id().to_string(),
            content: String::new(),
            attachment_names: vec![filename],
            reply_to,
            created_at: chrono::Utc::now().to_rfc3339(),
            status: PendingSendStatus::Uploading { progress_pct: None },
            payload: payload.clone(),
        });
        self.scroll_to_bottom();
        cx.notify();
        self.spawn_pending_send(local_id, target, payload, reply_to_id, cx);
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
                ConversationTarget::DmGroup { group_id } => {
                    if already_reacted {
                        core.api()
                            .remove_dm_group_reaction(&group_id, &message_id, &emoji)
                            .await
                    } else {
                        core.api()
                            .add_dm_group_reaction(&group_id, &message_id, &emoji)
                            .await
                    }
                }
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

    fn persist_member_width(&mut self, member_w: f32, cx: &mut Context<Self>) {
        let mut next = self.bridge.read(cx).snapshot.settings.clone();
        next.member_list_width = member_w.clamp(200.0, 320.0).round() as u32;
        self.bridge.update(cx, |b, cx| {
            b.update_settings(next, cx);
        });
    }

    fn reset_search_caret_blink(&mut self, cx: &mut Context<Self>) {
        self.search_caret_visible = true;
        self._search_caret_task = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(530))
                    .await;
                let keep_going = this
                    .update(cx, |view, cx| {
                        view.search_caret_visible = !view.search_caret_visible;
                        cx.notify();
                    })
                    .is_ok();
                if !keep_going {
                    break;
                }
            }
        }));
    }

    fn execute_search(&mut self, cx: &mut Context<Self>) {
        let query = self.search_query.trim().to_string();
        self.applied_search_query = query.clone();
        self.search_autocomplete_open = false;
        self.search_page = 1;
        if query.is_empty() {
            self.search_results.clear();
            self.search_results_open = false;
            self.is_searching = false;
            cx.notify();
            return;
        }
        let Some(target) = self.current_target(cx) else {
            return;
        };
        let parsed = parse_search_query(&query);
        if !parsed.has_any_filter() {
            self.search_results.clear();
            self.search_results_open = false;
            self.is_searching = false;
            cx.notify();
            return;
        }
        self.search_results_open = true;

        let (accessible_ids, accessible_text_channels, channel_names, cached_guild_msgs) = {
            let b = self.bridge.read(cx);
            let self_id = b
                .snapshot
                .current_user
                .as_ref()
                .map(|u| u.id.as_str())
                .unwrap_or("");
            match &target {
                ConversationTarget::Channel { guild_id, .. } => {
                    let mut ids = HashSet::new();
                    let mut text_chs: Vec<(String, String)> = Vec::new();
                    let mut names = HashMap::new();
                    let mut cached: Vec<Message> = Vec::new();
                    if let Some(g) = b.snapshot.guilds.iter().find(|g| &g.id == guild_id) {
                        for c in &g.channels {
                            if c.channel_type == ChannelType::Category {
                                continue;
                            }
                            if !crate::permissions::can_view_channel(g, c, self_id) {
                                continue;
                            }
                            ids.insert(c.id.clone());
                            names.insert(c.id.clone(), c.name.clone());
                            if c.channel_type == ChannelType::Text {
                                text_chs.push((c.id.clone(), c.name.clone()));
                                if let Some(list) = b.snapshot.messages_by_channel.get(&c.id) {
                                    cached.extend(list.iter().cloned());
                                }
                            }
                        }
                    }
                    (ids, text_chs, names, cached)
                }
                _ => (HashSet::new(), Vec::new(), HashMap::new(), Vec::new()),
            }
        };

        match target {
            ConversationTarget::Channel { guild_id, .. } if parsed.free_text.len() >= 2 => {
                self.is_searching = true;
                cx.notify();

                let (core, rt) = {
                    let b = self.bridge.read(cx);
                    (Arc::clone(&b.core), b.rt.clone())
                };
                let api_query = parsed.free_text.clone();
                let task = rt.spawn(async move {
                    core.api()
                        .search_guild_messages(&guild_id, &api_query)
                        .await
                        .map_err(|e| e.to_string())
                });

                cx.spawn(async move |this, cx| {
                    let res = task.await;
                    let _ = this.update(cx, |view, cx| {
                        view.is_searching = false;
                        match res {
                            Ok(Ok(results)) => {
                                let permitted: Vec<Message> = results
                                    .into_iter()
                                    .filter(|m| m.channel_id.as_deref().is_some_and(|cid| accessible_ids.contains(cid)))
                                    .collect();
                                view.search_results =
                                    filter_messages(&permitted, &parsed, Some(&channel_names));
                            }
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
            ConversationTarget::Channel { .. } => {
                // Filter-only (e.g. `de:usuario`, `tem:imagem`, `fixado:sim`) or short-text guild search:
                // scan all accessible text channels across the entire server (excluding channels without VIEW_CHANNEL).
                let target_channel_ids: Vec<String> = accessible_text_channels
                    .into_iter()
                    .filter(|(_, ch_name)| {
                        if parsed.in_channels.is_empty() {
                            true
                        } else {
                            let lower = ch_name.to_ascii_lowercase();
                            parsed
                                .in_channels
                                .iter()
                                .any(|needle| lower.contains(needle.as_str()))
                        }
                    })
                    .map(|(id, _)| id)
                    .collect();

                self.is_searching = true;
                cx.notify();

                let (core, rt) = {
                    let b = self.bridge.read(cx);
                    (Arc::clone(&b.core), b.rt.clone())
                };

                let task = rt.spawn(async move {
                    let mut by_id: HashMap<String, Message> = HashMap::new();
                    for msg in cached_guild_msgs {
                        by_id.insert(msg.id.clone(), msg);
                    }

                    let mut join_set = tokio::task::JoinSet::new();
                    for cid in target_channel_ids {
                        let core_ref = Arc::clone(&core);
                        join_set.spawn(async move {
                            core_ref.api().get_channel_messages(&cid, 100, None).await
                        });
                    }
                    while let Some(joined) = join_set.join_next().await {
                        if let Ok(Ok(msgs)) = joined {
                            for msg in msgs {
                                by_id.entry(msg.id.clone()).or_insert(msg);
                            }
                        }
                    }

                    by_id.into_values().collect::<Vec<Message>>()
                });

                cx.spawn(async move |this, cx| {
                    let res = task.await;
                    let _ = this.update(cx, |view, cx| {
                        view.is_searching = false;
                        if let Ok(all_msgs) = res {
                            let permitted: Vec<Message> = all_msgs
                                .into_iter()
                                .filter(|m| m.channel_id.as_deref().is_some_and(|cid| accessible_ids.contains(cid)))
                                .collect();
                            view.search_results =
                                filter_messages(&permitted, &parsed, Some(&channel_names));
                        }
                        cx.notify();
                    });
                })
                .detach();
            }
            _ => {
                let msgs = self.collect_messages(&target, cx);
                self.search_results = filter_messages(&msgs, &parsed, None);
                self.is_searching = false;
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
        let call_key = target.key();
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
                        view.active_dm_call_key = Some(call_key);
                        view.status_notice = None;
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
                self.quick_react_message_id = None;
                self.composer
                    .update(cx, |c, cx| c.set_replying_to(Some(msg), Some(window), cx));
            }
            MessageAction::TextSelectionChanged => {
                if self.text_selection.borrow().selected_text().is_some() {
                    window.focus(&self.messages_focus);
                }
                cx.notify();
            }
            MessageAction::SetHoveredMessage {
                message_id,
                hovered,
            } => {
                if hovered {
                    if self.hovered_message_id.as_deref() != Some(message_id.as_str()) {
                        self.hovered_message_id = Some(message_id);
                        cx.notify();
                    }
                } else if self.hovered_message_id.as_deref() == Some(message_id.as_str()) {
                    self.hovered_message_id = None;
                    cx.notify();
                }
            }
            MessageAction::ToggleQuickReact(msg_id) => {
                if self.quick_react_message_id.as_deref() == Some(msg_id.as_str()) {
                    self.quick_react_message_id = None;
                } else {
                    self.quick_react_message_id = Some(msg_id);
                }
                cx.notify();
            }
            MessageAction::OpenReactionPicker(msg_id) => {
                self.quick_react_message_id = None;
                self.pending_reaction_message_id = Some(msg_id);
                self.picker_open = true;
                self.picker.update(cx, |p, cx| {
                    p.set_reaction_mode(true, cx);
                    p.set_tab(PickerTab::Emojis, cx);
                });
                self.composer.update(cx, |c, cx| c.set_picker_open(true, cx));
                cx.notify();
            }
            MessageAction::ToggleReaction { message_id, emoji } => {
                self.quick_react_message_id = None;
                self.toggle_reaction(message_id, emoji, cx);
            }
            MessageAction::TogglePin(msg_id) => {
                self.toggle_pin(msg_id, cx);
            }
            MessageAction::StartEdit(msg) => {
                self.quick_react_message_id = None;
                self.start_inline_edit(msg.id, msg.content, Some(window), cx);
                cx.notify();
            }
            MessageAction::SaveInlineEdit {
                message_id,
                content,
            } => {
                let trimmed = content.trim().to_string();
                if !trimmed.is_empty() {
                    self.save_message_edit(message_id, trimmed, cx);
                }
                self.editing_message = None;
                let composer_fh = self.composer.read(cx).focus_handle(cx);
                window.focus(&composer_fh);
                cx.notify();
            }
            MessageAction::CancelInlineEdit => {
                self.editing_message = None;
                let composer_fh = self.composer.read(cx).focus_handle(cx);
                window.focus(&composer_fh);
                cx.notify();
            }
            MessageAction::Delete(msg_id) => {
                if let Some(target) = self.current_target(cx) {
                    let channel_id = target.raw_id().to_string();
                    self.bridge.update(cx, |b, cx| {
                        b.open_global_confirm(
                            "Excluir Mensagem",
                            "Tem certeza que deseja excluir esta mensagem?",
                            "Excluir",
                            true,
                            ContextMenuAction::DeleteMessage {
                                channel_id,
                                message_id: msg_id,
                            },
                            cx,
                        );
                    });
                }
            }
            MessageAction::OpenProfile(user) => {
                let pos = window.mouse_position();
                self.bridge.update(cx, |b, cx| {
                    b.open_user_profile(user, Some((f32::from(pos.x), f32::from(pos.y))), cx)
                });
            }
            MessageAction::OpenLightbox(url) => {
                self.bridge.update(cx, |b, cx| {
                    b.open_modal(ActiveModal::ImageLightbox(url), cx);
                });
            }
            MessageAction::OpenEncryptedAttachment(att) => {
                if let Some(DecryptedAttachmentState::Ready(path)) =
                    get_decrypted_attachment_state(&att.url)
                {
                    if path.is_file() {
                        cx.open_with_system(&path);
                        return;
                    }
                }
                let Some(params) = parse_e2ee_attachment(&att.url) else {
                    self.status_notice = Some("Chave de anexo criptografado indisponível.".to_string());
                    cx.notify();
                    return;
                };
                set_decrypted_attachment_state(&att.url, DecryptedAttachmentState::Loading);
                cx.notify();
                let (core, rt) = {
                    let b = self.bridge.read(cx);
                    (Arc::clone(&b.core), b.rt.clone())
                };
                let att_url = att.url.clone();
                let filename = att.filename.clone();
                let task = rt.spawn(async move {
                    fetch_and_decrypt_e2ee_attachment(&core, &att_url, &filename, params).await
                });
                let att_url_err = att.url.clone();
                cx.spawn(async move |this, cx| {
                    let res = task.await;
                    let _ = this.update(cx, |view, cx| {
                        match res {
                            Ok(Ok(path)) => {
                                cx.open_with_system(&path);
                            }
                            Ok(Err(err)) => {
                                set_decrypted_attachment_state(
                                    &att_url_err,
                                    DecryptedAttachmentState::Failed(err.clone()),
                                );
                                view.status_notice =
                                    Some(format!("Erro ao decifrar anexo: {err}"));
                            }
                            Err(err) => {
                                let msg = format!("Erro interno: {err}");
                                set_decrypted_attachment_state(
                                    &att_url_err,
                                    DecryptedAttachmentState::Failed(msg.clone()),
                                );
                                view.status_notice = Some(msg);
                            }
                        }
                        cx.notify();
                    });
                })
                .detach();
            }
            MessageAction::OpenUrl(url) => {
                cx.open_url(&url);
            }
            MessageAction::CopyText(text) => {
                cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
                self.status_notice = Some("Copiado para a área de transferência".to_string());
                cx.notify();
            }
            MessageAction::ToggleSpoiler {
                message_id,
                spoiler_id,
            } => {
                let key = (message_id, spoiler_id);
                if !self.revealed_spoilers.insert(key.clone()) {
                    self.revealed_spoilers.remove(&key);
                }
                cx.notify();
            }
            MessageAction::NavigateChannel(channel_id) => {
                let found = {
                    let b = self.bridge.read(cx);
                    b.snapshot.guilds.iter().find_map(|g| {
                        g.channels
                            .iter()
                            .find(|c| c.id == channel_id)
                            .map(|c| (g.id.clone(), c.channel_type == ChannelType::Voice))
                    })
                };
                if let Some((guild_id, is_voice)) = found {
                    self.bridge.update(cx, |b, cx| {
                        if is_voice {
                            b.join_voice_channel(channel_id, cx);
                        } else {
                            b.set_active_view(
                                ActiveView::GuildChannel {
                                    guild_id,
                                    channel_id,
                                },
                                cx,
                            );
                        }
                    });
                }
            }
            MessageAction::JumpToMessage(target_id) => {
                self.jump_to_message(target_id, cx);
            }
            MessageAction::ToggleFavoriteGif {
                gif_url,
                preview_url,
                title,
            } => {
                self.bridge.update(cx, |b, cx| {
                    b.toggle_favorite_gif(gif_url, preview_url, title, cx);
                });
            }
            MessageAction::RequestE2eeKey(msg) => {
                self.bridge.update(cx, |b, cx| {
                    b.request_e2ee_key(msg, cx);
                });
            }
            MessageAction::OpenAuthorContextMenu { user, position } => {
                let target = self.current_target(cx);
                let entries = {
                    let b = self.bridge.read(cx);
                    let actor_id = b
                        .snapshot
                        .current_user
                        .as_ref()
                        .map(|u| u.id.as_str())
                        .unwrap_or("");
                    let guild_ref = match &target {
                        Some(ConversationTarget::Channel { guild_id, .. }) => {
                            b.snapshot.guilds.iter().find(|g| g.id == *guild_id)
                        }
                        _ => None,
                    };
                    build_member_context_menu(guild_ref, actor_id, &user)
                };

                self.bridge.update(cx, |b, cx| {
                    b.open_context_menu(position, entries, cx);
                });
            }
            MessageAction::OpenContextMenu { message, position } => {
                let Some(target) = self.current_target(cx) else {
                    return;
                };
                let channel_id = target.raw_id().to_string();
                let (is_own, can_manage_messages) = {
                    let b = self.bridge.read(cx);
                    let own = b
                        .snapshot
                        .current_user
                        .as_ref()
                        .is_some_and(|u| u.id == message.author_id);
                    let manage = evaluate_can_manage_messages(b, &target);
                    (own, manage)
                };
                let can_pin =
                    !matches!(target, ConversationTarget::Channel { .. }) || can_manage_messages;
                let can_delete = is_own || can_manage_messages;

                let mut entries = vec![ContextMenuEntry::Item {
                    label: "Responder".to_string(),
                    icon: Some("icons/reply.svg"),
                    destructive: false,
                    action: ContextMenuAction::ReplyMessage(message.id.clone()),
                }];
                if is_own {
                    entries.push(ContextMenuEntry::Item {
                        label: "Editar Mensagem".to_string(),
                        icon: Some("icons/pencil.svg"),
                        destructive: false,
                        action: ContextMenuAction::EditMessage(message.id.clone()),
                    });
                }
                let copy_payload = self
                    .text_selection
                    .borrow()
                    .selected_text()
                    .map(str::to_string)
                    .unwrap_or_else(|| message.content.clone());
                entries.push(ContextMenuEntry::Item {
                    label: "Copiar Texto".to_string(),
                    icon: Some("icons/copy.svg"),
                    destructive: false,
                    action: ContextMenuAction::CopyText(copy_payload),
                });
                if can_pin {
                    entries.push(ContextMenuEntry::Item {
                        label: if message.is_pinned {
                            "Desafixar".to_string()
                        } else {
                            "Fixar".to_string()
                        },
                        icon: Some("icons/pin.svg"),
                        destructive: false,
                        action: ContextMenuAction::PinMessage {
                            channel_id: channel_id.clone(),
                            message_id: message.id.clone(),
                            currently_pinned: message.is_pinned,
                        },
                    });
                }
                if can_delete {
                    entries.push(ContextMenuEntry::Item {
                        label: "Excluir Mensagem".to_string(),
                        icon: Some("icons/trash-2.svg"),
                        destructive: true,
                        action: ContextMenuAction::DeleteMessage {
                            channel_id,
                            message_id: message.id.clone(),
                        },
                    });
                }
                entries.push(ContextMenuEntry::Separator);
                entries.push(ContextMenuEntry::Item {
                    label: "Copiar ID da Mensagem".to_string(),
                    icon: Some("icons/copy.svg"),
                    destructive: false,
                    action: ContextMenuAction::CopyText(message.id),
                });

                self.bridge.update(cx, |b, cx| {
                    b.open_context_menu(position, entries, cx);
                });
            }
        }
    }

    fn resolve_header_info(&self, cx: &gpui::App) -> (ChatHeaderKind, String, Option<String>, bool) {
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
                let name = ch
                    .map(|c| c.name.clone())
                    .unwrap_or_else(|| "canal".to_string());
                let topic = ch.and_then(|c| c.topic.clone()).filter(|t| !t.trim().is_empty());
                let kind = ChatHeaderKind::Channel {
                    name: name.clone(),
                    topic: topic.clone(),
                };
                (kind, name, topic, false)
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
                (ChatHeaderKind::Dm { recipient }, title, sub, true)
            }
            ActiveView::DmGroup { group_id } => {
                let grp = b.snapshot.dm_groups.iter().find(|g| &g.id == group_id);
                let title = grp
                    .and_then(|g| g.name.clone())
                    .filter(|n| !n.trim().is_empty())
                    .unwrap_or_else(|| "Grupo DM".to_string());
                let icon_url = grp
                    .and_then(|g| g.icon_url.clone())
                    .filter(|u| !u.trim().is_empty());
                let member_count = grp.map(|g| g.members.len()).unwrap_or(0);
                let sub = grp.map(|g| {
                    let count = g.members.len();
                    format!("{count} {}", if count == 1 { "membro" } else { "membros" })
                });
                let kind = ChatHeaderKind::DmGroup {
                    name: title.clone(),
                    icon_url,
                    member_count,
                };
                (kind, title, sub, true)
            }
            _ => (ChatHeaderKind::Other, "Conversa".to_string(), None, false),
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
                .bg(rgb(crate::theme::active_palette().bg_dark))
                .flex()
                .items_center()
                .justify_center()
                .child(
                    div()
                        .text_sm()
                        .text_color(rgb(crate::theme::active_palette().text_muted))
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

        let (header_kind, header_title, header_subtitle, show_call_btn) =
            self.resolve_header_info(cx);
        let editable_dm_group_id: Option<String> = {
            let b = self.bridge.read(cx);
            let me_id = b.snapshot.current_user.as_ref().map(|u| u.id.as_str());
            match &b.active_view {
                ActiveView::DmGroup { group_id } => b
                    .snapshot
                    .dm_groups
                    .iter()
                    .find(|g| &g.id == group_id)
                    .filter(|g| !g.owner_id.is_empty() && me_id == Some(g.owner_id.as_str()))
                    .map(|g| g.id.clone()),
                _ => None,
            }
        };
        let header_kind_for_banner = header_kind.clone();
        let chat_name_for_banner = header_title.clone();
        let is_at_beginning = self.reached_beginning.contains(&target.key())
            || (!self.loading_history && messages.is_empty());
        let typing_names = self.resolve_typing_names(&target, cx);
        self.pending_prepend_anchor = None;

        if self.pending_focus_inline_edit {
            self.pending_focus_inline_edit = false;
            if let Some(ref edit) = self.editing_message {
                let fh = edit.input.read(cx).focus_handle();
                window.focus(&fh);
            }
        }
        if self.pending_focus_composer {
            self.pending_focus_composer = false;
            let composer_fh = self.composer.read(cx).focus_handle(cx);
            window.focus(&composer_fh);
        }
        if self.pending_focus_search {
            self.pending_focus_search = false;
            window.focus(&self.search_focus);
        }

        let (
            current_user_id,
            current_user_opt,
            compact_density,
            speaking_ids,
            show_member_list,
            member_width,
            voice_muted,
            voice_deafened,
            voice_camera_on,
            voice_screensharing,
            is_dm_calling,
            active_dm_call_participants,
            base_url,
            custom_emojis,
            key_request_feedback,
            can_manage_messages,
            mention_ctx,
            censor_usernames,
            favorite_gif_urls,
            autoplay_gifs,
            link_previews_snapshot,
            search_members,
            search_channels,
            search_channel_names,
        ) = {
            let b = self.bridge.read(cx);
            let active_vc = b.snapshot.active_voice_channel_id.as_deref();
            let connecting_vc = b.voice_connecting_channel_id.as_deref();
            let matches_cid = |cid: &str| -> bool {
                match &target {
                    ConversationTarget::Dm { room_id } => {
                        cid == room_id
                            || cid == format!("dm:{room_id}")
                            || cid == format!("dm-{room_id}")
                            || cid.contains(room_id.as_str())
                    }
                    ConversationTarget::DmGroup { group_id } => {
                        cid == group_id
                            || cid == format!("group:{group_id}")
                            || cid == format!("dm_group:{group_id}")
                            || cid.contains(group_id.as_str())
                    }
                    ConversationTarget::Channel { .. } => false,
                }
            };
            let call_matches_target = active_vc.is_some_and(matches_cid)
                || self.active_dm_call_key.as_deref() == Some(key.as_str());
            let is_dm_calling = !call_matches_target
                && !matches!(target, ConversationTarget::Channel { .. })
                && ((b.voice_connecting && connecting_vc.is_some_and(matches_cid))
                    || self.status_notice.as_deref() == Some("Iniciando chamada de voz..."));

            let call_participants: Option<Vec<(String, Option<String>, bool)>> =
                if call_matches_target {
                    let mut list: Vec<(String, Option<String>, bool)> = active_vc
                        .and_then(|cid| b.snapshot.voice_states_by_channel.get(cid))
                        .map(|sessions| {
                            sessions
                                .iter()
                                .map(|vs| {
                                    let uname = vs
                                        .user
                                        .display_name
                                        .as_deref()
                                        .filter(|s| !s.trim().is_empty())
                                        .unwrap_or(&vs.user.username)
                                        .to_string();
                                    let speaking =
                                        b.speaking_user_ids.iter().any(|id| id == &vs.user_id);
                                    (uname, vs.user.avatar_url.clone(), speaking)
                                })
                                .collect()
                        })
                        .unwrap_or_default();

                    if list.is_empty() {
                        if let Some(me) = b.snapshot.current_user.as_ref() {
                            let me_name = me
                                .display_name
                                .as_deref()
                                .filter(|s| !s.trim().is_empty())
                                .unwrap_or(&me.username)
                                .to_string();
                            let speaking = b.speaking_user_ids.iter().any(|id| id == &me.id);
                            list.push((me_name, me.avatar_url.clone(), speaking));
                        }
                        match &target {
                            ConversationTarget::Dm { room_id } => {
                                if let Some(room) =
                                    b.snapshot.dm_rooms.iter().find(|r| &r.id == room_id)
                                {
                                    let rec_name = room
                                        .recipient
                                        .display_name
                                        .as_deref()
                                        .filter(|s| !s.trim().is_empty())
                                        .unwrap_or(&room.recipient.username)
                                        .to_string();
                                    let speaking = b
                                        .speaking_user_ids
                                        .iter()
                                        .any(|id| id == &room.recipient.id);
                                    list.push((rec_name, room.recipient.avatar_url.clone(), speaking));
                                }
                            }
                            ConversationTarget::DmGroup { group_id } => {
                                if let Some(grp) =
                                    b.snapshot.dm_groups.iter().find(|g| &g.id == group_id)
                                {
                                    for m in &grp.members {
                                        if b.snapshot
                                            .current_user
                                            .as_ref()
                                            .is_some_and(|me| me.id == m.id)
                                        {
                                            continue;
                                        }
                                        let m_name = m
                                            .display_name
                                            .as_deref()
                                            .filter(|s| !s.trim().is_empty())
                                            .unwrap_or(&m.username)
                                            .to_string();
                                        let speaking =
                                            b.speaking_user_ids.iter().any(|id| id == &m.id);
                                        list.push((m_name, m.avatar_url.clone(), speaking));
                                    }
                                }
                            }
                            ConversationTarget::Channel { .. } => {}
                        }
                    }
                    Some(list)
                } else {
                    None
                };

            let mention_ctx = Rc::new(build_mention_context(b, &target));
            let censor_usernames = b.should_censor_usernames();
            let favorite_gif_urls: Rc<HashSet<String>> = Rc::new(
                b.favorite_gifs
                    .iter()
                    .map(|g| g.gif_url.clone())
                    .collect(),
            );
            let link_previews_snapshot = b.link_previews.clone();
            let autoplay_gifs =
                b.snapshot.settings.autoplay_gifs && !b.snapshot.settings.reduced_motion;
            let member_width = self
                .drag_member_width
                .unwrap_or(b.snapshot.settings.member_list_width as f32)
                .clamp(200.0, 320.0);

            let (search_members, search_channels) = if self.search_autocomplete_open {
                match &target {
                    ConversationTarget::Channel { guild_id, .. } => {
                        let self_id = b
                            .snapshot
                            .current_user
                            .as_ref()
                            .map(|u| u.id.as_str())
                            .unwrap_or("");
                        b.snapshot
                            .guilds
                            .iter()
                            .find(|g| &g.id == guild_id)
                            .map(|g| {
                                let visible_channels = g
                                    .channels
                                    .iter()
                                    .filter(|c| crate::permissions::can_view_channel(g, c, self_id))
                                    .cloned()
                                    .collect();
                                (g.members.clone(), visible_channels)
                            })
                            .unwrap_or_default()
                    }
                    ConversationTarget::Dm { room_id } => {
                        let mut members = Vec::new();
                        if let Some(me) = b.snapshot.current_user.as_ref() {
                            members.push(me.clone());
                        }
                        if let Some(room) = b.snapshot.dm_rooms.iter().find(|r| &r.id == room_id) {
                            members.push(room.recipient.clone());
                        }
                        (members, Vec::new())
                    }
                    ConversationTarget::DmGroup { group_id } => {
                        let members = b
                            .snapshot
                            .dm_groups
                            .iter()
                            .find(|g| &g.id == group_id)
                            .map(|g| g.members.clone())
                            .unwrap_or_default();
                        (members, Vec::new())
                    }
                }
            } else {
                (Vec::new(), Vec::new())
            };

            let search_channel_names: HashMap<String, String> = if self.search_results_open {
                match &target {
                    ConversationTarget::Channel { guild_id, .. } => b
                        .snapshot
                        .guilds
                        .iter()
                        .find(|g| &g.id == guild_id)
                        .map(|g| {
                            g.channels
                                .iter()
                                .map(|c| (c.id.clone(), c.name.clone()))
                                .collect()
                        })
                        .unwrap_or_default(),
                    _ => HashMap::new(),
                }
            } else {
                HashMap::new()
            };

            (
                b.snapshot
                    .current_user
                    .as_ref()
                    .map(|u| u.id.clone())
                    .unwrap_or_default(),
                b.snapshot.current_user.clone(),
                b.snapshot
                    .settings
                    .chat_density
                    .eq_ignore_ascii_case("compact"),
                b.speaking_user_ids.clone(),
                b.show_member_list,
                member_width,
                b.snapshot.voice_muted,
                b.snapshot.voice_deafened,
                b.voice_camera_on,
                b.snapshot.voice_screensharing,
                is_dm_calling,
                call_participants,
                b.base_url.clone(),
                Rc::new(build_custom_emoji_map(b, &target)),
                b.key_request_feedback.clone(),
                evaluate_can_manage_messages(b, &target),
                mention_ctx,
                censor_usernames,
                favorite_gif_urls,
                autoplay_gifs,
                link_previews_snapshot,
                search_members,
                search_channels,
                search_channel_names,
            )
        };
        let need_refresh_favs = !self.favorite_gifs_requested;
        if need_refresh_favs {
            self.favorite_gifs_requested = true;
        }
        let mut urls_to_fetch: Vec<String> = Vec::new();
        let mut cached_per_msg: Vec<(Option<Rc<Vec<MessageBlock>>>, Vec<String>, String, String)> =
            Vec::with_capacity(messages.len());
        if self.parsed_cache.len() > 500 {
            self.parsed_cache.clear();
        }
        for msg in &messages {
            let needs_reparse = self
                .parsed_cache
                .get(&msg.id)
                .map(|c| c.content != msg.content || c.created_at != msg.created_at)
                .unwrap_or(true);
            if needs_reparse {
                let (blocks, preview_urls) = if !msg.content.trim().is_empty() {
                    (
                        Rc::new(parse_message_blocks(&msg.content)),
                        extract_previewable_urls(&msg.content, 3),
                    )
                } else {
                    (Rc::new(Vec::new()), Vec::new())
                };
                self.parsed_cache.insert(
                    msg.id.clone(),
                    CachedMessageParse {
                        content: msg.content.clone(),
                        created_at: msg.created_at.clone(),
                        blocks,
                        preview_urls,
                        header_ts: format_relative_timestamp(&msg.created_at),
                        gutter_ts: format_timestamp(&msg.created_at),
                    },
                );
            }
            let entry = &self.parsed_cache[&msg.id];
            for u in &entry.preview_urls {
                if !link_previews_snapshot.contains_key(u)
                    && self.requested_preview_urls.insert(u.clone())
                {
                    urls_to_fetch.push(u.clone());
                }
            }
            let blocks_opt = if entry.blocks.is_empty() {
                None
            } else {
                Some(Rc::clone(&entry.blocks))
            };
            cached_per_msg.push((
                blocks_opt,
                entry.preview_urls.clone(),
                entry.header_ts.clone(),
                entry.gutter_ts.clone(),
            ));
        }
        if need_refresh_favs || !urls_to_fetch.is_empty() {
            self.bridge.update(cx, |b, cx| {
                if need_refresh_favs && b.favorite_gifs.is_empty() {
                    b.refresh_favorite_gifs(cx);
                }
                for u in urls_to_fetch {
                    b.fetch_link_preview(u, cx);
                }
            });
        }
        let show_members_btn = !matches!(target, ConversationTarget::Dm { .. });
        let reactions_enabled = true;
        let can_pin = !matches!(target, ConversationTarget::Channel { .. }) || can_manage_messages;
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

        // Capture shared read-only state for the virtualized `gpui::list` closure so ONLY
        // visible messages construct `MessageItemView`s on each frame.
        let messages_rc = Rc::new(messages);
        let cached_per_msg_rc = Rc::new(cached_per_msg);
        let voice_players_map = Rc::new(self.voice_players.clone());
        let video_players_map = Rc::new(self.video_players.clone());
        let speaking_ids_rc = Rc::new(speaking_ids);
        let revealed_spoilers_rc = Rc::new(self.revealed_spoilers.clone());
        let link_previews_rc = Rc::new(link_previews_snapshot);
        let key_request_feedback_rc = Rc::new(key_request_feedback);
        let highlighted_message_id_rc = self.highlighted_message_id.clone();
        let quick_react_message_id_rc = self.quick_react_message_id.clone();
        let hovered_message_id_rc = self.hovered_message_id.clone();
        let editing_message_rc = self
            .editing_message
            .as_ref()
            .map(|e| (e.message_id.clone(), e.input.clone()));
        let text_selection_rc = Rc::clone(&self.text_selection);
        let base_url_for_list = base_url.clone();
        let current_user_id_for_list = current_user_id.clone();
        let custom_emojis_for_list = Rc::clone(&custom_emojis);
        let mention_ctx_for_list = Rc::clone(&mention_ctx);
        let favorite_gif_urls_for_list = Rc::clone(&favorite_gif_urls);
        let on_action_for_list = Rc::clone(&on_action);

        let current_channel_id = target.raw_id();
        let pending_author_name = current_user_opt
            .as_ref()
            .and_then(|u| u.display_name.as_deref().filter(|s| !s.trim().is_empty()).or(Some(&u.username)))
            .unwrap_or("Você")
            .to_string();
        let pending_author_avatar = current_user_opt
            .as_ref()
            .and_then(|u| u.avatar_url.as_deref())
            .map(|u| resolve_media_url(&base_url, u));
        let pending_elements: Vec<gpui::AnyElement> = self
            .pending_messages
            .iter()
            .filter(|p| p.channel_id == current_channel_id)
            .map(|p| {
                let is_failed = matches!(p.status, PendingSendStatus::Failed(_));
                let local_id_retry = p.local_id.clone();
                let local_id_discard = p.local_id.clone();
                let ts = format_timestamp(&p.created_at);

                let mut body = div().flex_1().min_w_0().flex().flex_col().gap(px(4.0));
                if !compact_density {
                    body = body.child(
                        div()
                            .flex()
                            .items_baseline()
                            .gap(px(6.0))
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(crate::theme::active_palette().text_primary))
                                    .child(pending_author_name.clone()),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(crate::theme::active_palette().text_muted))
                                    .child(ts.clone()),
                            ),
                    );
                }

                if !p.content.trim().is_empty() {
                    body = body.child(
                        div()
                            .text_sm()
                            .text_color(rgb(crate::theme::active_palette().text_primary))
                            .child(p.content.clone()),
                    );
                }

                if !p.attachment_names.is_empty() {
                    let status_label = match &p.status {
                        PendingSendStatus::Uploading {
                            progress_pct: Some(pct),
                        } => format!("Enviando ({pct}%)..."),
                        PendingSendStatus::Uploading { progress_pct: None } => {
                            "Enviando anexo...".to_string()
                        }
                        PendingSendStatus::Sending => "Enviando...".to_string(),
                        PendingSendStatus::Failed(_) => "Falha no envio".to_string(),
                    };
                    body = body.child(
                        div()
                            .px(px(10.0))
                            .py(px(6.0))
                            .rounded(px(6.0))
                            .bg(rgb(crate::theme::active_palette().bg_elevated))
                            .border_1()
                            .border_color(rgba(crate::theme::active_palette().border_subtle))
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .text_xs()
                            .child(svg_icon("icons/paperclip.svg", 13.0, rgb(crate::theme::active_palette().text_muted)))
                            .child(
                                div()
                                    .text_color(rgb(crate::theme::active_palette().text_primary))
                                    .font_weight(FontWeight::MEDIUM)
                                    .child(p.attachment_names.join(", ")),
                            )
                            .child(div().text_color(rgb(crate::theme::active_palette().text_muted)).child(status_label)),
                    );
                }

                if let PendingSendStatus::Failed(ref err) = p.status {
                    body = body.child(
                        div()
                            .mt(px(2.0))
                            .px(px(10.0))
                            .py(px(6.0))
                            .rounded(px(6.0))
                            .bg(rgba(0xda373c1a))
                            .border_1()
                            .border_color(rgba(0xda373c44))
                            .flex()
                            .items_center()
                            .flex_wrap()
                            .gap(px(8.0))
                            .text_xs()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_color(rgb(DND_RED))
                                    .child(format!("Falha ao enviar: {err}")),
                            )
                            .child(
                                div()
                                    .id(SharedString::from(format!(
                                        "pending-retry-{}",
                                        p.local_id
                                    )))
                                    .px(px(8.0))
                                    .py(px(3.0))
                                    .rounded(px(4.0))
                                    .bg(rgb(crate::theme::active_palette().brand))
                                    .hover(|s| s.bg(rgb(crate::theme::active_palette().brand_hover)))
                                    .text_color(rgb(0xffffff))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.retry_pending_message(local_id_retry.clone(), cx);
                                    }))
                                    .child("Tentar novamente"),
                            )
                            .child(
                                div()
                                    .id(SharedString::from(format!(
                                        "pending-discard-{}",
                                        p.local_id
                                    )))
                                    .px(px(8.0))
                                    .py(px(3.0))
                                    .rounded(px(4.0))
                                    .bg(rgba(0xda373c2e))
                                    .hover(|s| s.bg(rgba(0xda373c4d)))
                                    .text_color(rgb(DND_RED))
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.discard_pending_message(&local_id_discard, cx);
                                    }))
                                    .child("Excluir"),
                            ),
                    );
                }

                let mut row = div()
                    .id(SharedString::from(format!("pending-msg-{}", p.local_id)))
                    .w_full()
                    .px(px(16.0))
                    .py(px(if compact_density { 2.0 } else { 6.0 }))
                    .when(!is_failed, |el| el.opacity(0.65))
                    .when(is_failed, |el| {
                        el.border_l_2()
                            .border_color(rgb(DND_RED))
                            .bg(rgba(0xda373c14))
                    });

                if compact_density {
                    row = row.child(
                        div()
                            .w_full()
                            .flex()
                            .items_baseline()
                            .gap(px(6.0))
                            .child(
                                div()
                                    .font_family("monospace")
                                    .text_size(px(11.0))
                                    .text_color(rgb(crate::theme::active_palette().text_muted))
                                    .child(format!("[{ts}]")),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(crate::theme::active_palette().text_primary))
                                    .child(format!("{pending_author_name}:")),
                            )
                            .child(body),
                    );
                } else {
                    row = row.child(
                        div()
                            .w_full()
                            .flex()
                            .items_start()
                            .gap(px(12.0))
                            .child(div().w(px(40.0)).flex_shrink_0().child(avatar_circle(
                                &pending_author_name,
                                pending_author_avatar.as_deref(),
                                38.0,
                                false,
                                None,
                            )))
                            .child(body),
                    );
                }

                gpui::IntoElement::into_any_element(row)
            })
            .collect();

        let _has_messages = !messages_rc.is_empty();
        let palette = crate::theme::active_palette();
        let is_guild_view = matches!(target, ConversationTarget::Channel { .. });
        let is_dm_group_view = matches!(target, ConversationTarget::DmGroup { .. });
        let show_right_member_sidebar =
            !self.search_results_open && (is_guild_view || is_dm_group_view) && show_member_list;
        let autocomplete_suggestions = if self.search_autocomplete_open {
            compute_search_suggestions(
                &self.search_query,
                &search_members,
                &search_channels,
                is_guild_view,
            )
        } else {
            Vec::new()
        };

        let brand = palette.brand;
        let mut chat_column = div()
            .relative()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .drag_over::<gpui::ExternalPaths>(move |style, _, _, _| {
                style
                    .border_2()
                    .border_color(rgba((brand << 8) | 0xcc))
                    .bg(rgba((brand << 8) | 0x18))
            })
            .on_drop(cx.listener(|this, paths: &gpui::ExternalPaths, window, cx| {
                this.composer.update(cx, |composer, cx| {
                    composer.add_external_paths(paths.paths(), cx);
                    composer.focus(window);
                });
            }))
            // Compact DM / Group calling banner ("Chamando...")
            .when(is_dm_calling, |el| {
                el.child(
                    div()
                        .w_full()
                        .px(px(16.0))
                        .py(px(10.0))
                        .bg(rgb(crate::theme::active_palette().bg_darkest))
                        .border_b_1()
                        .border_color(rgba(crate::theme::active_palette().border_subtle))
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(12.0))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(10.0))
                                .child(
                                    div()
                                        .w(px(8.0))
                                        .h(px(8.0))
                                        .rounded_full()
                                        .bg(rgb(crate::theme::active_palette().brand)),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(crate::theme::active_palette().text_primary))
                                        .child("Chamando..."),
                                ),
                        )
                        .child(
                            icon_circle_button(
                                "dm-calling-cancel",
                                "icons/phone-off.svg",
                                false,
                                true,
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.active_dm_call_key = None;
                                this.status_notice = None;
                                this.bridge.update(cx, |b, cx| b.leave_voice(cx));
                            })),
                        ),
                )
            })
            // Compact DM / Group active call banner
            .when_some(active_dm_call_participants, |el, participants| {
                el.child(
                    div()
                        .w_full()
                        .px(px(16.0))
                        .py(px(10.0))
                        .bg(rgb(crate::theme::active_palette().bg_darkest))
                        .border_b_1()
                        .border_color(rgba(crate::theme::active_palette().border_subtle))
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(12.0))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(10.0))
                                .child(
                                    div()
                                        .w(px(8.0))
                                        .h(px(8.0))
                                        .rounded_full()
                                        .bg(rgb(SPEAKING_GREEN)),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(SPEAKING_GREEN))
                                        .child("Chamada de voz ativa"),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(6.0))
                                        .children(participants.into_iter().take(6).map(
                                            |(name, av_url, speaking)| {
                                                avatar_circle(
                                                    &name,
                                                    av_url.as_deref(),
                                                    28.0,
                                                    speaking,
                                                    None,
                                                )
                                            },
                                        )),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(8.0))
                                .child(
                                    icon_circle_button(
                                        "dm-call-mute",
                                        if voice_muted {
                                            "icons/mic-off.svg"
                                        } else {
                                            "icons/mic.svg"
                                        },
                                        false,
                                        voice_muted,
                                    )
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.bridge.update(cx, |b, cx| b.toggle_mute(cx));
                                    })),
                                )
                                .child(
                                    icon_circle_button(
                                        "dm-call-deafen",
                                        if voice_deafened {
                                            "icons/headphone-off.svg"
                                        } else {
                                            "icons/headphones.svg"
                                        },
                                        false,
                                        voice_deafened,
                                    )
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.bridge.update(cx, |b, cx| b.toggle_deafen(cx));
                                    })),
                                )
                                .child({
                                    let has_camera = self.bridge.read(cx).has_camera;
                                    let can_cam = has_camera || voice_camera_on;
                                    icon_circle_button(
                                        "dm-call-camera",
                                        if voice_camera_on {
                                            "icons/video.svg"
                                        } else {
                                            "icons/video-off.svg"
                                        },
                                        voice_camera_on,
                                        false,
                                    )
                                    .when(voice_camera_on, |d| d.bg(rgb(SPEAKING_GREEN)))
                                    .when(!can_cam, |d| d.opacity(0.45).cursor_not_allowed())
                                    .when(can_cam, |d| {
                                        d.on_click(cx.listener(move |this, _, _, cx| {
                                            this.bridge.update(cx, |b, cx| {
                                                b.toggle_camera(!voice_camera_on, cx);
                                            });
                                        }))
                                    })
                                })
                                .child(
                                    icon_circle_button(
                                        "dm-call-screen",
                                        "icons/monitor.svg",
                                        voice_screensharing,
                                        false,
                                    )
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.bridge.update(cx, |b, cx| {
                                            if voice_screensharing {
                                                b.stop_screen_share(cx);
                                            } else {
                                                b.open_modal(ActiveModal::ScreenShare, cx);
                                            }
                                        });
                                    })),
                                )
                                .child(
                                    icon_circle_button(
                                        "dm-call-stage",
                                        "icons/maximize-2.svg",
                                        false,
                                        false,
                                    )
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.bridge.update(cx, |b, cx| {
                                            b.set_active_view(ActiveView::VoiceStage, cx);
                                        });
                                    })),
                                )
                                .child(
                                    icon_circle_button(
                                        "dm-call-disconnect",
                                        "icons/phone-off.svg",
                                        false,
                                        true,
                                    )
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.active_dm_call_key = None;
                                        this.bridge.update(cx, |b, cx| b.leave_voice(cx));
                                    })),
                                ),
                        ),
                )
            })
            // 2. Collapsible PinnedMessagesBanner
            .when(self.show_pinned, |el| {
                let count = pinned_messages.len();
                el.child(
                    div()
                        .w_full()
                        .max_h(px(220.0))
                        .bg(rgb(crate::theme::active_palette().bg_darker))
                        .border_b_1()
                        .border_color(rgba(crate::theme::active_palette().border_subtle))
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
                                        .flex()
                                        .items_center()
                                        .gap(px(6.0))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(crate::theme::active_palette().text_primary))
                                        .child(svg_icon("icons/pin.svg", 13.0, rgb(IDLE_YELLOW)))
                                        .child(format!("{count} mensagens fixadas")),
                                )
                                .child(
                                    div()
                                        .id("pins-close-btn")
                                        .text_color(rgb(crate::theme::active_palette().brand))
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
                                    .text_color(rgb(crate::theme::active_palette().text_muted))
                                    .child("Carregando mensagens fixadas..."),
                            )
                        })
                        .when(!self.loading_pins && pinned_messages.is_empty(), |p| {
                            p.child(
                                div()
                                    .px(px(16.0))
                                    .pb(px(10.0))
                                    .text_xs()
                                    .text_color(rgb(crate::theme::active_palette().text_muted))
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
                                                .bg(rgb(crate::theme::active_palette().bg_elevated))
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
                                                                .text_color(rgb(crate::theme::active_palette().text_primary))
                                                                .child(format!(
                                                                    "{author}  •  {}",
                                                                    format_timestamp(&pm.created_at)
                                                                )),
                                                        )
                                                        .child(
                                                            div()
                                                                .text_color(rgb(crate::theme::active_palette().text_secondary))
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
                                                        .hover(|s| s.bg(rgb(crate::theme::active_palette().bg_hover)))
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
            });

        chat_column = chat_column
            // Optional status / slash command notice banner
            .when_some(self.status_notice.clone(), |el, notice| {
                el.child(
                    div()
                        .px(px(16.0))
                        .py(px(6.0))
                        .bg(rgb(crate::theme::active_palette().bg_darker))
                        .border_b_1()
                        .border_color(rgba(crate::theme::active_palette().border_subtle))
                        .flex()
                        .items_center()
                        .justify_between()
                        .text_xs()
                        .child(div().text_color(rgb(crate::theme::active_palette().text_secondary)).child(notice))
                        .child(
                            svg_icon_button("notice-dismiss", "icons/x.svg", false, false)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.status_notice = None;
                                    cx.notify();
                                })),
                        ),
                )
            })
                    // 4. Virtualized Scrollable Message List
            .child({
                self.sync_list_state(&key, &messages_rc, pending_elements.len());
                let loading_more_flag = self.loading_more;
                let loading_history_flag = self.loading_history;
                let pending_slots: Rc<RefCell<Vec<Option<gpui::AnyElement>>>> = Rc::new(
                    RefCell::new(pending_elements.into_iter().map(Some).collect()),
                );
                let msg_count = messages_rc.len();
                let list_state_clone = self.list_state.clone();

                let list_el = gpui::list(list_state_clone, move |ix, _window, _cx| {
                    if ix == 0 {
                        if loading_more_flag {
                            return div()
                                .px(px(16.0))
                                .py(px(10.0))
                                .flex()
                                .justify_center()
                                .text_xs()
                                .text_color(rgb(crate::theme::active_palette().text_muted))
                                .child("Carregando mensagens anteriores...")
                                .into_any_element();
                        }
                        if loading_history_flag
                            && msg_count == 0
                            && pending_slots.borrow().is_empty()
                        {
                            return div()
                                .py(px(32.0))
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_xs()
                                .text_color(rgb(crate::theme::active_palette().text_muted))
                                .child("Carregando mensagens...")
                                .into_any_element();
                        }
                        if is_at_beginning && !loading_history_flag {
                            let palette = crate::theme::active_palette();
                            let banner = div()
                                .w_full()
                                .px(px(16.0))
                                .pt(px(16.0))
                                .pb(px(12.0))
                                .mb(px(8.0))
                                .flex()
                                .flex_col()
                                .gap(px(6.0));

                            let banner = match &header_kind_for_banner {
                                ChatHeaderKind::Channel { name, topic } => {
                                    let subtitle = topic
                                        .clone()
                                        .unwrap_or_else(|| format!("Esse é o começo do canal #{name}."));
                                    banner
                                        .child(
                                            div()
                                                .size(px(48.0))
                                                .rounded_full()
                                                .bg(rgb(palette.bg_elevated))
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .child(svg_icon(
                                                    "icons/hash.svg",
                                                    24.0,
                                                    rgb(palette.text_primary),
                                                )),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(20.0))
                                                .font_weight(FontWeight::BOLD)
                                                .text_color(rgb(palette.text_primary))
                                                .child(format!("Bem-vindo a #{name}!")),
                                        )
                                        .child(
                                            div()
                                                .text_sm()
                                                .text_color(rgb(palette.text_muted))
                                                .child(subtitle),
                                        )
                                }
                                ChatHeaderKind::Dm { recipient } => {
                                    let (display_name, username, avatar_url, status) =
                                        if let Some(user) = recipient {
                                            let dn = user
                                                .display_name
                                                .as_deref()
                                                .filter(|s| !s.trim().is_empty())
                                                .unwrap_or(&user.username)
                                                .to_string();
                                            let av = user
                                                .avatar_url
                                                .as_deref()
                                                .map(|u| resolve_media_url(&base_url_for_list, u));
                                            (dn, Some(user.username.clone()), av, Some(user.status))
                                        } else {
                                            (chat_name_for_banner.clone(), None, None, None)
                                        };
                                    let avatar_el = if recipient.is_some() {
                                        avatar_circle(
                                            &display_name,
                                            avatar_url.as_deref(),
                                            48.0,
                                            false,
                                            status,
                                        )
                                        .into_any_element()
                                    } else {
                                        div()
                                            .size(px(48.0))
                                            .rounded_full()
                                            .bg(rgb(palette.bg_elevated))
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .child(svg_icon(
                                                "icons/message-square.svg",
                                                24.0,
                                                rgb(palette.text_primary),
                                            ))
                                            .into_any_element()
                                    };
                                    let subtitle = format!(
                                        "Esse é o começo do seu histórico de mensagens diretas com {display_name}."
                                    );
                                    banner
                                        .child(avatar_el)
                                        .child(
                                            div()
                                                .flex()
                                                .flex_col()
                                                .gap(px(2.0))
                                                .child(
                                                    div()
                                                        .text_size(px(20.0))
                                                        .font_weight(FontWeight::BOLD)
                                                        .text_color(rgb(palette.text_primary))
                                                        .child(display_name),
                                                )
                                                .when_some(username, |el, uname| {
                                                    el.child(
                                                        div()
                                                            .text_sm()
                                                            .text_color(rgb(palette.text_muted))
                                                            .child(format!("@{uname}")),
                                                    )
                                                }),
                                        )
                                        .child(
                                            div()
                                                .text_sm()
                                                .text_color(rgb(palette.text_muted))
                                                .child(subtitle),
                                        )
                                }
                                ChatHeaderKind::DmGroup {
                                    name,
                                    icon_url,
                                    member_count,
                                } => {
                                    let resolved_icon = icon_url
                                        .as_deref()
                                        .map(|u| resolve_media_url(&base_url_for_list, u));
                                    let members_label = format!(
                                        "{member_count} {}",
                                        if *member_count == 1 {
                                            "membro"
                                        } else {
                                            "membros"
                                        }
                                    );
                                    banner
                                        .child(avatar_circle(
                                            name,
                                            resolved_icon.as_deref(),
                                            48.0,
                                            false,
                                            None,
                                        ))
                                        .child(
                                            div()
                                                .text_size(px(20.0))
                                                .font_weight(FontWeight::BOLD)
                                                .text_color(rgb(palette.text_primary))
                                                .child(name.clone()),
                                        )
                                        .child(
                                            div()
                                                .text_sm()
                                                .text_color(rgb(palette.text_muted))
                                                .child(format!(
                                                    "Esse é o começo do grupo {name}. • {members_label}"
                                                )),
                                        )
                                }
                                ChatHeaderKind::Other => banner
                                    .child(
                                        div()
                                            .size(px(48.0))
                                            .rounded_full()
                                            .bg(rgb(palette.bg_elevated))
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .child(svg_icon(
                                                "icons/message-square.svg",
                                                34.0,
                                                rgb(palette.text_primary),
                                            )),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(28.0))
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(rgb(palette.text_primary))
                                            .child(chat_name_for_banner.clone()),
                                    )
                                    .child(
                                        div()
                                            .text_sm()
                                            .text_color(rgb(palette.text_muted))
                                            .child("Esse é o começo desta conversa."),
                                    ),
                            };

                            return banner.into_any_element();
                        }
                        return div().h(px(12.0)).into_any_element();
                    }

                    let msg_idx = ix - 1;
                    if msg_idx < msg_count {
                        let msg = &messages_rc[msg_idx];
                        let (cached_blocks, preview_urls, cached_header_ts, cached_gutter_ts) =
                            &cached_per_msg_rc[msg_idx];
                        let grouped = msg_idx > 0 && {
                            let prev = &messages_rc[msg_idx - 1];
                            !prev.author_id.is_empty()
                                && prev.author_id == msg.author_id
                                && msg.reply_to.is_none()
                                && super::time::is_within_grouping_window(
                                    &prev.created_at,
                                    &msg.created_at,
                                    300,
                                )
                        };

                        let voice_players: Vec<(String, Entity<VoiceNotePlayerView>)> = msg
                            .attachments
                            .iter()
                            .filter_map(|att| {
                                voice_players_map
                                    .get(&att.url)
                                    .map(|e| (att.url.clone(), e.clone()))
                            })
                            .collect();

                        let mut video_players: Vec<(String, Entity<VideoPlayerView>)> = Vec::new();
                        for att in &msg.attachments {
                            if MessageItemView::is_video_attachment(att) {
                                let vkey = if parse_e2ee_attachment(&att.url).is_some() {
                                    att.url.clone()
                                } else {
                                    resolve_media_url(&base_url_for_list, &att.url)
                                };
                                if let Some(e) = video_players_map.get(&vkey) {
                                    video_players.push((vkey, e.clone()));
                                }
                            }
                        }
                        if let Some(ref blocks) = cached_blocks {
                            for block in blocks.iter() {
                                if let MessageBlock::Paragraph(segments) = block {
                                    for seg in segments {
                                        if let InlineSegment::InlineAttachmentUrl(raw_url) = seg {
                                            if classify_gif_or_video_url(raw_url)
                                                == Some(MediaUrlKind::DirectVideo)
                                            {
                                                let resolved =
                                                    resolve_media_url(&base_url_for_list, raw_url);
                                                if let Some(e) = video_players_map.get(&resolved) {
                                                    if !video_players
                                                        .iter()
                                                        .any(|(k, _)| k == &resolved)
                                                    {
                                                        video_players.push((resolved, e.clone()));
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }

                        let is_speaking = speaking_ids_rc.iter().any(|id| id == &msg.author_id);
                        let is_own = !current_user_id_for_list.is_empty()
                            && msg.author_id == current_user_id_for_list;
                        let can_delete = is_own || can_manage_messages;
                        let author_role_color = mention_ctx_for_list
                            .users_by_key
                            .get(&msg.author_id.to_ascii_lowercase())
                            .and_then(|u| u.role_color);
                        let reply_author_role_color = msg.reply_to.as_ref().and_then(|r| {
                            mention_ctx_for_list
                                .users_by_key
                                .get(&r.author.id.to_ascii_lowercase())
                                .and_then(|u| u.role_color)
                        });
                        let is_highlighted =
                            highlighted_message_id_rc.as_deref() == Some(msg.id.as_str());
                        let revealed_spoilers: HashSet<usize> = revealed_spoilers_rc
                            .iter()
                            .filter(|(mid, _)| mid == &msg.id)
                            .map(|(_, sid)| *sid)
                            .collect();
                        let link_previews: Vec<LinkPreview> = preview_urls
                            .iter()
                            .filter_map(|u| link_previews_rc.get(u).and_then(|opt| opt.clone()))
                            .collect();
                        let inline_edit = editing_message_rc
                            .as_ref()
                            .filter(|(eid, _)| eid == &msg.id)
                            .map(|(_, input)| InlineEditProps {
                                input: input.clone(),
                            });
                        let show_quick_react =
                            quick_react_message_id_rc.as_deref() == Some(msg.id.as_str());
                        let is_hovered =
                            hovered_message_id_rc.as_deref() == Some(msg.id.as_str());

                        let item = MessageItemView {
                            message: msg.clone(),
                            current_user_id: current_user_id_for_list.clone(),
                            base_url: base_url_for_list.clone(),
                            custom_emojis: Rc::clone(&custom_emojis_for_list),
                            mention_ctx: Rc::clone(&mention_ctx_for_list),
                            author_role_color,
                            reply_author_role_color,
                            censor_usernames,
                            is_highlighted,
                            revealed_spoilers,
                            link_previews,
                            favorite_gif_urls: Rc::clone(&favorite_gif_urls_for_list),
                            autoplay_gifs,
                            key_request_feedback: key_request_feedback_rc.get(&msg.id).cloned(),
                            can_pin,
                            can_delete,
                            is_speaking,
                            grouped_with_prev: grouped,
                            compact_density,
                            reactions_enabled,
                            show_quick_react,
                            is_hovered,
                            cached_blocks: cached_blocks.clone(),
                            cached_header_ts: Some(cached_header_ts.clone()),
                            cached_gutter_ts: Some(cached_gutter_ts.clone()),
                            inline_edit,
                            voice_players,
                            video_players,
                            text_selection: Rc::clone(&text_selection_rc),
                            on_action: Rc::clone(&on_action_for_list),
                        };
                        return item.into_any_element();
                    }

                    let pending_idx = msg_idx - msg_count;
                    pending_slots
                        .borrow_mut()
                        .get_mut(pending_idx)
                        .and_then(|slot| slot.take())
                        .unwrap_or_else(|| div().into_any_element())
                })
                .size_full();

                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .id("conversation-messages-scroll")
                            .track_focus(&self.messages_focus)
                            .flex_1()
                            .min_h_0()
                            .size_full()
                            .on_scroll_wheel(cx.listener(|this, ev, window, cx| {
                                SmoothScroller::handle_list_wheel(
                                    this,
                                    ev,
                                    window,
                                    cx,
                                    |s| &mut s.smooth_scroll,
                                    |s| &s.list_state,
                                    Some(Self::maybe_load_more_at_top),
                                );
                            }))
                            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, _, cx| {
                                let is_copy = (ev.keystroke.modifiers.control
                                    || ev.keystroke.modifiers.platform)
                                    && ev.keystroke.key.eq_ignore_ascii_case("c");
                                if is_copy {
                                    if let Some(sel) =
                                        this.text_selection.borrow().selected_text().map(str::to_string)
                                    {
                                        cx.write_to_clipboard(gpui::ClipboardItem::new_string(sel));
                                        cx.stop_propagation();
                                    }
                                } else if ev.keystroke.key == "escape"
                                    && this.text_selection.borrow_mut().clear()
                                {
                                    cx.notify();
                                }
                            }))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, _, cx| {
                                    let mut dirty = this.quick_react_message_id.take().is_some();
                                    if this.text_selection.borrow_mut().clear() {
                                        dirty = true;
                                    }
                                    if dirty {
                                        cx.notify();
                                    }
                                }),
                            )
                            .on_mouse_up(
                                MouseButton::Left,
                                cx.listener(|this, _, _, _| {
                                    this.text_selection.borrow_mut().dragging = false;
                                }),
                            )
                            .child(list_el),
                    )
                    .when_some(
                        {
                            let max_y = f32::from(self.list_state.max_offset_for_scrollbar().height);
                            let view_h = f32::from(self.list_state.viewport_bounds().size.height);
                            if max_y <= 1.0 || view_h <= 1.0 {
                                None
                            } else {
                                let pad = 4.0_f32;
                                let track_h = (view_h - pad * 2.0).max(1.0);
                                let content_h = view_h + max_y;
                                let thumb_h = ((view_h / content_h) * track_h).clamp(28.0, track_h);
                                let scroll_y = (-f32::from(
                                    self.list_state.scroll_px_offset_for_scrollbar().y,
                                ))
                                .clamp(0.0, max_y);
                                let thumb_y = pad + (scroll_y / max_y) * (track_h - thumb_h);
                                let origin_y =
                                    f32::from(self.list_state.viewport_bounds().origin.y);
                                let is_active =
                                    self.scrollbar_drag.is_some() || self.scrollbar_hovered;
                                Some(
                                    div()
                                        .id("conversation-scrollbar-track")
                                        .absolute()
                                        .top_0()
                                        .bottom_0()
                                        .right_0()
                                        .w(px(12.0))
                                        .cursor_pointer()
                                        .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                                            this.scrollbar_hovered = *hovered;
                                            cx.notify();
                                        }))
                                        .on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                                                cx.stop_propagation();
                                                this.smooth_scroll.cancel();
                                                this.list_state.scrollbar_drag_started();
                                                let mouse_y = f32::from(ev.position.y);
                                                let rel_y = mouse_y - origin_y;
                                                let start_scroll = if rel_y >= thumb_y
                                                    && rel_y <= thumb_y + thumb_h
                                                {
                                                    scroll_y
                                                } else {
                                                    let travel = (track_h - thumb_h).max(1.0);
                                                    let ratio = ((rel_y - pad - thumb_h / 2.0)
                                                        / travel)
                                                        .clamp(0.0, 1.0);
                                                    let target_y = ratio * max_y;
                                                    this.list_state.set_offset_from_scrollbar(
                                                        gpui::point(px(0.0), px(-target_y)),
                                                    );
                                                    this.maybe_load_more_at_top(cx);
                                                    target_y
                                                };
                                                this.scrollbar_drag = Some((mouse_y, start_scroll));
                                                cx.notify();
                                            }),
                                        )
                                        .child(
                                            div()
                                                .absolute()
                                                .top(px(thumb_y))
                                                .right(px(2.0))
                                                .w(px(if is_active { 7.0 } else { 5.0 }))
                                                .h(px(thumb_h))
                                                .rounded_full()
                                                .bg(rgba(if is_active {
                                                    0xffffff66
                                                } else {
                                                    0xffffff38
                                                })),
                                        ),
                                )
                            }
                        },
                        |el, sb| el.child(sb),
                    )
            })
            // 5. TypingIndicator
            .child(render_typing_indicator(&typing_names))
            // 6. Floating EmojiGifPickerView popover + click-outside backdrop
            .when(self.picker_open, |el| {
                el.child(
                    div()
                        .id("picker-backdrop")
                        .absolute()
                        .inset_0()
                        .occlude()
                        .bg(rgba(0x00000000))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, _, cx| {
                                cx.stop_propagation();
                                this.picker_open = false;
                                this.pending_reaction_message_id = None;
                                this.composer
                                    .update(cx, |c, cx| c.set_picker_open(false, cx));
                                cx.notify();
                            }),
                        )
                        .on_mouse_down(
                            MouseButton::Right,
                            cx.listener(|this, _, _, cx| {
                                cx.stop_propagation();
                                this.picker_open = false;
                                this.pending_reaction_message_id = None;
                                this.composer
                                    .update(cx, |c, cx| c.set_picker_open(false, cx));
                                cx.notify();
                            }),
                        ),
                )
                .child(
                    div()
                        .id("picker-popover")
                        .absolute()
                        .bottom(px(74.0))
                        .right(px(20.0))
                        .occlude()
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                        .child(self.picker.clone()),
                )
            })
            // 7. MessageInput
            .child(self.composer.clone());

        let key_suggestions = autocomplete_suggestions.clone();
        let active_autocomplete_idx = if autocomplete_suggestions.is_empty() {
            0
        } else {
            self.search_autocomplete_idx
                .min(autocomplete_suggestions.len() - 1)
        };
        let autocomplete_navigated = self.search_autocomplete_navigated;
        let show_caret = search_focused && self.search_caret_visible;

        let search_bar = div()
            .relative()
            .child(
                div()
                    .id("chat-header-search-input")
                    .track_focus(&self.search_focus)
                    .w(px(220.0))
                    .h(px(28.0))
                    .px(px(8.0))
                    .rounded(px(6.0))
                    .bg(rgb(palette.bg_darkest))
                    .border_1()
                    .border_color(if search_focused {
                        rgb(palette.brand)
                    } else {
                        rgba(palette.border_subtle)
                    })
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .cursor_text()
                    .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                        if this._search_caret_task.take().is_some() {
                            this.search_caret_visible = false;
                            cx.notify();
                        }
                    }))
                    .on_click(cx.listener(|this, _, window, cx| {
                        window.focus(&this.search_focus);
                        this.search_autocomplete_open = true;
                        this.search_autocomplete_idx = 0;
                        this.search_autocomplete_navigated = false;
                        this.reset_search_caret_blink(cx);
                        cx.notify();
                    }))
                    .on_key_down(cx.listener(move |this, ev: &KeyDownEvent, _, cx| {
                        if ev.keystroke.key == "escape" {
                            if this.search_autocomplete_open {
                                this.search_autocomplete_open = false;
                                this.search_autocomplete_navigated = false;
                            } else {
                                this.search_query.clear();
                                this.applied_search_query.clear();
                                this.search_results.clear();
                                this.search_results_open = false;
                                this.is_searching = false;
                                this._search_caret_task = None;
                            }
                            cx.notify();
                            return;
                        }
                        if this.search_autocomplete_open && !key_suggestions.is_empty() {
                            if ev.keystroke.key == "down" {
                                cx.stop_propagation();
                                if !this.search_autocomplete_navigated {
                                    this.search_autocomplete_idx = 0;
                                    this.search_autocomplete_navigated = true;
                                } else {
                                    this.search_autocomplete_idx =
                                        (this.search_autocomplete_idx + 1) % key_suggestions.len();
                                }
                                this.reset_search_caret_blink(cx);
                                cx.notify();
                                return;
                            }
                            if ev.keystroke.key == "up" {
                                cx.stop_propagation();
                                if !this.search_autocomplete_navigated {
                                    this.search_autocomplete_idx = key_suggestions.len() - 1;
                                    this.search_autocomplete_navigated = true;
                                } else if this.search_autocomplete_idx == 0 {
                                    this.search_autocomplete_idx = key_suggestions.len() - 1;
                                } else {
                                    this.search_autocomplete_idx -= 1;
                                }
                                this.reset_search_caret_blink(cx);
                                cx.notify();
                                return;
                            }
                            if ev.keystroke.key == "tab"
                                || (ev.keystroke.key == "enter"
                                    && this.search_autocomplete_navigated)
                            {
                                cx.stop_propagation();
                                let idx = this
                                    .search_autocomplete_idx
                                    .min(key_suggestions.len() - 1);
                                let next_query = apply_search_suggestion(
                                    &this.search_query,
                                    &key_suggestions[idx],
                                );
                                this.search_autocomplete_open = next_query.ends_with(':');
                                this.search_query = next_query;
                                this.search_autocomplete_idx = 0;
                                this.search_autocomplete_navigated = false;
                                this.reset_search_caret_blink(cx);
                                cx.notify();
                                return;
                            }
                        }
                        let clip = cx.read_from_clipboard().and_then(|item| item.text());
                        if handle_text_input_key_with_clipboard(
                            &mut this.search_query,
                            ev,
                            200,
                            clip.as_deref(),
                        ) {
                            this.search_autocomplete_navigated = false;
                            this.execute_search(cx);
                        } else {
                            this.search_autocomplete_open = true;
                            this.search_autocomplete_idx = 0;
                            this.search_autocomplete_navigated = false;
                            this.reset_search_caret_blink(cx);
                            cx.notify();
                        }
                    }))
                    .child(svg_icon(
                        "icons/search.svg",
                        13.0,
                        rgb(palette.text_muted),
                    ))
                    .child(if self.search_query.is_empty() {
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .flex()
                            .items_center()
                            .when(show_caret, |d| {
                                d.child(
                                    div()
                                        .w(px(1.5))
                                        .h(px(14.0))
                                        .mr(px(1.0))
                                        .flex_shrink_0()
                                        .bg(rgb(palette.text_primary)),
                                )
                            })
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_xs()
                                    .text_color(rgb(palette.text_muted))
                                    .child("Buscar..."),
                            )
                    } else {
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .flex()
                            .items_center()
                            .child(
                                div()
                                    .whitespace_nowrap()
                                    .text_xs()
                                    .text_color(rgb(palette.text_primary))
                                    .child(self.search_query.clone()),
                            )
                            .when(show_caret, |d| {
                                d.child(
                                    div()
                                        .w(px(1.5))
                                        .h(px(14.0))
                                        .ml(px(1.0))
                                        .flex_shrink_0()
                                        .bg(rgb(palette.text_primary)),
                                )
                            })
                    })
                    .when(
                        !self.search_query.is_empty() || self.search_results_open,
                        |el| {
                            el.child(
                                div()
                                    .id("chat-header-search-clear")
                                    .w(px(16.0))
                                    .h(px(16.0))
                                    .rounded(px(4.0))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer()
                                    .hover(move |s| s.bg(rgb(palette.bg_hover)))
                                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                        cx.stop_propagation();
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.search_query.clear();
                                        this.applied_search_query.clear();
                                        this.search_results.clear();
                                        this.search_results_open = false;
                                        this.search_autocomplete_open = false;
                                        this.is_searching = false;
                                        cx.notify();
                                    }))
                                    .child(svg_icon(
                                        "icons/x.svg",
                                        11.0,
                                        rgb(palette.text_muted),
                                    )),
                            )
                        },
                    ),
            )
            .when(
                self.search_autocomplete_open && !autocomplete_suggestions.is_empty(),
                |el| {
                    el.child(
                        div()
                            .absolute()
                            .top_full()
                            .right_0()
                            .w(px(0.0))
                            .h(px(0.0))
                            .child(
                                deferred(
                                    anchored()
                                        .anchor(Corner::TopRight)
                                        .snap_to_window_with_margin(px(8.0))
                                        .child(
                                            div().pt(px(4.0)).child(
                                                div()
                                                    .id("search-autocomplete-popout")
                                            .w(px(300.0))
                                            .max_h(px(320.0))
                                            .overflow_y_scroll()
                                            .bg(rgb(palette.bg_darker))
                                            .border_1()
                                            .border_color(rgba(palette.border_subtle))
                                            .rounded(px(8.0))
                                            .shadow_lg()
                                            .p(px(6.0))
                                            .flex()
                                            .flex_col()
                                            .gap(px(2.0))
                                            .occlude()
                                            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                                cx.stop_propagation();
                                            })
                                            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                                                this.search_autocomplete_open = false;
                                                cx.notify();
                                            }))
                                            .child(
                                                div()
                                                    .px(px(8.0))
                                                    .py(px(4.0))
                                                    .text_xs()
                                                    .font_weight(FontWeight::BOLD)
                                                    .text_color(rgb(palette.text_muted))
                                                    .child("OPÇÕES DE PESQUISA"),
                                            )
                                            .children(
                                                autocomplete_suggestions.into_iter().enumerate().map(
                                                    |(idx, suggestion)| {
                                                        let label = suggestion.label.clone();
                                                        let detail = suggestion.detail.clone();
                                                        let is_highlighted = autocomplete_navigated
                                                            && idx == active_autocomplete_idx;
                                                        div()
                                                            .id(("search-suggestion", idx))
                                                            .px(px(8.0))
                                                            .py(px(6.0))
                                                            .rounded(px(5.0))
                                                            .when(is_highlighted, |d| {
                                                                d.bg(rgb(palette.bg_active))
                                                            })
                                                            .cursor_pointer()
                                                            .hover(move |s| {
                                                                s.bg(rgb(palette.bg_hover))
                                                            })
                                                            .flex()
                                                            .items_center()
                                                            .justify_between()
                                                            .gap(px(8.0))
                                                            .on_click(cx.listener(
                                                                move |this, _, window, cx| {
                                                                    let next_query =
                                                                        apply_search_suggestion(
                                                                            &this.search_query,
                                                                            &suggestion,
                                                                        );
                                                                    let keeps_open =
                                                                        next_query.ends_with(':');
                                                                    this.search_query = next_query;
                                                                    this.search_autocomplete_open =
                                                                        keeps_open;
                                                                    this.search_autocomplete_idx = 0;
                                                                    this.search_autocomplete_navigated =
                                                                        false;
                                                                    this.reset_search_caret_blink(cx);
                                                                    window.focus(&this.search_focus);
                                                                    cx.notify();
                                                                },
                                                            ))
                                                            .child(
                                                                div()
                                                                    .text_xs()
                                                                    .font_weight(
                                                                        FontWeight::SEMIBOLD,
                                                                    )
                                                                    .text_color(rgb(
                                                                        palette.text_primary
                                                                    ))
                                                                    .flex_shrink_0()
                                                                    .child(label),
                                                            )
                                                            .child(
                                                                div()
                                                                    .text_xs()
                                                                    .text_color(rgb(
                                                                        palette.text_muted
                                                                    ))
                                                                    .truncate()
                                                                    .child(detail),
                                                            )
                                                    },
                                                ),
                                            ),
                                    ),
                                ),
                                )
                                .with_priority(30),
                            ),
                    )
                },
            );

        let full_header = div()
            .w_full()
            .h(px(48.0))
            .px(px(16.0))
            .bg(rgb(palette.bg_dark))
            .border_b_1()
            .border_color(rgba(palette.border_subtle))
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
                    .child(match header_kind {
                        ChatHeaderKind::Channel { .. } => svg_icon(
                            "icons/hash.svg",
                            18.0,
                            rgb(palette.text_muted),
                        )
                        .into_any_element(),
                        ChatHeaderKind::Dm {
                            recipient: Some(user),
                        } => {
                            let resolved_avatar = user
                                .avatar_url
                                .as_deref()
                                .map(|u| resolve_media_url(&base_url, u));
                            avatar_circle(
                                user.display_name.as_deref().unwrap_or(&user.username),
                                resolved_avatar.as_deref(),
                                24.0,
                                false,
                                Some(user.status),
                            )
                            .into_any_element()
                        }
                        ChatHeaderKind::DmGroup {
                            name, icon_url, ..
                        } => {
                            let resolved_icon = icon_url
                                .as_deref()
                                .map(|u| resolve_media_url(&base_url, u));
                            avatar_circle(&name, resolved_icon.as_deref(), 24.0, false, None)
                                .into_any_element()
                        }
                        _ => div().into_any_element(),
                    })
                    .child(if let Some(edit_gid) = editable_dm_group_id {
                        let bridge_edit = self.bridge.clone();
                        div()
                            .id("chat-header-dm-group-title")
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .min_w_0()
                            .px(px(6.0))
                            .py(px(3.0))
                            .mx(px(-6.0))
                            .rounded(px(6.0))
                            .cursor_pointer()
                            .hover(move |s| s.bg(rgb(palette.bg_hover)))
                            .on_click(move |_, _, cx| {
                                let gid = edit_gid.clone();
                                bridge_edit.update(cx, |b, cx| {
                                    b.open_modal(ActiveModal::EditDMGroup(gid), cx);
                                });
                            })
                            .tooltip(move |_, cx| {
                                cx.new(|_| HeaderTooltip {
                                    text: "Editar grupo",
                                    palette,
                                })
                                .into()
                            })
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(rgb(palette.text_primary))
                                    .truncate()
                                    .child(header_title),
                            )
                            .child(svg_icon(
                                "icons/pencil.svg",
                                13.0,
                                rgb(palette.text_muted),
                            ))
                            .into_any_element()
                    } else {
                        div()
                            .text_sm()
                            .font_weight(FontWeight::BOLD)
                            .text_color(rgb(palette.text_primary))
                            .truncate()
                            .child(header_title)
                            .into_any_element()
                    })
                    .when_some(header_subtitle, |el, sub| {
                        el.child(
                            div()
                                .w(px(1.0))
                                .h(px(14.0))
                                .bg(rgba(palette.border_subtle)),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(rgb(palette.text_muted))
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
                            svg_icon_button(
                                "chat-dm-call-btn",
                                "icons/phone.svg",
                                false,
                                false,
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.start_dm_or_group_call(cx);
                            })),
                        )
                    })
                    .child(
                        svg_icon_button(
                            "chat-pins-toggle",
                            "icons/pin.svg",
                            self.show_pinned,
                            false,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.show_pinned = !this.show_pinned;
                            if this.show_pinned {
                                this.load_pins(cx);
                            }
                            cx.notify();
                        })),
                    )
                    .when(show_members_btn, |el| {
                        el.child(
                            svg_icon_button(
                                "chat-members-toggle",
                                "icons/users.svg",
                                show_member_list,
                                false,
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.bridge.update(cx, |b, cx| b.toggle_member_list(cx));
                            })),
                        )
                    })
                    .child(search_bar),
            );

        let mut body_row = div()
            .flex_1()
            .min_h_0()
            .w_full()
            .flex()
            .flex_row()
            .overflow_hidden()
            .child(chat_column);

        if self.search_results_open {
            let parsed_applied = parse_search_query(&self.applied_search_query);
            let sorted_results = sort_filtered_messages(
                self.search_results.clone(),
                self.search_sort,
                &parsed_applied,
            );
            let total_results = sorted_results.len();
            let total_pages = total_results.div_ceil(SEARCH_PAGE_SIZE).max(1);
            let current_page = self.search_page.clamp(1, total_pages);
            let start_idx = (current_page - 1) * SEARCH_PAGE_SIZE;
            let end_idx = (start_idx + SEARCH_PAGE_SIZE).min(total_results);
            let page_messages = if start_idx < total_results {
                &sorted_results[start_idx..end_idx]
            } else {
                &[]
            };
            let sort_idx = match self.search_sort {
                SearchSortOption::Newest => 0,
                SearchSortOption::Oldest => 1,
                SearchSortOption::Relevant => 2,
            };

            let panel = render_search_results_panel(
                SearchPanelProps {
                    raw_query: &self.applied_search_query,
                    free_text: &parsed_applied.free_text,
                    page_messages,
                    total_results,
                    active_filter_count: parsed_applied.active_filter_count(),
                    current_page,
                    total_pages,
                    sort_idx,
                    is_loading: self.is_searching,
                    base_url: &base_url,
                    channel_names: &search_channel_names,
                    scroll_handle: &self.search_scroll_handle,
                },
                |this, _, cx| {
                    this.search_results_open = false;
                    this.applied_search_query.clear();
                    this.search_query.clear();
                    this.search_results.clear();
                    this.search_autocomplete_open = false;
                    this.is_searching = false;
                    cx.notify();
                },
                |this, idx, cx| {
                    this.search_sort = match idx {
                        1 => SearchSortOption::Oldest,
                        2 => SearchSortOption::Relevant,
                        _ => SearchSortOption::Newest,
                    };
                    this.search_page = 1;
                    this.search_scroll_handle
                        .set_offset(gpui::point(px(0.0), px(0.0)));
                    cx.notify();
                },
                |this, page, cx| {
                    this.search_page = page.max(1);
                    this.search_scroll_handle
                        .set_offset(gpui::point(px(0.0), px(0.0)));
                    cx.notify();
                },
                |this, channel_id, message_id, cx| {
                    if let Some(ConversationTarget::Channel {
                        guild_id,
                        channel_id: cur_channel_id,
                    }) = this.current_target(cx)
                    {
                        if !channel_id.is_empty() && channel_id != cur_channel_id {
                            this.bridge.update(cx, |b, cx| {
                                b.set_active_view(
                                    ActiveView::GuildChannel {
                                        guild_id,
                                        channel_id,
                                    },
                                    cx,
                                );
                            });
                        }
                    }
                    this.jump_to_message(message_id, cx);
                },
                cx,
            );

            body_row = body_row.child(
                div()
                    .w(px(340.0))
                    .h_full()
                    .flex_shrink_0()
                    .overflow_hidden()
                    .child(panel),
            );
        } else if show_right_member_sidebar {
            let is_dragging_member = self.member_resizer_drag.is_some();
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
                            this.member_resizer_drag = None;
                            this.drag_member_width = None;
                            this.persist_member_width(240.0, cx);
                        } else {
                            this.member_resizer_drag =
                                Some((f32::from(ev.position.x), member_width));
                        }
                    }),
                );

            body_row = body_row.child(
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

        div()
            .size_full()
            .bg(rgb(palette.bg_dark))
            .relative()
            .flex()
            .flex_col()
            .overflow_hidden()
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, _, cx| {
                if ev.keystroke.key == "escape" && this.quick_react_message_id.take().is_some() {
                    cx.notify();
                }
            }))
            .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _, cx| {
                if this.scrollbar_drag.is_some() {
                    this.apply_scrollbar_drag(f32::from(ev.position.y), cx);
                }
                if let Some((start_x, start_w)) = this.member_resizer_drag {
                    let dx = f32::from(ev.position.x) - start_x;
                    this.drag_member_width = Some((start_w - dx).clamp(200.0, 320.0));
                    cx.notify();
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    if this.scrollbar_drag.take().is_some() {
                        this.list_state.scrollbar_drag_ended();
                        cx.notify();
                    }
                    if this.member_resizer_drag.take().is_some() {
                        if let Some(mw) = this.drag_member_width.take() {
                            this.persist_member_width(mw, cx);
                        }
                    }
                }),
            )
            .child(full_header)
            .child(body_row)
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
                    .child(div().w(px(5.0)).h(px(5.0)).rounded_full().bg(rgb(crate::theme::active_palette().brand)))
                    .child(div().w(px(5.0)).h(px(5.0)).rounded_full().bg(rgb(SPEAKING_GREEN))),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(rgb(crate::theme::active_palette().text_secondary))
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

async fn fetch_and_decrypt_e2ee_attachment(
    core: &CoreEngine,
    att_url: &str,
    filename: &str,
    params: E2eeAttachmentParams,
) -> Result<PathBuf, String> {
    let ciphertext = core
        .api()
        .e2ee_download_attachment(&params.attachment_id)
        .await
        .map_err(|e| e.to_string())?;
    let plaintext = decrypt_attachment(&ciphertext, &params.key, &params.iv, &params.sha256)
        .map_err(|e| e.to_string())?;
    cache_decrypted_attachment_bytes(att_url, &params.attachment_id, filename, &plaintext)
}

async fn extract_video_preview(
    input: &str,
    cache_key: &str,
) -> Result<(PathBuf, u32, u32), String> {
    use std::collections::hash_map::DefaultHasher;
    use std::hash::{Hash, Hasher};
    use std::sync::OnceLock;
    use tokio::sync::Semaphore;

    let trimmed = input.trim();
    let is_http = trimmed.starts_with("http://") || trimmed.starts_with("https://");
    let is_local = std::path::Path::new(trimmed).is_file();
    if !is_http && !is_local {
        return Err("Fonte de vídeo não suportada".to_string());
    }

    let thumb_dir = std::env::temp_dir().join("zerovc-gpui-video-thumbs");
    std::fs::create_dir_all(&thumb_dir).map_err(|e| e.to_string())?;

    let mut hasher = DefaultHasher::new();
    cache_key.hash(&mut hasher);
    let out_path = thumb_dir.join(format!("{:016x}.jpg", hasher.finish()));

    if let Ok(meta) = std::fs::metadata(&out_path) {
        if meta.len() > 0 {
            if let Ok((w, h)) = image::ImageReader::open(&out_path)
                .and_then(|r| r.with_guessed_format())
                .map_err(|e| e.to_string())
                .and_then(|r| r.into_dimensions().map_err(|e| e.to_string()))
            {
                return Ok((out_path, w, h));
            }
        }
    }

    static FFMPEG_SEM: OnceLock<Arc<Semaphore>> = OnceLock::new();
    let sem = FFMPEG_SEM.get_or_init(|| Arc::new(Semaphore::new(3)));
    let _permit = sem.acquire().await.map_err(|e| e.to_string())?;

    let run_ffmpeg = |seek: Option<&str>| {
        let input = trimmed.to_string();
        let out = out_path.clone();
        let seek = seek.map(str::to_string);
        async move {
            let mut cmd = tokio::process::Command::new("ffmpeg");
            cmd.args(["-y", "-nostdin", "-loglevel", "error"]);
            if let Some(ss) = seek {
                cmd.args(["-ss", &ss]);
            }
            cmd.args([
                "-i",
                &input,
                "-frames:v",
                "1",
                "-q:v",
                "3",
                "-vf",
                "scale='min(720,iw)':-2",
            ])
            .arg(&out)
            .kill_on_drop(true);
            let status = tokio::time::timeout(Duration::from_secs(15), cmd.status())
                .await
                .map_err(|_| "timeout".to_string())?
                .map_err(|e| e.to_string())?;
            if status.success()
                && std::fs::metadata(&out).map(|m| m.len() > 0).unwrap_or(false)
            {
                Ok(())
            } else {
                Err("ffmpeg não gerou frame".to_string())
            }
        }
    };

    if run_ffmpeg(Some("00:00:00.5")).await.is_err() {
        run_ffmpeg(None).await?;
    }

    let (w, h) = image::ImageReader::open(&out_path)
        .and_then(|r| r.with_guessed_format())
        .map_err(|e| e.to_string())
        .and_then(|r| r.into_dimensions().map_err(|e| e.to_string()))?;
    Ok((out_path, w, h))
}

async fn is_e2ee_target(core: &CoreEngine, conv_type: &str, conv_id: &str) -> bool {
    let snap = core.snapshot().await;
    match conv_type {
        "dm" => snap
            .dm_rooms
            .iter()
            .find(|r| r.id == conv_id)
            .is_some_and(|r| r.e2ee_enabled),
        "dm_group" => snap
            .dm_groups
            .iter()
            .find(|g| g.id == conv_id)
            .is_some_and(|g| g.e2ee_enabled),
        _ => snap
            .guilds
            .iter()
            .flat_map(|g| g.channels.iter())
            .find(|c| c.id == conv_id)
            .and_then(|c| c.e2ee_enabled)
            .unwrap_or(false),
    }
}

fn guess_mime_type(path: &std::path::Path) -> &'static str {
    match path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .as_deref()
    {
        Some("png") => "image/png",
        Some("jpg") | Some("jpeg") => "image/jpeg",
        Some("gif") => "image/gif",
        Some("webp") => "image/webp",
        Some("svg") => "image/svg+xml",
        Some("wav") => "audio/wav",
        Some("mp3") => "audio/mpeg",
        Some("ogg") => "audio/ogg",
        Some("m4a") => "audio/mp4",
        Some("mp4") => "video/mp4",
        Some("webm") => "video/webm",
        Some("pdf") => "application/pdf",
        Some("txt") | Some("md") | Some("log") => "text/plain",
        Some("json") => "application/json",
        _ => "application/octet-stream",
    }
}

#[allow(dead_code)]
fn _unused_color_anchor() -> u32 {
    DND_RED ^ crate::theme::active_palette().bg_active
}
