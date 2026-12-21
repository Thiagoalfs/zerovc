use std::collections::HashSet;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use gpui::prelude::FluentBuilder;
use gpui::{
    div, img, px, rgb, rgba, App, ClipboardItem, Context, Div, Entity, FocusHandle, Focusable,
    FontWeight, InteractiveElement, IntoElement, KeyDownEvent, MouseButton, ObjectFit,
    ParentElement, Render, SharedString, StatefulInteractiveElement, Styled, StyledImage,
    Subscription, Task, Window,
};
use zerovc_core::types::{ActivityType, CustomActivity, Friendship, Role, User, UserStatus};

use crate::bridge::{ActiveModal, ActiveView, AppBridge};
use crate::modals::context_menu::{ContextMenuAction, ContextMenuEntry};
use crate::permissions::{can_edit_role, parse_role_color, sort_roles_by_hierarchy};
use crate::theme::{
    avatar_accent, avatar_circle, avatar_uri_for_size, banner_uri_for_size,
    handle_text_input_key_with_clipboard, image_source_with_dimensions_for_url, pill_badge,
    resolve_media_url, svg_icon, ThemePalette, DND_RED, SPEAKING_GREEN,
};

enum FriendRelation {
    None,
    Friend { friendship_id: String },
    OutgoingPending,
    IncomingRequest { friendship_id: String },
}

#[derive(Clone)]
struct DisplayActivity {
    header: &'static str,
    name: String,
    details: Option<String>,
    state: Option<String>,
    icon_url: Option<String>,
    start_time: Option<i64>,
}

#[derive(Clone)]
struct MutualGuildItem {
    id: String,
    name: String,
    icon_url: Option<String>,
}

#[derive(Clone)]
struct MutualFriendItem {
    id: String,
    username: String,
    display_name: Option<String>,
    avatar_url: Option<String>,
}

pub struct UserProfileModal {
    bridge: Entity<AppBridge>,
    user: User,
    is_focus: bool,
    joined_at: Option<String>,
    mutual_guilds: Vec<MutualGuildItem>,
    mutual_friends: Vec<MutualFriendItem>,
    mutual_guilds_count: usize,
    mutual_friends_count: usize,
    show_mutual_guilds: bool,
    show_mutual_friends: bool,
    quick_dm_input: String,
    is_sending_dm: bool,
    username_copied: bool,
    role_busy_id: Option<String>,
    action_error: Option<String>,
    card_focus: FocusHandle,
    dm_input_focus: FocusHandle,
    _copy_reset_task: Option<Task<()>>,
    _sub: Subscription,
}

impl Focusable for UserProfileModal {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.card_focus.clone()
    }
}

impl UserProfileModal {
    pub fn new(bridge: Entity<AppBridge>, user: User, cx: &mut Context<Self>) -> Self {
        Self::create(bridge, user, false, cx)
    }

    pub fn new_focus(bridge: Entity<AppBridge>, user: User, cx: &mut Context<Self>) -> Self {
        Self::create(bridge, user, true, cx)
    }

    fn create(
        bridge: Entity<AppBridge>,
        mut user: User,
        is_focus: bool,
        cx: &mut Context<Self>,
    ) -> Self {
        let (core, rt, guild_id, cached_entry) = {
            let b = bridge.read(cx);
            if let Some(live) = Self::find_live_user(b, &user.id) {
                user.status = live.status;
                if live.custom_status.is_some() {
                    user.custom_status = live.custom_status;
                }
                if live.custom_activity.is_some() {
                    user.custom_activity = live.custom_activity;
                }
                if live.show_activity_status.is_some() {
                    user.show_activity_status = live.show_activity_status;
                }
                if live.display_name.is_some() {
                    user.display_name = live.display_name;
                }
                if live.avatar_url.is_some() {
                    user.avatar_url = live.avatar_url;
                }
            }
            let gid = b.active_guild().map(|g| g.id.clone());
            let cached = b
                .user_profile_cache
                .get(&(user.id.clone(), gid.clone()))
                .cloned();
            (Arc::clone(&b.core), b.rt.clone(), gid, cached)
        };

        let should_fetch = match &cached_entry {
            Some((_, fetched_at)) => fetched_at.elapsed() >= Duration::from_secs(60),
            None => true,
        };

        if should_fetch {
            let uid = user.id.clone();
            let gid_for_req = guild_id.clone();
            let cache_key = (user.id.clone(), guild_id);
            let task = rt.spawn(async move {
                core.api()
                    .get_user_profile(&uid, gid_for_req.as_deref())
                    .await
                    .map_err(|e| e.to_string())
            });

            cx.spawn(async move |this, cx| {
                if let Ok(Ok(profile)) = task.await {
                    let _ = this.update(cx, |modal, cx| {
                        modal.bridge.update(cx, |b, _| {
                            b.user_profile_cache
                                .insert(cache_key, (profile.clone(), std::time::Instant::now()));
                        });
                        modal.apply_profile_response(profile);
                        if let Some(act) = modal.user.custom_activity.as_ref() {
                            if act.icon_url.as_deref().map(str::trim).unwrap_or("").is_empty() {
                                let game_name = act.name.clone();
                                modal.bridge.update(cx, |b, cx| {
                                    b.ensure_game_icon_resolved(&game_name, cx);
                                });
                            }
                        }
                        cx.notify();
                    });
                }
            })
            .detach();
        }

        let sub = cx.observe(&bridge, |this, b, cx| {
            let snap_user = Self::find_live_user(&b.read(cx), &this.user.id);
            if let Some(live) = snap_user {
                this.user.status = live.status;
                this.user.custom_status = live.custom_status;
                this.user.custom_activity = live.custom_activity;
                if live.display_name.is_some() {
                    this.user.display_name = live.display_name;
                }
                if live.avatar_url.is_some() {
                    this.user.avatar_url = live.avatar_url;
                }
            }
            cx.notify();
        });

        let mut modal = Self {
            bridge,
            user,
            is_focus,
            joined_at: None,
            mutual_guilds: Vec::new(),
            mutual_friends: Vec::new(),
            mutual_guilds_count: 0,
            mutual_friends_count: 0,
            show_mutual_guilds: false,
            show_mutual_friends: false,
            quick_dm_input: String::new(),
            is_sending_dm: false,
            username_copied: false,
            role_busy_id: None,
            action_error: None,
            card_focus: cx.focus_handle(),
            dm_input_focus: cx.focus_handle(),
            _copy_reset_task: None,
            _sub: sub,
        };
        if let Some((cached, _)) = cached_entry {
            modal.apply_profile_response(cached);
        }
        // Trigger on-demand /games/icon lookup if the opened profile has an activity without icon_url
        let missing_icon_game: Option<String> = {
            let b = modal.bridge.read(cx);
            let is_me = b
                .snapshot
                .current_user
                .as_ref()
                .is_some_and(|me| me.id == modal.user.id);
            modal
                .user
                .custom_activity
                .as_ref()
                .filter(|a| a.icon_url.as_deref().map(str::trim).unwrap_or("").is_empty())
                .map(|a| a.name.clone())
                .or_else(|| {
                    if is_me {
                        b.detected_activity
                            .as_ref()
                            .filter(|d| {
                                d.icon_url.as_deref().map(str::trim).unwrap_or("").is_empty()
                            })
                            .map(|d| d.name.clone())
                    } else {
                        None
                    }
                })
        };
        if let Some(game_name) = missing_icon_game {
            modal.bridge.update(cx, |b, cx| {
                b.ensure_game_icon_resolved(&game_name, cx);
            });
        }
        modal
    }

