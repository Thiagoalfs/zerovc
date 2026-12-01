use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use gpui::prelude::FluentBuilder;
use gpui::{
    div, img, px, rgb, rgba, Context, Div, Entity, FontWeight, InteractiveElement, IntoElement,
    MouseButton, ObjectFit, ParentElement, Render, StatefulInteractiveElement, Styled,
    StyledImage, Subscription, Window,
};
use zerovc_core::types::{ActivityType, CustomActivity, Friendship, Role, User, UserStatus};

use crate::bridge::{ActiveModal, AppBridge};
use crate::theme::{
    avatar_accent, avatar_circle, pill_badge, resolve_media_url, status_color, status_label,
    BG_ACTIVE, BG_DARK, BG_DARKER, BG_DARKEST, BG_ELEVATED, BG_HOVER, BORDER_SUBTLE, BRAND,
    BRAND_HOVER, DND_RED, SPEAKING_GREEN, TEXT_MUTED, TEXT_PRIMARY, TEXT_SECONDARY,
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
    emoji: Option<String>,
    icon_url: Option<String>,
    start_time: Option<i64>,
}

pub struct UserProfileModal {
    bridge: Entity<AppBridge>,
    user: User,
    joined_at: Option<String>,
    mutual_guilds_count: usize,
    mutual_friends_count: usize,
    is_blocking: bool,
    action_error: Option<String>,
    _sub: Subscription,
}

impl UserProfileModal {
    pub fn new(bridge: Entity<AppBridge>, user: User, cx: &mut Context<Self>) -> Self {
        let (core, rt, guild_id) = {
            let b = bridge.read(cx);
            (
                Arc::clone(&b.core),
                b.rt.clone(),
                b.active_guild().map(|g| g.id.clone()),
            )
        };

        let uid = user.id.clone();
        let task = rt.spawn(async move {
            core.api()
                .get_user_profile(&uid, guild_id.as_deref())
                .await
                .map_err(|e| e.to_string())
        });

        cx.spawn(async move |this, cx| {
            if let Ok(Ok(profile)) = task.await {
                let _ = this.update(cx, |modal, cx| {
                    // Merge enriched fields while keeping any fresher presence fields
                    if profile.user.banner_url.is_some() {
                        modal.user.banner_url = profile.user.banner_url;
                    }
                    if profile.user.bio.is_some() {
                        modal.user.bio = profile.user.bio;
                    }
                    if profile.user.created_at.is_some() {
                        modal.user.created_at = profile.user.created_at;
                    }
                    if profile.user.roles.as_ref().is_some_and(|r| !r.is_empty()) {
                        modal.user.roles = profile.user.roles;
                    }
                    if profile.joined_at.is_some() {
                        modal.joined_at = profile.joined_at;
                    }
                    modal.mutual_guilds_count = profile.mutual_guilds.len();
                    modal.mutual_friends_count = profile.mutual_friends.len();
                    cx.notify();
                });
            }
        })
        .detach();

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

        Self {
            bridge,
            user,
            joined_at: None,
            mutual_guilds_count: 0,
            mutual_friends_count: 0,
            is_blocking: false,
            action_error: None,
            _sub: sub,
        }
    }