    fn apply_profile_response(&mut self, profile: zerovc_core::api::UserProfileResponse) {
        // Merge enriched fields while keeping any fresher presence fields
        if profile.user.banner_url.is_some() {
            self.user.banner_url = profile.user.banner_url;
        }
        if profile.user.bio.is_some() {
            self.user.bio = profile.user.bio;
        }
        if profile.user.created_at.is_some() {
            self.user.created_at = profile.user.created_at;
        }
        if profile.user.roles.as_ref().is_some_and(|r| !r.is_empty()) {
            self.user.roles = profile.user.roles;
        }
        if self.user.status == UserStatus::Offline && profile.user.status != UserStatus::Offline {
            self.user.status = profile.user.status;
        }
        if self.user.custom_status.is_none() && profile.user.custom_status.is_some() {
            self.user.custom_status = profile.user.custom_status;
        }
        if self.user.custom_activity.is_none() && profile.user.custom_activity.is_some() {
            self.user.custom_activity = profile.user.custom_activity;
        }
        if profile.user.show_activity_status.is_some() {
            self.user.show_activity_status = profile.user.show_activity_status;
        }
        if profile.joined_at.is_some() {
            self.joined_at = profile.joined_at;
        }
        self.mutual_guilds = profile
            .mutual_guilds
            .iter()
            .filter_map(|v| {
                let id = v.get("id")?.as_str()?.to_string();
                let name = v.get("name")?.as_str()?.to_string();
                let icon_url = v
                    .get("icon_url")
                    .and_then(|i| i.as_str())
                    .filter(|s| !s.is_empty())
                    .map(str::to_string);
                Some(MutualGuildItem { id, name, icon_url })
            })
            .collect();
        self.mutual_friends = profile
            .mutual_friends
            .iter()
            .filter_map(|v| {
                let id = v.get("id")?.as_str()?.to_string();
                let username = v.get("username")?.as_str()?.to_string();
                let display_name = v
                    .get("display_name")
                    .and_then(|d| d.as_str())
                    .filter(|s| !s.trim().is_empty())
                    .map(str::to_string);
                let avatar_url = v
                    .get("avatar_url")
                    .and_then(|a| a.as_str())
                    .filter(|s| !s.is_empty())
                    .map(str::to_string);
                Some(MutualFriendItem {
                    id,
                    username,
                    display_name,
                    avatar_url,
                })
            })
            .collect();
        self.mutual_guilds_count = profile.mutual_guilds.len();
        self.mutual_friends_count = profile.mutual_friends.len();
    }

    fn find_live_user(b: &AppBridge, user_id: &str) -> Option<User> {
        if let Some(me) = &b.snapshot.current_user {
            if me.id == user_id {
                return Some(me.clone());
            }
        }
        let mut fallback: Option<User> = None;
        let mut consider = |u: &User| -> Option<User> {
            if u.id != user_id {
                return None;
            }
            if u.custom_activity.is_some() {
                return Some(u.clone());
            }
            if fallback.is_none() || fallback.as_ref().is_some_and(|f| f.status == UserStatus::Offline && u.status != UserStatus::Offline) {
                fallback = Some(u.clone());
            }
            None
        };
        for g in &b.snapshot.guilds {
            for m in &g.members {
                if let Some(found) = consider(m) {
                    return Some(found);
                }
            }
        }
        for dm in &b.snapshot.dm_rooms {
            if let Some(found) = consider(&dm.recipient) {
                return Some(found);
            }
        }
        for grp in &b.snapshot.dm_groups {
            for m in &grp.members {
                if let Some(found) = consider(m) {
                    return Some(found);
                }
            }
        }
        for f in &b.snapshot.friends {
            if let Some(u) = &f.friend {
                if let Some(found) = consider(u) {
                    return Some(found);
                }
            }
            if let Some(u) = &f.user {
                if let Some(found) = consider(u) {
                    return Some(found);
                }
            }
        }
        fallback
    }

    fn matches_friendship(f: &Friendship, target_id: &str) -> bool {
        f.friend_id == target_id
            || f.user_id == target_id
            || f.friend.as_ref().is_some_and(|u| u.id == target_id)
            || f.user.as_ref().is_some_and(|u| u.id == target_id)
    }

    fn friend_relation(&self, cx: &Context<Self>) -> FriendRelation {
        let b = self.bridge.read(cx);
        let uid = &self.user.id;
        if let Some(f) = b
            .snapshot
            .friends
            .iter()
            .find(|f| Self::matches_friendship(f, uid))
        {
            return FriendRelation::Friend {
                friendship_id: f.id.clone(),
            };
        }
        if b.snapshot
            .incoming_friends
            .iter()
            .any(|f| Self::matches_friendship(f, uid))
        {
            let fid = b
                .snapshot
                .incoming_friends
                .iter()
                .find(|f| Self::matches_friendship(f, uid))
                .map(|f| f.id.clone())
                .unwrap_or_default();
            return FriendRelation::IncomingRequest { friendship_id: fid };
        }
        if b.snapshot
            .pending_friends
            .iter()
            .any(|f| Self::matches_friendship(f, uid))
        {
            return FriendRelation::OutgoingPending;
        }
        FriendRelation::None
    }