    fn find_live_user(b: &AppBridge, user_id: &str) -> Option<User> {
        if let Some(me) = &b.snapshot.current_user {
            if me.id == user_id {
                return Some(me.clone());
            }
        }
        for g in &b.snapshot.guilds {
            if let Some(m) = g.members.iter().find(|m| m.id == user_id) {
                return Some(m.clone());
            }
        }
        for dm in &b.snapshot.dm_rooms {
            if dm.recipient.id == user_id {
                return Some(dm.recipient.clone());
            }
        }
        None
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

    fn toggle_block_user(&mut self, currently_blocked: bool, cx: &mut Context<Self>) {
        if currently_blocked {
            let uid = self.user.id.clone();
            self.bridge.update(cx, |b, cx| b.unblock_user(uid, cx));
            return;
        }
        if self.is_blocking {
            return;
        }
        self.is_blocking = true;
        self.action_error = None;
        cx.notify();

        let (core, rt) = {
            let b = self.bridge.read(cx);
            (Arc::clone(&b.core), b.rt.clone())
        };
        let uid = self.user.id.clone();

        let task = rt.spawn(async move {
            core.api()
                .block_user(&uid)
                .await
                .map_err(|e| e.to_string())?;
            let _ = core.hydrate().await;
            Ok::<(), String>(())
        });

        cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |modal, cx| {
                modal.is_blocking = false;
                match res {
                    Ok(Ok(())) => {
                        modal.bridge.update(cx, |b, cx| {
                            b.refresh_friends(cx);
                            b.refresh_blocked_users(cx);
                        });
                    }
                    Ok(Err(err)) => modal.action_error = Some(err),
                    Err(err) => modal.action_error = Some(err.to_string()),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn resolve_roles(&self, cx: &Context<Self>) -> Vec<Role> {
        if let Some(roles) = &self.user.roles {
            if !roles.is_empty() {
                return roles.clone();
            }
        }
        let b = self.bridge.read(cx);
        if let Some(guild) = b.active_guild() {
            if let Some(member) = guild.members.iter().find(|m| m.id == self.user.id) {
                if let Some(roles) = &member.roles {
                    return roles.clone();
                }
            }
        }
        Vec::new()
    }

    fn resolve_activity(&self, is_me: bool, cx: &Context<Self>) -> Option<DisplayActivity> {
        if self.user.status == UserStatus::Offline {
            return None;
        }
        if let Some(act) = &self.user.custom_activity {
            return Some(Self::from_custom_activity(act));
        }
        if is_me && self.user.show_activity_status != Some(false) {
            let b = self.bridge.read(cx);
            if let Some(det) = &b.detected_activity {
                let header = match det.activity_type.as_str() {
                    "listening" => "OUVINDO",
                    "watching" => "ASSISTINDO",
                    "streaming" => "TRANSMITINDO",
                    _ => "JOGANDO",
                };
                return Some(DisplayActivity {
                    header,
                    name: det.name.clone(),
                    details: det.details.clone(),
                    state: None,
                    emoji: None,
                    icon_url: det.icon_url.clone(),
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
            emoji: act.emoji.clone(),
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

    fn parse_hex_color(raw: &str) -> u32 {
        let trimmed = raw.trim().trim_start_matches('#');
        if trimmed.len() == 6 {
            u32::from_str_radix(trimmed, 16).unwrap_or(BRAND)
        } else {
            BRAND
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

    fn render_activity_card(act: DisplayActivity, base_url: &str) -> Div {
        let elapsed = Self::format_elapsed(act.start_time);

        let icon_el: Div = if let Some(url) = act
            .icon_url
            .as_deref()
            .map(str::trim)
            .filter(|u| !u.is_empty())
        {
            // Activity icon WITHOUT border/padding box
            let resolved = resolve_media_url(base_url, url);
            div().w(px(44.0)).h(px(44.0)).flex_shrink_0().child(
                img(resolved)
                    .size_full()
                    .rounded_xl()
                    .object_fit(ObjectFit::Cover),
            )
        } else {
            div()
                .w(px(44.0))
                .h(px(44.0))
                .rounded_xl()
                .bg(rgb(BG_ELEVATED))
                .flex_shrink_0()
                .flex()
                .items_center()
                .justify_center()
                .text_base()
                .child(act.emoji.clone().unwrap_or_else(|| "🎮".to_string()))
        };

        let mut info = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(2.0))
            .child(
                div()
                    .text_color(rgb(TEXT_PRIMARY))
                    .text_xs()
                    .font_weight(FontWeight::BOLD)
                    .truncate()
                    .child(act.name),
            );

        if let Some(el) = elapsed {
            // Gray elapsed game time
            info = info.child(
                div()
                    .text_color(rgb(TEXT_MUTED))
                    .text_xs()
                    .truncate()
                    .child(el),
            );
        }

        if let Some(details) = act.details.filter(|d| !d.trim().is_empty()) {
            info = info.child(
                div()
                    .text_color(rgb(TEXT_SECONDARY))
                    .text_xs()
                    .truncate()
                    .child(details),
            );
        } else if let Some(state) = act.state.filter(|s| !s.trim().is_empty()) {
            info = info.child(
                div()
                    .text_color(rgb(TEXT_MUTED))
                    .text_xs()
                    .truncate()
                    .child(state),
            );
        }

        div()
            .p(px(12.0))
            .rounded(px(10.0))
            .bg(rgb(BG_DARKEST))
            .border_1()
            .border_color(rgba(BORDER_SUBTLE))
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(
                div()
                    .text_color(rgb(TEXT_MUTED))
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
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (base_url, is_me, is_speaking, is_blocked) = {
            let b = self.bridge.read(cx);
            let me = b
                .snapshot
                .current_user
                .as_ref()
                .is_some_and(|u| u.id == self.user.id);
            let speaking = b.is_user_speaking(&self.user.id);
            let blocked = b.blocked_users.iter().any(|u| u.id == self.user.id);
            (b.base_url.clone(), me, speaking, blocked)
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
        let mut banner = div()
            .relative()
            .w_full()
            .h(px(110.0))
            .bg(rgb(accent))
            .overflow_hidden()
            .flex_shrink_0();

        if let Some(banner_url) = self
            .user
            .banner_url
            .as_deref()
            .map(str::trim)
            .filter(|u| !u.is_empty())
        {
            let resolved = resolve_media_url(&base_url, banner_url);
            banner = banner.child(
                img(resolved)
                    .absolute()
                    .inset_0()
                    .size_full()
                    .object_fit(ObjectFit::Cover),
            );
        }

        banner = banner.child(
            div()
                .id("profile-modal-close")
                .absolute()
                .top(px(10.0))
                .right(px(10.0))
                .w(px(28.0))
                .h(px(28.0))
                .rounded_full()
                .bg(rgba(0x111214b3))
                .hover(|s| s.bg(rgb(BG_DARKEST)))
                .text_color(rgb(TEXT_PRIMARY))
                .text_xs()
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .on_click(cx.listener(|this, _, _, cx| {
                    this.bridge.update(cx, |b, cx| b.close_modal(cx));
                }))
                .child("✕"),
        );

        // Avatar overlapping banner bottom-left
        let avatar_row = div()
            .px(px(20.0))
            .mt(px(-42.0))
            .flex()
            .items_end()
            .justify_between()
            .child(
                div()
                    .p(px(4.0))
                    .rounded_full()
                    .bg(rgb(BG_DARK))
                    .child(avatar_circle(
                        &display_name,
                        self.user.avatar_url.as_deref(),
                        80.0,
                        is_speaking,
                        Some(self.user.status),
                    )),
            )
            .child(
                div()
                    .pb(px(4.0))
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .when(self.user.is_bot == Some(true), |d| {
                        d.child(pill_badge("BOT", BRAND, TEXT_PRIMARY))
                    })
                    .child(
                        div()
                            .px(px(8.0))
                            .py(px(3.0))
                            .rounded_full()
                            .bg(rgb(BG_DARKEST))
                            .border_1()
                            .border_color(rgba(BORDER_SUBTLE))
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .child(
                                div()
                                    .w(px(8.0))
                                    .h(px(8.0))
                                    .rounded_full()
                                    .bg(status_color(self.user.status)),
                            )
                            .child(
                                div()
                                    .text_color(rgb(TEXT_SECONDARY))
                                    .text_xs()
                                    .child(status_label(self.user.status)),
                            ),
                    ),
            );

        let mut scroll_body = div()
            .id("profile-modal-scroll")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .px(px(20.0))
            .pt(px(10.0))
            .pb(px(20.0))
            .flex()
            .flex_col()
            .gap(px(14.0))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    .child(
                        div()
                            .text_color(rgb(TEXT_PRIMARY))
                            .text_lg()
                            .font_weight(FontWeight::BOLD)
                            .child(display_name),
                    )
                    .child(
                        div()
                            .text_color(rgb(TEXT_MUTED))
                            .text_xs()
                            .child(format!("@{}", self.user.username)),
                    ),
            );

        if let Some(cs) = visible_custom_status {
            scroll_body = scroll_body.child(
                div()
                    .px(px(12.0))
                    .py(px(8.0))
                    .rounded(px(8.0))
                    .bg(rgb(BG_DARKER))
                    .border_1()
                    .border_color(rgba(BORDER_SUBTLE))
                    .text_color(rgb(TEXT_PRIMARY))
                    .text_xs()
                    .child(cs),
            );
        }

        if let Some(act) = activity {
            scroll_body = scroll_body.child(Self::render_activity_card(act, &base_url));
        }

        // Bio
        let bio_text = self
            .user
            .bio
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("Sem biografia.");

        scroll_body = scroll_body.child(
            div()
                .p(px(12.0))
                .rounded(px(10.0))
                .bg(rgb(BG_DARKEST))
                .border_1()
                .border_color(rgba(BORDER_SUBTLE))
                .flex()
                .flex_col()
                .gap(px(6.0))
                .child(
                    div()
                        .text_color(rgb(TEXT_MUTED))
                        .text_xs()
                        .font_weight(FontWeight::BOLD)
                        .child("SOBRE MIM"),
                )
                .child(
                    div()
                        .text_color(rgb(TEXT_SECONDARY))
                        .text_xs()
                        .child(bio_text.to_string()),
                ),
        );

        // Roles pills
        if !roles.is_empty() {
            let mut pills = div().flex().flex_wrap().gap(px(6.0));
            for r in roles {
                let color_hex = Self::parse_hex_color(&r.color);
                pills = pills.child(
                    div()
                        .px(px(8.0))
                        .py(px(3.0))
                        .rounded_full()
                        .bg(rgb(BG_DARKER))
                        .border_1()
                        .border_color(rgba(BORDER_SUBTLE))
                        .flex()
                        .items_center()
                        .gap(px(5.0))
                        .child(
                            div()
                                .w(px(8.0))
                                .h(px(8.0))
                                .rounded_full()
                                .bg(rgb(color_hex)),
                        )
                        .child(
                            div()
                                .text_color(rgb(TEXT_PRIMARY))
                                .text_xs()
                                .font_weight(FontWeight::MEDIUM)
                                .child(r.name),
                        ),
                );
            }

            scroll_body = scroll_body.child(
                div()
                    .p(px(12.0))
                    .rounded(px(10.0))
                    .bg(rgb(BG_DARKEST))
                    .border_1()
                    .border_color(rgba(BORDER_SUBTLE))
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .child(
                        div()
                            .text_color(rgb(TEXT_MUTED))
                            .text_xs()
                            .font_weight(FontWeight::BOLD)
                            .child("CARGOS"),
                    )
                    .child(pills),
            );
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

        if created.is_some() || joined.is_some() || self.mutual_guilds_count > 0 || self.mutual_friends_count > 0 {
            let mut meta_box = div()
                .p(px(12.0))
                .rounded(px(10.0))
                .bg(rgb(BG_DARKEST))
                .border_1()
                .border_color(rgba(BORDER_SUBTLE))
                .flex()
                .flex_col()
                .gap(px(4.0));
            if let Some(c) = created {
                meta_box = meta_box.child(
                    div()
                        .text_color(rgb(TEXT_MUTED))
                        .text_xs()
                        .child(format!("Membro do ZeroVC desde {c}")),
                );
            }
            if let Some(j) = joined {
                meta_box = meta_box.child(
                    div()
                        .text_color(rgb(TEXT_MUTED))
                        .text_xs()
                        .child(format!("Entrou no servidor em {j}")),
                );
            }
            if !is_me && (self.mutual_guilds_count > 0 || self.mutual_friends_count > 0) {
                meta_box = meta_box.child(
                    div()
                        .text_color(rgb(TEXT_SECONDARY))
                        .text_xs()
                        .child(format!(
                            "{} servidor(es) em comum • {} amigo(s) em comum",
                            self.mutual_guilds_count, self.mutual_friends_count
                        )),
                );
            }
            scroll_body = scroll_body.child(meta_box);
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

        // Action Buttons
        let mut actions = div().flex().flex_wrap().gap(px(8.0)).pt(px(2.0));
        if is_me {
            actions = actions.child(
                div()
                    .id("profile-edit-self")
                    .flex_1()
                    .h(px(36.0))
                    .rounded(px(8.0))
                    .bg(rgb(BRAND))
                    .hover(|s| s.bg(rgb(BRAND_HOVER)))
                    .text_color(rgb(TEXT_PRIMARY))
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
            let uid_dm = self.user.id.clone();
            actions = actions.child(
                div()
                    .id("profile-send-dm")
                    .flex_1()
                    .min_w(px(110.0))
                    .h(px(36.0))
                    .px(px(12.0))
                    .rounded(px(8.0))
                    .bg(rgb(BRAND))
                    .hover(|s| s.bg(rgb(BRAND_HOVER)))
                    .text_color(rgb(TEXT_PRIMARY))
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
                    .child("Enviar DM"),
            );

            match relation {
                FriendRelation::Friend { friendship_id } => {
                    actions = actions.child(
                        div()
                            .id("profile-remove-friend")
                            .h(px(36.0))
                            .px(px(12.0))
                            .rounded(px(8.0))
                            .bg(rgb(BG_ELEVATED))
                            .hover(|s| s.bg(rgb(BG_HOVER)))
                            .text_color(rgb(TEXT_PRIMARY))
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let fid = friendship_id.clone();
                                this.bridge.update(cx, |b, cx| b.remove_friend(fid, cx));
                            }))
                            .child("Remover Amigo"),
                    );
                }
                FriendRelation::IncomingRequest { friendship_id } => {
                    actions = actions.child(
                        div()
                            .id("profile-accept-friend")
                            .h(px(36.0))
                            .px(px(12.0))
                            .rounded(px(8.0))
                            .bg(rgb(SPEAKING_GREEN))
                            .hover(|s| s.opacity(0.9))
                            .text_color(rgb(TEXT_PRIMARY))
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let fid = friendship_id.clone();
                                this.bridge
                                    .update(cx, |b, cx| b.accept_friend_request(fid, cx));
                            }))
                            .child("Aceitar Amigo"),
                    );
                }
                FriendRelation::OutgoingPending => {
                    actions = actions.child(
                        div()
                            .id("profile-pending-friend")
                            .h(px(36.0))
                            .px(px(12.0))
                            .rounded(px(8.0))
                            .bg(rgb(BG_ACTIVE))
                            .text_color(rgb(TEXT_MUTED))
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .flex()
                            .items_center()
                            .justify_center()
                            .child("Pedido Enviado"),
                    );
                }
                FriendRelation::None => {
                    let uname = self.user.username.clone();
                    actions = actions.child(
                        div()
                            .id("profile-add-friend")
                            .h(px(36.0))
                            .px(px(12.0))
                            .rounded(px(8.0))
                            .bg(rgb(SPEAKING_GREEN))
                            .hover(|s| s.opacity(0.9))
                            .text_color(rgb(TEXT_PRIMARY))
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
                            .child("Adicionar Amigo"),
                    );
                }
            }

            actions = actions.child(
                div()
                    .id("profile-block-toggle")
                    .h(px(36.0))
                    .px(px(12.0))
                    .rounded(px(8.0))
                    .bg(if is_blocked {
                        rgb(BG_ELEVATED)
                    } else {
                        rgba(0xda373c2e)
                    })
                    .hover(move |s| {
                        if is_blocked {
                            s.bg(rgb(BG_HOVER))
                        } else {
                            s.bg(rgb(DND_RED)).text_color(rgb(TEXT_PRIMARY))
                        }
                    })
                    .text_color(if is_blocked {
                        rgb(TEXT_PRIMARY)
                    } else {
                        rgb(DND_RED)
                    })
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.toggle_block_user(is_blocked, cx);
                    }))
                    .child(if is_blocked {
                        "Desbloquear"
                    } else if self.is_blocking {
                        "Bloqueando..."
                    } else {
                        "Bloquear"
                    }),
            );
        }

        scroll_body = scroll_body.child(actions);

        div()
            .id("user-profile-modal-card")
            .w(px(440.0))
            .max_h(px(620.0))
            .rounded(px(12.0))
            .bg(rgb(BG_DARK))
            .border_1()
            .border_color(rgba(BORDER_SUBTLE))
            .overflow_hidden()
            .flex()
            .flex_col()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(banner)
            .child(avatar_row)
            .child(scroll_body)
    }
}