    fn copy_username(&mut self, username: String, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(username));
        self.username_copied = true;
        cx.notify();
        self._copy_reset_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_secs(2))
                .await;
            let _ = this.update(cx, |modal, cx| {
                modal.username_copied = false;
                cx.notify();
            });
        }));
    }

    fn send_quick_dm(&mut self, cx: &mut Context<Self>) {
        let content = self.quick_dm_input.trim().to_string();
        if content.is_empty() || self.is_sending_dm {
            return;
        }
        self.is_sending_dm = true;
        self.action_error = None;
        cx.notify();

        let (core, rt) = {
            let b = self.bridge.read(cx);
            (Arc::clone(&b.core), b.rt.clone())
        };
        let uid = self.user.id.clone();

        let task = rt.spawn(async move {
            let room = core
                .api()
                .create_or_get_dm(&uid)
                .await
                .map_err(|e| e.to_string())?;
            core.send_dm_message(&room.id, &content, None)
                .await
                .map_err(|e| e.to_string())?;
            let _ = core.hydrate().await;
            Ok::<String, String>(room.id)
        });

        cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |modal, cx| {
                modal.is_sending_dm = false;
                match res {
                    Ok(Ok(room_id)) => {
                        modal.quick_dm_input.clear();
                        modal.bridge.update(cx, |b, cx| {
                            b.set_active_view(ActiveView::Dm { room_id }, cx);
                            b.close_modal(cx);
                            b.refresh_snapshot(cx);
                        });
                    }
                    Ok(Err(err)) => {
                        modal.action_error = Some(err);
                        cx.notify();
                    }
                    Err(err) => {
                        modal.action_error = Some(err.to_string());
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }

    fn resolve_roles(&self, cx: &Context<Self>) -> Vec<Role> {
        let b = self.bridge.read(cx);
        if let Some(guild) = b.active_guild() {
            if let Some(member) = guild.members.iter().find(|m| m.id == self.user.id) {
                let mut roles: Vec<Role> = member
                    .roles
                    .as_deref()
                    .unwrap_or(&[])
                    .iter()
                    .filter(|r| r.name != "@everyone")
                    .map(|r| {
                        guild
                            .roles
                            .iter()
                            .find(|gr| gr.id == r.id)
                            .cloned()
                            .unwrap_or_else(|| r.clone())
                    })
                    .collect();
                sort_roles_by_hierarchy(&mut roles);
                return roles;
            }
        }
        let mut roles: Vec<Role> = self
            .user
            .roles
            .as_deref()
            .unwrap_or(&[])
            .iter()
            .filter(|r| r.name != "@everyone")
            .cloned()
            .collect();
        sort_roles_by_hierarchy(&mut roles);
        roles
    }

    fn toggle_role(
        &mut self,
        guild_id: String,
        role_id: String,
        currently_assigned: bool,
        cx: &mut Context<Self>,
    ) {
        if self.role_busy_id.is_some() {
            return;
        }
        self.role_busy_id = Some(role_id.clone());
        self.action_error = None;
        cx.notify();

        let (core, rt) = {
            let b = self.bridge.read(cx);
            (Arc::clone(&b.core), b.rt.clone())
        };
        let uid = self.user.id.clone();
        let gid = guild_id.clone();
        let rid = role_id.clone();

        let task = rt.spawn(async move {
            if currently_assigned {
                core.api()
                    .remove_role(&gid, &uid, &rid)
                    .await
                    .map_err(|e| e.to_string())?;
            } else {
                core.api()
                    .assign_role(&gid, &uid, &rid)
                    .await
                    .map_err(|e| e.to_string())?;
            }
            let updated_guild = core
                .fetch_guild_details(&gid)
                .await
                .map_err(|e| e.to_string())?;
            Ok::<zerovc_core::types::Guild, String>(updated_guild)
        });

        cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |modal, cx| {
                modal.role_busy_id = None;
                match res {
                    Ok(Ok(updated_guild)) => {
                        let synced_roles = updated_guild
                            .members
                            .iter()
                            .find(|m| m.id == modal.user.id)
                            .and_then(|m| m.roles.clone());
                        modal.user.roles = Some(synced_roles.unwrap_or_default());
                        modal.bridge.update(cx, |b, cx| {
                            b.user_profile_cache
                                .remove(&(modal.user.id.clone(), Some(guild_id.clone())));
                            b.refresh_snapshot(cx);
                        });
                        cx.notify();
                    }
                    Ok(Err(err)) => {
                        modal.action_error = Some(err);
                        cx.notify();
                    }
                    Err(err) => {
                        modal.action_error = Some(err.to_string());
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }

    fn resolve_activity(&self, is_me: bool, cx: &Context<Self>) -> Option<DisplayActivity> {
        let b = self.bridge.read(cx);
        let live = Self::find_live_user(b, &self.user.id);
        let status = live.as_ref().map(|u| u.status).unwrap_or(self.user.status);
        if status == UserStatus::Offline {
            return None;
        }
        if let Some(act) = live
            .as_ref()
            .and_then(|u| u.custom_activity.as_ref())
            .or(self.user.custom_activity.as_ref())
        {
            let mut disp = Self::from_custom_activity(act);
            if disp.icon_url.as_deref().map(str::trim).unwrap_or("").is_empty() {
                let key = disp.name.trim().to_ascii_lowercase();
                if let Some(Some(cached_icon)) = b.game_icon_cache.get(&key) {
                    disp.icon_url = Some(cached_icon.clone());
                } else if is_me {
                    if let Some(det) = &b.detected_activity {
                        if det.name.trim().eq_ignore_ascii_case(&disp.name) {
                            disp.icon_url = det.icon_url.clone();
                        }
                    }
                }
            }
            return Some(disp);
        }
        let show_activity = live
            .as_ref()
            .and_then(|u| u.show_activity_status)
            .or(self.user.show_activity_status);
        if is_me && show_activity != Some(false) {
            if let Some(det) = &b.detected_activity {
                let header = match det.activity_type.as_str() {
                    "listening" => "OUVINDO",
                    "watching" => "ASSISTINDO",
                    "streaming" => "TRANSMITINDO",
                    _ => "JOGANDO",
                };
                let mut icon_url = det.icon_url.clone();
                if icon_url.as_deref().map(str::trim).unwrap_or("").is_empty() {
                    let key = det.name.trim().to_ascii_lowercase();
                    if let Some(Some(cached)) = b.game_icon_cache.get(&key) {
                        icon_url = Some(cached.clone());
                    }
                }
                return Some(DisplayActivity {
                    header,
                    name: det.name.clone(),
                    details: det.details.clone(),
                    state: None,
                    icon_url,
                    start_time: Some(det.start_time as i64),
                });
            }
        }
        None
    }

    fn from_custom_activity(act: &CustomActivity) -> DisplayActivity {
        let header = match act.activity_type {
            ActivityType::Playing => "JOGANDO",
            ActivityType::Listening => "OUVINDO",
            ActivityType::Watching => "ASSISTINDO",
            ActivityType::Streaming => "TRANSMITINDO",
            ActivityType::Competing => "COMPETINDO",
            ActivityType::Custom => "ATIVIDADE",
        };
        DisplayActivity {
            header,
            name: act.name.clone(),
            details: act.details.clone(),
            state: act.state.clone(),
            icon_url: act.icon_url.clone(),
            start_time: act.start_time,
        }
    }

    fn format_elapsed(start_time: Option<i64>) -> Option<String> {
        let raw = start_time?;
        if raw <= 0 {
            return None;
        }
        let start_secs = if raw > 1_000_000_000_000 {
            (raw / 1000) as u64
        } else {
            raw as u64
        };
        let now_secs = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .ok()?
            .as_secs();
        if now_secs < start_secs {
            return Some("00:00 decorridos".to_string());
        }
        let diff = now_secs - start_secs;
        let hours = diff / 3600;
        let mins = (diff % 3600) / 60;
        let secs = diff % 60;
        if hours > 0 {
            Some(format!("{hours:02}:{mins:02}:{secs:02} decorridos"))
        } else {
            Some(format!("{mins:02}:{secs:02} decorridos"))
        }
    }

    fn format_short_date(raw: &str) -> String {
        let date_part = raw.split('T').next().unwrap_or(raw).trim();
        let parts: Vec<&str> = date_part.split('-').collect();
        if parts.len() == 3 {
            format!("{}/{}/{}", parts[2], parts[1], parts[0])
        } else {
            date_part.to_string()
        }
    }

    fn render_activity_card(
        act: DisplayActivity,
        base_url: &str,
        palette: ThemePalette,
    ) -> Div {
        let elapsed = Self::format_elapsed(act.start_time);

        let icon_el: Div = if let Some(url) = act
            .icon_url
            .as_deref()
            .map(str::trim)
            .filter(|u| !u.is_empty())
        {
            // Activity icon WITHOUT border/padding box
            let resolved = resolve_media_url(base_url, url);
            let (icon_src, _) = image_source_with_dimensions_for_url(&resolved);
            div().w(px(44.0)).h(px(44.0)).flex_shrink_0().child(
                img(icon_src)
                    .size_full()
                    .rounded_xl()
                    .object_fit(ObjectFit::Cover),
            )
        } else {
            div()
                .w(px(44.0))
                .h(px(44.0))
                .rounded_xl()
                .bg(rgb(palette.bg_elevated))
                .flex_shrink_0()
                .flex()
                .items_center()
                .justify_center()
                .child(svg_icon("icons/gamepad-2.svg", 22.0, rgb(palette.text_muted)))
        };

        let mut info = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(2.0))
            .child(
                div()
                    .text_color(rgb(palette.text_primary))
                    .text_xs()
                    .font_weight(FontWeight::BOLD)
                    .truncate()
                    .child(act.name),
            );

        if let Some(el) = elapsed {
            // Gray elapsed game time
            info = info.child(
                div()
                    .text_color(rgb(palette.text_muted))
                    .text_xs()
                    .truncate()
                    .child(el),
            );
        }

        if let Some(details) = act.details.filter(|d| !d.trim().is_empty()) {
            info = info.child(
                div()
                    .text_color(rgb(palette.text_secondary))
                    .text_xs()
                    .truncate()
                    .child(details),
            );
        } else if let Some(state) = act.state.filter(|s| !s.trim().is_empty()) {
            info = info.child(
                div()
                    .text_color(rgb(palette.text_muted))
                    .text_xs()
                    .truncate()
                    .child(state),
            );
        }

        div()
            .p(px(12.0))
            .rounded(px(10.0))
            .bg(rgb(palette.bg_darkest))
            .border_1()
            .border_color(rgba(palette.border_subtle))
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(
                div()
                    .text_color(rgb(palette.text_muted))
                    .text_xs()
                    .font_weight(FontWeight::BOLD)
                    .child(act.header),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(12.0))
                    .child(icon_el)
                    .child(info),
            )
    }
}

impl Render for UserProfileModal {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (base_url, is_me, is_speaking, palette) = {
            let b = self.bridge.read(cx);
            let me = b
                .snapshot
                .current_user
                .as_ref()
                .is_some_and(|u| u.id == self.user.id);
            let speaking = b.is_user_speaking(&self.user.id);
            (b.base_url.clone(), me, speaking, b.palette())
        };

        let display_name = self
            .user
            .display_name
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(&self.user.username)
            .to_string();
        let accent = avatar_accent(&display_name);
        let roles = self.resolve_roles(cx);
        let activity = self.resolve_activity(is_me, cx);
        let relation = self.friend_relation(cx);

        // Hide custom status when user is Offline
        let visible_custom_status = if self.user.status != UserStatus::Offline {
            self.user
                .custom_status
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
        } else {
            None
        };

        // Banner
        let banner_w = if self.is_focus { 560.0 } else { 340.0 };
        let banner_h = if self.is_focus { 140.0 } else { 110.0 };
        let banner_raw = self
            .user
            .banner_url
            .as_deref()
            .map(str::trim)
            .filter(|u| !u.is_empty())
            .map(str::to_string);
        let mut banner = div()
            .id("profile-banner-trigger")
            .relative()
            .w_full()
            .h(px(banner_h))
            .rounded_t(px(15.0))
            .bg(rgb(accent))
            .overflow_hidden()
            .flex_shrink_0();

        if let Some(ref banner_url) = banner_raw {
            let resolved = resolve_media_url(&base_url, banner_url);
            let sized_banner = banner_uri_for_size(&resolved, banner_w, banner_h);
            banner = banner.child(
                img(sized_banner)
                    .absolute()
                    .inset_0()
                    .size_full()
                    .rounded_t(px(15.0))
                    .object_fit(ObjectFit::Fill),
            );
            if self.is_focus {
                let lightbox_url = banner_url.clone();
                banner = banner
                    .cursor_pointer()
                    .hover(|s| s.opacity(0.95))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let url = lightbox_url.clone();
                        this.bridge
                            .update(cx, |b, cx| b.open_modal(ActiveModal::ImageLightbox(url), cx));
                    }));
            }
        }

        if self.is_focus {
            banner = banner.child(
                div()
                    .id("profile-modal-close")
                    .absolute()
                    .top(px(12.0))
                    .right(px(12.0))
                    .w(px(32.0))
                    .h(px(32.0))
                    .rounded_full()
                    .bg(rgba(0x111214b3))
                    .hover(|s| s.bg(rgb(palette.bg_darkest)))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(|this, _, _, cx| {
                        cx.stop_propagation();
                        this.bridge.update(cx, |b, cx| b.close_modal(cx));
                    }))
                    .child(svg_icon("icons/x.svg", 16.0, rgb(0xffffff))),
            );
        } else {
            banner = banner
                .cursor_pointer()
                .hover(|s| s.opacity(0.95))
                .on_click(cx.listener(|this, _, _, cx| {
                    let u = this.user.clone();
                    this.bridge
                        .update(cx, |b, cx| b.open_user_profile_focus(u, cx));
                }))
                .child(
                    div()
                        .id("profile-modal-expand")
                        .absolute()
                        .top(px(10.0))
                        .right(px(10.0))
                        .w(px(28.0))
                        .h(px(28.0))
                        .rounded_full()
                        .bg(rgba(0x111214b3))
                        .hover(|s| s.bg(rgb(palette.bg_darkest)))
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(cx.listener(|this, _, _, cx| {
                            cx.stop_propagation();
                            let u = this.user.clone();
                            this.bridge
                                .update(cx, |b, cx| b.open_user_profile_focus(u, cx));
                        }))
                        .child(svg_icon("icons/external-link.svg", 14.0, rgb(0xffffff))),
                );
        }

        let active_guild_meta = {
            let b = self.bridge.read(cx);
            b.active_guild()
                .map(|g| (g.name.clone(), g.icon_url.clone()))
        };

        let avatar_size = if self.is_focus { 96.0 } else { 72.0 };
        let avatar_mt = if self.is_focus { -52.0 } else { -40.0 };
        let pad_x = if self.is_focus { 24.0 } else { 16.0 };

        // Avatar overlapping banner bottom-left
        let mut avatar_wrap = div()
            .id("profile-avatar-trigger")
            .p(px(5.0))
            .rounded_full()
            .bg(rgb(palette.bg_darker))
            .child(avatar_circle(
                &display_name,
                self.user.avatar_url.as_deref(),
                avatar_size,
                is_speaking,
                Some(self.user.status),
            ));
        if !self.is_focus {
            avatar_wrap = avatar_wrap
                .cursor_pointer()
                .hover(|s| s.opacity(0.9))
                .on_click(cx.listener(|this, _, _, cx| {
                    let u = this.user.clone();
                    this.bridge
                        .update(cx, |b, cx| b.open_user_profile_focus(u, cx));
                }));
        } else if let Some(avatar_url) = self
            .user
            .avatar_url
            .as_deref()
            .map(str::trim)
            .filter(|u| !u.is_empty())
            .map(str::to_string)
        {
            avatar_wrap = avatar_wrap
                .cursor_pointer()
                .hover(|s| s.opacity(0.9))
                .on_click(cx.listener(move |this, _, _, cx| {
                    let url = avatar_url.clone();
                    this.bridge
                        .update(cx, |b, cx| b.open_modal(ActiveModal::ImageLightbox(url), cx));
                }));
        }

        let mut avatar_row = div()
            .px(px(pad_x))
            .mt(px(avatar_mt))
            .flex()
            .items_end()
            .justify_between()
            .child(avatar_wrap);

        if self.is_focus {
            let mut top_actions = div().pb(px(6.0)).flex().items_center().gap(px(8.0));
            if is_me {
                top_actions = top_actions.child(
                    div()
                        .id("profile-focus-edit-self")
                        .px(px(14.0))
                        .h(px(34.0))
                        .rounded_full()
                        .bg(rgb(palette.text_primary))
                        .hover(|s| s.opacity(0.9))
                        .text_color(rgb(palette.bg_darkest))
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.bridge
                                .update(cx, |b, cx| b.open_modal(ActiveModal::Settings, cx));
                        }))
                        .child("Editar Perfil"),
                );
            } else {
                let mut add_dm_btn = true;
                match &relation {
                    FriendRelation::None => {
                        let uname = self.user.username.clone();
                        top_actions = top_actions.child(
                            div()
                                .id("profile-focus-add-friend")
                                .px(px(14.0))
                                .h(px(34.0))
                                .rounded_full()
                                .bg(rgb(palette.text_primary))
                                .hover(|s| s.opacity(0.9))
                                .text_color(rgb(palette.bg_darkest))
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor_pointer()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    let name = uname.clone();
                                    this.bridge
                                        .update(cx, |b, cx| b.send_friend_request(name, cx));
                                }))
                                .child("Adicionar amigo"),
                        );
                    }
                    FriendRelation::Friend { friendship_id } => {
                        add_dm_btn = false;
                        let uid_dm = self.user.id.clone();
                        let fid = friendship_id.clone();
                        top_actions = top_actions
                            .child(
                                div()
                                    .id("profile-focus-send-message")
                                    .px(px(14.0))
                                    .h(px(34.0))
                                    .rounded_full()
                                    .bg(rgb(palette.brand))
                                    .hover(|s| s.bg(rgb(palette.brand_hover)))
                                    .text_color(rgb(0xffffff))
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        let id = uid_dm.clone();
                                        this.bridge.update(cx, |b, cx| b.open_dm_with_user(id, cx));
                                    }))
                                    .child("Enviar mensagem"),
                            )
                            .child(
                                div()
                                    .id("profile-focus-remove-friend")
                                    .px(px(12.0))
                                    .h(px(34.0))
                                    .rounded_full()
                                    .bg(rgba(0xffffff0a))
                                    .border_1()
                                    .border_color(rgba(palette.border_subtle))
                                    .hover(|s| s.bg(rgb(palette.bg_hover)))
                                    .text_color(rgb(palette.text_secondary))
                                    .text_xs()
                                    .font_weight(FontWeight::MEDIUM)
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        let id = fid.clone();
                                        this.bridge.update(cx, |b, cx| b.remove_friend(id, cx));
                                    }))
                                    .child("Remover amigo"),
                            );
                    }
                    FriendRelation::IncomingRequest { friendship_id } => {
                        let fid = friendship_id.clone();
                        top_actions = top_actions.child(
                            div()
                                .id("profile-focus-accept-friend")
                                .px(px(14.0))
                                .h(px(34.0))
                                .rounded_full()
                                .bg(rgb(SPEAKING_GREEN))
                                .hover(|s| s.opacity(0.9))
                                .text_color(rgb(0xffffff))
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor_pointer()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    let id = fid.clone();
                                    this.bridge
                                        .update(cx, |b, cx| b.accept_friend_request(id, cx));
                                }))
                                .child("Aceitar pedido"),
                        );
                    }
                    FriendRelation::OutgoingPending => {
                        top_actions = top_actions.child(
                            div()
                                .px(px(14.0))
                                .h(px(34.0))
                                .rounded_full()
                                .bg(rgb(palette.bg_active))
                                .text_color(rgb(palette.text_muted))
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .flex()
                                .items_center()
                                .justify_center()
                                .child("Pedido enviado"),
                        );
                    }
                }
                if add_dm_btn {
                    let uid_dm = self.user.id.clone();
                    top_actions = top_actions.child(
                        div()
                            .id("profile-focus-dm")
                            .px(px(10.0))
                            .h(px(34.0))
                            .rounded(px(8.0))
                            .bg(rgba(0xffffff0d))
                            .border_1()
                            .border_color(rgba(0xffffff1a))
                            .hover(|s| s.bg(rgb(palette.bg_hover)))
                            .text_color(rgb(palette.text_primary))
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let id = uid_dm.clone();
                                this.bridge.update(cx, |b, cx| b.open_dm_with_user(id, cx));
                            }))
                            .child("DM"),
                    );
                }
            }
            avatar_row = avatar_row.child(top_actions);
        } else if self.user.is_bot == Some(true) {
            avatar_row = avatar_row
                .child(div().pb(px(4.0)).child(pill_badge("BOT", palette.brand, 0xffffff)));
        }

        let name_block = if self.is_focus {
            let uname_copy = self.user.username.clone();
            let copied = self.username_copied;
            div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .child(
                    div()
                        .text_color(rgb(palette.text_primary))
                        .text_xl()
                        .font_weight(FontWeight::BOLD)
                        .child(display_name),
                )
                .child(
                    div()
                        .id("profile-copy-username")
                        .px(px(6.0))
                        .py(px(2.0))
                        .rounded(px(6.0))
                        .hover(|s| s.bg(rgba(0xffffff0d)))
                        .flex()
                        .items_center()
                        .gap(px(5.0))
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.copy_username(uname_copy.clone(), cx);
                        }))
                        .child(
                            div()
                                .text_color(if copied {
                                    rgb(SPEAKING_GREEN)
                                } else {
                                    rgb(palette.text_muted)
                                })
                                .text_sm()
                                .child(if copied {
                                    "Copiado".to_string()
                                } else {
                                    format!("@{}", self.user.username)
                                }),
                        )
                        .child(svg_icon(
                            if copied {
                                "icons/check.svg"
                            } else {
                                "icons/copy.svg"
                            },
                            12.0,
                            if copied {
                                rgb(SPEAKING_GREEN)
                            } else {
                                rgb(palette.text_muted)
                            },
                        )),
                )
        } else {
            div()
                .flex()
                .flex_col()
                .gap(px(2.0))
                .child(
                    div()
                        .text_color(rgb(palette.text_primary))
                        .text_lg()
                        .font_weight(FontWeight::BOLD)
                        .child(display_name),
                )
                .child(
                    div()
                        .text_color(rgb(palette.text_muted))
                        .text_xs()
                        .child(format!("@{}", self.user.username)),
                )
        };

        let mut scroll_body = div()
            .id("profile-modal-scroll")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .px(px(pad_x))
            .pt(px(10.0))
            .pb(px(if self.is_focus { 22.0 } else { 16.0 }))
            .flex()
            .flex_col()
            .gap(px(12.0))
            .child(name_block);

        if let Some(cs) = visible_custom_status {
            scroll_body = scroll_body.child(
                div()
                    .text_color(rgb(palette.text_secondary))
                    .text_xs()
                    .child(cs),
            );
        }

        if let Some(act) = activity {
            scroll_body = scroll_body.child(Self::render_activity_card(act, &base_url, palette));
        }

        // Bio (only shown when non-empty)
        if let Some(bio_text) = self
            .user
            .bio
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            scroll_body = scroll_body.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.0))
                    .child(
                        div()
                            .text_color(rgb(palette.text_muted))
                            .text_xs()
                            .font_weight(FontWeight::BOLD)
                            .child("SOBRE MIM"),
                    )
                    .child(
                        div()
                            .text_color(rgb(palette.text_secondary))
                            .text_xs()
                            .child(bio_text.to_string()),
                    ),
            );
        }

        // Roles section (excluding @everyone)
        let (active_guild_id, manageable_roles): (Option<String>, Vec<Role>) = {
            let b = self.bridge.read(cx);
            let my_id = b
                .snapshot
                .current_user
                .as_ref()
                .map(|u| u.id.as_str())
                .unwrap_or("");
            if let Some(guild) = b.active_guild() {
                let mut manageable: Vec<Role> = guild
                    .roles
                    .iter()
                    .filter(|r| r.name != "@everyone" && can_edit_role(guild, my_id, r))
                    .cloned()
                    .collect();
                sort_roles_by_hierarchy(&mut manageable);
                (Some(guild.id.clone()), manageable)
            } else {
                (None, Vec::new())
            }
        };
        let can_manage_roles = active_guild_id.is_some() && !manageable_roles.is_empty();
        let editable_role_ids: HashSet<String> =
            manageable_roles.iter().map(|r| r.id.clone()).collect();
        let visible_roles: Vec<Role> = roles
            .into_iter()
            .filter(|r| r.name != "@everyone")
            .collect();
        let assigned_role_ids: HashSet<String> =
            visible_roles.iter().map(|r| r.id.clone()).collect();

        if can_manage_roles || !visible_roles.is_empty() {
            let role_count = visible_roles.len();
            let section_title = if role_count > 0 {
                format!("CARGOS ({role_count})")
            } else {
                "CARGOS".to_string()
            };

            let mut pills = div().flex().flex_wrap().items_center().gap(px(6.0));
            for (idx, r) in visible_roles.iter().enumerate() {
                let color_hex = parse_role_color(&r.color).unwrap_or(palette.text_muted);
                let can_remove =
                    active_guild_id.is_some() && editable_role_ids.contains(&r.id);
                let is_busy = self.role_busy_id.as_deref() == Some(r.id.as_str());

                let mut chip = div()
                    .px(px(8.0))
                    .py(px(3.0))
                    .rounded(px(6.0))
                    .bg(rgba(0xffffff0a))
                    .border_1()
                    .border_color(rgba(0xffffff1a))
                    .flex()
                    .items_center()
                    .gap(px(5.0))
                    .when(is_busy, |d| d.opacity(0.6))
                    .child(
                        div()
                            .w(px(8.0))
                            .h(px(8.0))
                            .rounded_full()
                            .flex_shrink_0()
                            .bg(rgb(color_hex)),
                    )
                    .child(
                        div()
                            .text_color(rgb(palette.text_primary))
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .child(r.name.clone()),
                    );

                if can_remove {
                    if let Some(ref gid) = active_guild_id {
                        let gid_clone = gid.clone();
                        let rid_clone = r.id.clone();
                        chip = chip.child(
                            div()
                                .id(SharedString::from(format!("profile-role-remove-{idx}")))
                                .w(px(14.0))
                                .h(px(14.0))
                                .rounded(px(4.0))
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor_pointer()
                                .hover(|s| s.bg(rgba(0xffffff1a)))
                                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.toggle_role(
                                        gid_clone.clone(),
                                        rid_clone.clone(),
                                        true,
                                        cx,
                                    );
                                }))
                                .child(svg_icon("icons/x.svg", 10.0, rgb(palette.text_muted))),
                        );
                    }
                }

                pills = pills.child(chip);
            }

            if can_manage_roles {
                if let Some(ref gid) = active_guild_id {
                    let gid_for_menu = gid.clone();
                    let role_items: Vec<(String, String, bool)> = manageable_roles
                        .iter()
                        .map(|r| (r.id.clone(), r.name.clone(), assigned_role_ids.contains(&r.id)))
                        .collect();
                    pills = pills.child(
                        div()
                            .id("profile-role-add-toggle")
                            .w(px(22.0))
                            .h(px(22.0))
                            .rounded(px(6.0))
                            .bg(rgba(0xffffff0a))
                            .border_1()
                            .border_color(rgba(0xffffff1a))
                            .hover(|s| s.bg(rgb(palette.bg_hover)))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .on_click(cx.listener(move |this, ev: &gpui::ClickEvent, _, cx| {
                                cx.stop_propagation();
                                let pos = ev.position();
                                let entries: Vec<ContextMenuEntry> = role_items
                                    .iter()
                                    .map(|(rid, rname, is_assigned)| ContextMenuEntry::Item {
                                        label: rname.clone(),
                                        icon: if *is_assigned {
                                            Some("icons/check.svg")
                                        } else {
                                            None
                                        },
                                        destructive: false,
                                        action: ContextMenuAction::ToggleMemberRole {
                                            guild_id: gid_for_menu.clone(),
                                            user_id: this.user.id.clone(),
                                            role_id: rid.clone(),
                                            assign: !*is_assigned,
                                        },
                                    })
                                    .collect();
                                this.bridge.update(cx, |b, cx| {
                                    b.open_context_menu(
                                        (f32::from(pos.x), f32::from(pos.y)),
                                        entries,
                                        cx,
                                    );
                                });
                            }))
                            .child(svg_icon(
                                "icons/plus.svg",
                                12.0,
                                rgb(palette.text_secondary),
                            )),
                    );
                }
            }

            let roles_section = div()
                .flex()
                .flex_col()
                .gap(px(6.0))
                .child(
                    div()
                        .text_color(rgb(palette.text_muted))
                        .text_size(px(10.0))
                        .font_weight(FontWeight::BOLD)
                        .child(section_title),
                )
                .child(pills);

            scroll_body = scroll_body.child(roles_section);
        }

        // Account / membership info
        let created = self
            .user
            .created_at
            .as_deref()
            .filter(|s| !s.is_empty())
            .map(Self::format_short_date);
        let joined = self
            .joined_at
            .as_deref()
            .or(self.user.joined_at.as_deref())
            .filter(|s| !s.is_empty())
            .map(Self::format_short_date);

        if self.is_focus {
            if !is_me {
                let mut mutual_guild_icons = div().flex().items_center().gap(px(4.0));
                for g in self.mutual_guilds.iter().take(5) {
                    if let Some(icon_url) = &g.icon_url {
                        let resolved = avatar_uri_for_size(&resolve_media_url(&base_url, icon_url), 22.0);
                        mutual_guild_icons = mutual_guild_icons.child(
                            div()
                                .w(px(22.0))
                                .h(px(22.0))
                                .rounded_full()
                                .overflow_hidden()
                                .child(
                                    img(resolved)
                                        .size_full()
                                        .rounded_full()
                                        .object_fit(ObjectFit::Fill),
                                ),
                        );
                    } else {
                        mutual_guild_icons = mutual_guild_icons.child(avatar_circle(
                            &g.name,
                            None,
                            22.0,
                            false,
                            None,
                        ));
                    }
                }
                if self.mutual_guilds.is_empty() {
                    mutual_guild_icons = mutual_guild_icons.child(
                        div()
                            .text_color(rgb(palette.text_muted))
                            .text_xs()
                            .child(self.mutual_guilds_count.to_string()),
                    );
                }

                let mut mutual_friend_icons = div().flex().items_center().gap(px(4.0));
                for f in self.mutual_friends.iter().take(5) {
                    let f_label = f.display_name.as_deref().unwrap_or(&f.username);
                    if let Some(av_url) = &f.avatar_url {
                        let resolved = avatar_uri_for_size(&resolve_media_url(&base_url, av_url), 22.0);
                        mutual_friend_icons = mutual_friend_icons.child(
                            div()
                                .w(px(22.0))
                                .h(px(22.0))
                                .rounded_full()
                                .overflow_hidden()
                                .child(
                                    img(resolved)
                                        .size_full()
                                        .rounded_full()
                                        .object_fit(ObjectFit::Fill),
                                ),
                        );
                    } else {
                        mutual_friend_icons = mutual_friend_icons.child(avatar_circle(
                            f_label,
                            None,
                            22.0,
                            false,
                            None,
                        ));
                    }
                }
                if self.mutual_friends.is_empty() {
                    mutual_friend_icons = mutual_friend_icons.child(
                        div()
                            .text_color(rgb(palette.text_muted))
                            .text_xs()
                            .child(self.mutual_friends_count.to_string()),
                    );
                }

                let mut guilds_section = div().flex().flex_col().gap(px(4.0)).child(
                    div()
                        .id("profile-mutual-guilds-toggle")
                        .px(px(6.0))
                        .py(px(4.0))
                        .rounded(px(6.0))
                        .hover(|s| s.bg(rgba(0xffffff0a)))
                        .cursor_pointer()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.show_mutual_guilds = !this.show_mutual_guilds;
                            cx.notify();
                        }))
                        .child(
                            div()
                                .text_color(rgb(palette.text_primary))
                                .text_xs()
                                .font_weight(FontWeight::MEDIUM)
                                .child("Servidores em comum"),
                        )
                        .child(svg_icon(
                            if self.show_mutual_guilds {
                                "icons/chevron-down.svg"
                            } else {
                                "icons/chevron-right.svg"
                            },
                            14.0,
                            rgb(palette.text_muted),
                        ))
                        .child(mutual_guild_icons),
                );

                if self.show_mutual_guilds {
                    let mut list = div()
                        .id("profile-mutual-guilds-list")
                        .max_h(px(160.0))
                        .overflow_y_scroll()
                        .pl(px(6.0))
                        .flex()
                        .flex_col()
                        .gap(px(2.0));
                    if self.mutual_guilds.is_empty() {
                        list = list.child(
                            div()
                                .py(px(4.0))
                                .text_color(rgb(palette.text_muted))
                                .text_xs()
                                .child("Nenhum servidor em comum"),
                        );
                    } else {
                        for (idx, g) in self.mutual_guilds.iter().enumerate() {
                            let gid = g.id.clone();
                            let icon_el: Div = if let Some(icon_url) = &g.icon_url {
                                let resolved = resolve_media_url(&base_url, icon_url);
                                div()
                                    .w(px(24.0))
                                    .h(px(24.0))
                                    .rounded(px(6.0))
                                    .overflow_hidden()
                                    .flex_shrink_0()
                                    .child(img(resolved).size_full().object_fit(ObjectFit::Cover))
                            } else {
                                avatar_circle(&g.name, None, 24.0, false, None)
                            };
                            list = list.child(
                                div()
                                    .id(SharedString::from(format!("profile-mutual-guild-{idx}")))
                                    .px(px(8.0))
                                    .py(px(5.0))
                                    .rounded(px(6.0))
                                    .hover(|s| s.bg(rgba(0xffffff0a)))
                                    .cursor_pointer()
                                    .flex()
                                    .items_center()
                                    .gap(px(8.0))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        let id = gid.clone();
                                        this.bridge.update(cx, |b, cx| {
                                            b.select_guild(id, cx);
                                            b.close_modal(cx);
                                        });
                                    }))
                                    .child(icon_el)
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .text_color(rgb(palette.text_primary))
                                            .text_xs()
                                            .font_weight(FontWeight::MEDIUM)
                                            .truncate()
                                            .child(g.name.clone()),
                                    ),
                            );
                        }
                    }
                    guilds_section = guilds_section.child(list);
                }

                let mut friends_section = div().flex().flex_col().gap(px(4.0)).child(
                    div()
                        .id("profile-mutual-friends-toggle")
                        .px(px(6.0))
                        .py(px(4.0))
                        .rounded(px(6.0))
                        .hover(|s| s.bg(rgba(0xffffff0a)))
                        .cursor_pointer()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.show_mutual_friends = !this.show_mutual_friends;
                            cx.notify();
                        }))
                        .child(
                            div()
                                .text_color(rgb(palette.text_primary))
                                .text_xs()
                                .font_weight(FontWeight::MEDIUM)
                                .child("Amigos em comum"),
                        )
                        .child(svg_icon(
                            if self.show_mutual_friends {
                                "icons/chevron-down.svg"
                            } else {
                                "icons/chevron-right.svg"
                            },
                            14.0,
                            rgb(palette.text_muted),
                        ))
                        .child(mutual_friend_icons),
                );

                if self.show_mutual_friends {
                    let mut list = div()
                        .id("profile-mutual-friends-list")
                        .max_h(px(160.0))
                        .overflow_y_scroll()
                        .pl(px(6.0))
                        .flex()
                        .flex_col()
                        .gap(px(2.0));
                    if self.mutual_friends.is_empty() {
                        list = list.child(
                            div()
                                .py(px(4.0))
                                .text_color(rgb(palette.text_muted))
                                .text_xs()
                                .child("Nenhum amigo em comum"),
                        );
                    } else {
                        for (idx, f) in self.mutual_friends.iter().enumerate() {
                            let fid = f.id.clone();
                            let f_name = f
                                .display_name
                                .as_deref()
                                .unwrap_or(&f.username)
                                .to_string();
                            let av_el: Div = if let Some(av_url) = &f.avatar_url {
                                let resolved = resolve_media_url(&base_url, av_url);
                                div()
                                    .w(px(24.0))
                                    .h(px(24.0))
                                    .rounded_full()
                                    .overflow_hidden()
                                    .flex_shrink_0()
                                    .child(img(resolved).size_full().object_fit(ObjectFit::Cover))
                            } else {
                                avatar_circle(&f_name, None, 24.0, false, None)
                            };
                            list = list.child(
                                div()
                                    .id(SharedString::from(format!("profile-mutual-friend-{idx}")))
                                    .px(px(8.0))
                                    .py(px(5.0))
                                    .rounded(px(6.0))
                                    .hover(|s| s.bg(rgba(0xffffff0a)))
                                    .cursor_pointer()
                                    .flex()
                                    .items_center()
                                    .gap(px(8.0))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        let id = fid.clone();
                                        this.bridge.update(cx, |b, cx| {
                                            b.open_dm_with_user(id, cx);
                                            b.close_modal(cx);
                                        });
                                    }))
                                    .child(av_el)
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .flex()
                                            .items_baseline()
                                            .gap(px(6.0))
                                            .child(
                                                div()
                                                    .text_color(rgb(palette.text_primary))
                                                    .text_xs()
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .truncate()
                                                    .child(f_name),
                                            )
                                            .child(
                                                div()
                                                    .text_color(rgb(palette.text_muted))
                                                    .text_size(px(11.0))
                                                    .truncate()
                                                    .child(format!("@{}", f.username)),
                                            ),
                                    ),
                            );
                        }
                    }
                    friends_section = friends_section.child(list);
                }

                scroll_body = scroll_body
                    .child(div().w_full().h(px(1.0)).bg(rgba(palette.border_subtle)))
                    .child(guilds_section)
                    .child(friends_section);
            }

            if created.is_some() || joined.is_some() {
                let mut cols = div().flex().items_start().gap(px(32.0));
                if let Some(c) = created {
                    cols = cols.child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(2.0))
                            .child(
                                div()
                                    .text_color(rgb(palette.text_muted))
                                    .text_size(px(10.0))
                                    .font_weight(FontWeight::BOLD)
                                    .child("NO ZEROVC"),
                            )
                            .child(
                                div()
                                    .text_color(rgb(palette.text_primary))
                                    .text_xs()
                                    .font_weight(FontWeight::MEDIUM)
                                    .child(c),
                            ),
                    );
                }
                if let Some(j) = joined {
                    let (g_name, g_icon) = active_guild_meta
                        .unwrap_or_else(|| ("SERVIDOR".to_string(), None));
                    let mut guild_col = div().flex().items_center().gap(px(8.0));
                    if let Some(icon_url) = g_icon.as_deref().filter(|s| !s.is_empty()) {
                        let resolved = avatar_uri_for_size(&resolve_media_url(&base_url, icon_url), 24.0);
                        guild_col = guild_col.child(
                            div()
                                .w(px(24.0))
                                .h(px(24.0))
                                .rounded(px(6.0))
                                .overflow_hidden()
                                .child(
                                    img(resolved)
                                        .size_full()
                                        .rounded(px(6.0))
                                        .object_fit(ObjectFit::Fill),
                                ),
                        );
                    }
                    guild_col = guild_col.child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(2.0))
                            .child(
                                div()
                                    .text_color(rgb(palette.text_muted))
                                    .text_size(px(10.0))
                                    .font_weight(FontWeight::BOLD)
                                    .child(g_name.to_uppercase()),
                            )
                            .child(
                                div()
                                    .text_color(rgb(palette.text_primary))
                                    .text_xs()
                                    .font_weight(FontWeight::MEDIUM)
                                    .child(j),
                            ),
                    );
                    cols = cols.child(guild_col);
                }

                scroll_body = scroll_body.child(
                    div()
                        .pt(px(4.0))
                        .flex()
                        .flex_col()
                        .gap(px(6.0))
                        .child(
                            div()
                                .text_color(rgb(palette.text_muted))
                                .text_size(px(10.0))
                                .font_weight(FontWeight::BOLD)
                                .child("MEMBRO DESDE"),
                        )
                        .child(cols),
                );
            }
        } else {
            if let Some(c) = created {
                scroll_body = scroll_body.child(
                    div()
                        .pt(px(4.0))
                        .text_color(rgb(palette.text_muted))
                        .text_xs()
                        .child(format!("Membro desde {c}")),
                );
            }

            if !is_me && (self.mutual_guilds_count > 0 || self.mutual_friends_count > 0) {
                scroll_body = scroll_body.child(
                    div()
                        .text_color(rgb(palette.text_muted))
                        .text_xs()
                        .child(format!(
                            "{} servidor(es) em comum • {} amigo(s) em comum",
                            self.mutual_guilds_count, self.mutual_friends_count
                        )),
                );
            }
        }

        if let Some(err) = &self.action_error {
            scroll_body = scroll_body.child(
                div()
                    .p(px(10.0))
                    .rounded(px(6.0))
                    .bg(rgba(0xda373c22))
                    .text_color(rgb(DND_RED))
                    .text_xs()
                    .child(err.clone()),
            );
        }

        let card_w = if self.is_focus { 560.0 } else { 340.0 };
        let card_max_h = if self.is_focus { 640.0 } else { 560.0 };

        let mut card = div()
            .id("user-profile-modal-card")
            .track_focus(&self.card_focus)
            .w(px(card_w))
            .max_h(px(card_max_h))
            .rounded(px(16.0))
            .bg(rgb(palette.bg_darker))
            .border_1()
            .border_color(rgba(palette.border_subtle))
            .shadow_lg()
            .overflow_hidden()
            .flex()
            .flex_col()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, _, cx| {
                if ev.keystroke.key == "escape" {
                    this.bridge.update(cx, |b, cx| b.close_modal(cx));
                }
            }))
            .child(banner)
            .child(avatar_row)
            .child(scroll_body);

        if !self.is_focus && !is_me && self.user.is_bot != Some(true) {
            let dm_focused = self.dm_input_focus.is_focused(window);
            let is_empty = self.quick_dm_input.is_empty();
            let placeholder = format!("Enviar mensagem para @{}...", self.user.username);
            let input_text = if self.is_sending_dm {
                "Enviando...".to_string()
            } else if is_empty {
                placeholder
            } else {
                self.quick_dm_input.clone()
            };
            let has_text = !self.quick_dm_input.trim().is_empty() && !self.is_sending_dm;

            card = card.child(
                div()
                    .px(px(16.0))
                    .pt(px(8.0))
                    .pb(px(14.0))
                    .border_t_1()
                    .border_color(rgba(palette.border_subtle))
                    .flex_shrink_0()
                    .child(
                        div()
                            .id("profile-quick-dm-input")
                            .track_focus(&self.dm_input_focus)
                            .h(px(36.0))
                            .px(px(10.0))
                            .rounded(px(8.0))
                            .bg(rgb(palette.bg_darkest))
                            .border_1()
                            .border_color(if dm_focused {
                                rgb(palette.brand)
                            } else {
                                rgba(palette.border_subtle)
                            })
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .cursor_text()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, window, cx| {
                                    cx.stop_propagation();
                                    window.focus(&this.dm_input_focus);
                                    cx.notify();
                                }),
                            )
                            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, _, cx| {
                                if ev.keystroke.key == "escape" {
                                    this.bridge.update(cx, |b, cx| b.close_modal(cx));
                                    return;
                                }
                                if this.is_sending_dm {
                                    return;
                                }
                                let clipboard_text =
                                    cx.read_from_clipboard().and_then(|item| item.text());
                                if handle_text_input_key_with_clipboard(
                                    &mut this.quick_dm_input,
                                    ev,
                                    2000,
                                    clipboard_text.as_deref(),
                                ) {
                                    this.send_quick_dm(cx);
                                } else {
                                    cx.notify();
                                }
                            }))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_xs()
                                    .text_color(if is_empty || self.is_sending_dm {
                                        rgb(palette.text_muted)
                                    } else {
                                        rgb(palette.text_primary)
                                    })
                                    .truncate()
                                    .child(input_text),
                            )
                            .child(
                                div()
                                    .id("profile-quick-dm-send")
                                    .w(px(22.0))
                                    .h(px(22.0))
                                    .rounded(px(5.0))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .when(has_text, |d| {
                                        d.cursor_pointer()
                                            .hover(|s| s.bg(rgb(palette.bg_hover)))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.send_quick_dm(cx);
                                            }))
                                    })
                                    .child(svg_icon(
                                        "icons/send.svg",
                                        13.0,
                                        if has_text {
                                            rgb(palette.brand)
                                        } else {
                                            rgb(palette.text_muted)
                                        },
                                    )),
                            ),
                    ),
            );
        }

        card
    }
}
