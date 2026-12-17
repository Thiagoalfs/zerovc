use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use gpui::prelude::FluentBuilder;
use gpui::{
    div, img, linear_color_stop, linear_gradient, px, rgb, rgba, AnyElement, AppContext, Context,
    Div, DragMoveEvent, Entity, FontWeight, InteractiveElement, IntoElement, MouseButton,
    MouseMoveEvent, ObjectFit, ParentElement, Render, ScrollHandle, SharedString,
    StatefulInteractiveElement, Styled, StyledImage, Subscription, Task, Window,
};
use zerovc_core::api::{ChannelPositionUpdate, UpdateProfileRequest};
use zerovc_core::state::CoreSnapshot;
use zerovc_core::types::{
    ActivityType, Channel, ChannelType, DMGroup, Guild, Role, ServerFolder, User, UserStatus,
    VoiceSession,
};
use zerovc_media::{AudioDeviceInfo, MediaBridge};

use crate::bridge::{ActiveModal, ActiveView, AppBridge, VoiceConnectionStatus};
use crate::dropdown::{DropdownOption, DropdownPlacement, SelectDropdown};
use crate::modals::context_menu::{ContextMenuAction, ContextMenuEntry};
use crate::permissions::{
    can_manage_channels, can_manage_guild, can_moderate_member, can_view_channel,
    highest_role_color, parse_role_color, BAN_MEMBERS, KICK_MEMBERS, MUTE_MEMBERS,
};
use crate::theme::{
    avatar_accent, avatar_circle, avatar_uri_for_size, initials_for, pill_badge,
    render_interactive_vertical_scrollbar, resolve_media_url, status_color, status_label, svg_icon,
    svg_icon_button, SmoothScroller, ThemePalette, VerticalScrollbarState, DND_RED, IDLE_YELLOW,
    SPEAKING_GREEN,
};

// ============================================================================
// ServerList (72px leftmost guild rail)
// ============================================================================

struct RailTooltip {
    text: String,
    palette: ThemePalette,
}

impl Render for RailTooltip {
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
            .child(self.text.clone())
    }
}

#[derive(Clone)]
struct DraggedGuild {
    guild_id: String,
    name: String,
    icon_url: Option<String>,
    accent: u32,
}

struct DraggedGuildGhost {
    name: String,
    icon_url: Option<String>,
    accent: u32,
}

impl Render for DraggedGuildGhost {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let mut box_el = div()
            .w(px(48.0))
            .h(px(48.0))
            .rounded(px(16.0))
            .bg(rgb(self.accent))
            .border_2()
            .border_color(rgba(0xffffff66))
            .overflow_hidden()
            .opacity(0.9)
            .flex()
            .items_center()
            .justify_center()
            .text_sm()
            .font_weight(FontWeight::BOLD)
            .text_color(rgb(0xffffff));

        if let Some(ref url) = self.icon_url {
            box_el = box_el.child(
                img(avatar_uri_for_size(url, 96.0))
                    .size_full()
                    .object_fit(ObjectFit::Cover),
            );
        } else {
            box_el = box_el.child(initials_for(&self.name));
        }
        box_el
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DropZone {
    Top,
    Center,
    Bottom,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum ServerDropTarget {
    Guild {
        id: String,
        folder_id: Option<String>,
        zone: DropZone,
    },
    Folder(String),
    Root,
}

fn apply_server_drop(
    src_guild_id: &str,
    target: &ServerDropTarget,
    folders: &[ServerFolder],
    positions: &[String],
    all_guild_ids: &[String],
) -> (Vec<ServerFolder>, Vec<String>) {
    let base_positions: Vec<String> = if positions.is_empty() {
        all_guild_ids.to_vec()
    } else {
        positions.to_vec()
    };

    let remove_from_folders = |list: &[ServerFolder], remove_ids: &[&str]| -> Vec<ServerFolder> {
        list.iter()
            .map(|f| {
                let mut f = f.clone();
                f.guild_ids.retain(|id| !remove_ids.contains(&id.as_str()));
                f
            })
            .filter(|f| f.guild_ids.len() > 1)
            .collect()
    };

    let src_folder_id = folders
        .iter()
        .find(|f| f.guild_ids.iter().any(|id| id == src_guild_id))
        .map(|f| f.id.clone());

    match target {
        ServerDropTarget::Root => {
            let clean_folders = remove_from_folders(folders, &[src_guild_id]);
            let mut next_pos: Vec<String> = base_positions
                .into_iter()
                .filter(|id| id != src_guild_id)
                .collect();
            next_pos.push(src_guild_id.to_string());
            (clean_folders, next_pos)
        }
        ServerDropTarget::Folder(folder_id) => {
            let mut clean_folders = remove_from_folders(folders, &[src_guild_id]);
            for f in &mut clean_folders {
                if &f.id == folder_id {
                    if !f.guild_ids.iter().any(|id| id == src_guild_id) {
                        f.guild_ids.push(src_guild_id.to_string());
                    }
                    f.is_collapsed = Some(false);
                }
            }
            (clean_folders, base_positions)
        }
        ServerDropTarget::Guild {
            id: target_id,
            folder_id: target_folder_id,
            zone,
        } => {
            if src_guild_id == target_id {
                return (folders.to_vec(), base_positions);
            }

            // Center drop onto a guild inside a folder -> join that folder
            if *zone == DropZone::Center {
                if let Some(tfid) = target_folder_id {
                    return apply_server_drop(
                        src_guild_id,
                        &ServerDropTarget::Folder(tfid.clone()),
                        folders,
                        &base_positions,
                        all_guild_ids,
                    );
                }
                // Center drop onto standalone guild -> create a new folder
                let mut clean_folders = remove_from_folders(folders, &[src_guild_id, target_id]);
                let ts = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .map(|d| d.as_millis())
                    .unwrap_or(0);
                clean_folders.push(ServerFolder {
                    id: format!("folder-{ts}"),
                    name: "Pasta de Servidores".to_string(),
                    color: None,
                    guild_ids: vec![target_id.clone(), src_guild_id.to_string()],
                    is_collapsed: Some(false),
                });
                return (clean_folders, base_positions);
            }

            // Top/bottom inside the same folder -> reorder within folder
            if let (Some(sfid), Some(tfid)) = (src_folder_id.as_deref(), target_folder_id.as_deref())
            {
                if sfid == tfid {
                    let updated: Vec<ServerFolder> = folders
                        .iter()
                        .map(|f| {
                            if f.id != sfid {
                                return f.clone();
                            }
                            let mut f = f.clone();
                            f.guild_ids.retain(|id| id != src_guild_id);
                            let idx = f
                                .guild_ids
                                .iter()
                                .position(|id| id == target_id)
                                .unwrap_or(f.guild_ids.len());
                            let insert_idx = if *zone == DropZone::Bottom {
                                (idx + 1).min(f.guild_ids.len())
                            } else {
                                idx
                            };
                            f.guild_ids.insert(insert_idx, src_guild_id.to_string());
                            f
                        })
                        .collect();
                    return (updated, base_positions);
                }
            }

            // Top/bottom on standalone guild or outside source folder -> pull out & reorder
            let clean_folders = remove_from_folders(folders, &[src_guild_id]);
            let mut next_pos: Vec<String> = base_positions
                .into_iter()
                .filter(|id| id != src_guild_id)
                .collect();
            let insert_idx = match next_pos.iter().position(|id| id == target_id) {
                Some(idx) => {
                    if *zone == DropZone::Bottom {
                        (idx + 1).min(next_pos.len())
                    } else {
                        idx
                    }
                }
                None => next_pos.len(),
            };
            next_pos.insert(insert_idx, src_guild_id.to_string());
            (clean_folders, next_pos)
        }
    }
}

pub struct ServerList {
    bridge: Entity<AppBridge>,
    folders: Vec<ServerFolder>,
    guild_positions: Vec<String>,
    hydrated_user_id: Option<String>,
    drag_over: Option<ServerDropTarget>,
    scroll_handle: ScrollHandle,
    smooth_scroll: SmoothScroller,
    _sync_task: Option<Task<()>>,
    _sub: Subscription,
}

impl ServerList {
    pub fn new(bridge: Entity<AppBridge>, cx: &mut Context<Self>) -> Self {
        let sub = cx.observe(&bridge, |this, _, cx| {
            this.hydrate_from_user(cx);
            cx.notify();
        });
        let mut list = Self {
            bridge,
            folders: Vec::new(),
            guild_positions: Vec::new(),
            hydrated_user_id: None,
            drag_over: None,
            scroll_handle: ScrollHandle::new(),
            smooth_scroll: SmoothScroller::default(),
            _sync_task: None,
            _sub: sub,
        };
        list.hydrate_from_user(cx);
        list
    }

    fn hydrate_from_user(&mut self, cx: &mut Context<Self>) {
        let user = self.bridge.read(cx).snapshot.current_user.clone();
        let uid = user.as_ref().map(|u| u.id.clone());
        if uid == self.hydrated_user_id {
            return;
        }
        self.hydrated_user_id = uid;
        if let Some(u) = user {
            self.folders = u.server_folders.unwrap_or_default();
            self.guild_positions = u.guild_positions.unwrap_or_default();
        } else {
            self.folders.clear();
            self.guild_positions.clear();
        }
    }

    fn sync_folders_and_positions(
        &mut self,
        new_folders: Vec<ServerFolder>,
        new_positions: Vec<String>,
        cx: &mut Context<Self>,
    ) {
        self.folders = new_folders.clone();
        self.guild_positions = new_positions.clone();
        cx.notify();

        let (core, rt, bridge) = {
            let b = self.bridge.read(cx);
            (Arc::clone(&b.core), b.rt.clone(), self.bridge.clone())
        };
        self._sync_task = Some(cx.spawn(async move |_this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(500))
                .await;
            let req = UpdateProfileRequest {
                server_folders: Some(new_folders),
                guild_positions: Some(new_positions),
                ..Default::default()
            };
            let handle = rt.spawn(async move { core.api().update_profile(&req).await });
            if let Ok(Ok(_)) = handle.await {
                let _ = bridge.update(cx, |b, cx| b.refresh_snapshot(cx));
            }
        }));
    }

    fn toggle_folder_collapse(&mut self, folder_id: &str, cx: &mut Context<Self>) {
        let updated: Vec<ServerFolder> = self
            .folders
            .iter()
            .map(|f| {
                if f.id == folder_id {
                    let mut f = f.clone();
                    f.is_collapsed = Some(!f.is_collapsed.unwrap_or(false));
                    f
                } else {
                    f.clone()
                }
            })
            .collect();
        let positions = self.guild_positions.clone();
        self.sync_folders_and_positions(updated, positions, cx);
    }

    fn commit_drop(
        &mut self,
        src_guild_id: &str,
        target: ServerDropTarget,
        cx: &mut Context<Self>,
    ) {
        self.drag_over = None;
        let all_guild_ids: Vec<String> = self
            .bridge
            .read(cx)
            .snapshot
            .guilds
            .iter()
            .map(|g| g.id.clone())
            .collect();
        let (next_folders, next_positions) = apply_server_drop(
            src_guild_id,
            &target,
            &self.folders,
            &self.guild_positions,
            &all_guild_ids,
        );
        self.sync_folders_and_positions(next_folders, next_positions, cx);
    }
}

impl Render for ServerList {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (
            palette,
            guilds,
            dm_rooms,
            dm_groups,
            incoming_requests,
            self_id,
            active_view,
            selected_guild_id,
            read_states,
            base_url,
        ) = {
            let b = self.bridge.read(cx);
            (
                b.palette(),
                b.snapshot.guilds.clone(),
                b.snapshot.dm_rooms.clone(),
                b.snapshot.dm_groups.clone(),
                b.snapshot.incoming_friends.len() as u32,
                b.snapshot
                    .current_user
                    .as_ref()
                    .map(|u| u.id.clone())
                    .unwrap_or_default(),
                b.active_view.clone(),
                b.selected_guild_id.clone(),
                b.snapshot.read_states.clone(),
                b.base_url.clone(),
            )
        };

        let is_home_active = matches!(
            active_view,
            ActiveView::Home | ActiveView::Dm { .. } | ActiveView::DmGroup { .. }
        );

        let total_unread_dms: u32 = dm_rooms
            .iter()
            .filter_map(|r| read_states.get(&r.id))
            .map(|r| r.unread_count)
            .sum::<u32>()
            + dm_groups
                .iter()
                .filter_map(|g| read_states.get(&g.id))
                .map(|r| r.unread_count)
                .sum::<u32>();
        let home_unread = total_unread_dms + incoming_requests;

        let bridge_home = self.bridge.clone();
        let bridge_create = self.bridge.clone();

        let mut list = div()
            .id("server-list-scroll")
            .track_scroll(&self.scroll_handle)
            .w(px(72.0))
            .h_full()
            .bg(rgb(palette.bg_darker))
            .border_r_1()
            .border_color(rgba(palette.border_subtle))
            .py(px(12.0))
            .flex()
            .flex_col()
            .items_center()
            .gap(px(8.0))
            .pb(px(76.0))
            .overflow_y_scroll()
            .on_scroll_wheel(cx.listener(|this, ev, window, cx| {
                SmoothScroller::handle_wheel(
                    this,
                    ev,
                    window,
                    cx,
                    |s| &mut s.smooth_scroll,
                    |s| &s.scroll_handle,
                    None,
                );
            }))
            .on_drop(cx.listener(|this, dragged: &DraggedGuild, _, cx| {
                this.commit_drop(&dragged.guild_id, ServerDropTarget::Root, cx);
            }))
            .child(render_rail_item(
                "rail-home-btn",
                svg_icon("icons/message-square.svg", 20.0, rgb(palette.text_primary))
                    .into_any_element(),
                None,
                Some("Mensagens Diretas".to_string()),
                is_home_active,
                home_unread,
                if is_home_active {
                    palette.brand
                } else {
                    palette.bg_dark
                },
                palette,
                None,
                move |_, _, cx| {
                    bridge_home.update(cx, |b, cx| {
                        b.set_active_view(ActiveView::Home, cx);
                    });
                },
            ));

        // Unread DM rooms & DM groups right below Home
        for room in &dm_rooms {
            let unread = read_states
                .get(&room.id)
                .map(|r| r.unread_count)
                .unwrap_or(0);
            if unread == 0 {
                continue;
            }
            let rid = room.id.clone();
            let is_active = matches!(&active_view, ActiveView::Dm { room_id } if room_id == &rid);
            let name = room
                .recipient
                .display_name
                .as_deref()
                .filter(|s| !s.is_empty())
                .unwrap_or(&room.recipient.username)
                .to_string();
            let initials = initials_for(&name);
            let resolved_avatar = room
                .recipient
                .avatar_url
                .as_deref()
                .map(|u| resolve_media_url(&base_url, u));
            let bridge_dm = self.bridge.clone();
            list = list.child(render_rail_item(
                SharedString::from(format!("rail-unread-dm-{}", room.id)),
                div().child(initials).into_any_element(),
                resolved_avatar.as_deref(),
                Some(name),
                is_active,
                unread,
                palette.brand,
                palette,
                None,
                move |_, _, cx| {
                    let room_id = rid.clone();
                    bridge_dm.update(cx, |b, cx| {
                        b.set_active_view(ActiveView::Dm { room_id }, cx);
                    });
                },
            ));
        }

        for group in &dm_groups {
            let unread = read_states
                .get(&group.id)
                .map(|r| r.unread_count)
                .unwrap_or(0);
            if unread == 0 {
                continue;
            }
            let gid = group.id.clone();
            let is_active =
                matches!(&active_view, ActiveView::DmGroup { group_id } if group_id == &gid);
            let label = group
                .name
                .clone()
                .unwrap_or_else(|| "Grupo DM".to_string());
            let initials = initials_for(&label);
            let resolved_icon = group
                .icon_url
                .as_deref()
                .map(|u| resolve_media_url(&base_url, u));
            let bridge_grp = self.bridge.clone();
            list = list.child(render_rail_item(
                SharedString::from(format!("rail-unread-grp-{}", group.id)),
                div().child(initials).into_any_element(),
                resolved_icon.as_deref(),
                Some(label),
                is_active,
                unread,
                palette.brand,
                palette,
                None,
                move |_, _, cx| {
                    let group_id = gid.clone();
                    bridge_grp.update(cx, |b, cx| {
                        b.set_active_view(ActiveView::DmGroup { group_id }, cx);
                    });
                },
            ));
        }

        list = list.child(
            div()
                .w(px(32.0))
                .h(px(2.0))
                .rounded_full()
                .bg(rgba(palette.border_subtle))
                .flex_shrink_0(),
        );

        // Order guilds by guild_positions, then group into ServerFolders + standalone guilds
        let guild_map: HashMap<String, &Guild> =
            guilds.iter().map(|g| (g.id.clone(), g)).collect();
        let mut ordered_guilds: Vec<&Guild> = Vec::with_capacity(guilds.len());
        let mut seen_ids: HashSet<String> = HashSet::new();
        for gid in &self.guild_positions {
            if let Some(&g) = guild_map.get(gid) {
                if seen_ids.insert(gid.clone()) {
                    ordered_guilds.push(g);
                }
            }
        }
        for g in &guilds {
            if seen_ids.insert(g.id.clone()) {
                ordered_guilds.push(g);
            }
        }

        let render_draggable_guild =
            |guild: &Guild, folder_id: Option<String>, drag_over: &Option<ServerDropTarget>, cx: &mut Context<Self>| {
                let gid = guild.id.clone();
                let is_active = selected_guild_id.as_deref() == Some(gid.as_str())
                    || matches!(&active_view, ActiveView::GuildChannel { guild_id, .. } if guild_id == &gid);
                let unread_count: u32 = guild
                    .channels
                    .iter()
                    .filter(|c| {
                        c.channel_type != ChannelType::Category
                            && can_view_channel(guild, c, &self_id)
                    })
                    .filter_map(|c| read_states.get(&c.id))
                    .map(|r| r.unread_count)
                    .sum();
                let initials = initials_for(&guild.name);
                let accent = if is_active {
                    palette.brand
                } else {
                    avatar_accent(&guild.name)
                };
                let bridge_click = self.bridge.clone();
                let resolved_icon = guild
                    .icon_url
                    .as_deref()
                    .map(|u| resolve_media_url(&base_url, u));
                let can_leave = guild.owner_id != self_id;
                let can_manage_ch = can_manage_channels(guild, &self_id);
                let can_manage_srv = can_manage_guild(guild, &self_id);

                let active_zone = match drag_over {
                    Some(ServerDropTarget::Guild { id, zone, .. }) if id == &gid => Some(*zone),
                    _ => None,
                };

                let drag_payload = DraggedGuild {
                    guild_id: gid.clone(),
                    name: guild.name.clone(),
                    icon_url: resolved_icon.clone(),
                    accent,
                };
                let gid_move = gid.clone();
                let fid_move = folder_id.clone();
                let gid_drop = gid.clone();
                let fid_drop = folder_id.clone();
                let gid_click = gid.clone();

                let item = render_rail_item(
                    SharedString::from(format!("rail-guild-{}", guild.id)),
                    div().child(initials).into_any_element(),
                    resolved_icon.as_deref(),
                    Some(guild.name.clone()),
                    is_active,
                    unread_count,
                    accent,
                    palette,
                    Some((
                        gid.clone(),
                        can_manage_srv,
                        can_manage_ch,
                        can_leave,
                        self.bridge.clone(),
                    )),
                    move |_, _, cx| {
                        let gid_clone = gid_click.clone();
                        bridge_click.update(cx, |b, cx| {
                            b.select_guild(gid_clone, cx);
                        });
                    },
                );

                div()
                    .id(SharedString::from(format!("rail-guild-dnd-{}", guild.id)))
                    .relative()
                    .w_full()
                    .flex()
                    .flex_col()
                    .items_center()
                    .on_drag(drag_payload, |dragged, _offset, _window, cx| {
                        cx.new(|_| DraggedGuildGhost {
                            name: dragged.name.clone(),
                            icon_url: dragged.icon_url.clone(),
                            accent: dragged.accent,
                        })
                    })
                    .on_drag_move(cx.listener(
                        move |this, ev: &DragMoveEvent<DraggedGuild>, _, cx| {
                            if !ev.bounds.contains(&ev.event.position) {
                                return;
                            }
                            let dragged = ev.drag(cx);
                            if dragged.guild_id == gid_move {
                                return;
                            }
                            let h = f32::from(ev.bounds.size.height).max(1.0);
                            let rel_y = f32::from(ev.event.position.y - ev.bounds.origin.y);
                            let zone = if rel_y < h * 0.28 {
                                DropZone::Top
                            } else if rel_y > h * 0.72 {
                                DropZone::Bottom
                            } else {
                                DropZone::Center
                            };
                            let next = ServerDropTarget::Guild {
                                id: gid_move.clone(),
                                folder_id: fid_move.clone(),
                                zone,
                            };
                            if this.drag_over.as_ref() != Some(&next) {
                                this.drag_over = Some(next);
                                cx.notify();
                            }
                        },
                    ))
                    .on_drop(cx.listener(move |this, dragged: &DraggedGuild, _, cx| {
                        cx.stop_propagation();
                        let zone = match &this.drag_over {
                            Some(ServerDropTarget::Guild { id, zone, .. }) if id == &gid_drop => {
                                *zone
                            }
                            _ => DropZone::Bottom,
                        };
                        this.commit_drop(
                            &dragged.guild_id,
                            ServerDropTarget::Guild {
                                id: gid_drop.clone(),
                                folder_id: fid_drop.clone(),
                                zone,
                            },
                            cx,
                        );
                    }))
                    .when(active_zone == Some(DropZone::Top), |el| {
                        el.child(
                            div()
                                .absolute()
                                .top(px(-5.0))
                                .w(px(40.0))
                                .h(px(3.0))
                                .rounded_full()
                                .bg(rgb(palette.brand)),
                        )
                    })
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .justify_center()
                            .when(active_zone == Some(DropZone::Center), |el| {
                                el.rounded(px(18.0))
                                    .border_2()
                                    .border_color(rgb(palette.brand))
                            })
                            .child(item),
                    )
                    .when(active_zone == Some(DropZone::Bottom), |el| {
                        el.child(
                            div()
                                .absolute()
                                .bottom(px(-5.0))
                                .w(px(40.0))
                                .h(px(3.0))
                                .rounded_full()
                                .bg(rgb(palette.brand)),
                        )
                    })
            };

        let mut handled_guild_ids: HashSet<String> = HashSet::new();
        let folders_snapshot = self.folders.clone();
        let drag_over_snapshot = self.drag_over.clone();

        for folder in &folders_snapshot {
            let valid_guilds: Vec<&Guild> = folder
                .guild_ids
                .iter()
                .filter_map(|gid| guild_map.get(gid).copied())
                .collect();
            if valid_guilds.is_empty() {
                continue;
            }
            for g in &valid_guilds {
                handled_guild_ids.insert(g.id.clone());
            }

            let is_collapsed = folder.is_collapsed.unwrap_or(false);
            let fid_click = folder.id.clone();
            let fid_move = folder.id.clone();
            let fid_drop = folder.id.clone();
            let is_folder_target = matches!(
                &drag_over_snapshot,
                Some(ServerDropTarget::Folder(id)) if id == &folder.id
            );

            // 2x2 mini-preview inside folder header
            let mut mini_grid = div()
                .w(px(36.0))
                .h(px(36.0))
                .flex()
                .flex_wrap()
                .items_center()
                .justify_center()
                .gap(px(2.0));
            for g in valid_guilds.iter().take(4) {
                let mini_icon = g
                    .icon_url
                    .as_deref()
                    .map(|u| resolve_media_url(&base_url, u));
                let mut cell = div()
                    .w(px(16.0))
                    .h(px(16.0))
                    .rounded(px(5.0))
                    .bg(rgb(avatar_accent(&g.name)))
                    .overflow_hidden()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(8.0))
                    .font_weight(FontWeight::BOLD)
                    .text_color(rgb(palette.text_primary));
                if let Some(ref url) = mini_icon {
                    cell = cell.child(
                        img(avatar_uri_for_size(url, 32.0))
                            .size_full()
                            .object_fit(ObjectFit::Cover),
                    );
                } else {
                    cell = cell.child(initials_for(&g.name));
                }
                mini_grid = mini_grid.child(cell);
            }

            let folder_header = div()
                .id(SharedString::from(format!("rail-folder-{}", folder.id)))
                .w(px(48.0))
                .h(px(48.0))
                .rounded(px(16.0))
                .bg(rgba((palette.brand << 8) | 0x26))
                .border_2()
                .border_color(if is_folder_target {
                    rgb(palette.brand)
                } else {
                    rgba(0x00000000)
                })
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.toggle_folder_collapse(&fid_click, cx);
                }))
                .on_drag_move(cx.listener(
                    move |this, ev: &DragMoveEvent<DraggedGuild>, _, cx| {
                        if !ev.bounds.contains(&ev.event.position) {
                            return;
                        }
                        let next = ServerDropTarget::Folder(fid_move.clone());
                        if this.drag_over.as_ref() != Some(&next) {
                            this.drag_over = Some(next);
                            cx.notify();
                        }
                    },
                ))
                .on_drop(cx.listener(move |this, dragged: &DraggedGuild, _, cx| {
                    cx.stop_propagation();
                    this.commit_drop(
                        &dragged.guild_id,
                        ServerDropTarget::Folder(fid_drop.clone()),
                        cx,
                    );
                }))
                .child(mini_grid);

            let mut folder_box = div()
                .w(px(56.0))
                .py(px(4.0))
                .rounded(px(18.0))
                .bg(rgba(0xffffff0a))
                .flex()
                .flex_col()
                .items_center()
                .gap(px(6.0))
                .child(folder_header);

            if !is_collapsed {
                for g in &valid_guilds {
                    folder_box = folder_box.child(render_draggable_guild(
                        g,
                        Some(folder.id.clone()),
                        &drag_over_snapshot,
                        cx,
                    ));
                }
            }

            list = list.child(folder_box);
        }

        for guild in ordered_guilds {
            if handled_guild_ids.contains(&guild.id) {
                continue;
            }
            list = list.child(render_draggable_guild(
                guild,
                None,
                &drag_over_snapshot,
                cx,
            ));
        }

        list.child(
            div()
                .id("rail-create-server")
                .w(px(48.0))
                .h(px(48.0))
                .rounded_full()
                .bg(rgb(palette.bg_dark))
                .flex_shrink_0()
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .hover(|s| {
                    s.bg(rgba((SPEAKING_GREEN << 8) | 0x26))
                        .rounded(px(16.0))
                })
                .on_click(move |_, _, cx| {
                    bridge_create.update(cx, |b, cx| {
                        b.open_modal(ActiveModal::CreateServer, cx);
                    });
                })
                .child(svg_icon("icons/plus.svg", 20.0, rgb(SPEAKING_GREEN))),
        )
    }
}

#[allow(clippy::too_many_arguments)]
fn render_rail_item(
    id: impl Into<gpui::ElementId>,
    fallback_content: AnyElement,
    icon_url: Option<&str>,
    tooltip_text: Option<String>,
    is_active: bool,
    unread_count: u32,
    bg_hex: u32,
    palette: ThemePalette,
    guild_menu: Option<(String, bool, bool, bool, Entity<AppBridge>)>,
    on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> Div {
    let icon_radius = if is_active { px(16.0) } else { px(24.0) };
    let mut icon_box = div()
        .id(id)
        .w(px(48.0))
        .h(px(48.0))
        .rounded(icon_radius)
        .bg(rgb(bg_hex))
        .overflow_hidden()
        .relative()
        .flex()
        .items_center()
        .justify_center()
        .text_color(rgb(palette.text_primary))
        .text_sm()
        .font_weight(FontWeight::BOLD)
        .cursor_pointer()
        .hover(move |s| s.rounded(px(16.0)).bg(rgb(palette.brand)))
        .on_click(on_click)
        .child(fallback_content);

    if let Some(label) = tooltip_text {
        icon_box = icon_box.tooltip(move |_window, cx| {
            cx.new(|_| RailTooltip {
                text: label.clone(),
                palette,
            })
            .into()
        });
    }

    if let Some((gid, can_manage_srv, can_manage_ch, can_leave, bridge_ctx)) = guild_menu {
        icon_box = icon_box.on_mouse_down(MouseButton::Right, move |ev, _, cx| {
            cx.stop_propagation();
            let pos = ev.position;
            let mut entries = Vec::new();
            if can_manage_srv {
                entries.push(ContextMenuEntry::Item {
                    label: "Configurações do Servidor".to_string(),
                    icon: Some("icons/settings.svg"),
                    destructive: false,
                    action: ContextMenuAction::OpenServerSettings(gid.clone()),
                });
            }
            entries.push(ContextMenuEntry::Item {
                label: "Convidar Pessoas".to_string(),
                icon: Some("icons/user-plus.svg"),
                destructive: false,
                action: ContextMenuAction::OpenInvite(gid.clone()),
            });
            if can_manage_ch {
                entries.push(ContextMenuEntry::Item {
                    label: "Criar Canal".to_string(),
                    icon: Some("icons/plus.svg"),
                    destructive: false,
                    action: ContextMenuAction::OpenCreateChannel(gid.clone()),
                });
            }
            entries.push(ContextMenuEntry::Separator);
            entries.push(ContextMenuEntry::Item {
                label: "Copiar ID do Servidor".to_string(),
                icon: Some("icons/copy.svg"),
                destructive: false,
                action: ContextMenuAction::CopyText(gid.clone()),
            });
            if can_leave {
                entries.push(ContextMenuEntry::Item {
                    label: "Sair do Servidor".to_string(),
                    icon: Some("icons/external-link.svg"),
                    destructive: true,
                    action: ContextMenuAction::LeaveGuild(gid.clone()),
                });
            }
            bridge_ctx.update(cx, |b, cx| {
                b.open_context_menu((f32::from(pos.x), f32::from(pos.y)), entries, cx);
            });
        });
    }

    if let Some(url) = icon_url.map(str::trim).filter(|u| !u.is_empty()) {
        icon_box = icon_box.child(
            img(avatar_uri_for_size(url, 48.0))
                .absolute()
                .inset_0()
                .size_full()
                .rounded(icon_radius)
                .hover(|s| s.rounded(px(16.0)))
                .object_fit(ObjectFit::Fill),
        );
    }

    let mut avatar_wrap = div()
        .relative()
        .w(px(48.0))
        .h(px(48.0))
        .child(icon_box);

    if unread_count > 0 && !is_active {
        let badge_text = if unread_count > 99 {
            "99+".to_string()
        } else {
            unread_count.to_string()
        };
        avatar_wrap = avatar_wrap.child(
            div()
                .absolute()
                .bottom(px(-2.0))
                .right(px(-2.0))
                .min_w(px(18.0))
                .h(px(18.0))
                .px(px(4.0))
                .rounded_full()
                .bg(rgb(DND_RED))
                .border_2()
                .border_color(rgb(palette.bg_darkest))
                .flex()
                .items_center()
                .justify_center()
                .text_color(rgb(palette.text_primary))
                .text_size(px(10.0))
                .font_weight(FontWeight::BOLD)
                .child(badge_text),
        );
    }

    let mut row = div()
        .w_full()
        .relative()
        .flex()
        .items_center()
        .justify_center()
        .flex_shrink_0()
        .child(avatar_wrap);

    if is_active {
        row = row.child(
            div()
                .absolute()
                .left(px(0.0))
                .w(px(4.0))
                .h(px(36.0))
                .rounded_r(px(4.0))
                .bg(rgb(palette.text_primary)),
        );
    } else if unread_count > 0 {
        row = row.child(
            div()
                .absolute()
                .left(px(0.0))
                .w(px(4.0))
                .h(px(8.0))
                .rounded_r(px(4.0))
                .bg(rgb(palette.text_primary)),
        );
    }

    row
}

// ============================================================================
// ChannelList (text & voice channels grouped by category + voice participants)
// ============================================================================

#[derive(Clone)]
struct DraggedChannel {
    channel_id: String,
    guild_id: String,
    name: String,
    is_voice: bool,
}

struct DraggedChannelGhost {
    name: String,
    is_voice: bool,
}

impl Render for DraggedChannelGhost {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let palette = crate::theme::active_palette();
        div()
            .px(px(10.0))
            .py(px(6.0))
            .rounded(px(6.0))
            .bg(rgb(palette.bg_darker))
            .border_1()
            .border_color(rgba(palette.border_subtle))
            .opacity(0.92)
            .flex()
            .items_center()
            .gap(px(6.0))
            .text_xs()
            .font_weight(FontWeight::MEDIUM)
            .text_color(rgb(palette.text_primary))
            .child(svg_icon(
                if self.is_voice {
                    "icons/volume.svg"
                } else {
                    "icons/hash.svg"
                },
                14.0,
                rgb(palette.text_muted),
            ))
            .child(self.name.clone())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum ChannelDropTarget {
    Channel {
        id: String,
        category_id: Option<String>,
        bottom: bool,
    },
    Category(String),
    Root {
        top: bool,
    },
}

fn channel_sort_key(c: &Channel) -> (u8, i32) {
    (u8::from(c.channel_type == ChannelType::Voice), c.position)
}

fn compute_channel_reorder(
    dragged_id: &str,
    target: &ChannelDropTarget,
    channels: &[Channel],
) -> Vec<ChannelPositionUpdate> {
    let Some(dragged) = channels.iter().find(|c| c.id == dragged_id) else {
        return Vec::new();
    };
    if dragged.channel_type == ChannelType::Category {
        return Vec::new();
    }

    let order_chat_before_call = |list: &mut Vec<&Channel>| {
        // Stable partition: text channels first, voice channels below
        let mut texts: Vec<&Channel> = Vec::with_capacity(list.len());
        let mut voices: Vec<&Channel> = Vec::new();
        for c in list.drain(..) {
            if c.channel_type == ChannelType::Voice {
                voices.push(c);
            } else {
                texts.push(c);
            }
        }
        list.extend(texts);
        list.extend(voices);
    };

    match target {
        ChannelDropTarget::Channel {
            id: target_id,
            category_id,
            bottom,
        } => {
            if dragged_id == target_id {
                return Vec::new();
            }
            let is_root = category_id.is_none();
            let mut siblings: Vec<&Channel> = channels
                .iter()
                .filter(|c| {
                    c.channel_type != ChannelType::Category
                        && c.id != dragged_id
                        && if is_root {
                            c.category_id.is_none()
                        } else {
                            c.category_id.as_deref() == category_id.as_deref()
                        }
                })
                .collect();
            siblings.sort_by_key(|c| channel_sort_key(c));

            let insert_idx = match siblings.iter().position(|c| c.id == *target_id) {
                Some(idx) => {
                    if *bottom {
                        (idx + 1).min(siblings.len())
                    } else {
                        idx
                    }
                }
                None => siblings.len(),
            };
            siblings.insert(insert_idx, dragged);
            order_chat_before_call(&mut siblings);

            siblings
                .into_iter()
                .enumerate()
                .map(|(idx, c)| ChannelPositionUpdate {
                    id: c.id.clone(),
                    position: idx as i32,
                    category_id: category_id.clone(),
                    clear_category: is_root,
                })
                .collect()
        }
        ChannelDropTarget::Category(cat_id) => {
            let mut children: Vec<&Channel> = channels
                .iter()
                .filter(|c| {
                    c.channel_type != ChannelType::Category
                        && c.id != dragged_id
                        && c.category_id.as_deref() == Some(cat_id.as_str())
                })
                .collect();
            children.sort_by_key(|c| channel_sort_key(c));
            children.insert(0, dragged);
            order_chat_before_call(&mut children);

            children
                .into_iter()
                .enumerate()
                .map(|(idx, c)| ChannelPositionUpdate {
                    id: c.id.clone(),
                    position: idx as i32,
                    category_id: Some(cat_id.clone()),
                    clear_category: false,
                })
                .collect()
        }
        ChannelDropTarget::Root { top } => {
            let mut root_list: Vec<&Channel> = channels
                .iter()
                .filter(|c| {
                    c.channel_type != ChannelType::Category
                        && c.category_id.is_none()
                        && c.id != dragged_id
                })
                .collect();
            root_list.sort_by_key(|c| channel_sort_key(c));
            if *top {
                root_list.insert(0, dragged);
            } else {
                root_list.push(dragged);
            }
            order_chat_before_call(&mut root_list);

            root_list
                .into_iter()
                .enumerate()
                .map(|(idx, c)| ChannelPositionUpdate {
                    id: c.id.clone(),
                    position: idx as i32,
                    category_id: None,
                    clear_category: true,
                })
                .collect()
        }
    }
}

pub struct ChannelList {
    bridge: Entity<AppBridge>,
    collapsed_categories: HashSet<String>,
    show_guild_menu: bool,
    scroll_handle: ScrollHandle,
    smooth_scroll: SmoothScroller,
    scrollbar_state: VerticalScrollbarState,
    drag_over: Option<ChannelDropTarget>,
    _sub: Subscription,
    _voice_timer: Option<Task<()>>,
}

impl ChannelList {
    pub fn new(bridge: Entity<AppBridge>, cx: &mut Context<Self>) -> Self {
        let sub = cx.observe(&bridge, |this, _, cx| {
            this.sync_voice_timer(cx);
            cx.notify();
        });
        let mut list = Self {
            bridge,
            collapsed_categories: HashSet::new(),
            show_guild_menu: false,
            scroll_handle: ScrollHandle::new(),
            smooth_scroll: SmoothScroller::default(),
            scrollbar_state: VerticalScrollbarState::default(),
            drag_over: None,
            _sub: sub,
            _voice_timer: None,
        };
        list.sync_voice_timer(cx);
        list
    }

    fn commit_channel_drop(
        &mut self,
        dragged: &DraggedChannel,
        target: ChannelDropTarget,
        cx: &mut Context<Self>,
    ) {
        self.drag_over = None;
        let (updates, core, rt, bridge) = {
            let b = self.bridge.read(cx);
            let self_id = b
                .snapshot
                .current_user
                .as_ref()
                .map(|u| u.id.as_str())
                .unwrap_or("");
            let Some(guild) = b.snapshot.guilds.iter().find(|g| g.id == dragged.guild_id) else {
                return;
            };
            if !can_manage_channels(guild, self_id) {
                return;
            }
            let updates = compute_channel_reorder(&dragged.channel_id, &target, &guild.channels);
            if updates.is_empty() {
                return;
            }
            (updates, Arc::clone(&b.core), b.rt.clone(), self.bridge.clone())
        };

        // Optimistic UI update on snapshot so reorder feels instant
        let gid_opt = dragged.guild_id.clone();
        let updates_opt = updates.clone();
        self.bridge.update(cx, |b, cx| {
            if let Some(g) = b.snapshot.guilds.iter_mut().find(|g| g.id == gid_opt) {
                for u in &updates_opt {
                    if let Some(ch) = g.channels.iter_mut().find(|c| c.id == u.id) {
                        ch.position = u.position;
                        if u.clear_category {
                            ch.category_id = None;
                        } else if u.category_id.is_some() {
                            ch.category_id = u.category_id.clone();
                        }
                    }
                }
            }
            cx.notify();
        });

        let gid_req = dragged.guild_id.clone();
        cx.spawn(async move |_this, cx| {
            let handle =
                rt.spawn(async move { core.reorder_channels(&gid_req, &updates).await });
            let _ = handle.await;
            let _ = bridge.update(cx, |b, cx| b.refresh_snapshot(cx));
        })
        .detach();
    }

    fn sync_voice_timer(&mut self, cx: &mut Context<Self>) {
        let active = self.bridge.read(cx).voice_joined_at.is_some();
        if active && self._voice_timer.is_none() {
            let task = cx.spawn(async move |this, cx| loop {
                cx.background_executor()
                    .timer(Duration::from_secs(1))
                    .await;
                let keep = this
                    .update(cx, |list, cx| {
                        if list.bridge.read(cx).voice_joined_at.is_none() {
                            list._voice_timer = None;
                            return false;
                        }
                        cx.notify();
                        true
                    })
                    .unwrap_or(false);
                if !keep {
                    break;
                }
            });
            self._voice_timer = Some(task);
        } else if !active {
            self._voice_timer = None;
        }
    }

    fn format_voice_duration(joined_at: Option<std::time::Instant>) -> Option<String> {
        let elapsed = joined_at?.elapsed().as_secs();
        let mins = elapsed / 60;
        let secs = elapsed % 60;
        Some(format!("{mins:02}:{secs:02}"))
    }

    fn channel_voice_sessions(
        bridge: &AppBridge,
        channel: &Channel,
    ) -> Vec<VoiceSession> {
        let mut sessions = if let Some(list) = bridge.snapshot.voice_states_by_channel.get(&channel.id)
        {
            list.clone()
        } else {
            channel.voice_sessions.clone().unwrap_or_default()
        };

        if bridge.voice_connecting {
            if let Some(connecting_cid) = bridge.voice_connecting_channel_id.as_deref() {
                if let Some(me) = bridge.snapshot.current_user.as_ref() {
                    if connecting_cid == channel.id {
                        if !sessions.iter().any(|vs| vs.user_id == me.id) {
                            sessions.push(VoiceSession {
                                id: format!("connecting-{}", me.id),
                                channel_id: channel.id.clone(),
                                user_id: me.id.clone(),
                                user: me.clone(),
                                is_muted: bridge.snapshot.voice_muted,
                                is_deafened: bridge.snapshot.voice_deafened,
                                ..Default::default()
                            });
                        }
                    } else {
                        sessions.retain(|vs| vs.user_id != me.id);
                    }
                }
            }
        }

        sessions
    }
}

impl Render for ChannelList {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (
            palette,
            guild_opt,
            self_id,
            active_view,
            active_voice_id,
            voice_connecting,
            connecting_voice_id,
            voice_joined_at,
            read_states,
            speaking_ids,
            base_url,
        ) = {
            let b = self.bridge.read(cx);
            (
                b.palette(),
                b.active_guild().cloned(),
                b.snapshot
                    .current_user
                    .as_ref()
                    .map(|u| u.id.clone())
                    .unwrap_or_default(),
                b.active_view.clone(),
                b.snapshot.active_voice_channel_id.clone(),
                b.is_voice_connecting(),
                b.voice_connecting_channel_id.clone(),
                b.voice_joined_at,
                b.snapshot.read_states.clone(),
                b.speaking_user_ids.clone(),
                b.base_url.clone(),
            )
        };

        let Some(guild) = guild_opt else {
            return div()
                .w_full()
                .flex_1()
                .bg(rgb(palette.bg_darker))
                .p(px(16.0))
                .text_color(rgb(palette.text_muted))
                .text_sm()
                .child("Selecione um servidor");
        };

        let active_channel_id = match &active_view {
            ActiveView::GuildChannel { channel_id, .. } => Some(channel_id.as_str()),
            _ => None,
        };
        let can_manage_ch = can_manage_channels(&guild, &self_id);
        let can_manage_srv = can_manage_guild(&guild, &self_id);
        let voice_timer_str = Self::format_voice_duration(voice_joined_at);

        let bridge_invite = self.bridge.clone();
        let header_invite_btn =
            svg_icon_button("ch-invite-btn", "icons/user-plus.svg", false, false).on_click(
                move |_, _, cx| {
                    cx.stop_propagation();
                    bridge_invite.update(cx, |b, cx| {
                        b.open_modal(ActiveModal::Invite, cx);
                    });
                },
            );

        let banner_url = guild
            .banner_url
            .as_deref()
            .map(str::trim)
            .filter(|u| !u.is_empty())
            .map(|u| resolve_media_url(&base_url, u));
        let has_banner = banner_url.is_some();

        let name_trigger = div()
            .id("ch-guild-menu-trigger")
            .flex_1()
            .overflow_hidden()
            .flex()
            .items_center()
            .gap(px(6.0))
            .cursor_pointer()
            .on_click(cx.listener(|this, _, _, cx| {
                this.show_guild_menu = !this.show_guild_menu;
                cx.notify();
            }))
            .child(
                div()
                    .flex_1()
                    .overflow_hidden()
                    .text_ellipsis()
                    .whitespace_nowrap()
                    .text_color(rgb(if has_banner {
                        0xffffff
                    } else {
                        palette.text_primary
                    }))
                    .text_sm()
                    .font_weight(FontWeight::BOLD)
                    .child(guild.name.clone()),
            )
            .child(svg_icon(
                if self.show_guild_menu {
                    "icons/chevron-up.svg"
                } else {
                    "icons/chevron-down.svg"
                },
                14.0,
                rgb(if has_banner {
                    0xe5e7eb
                } else {
                    palette.text_secondary
                }),
            ));

        let header = if let Some(banner) = banner_url {
            div()
                .w_full()
                .h(px(144.0))
                .relative()
                .overflow_hidden()
                .border_b_1()
                .border_color(rgba(palette.border_subtle))
                .flex_shrink_0()
                .child(
                    img(banner)
                        .absolute()
                        .inset_0()
                        .size_full()
                        .object_fit(ObjectFit::Cover),
                )
                .child(
                    div()
                        .absolute()
                        .inset_0()
                        .bg(linear_gradient(
                            180.0,
                            linear_color_stop(rgba(0x000000cc), 0.0),
                            linear_color_stop(rgba(0x00000022), 1.0),
                        )),
                )
                .child(
                    div()
                        .relative()
                        .w_full()
                        .px(px(14.0))
                        .pt(px(10.0))
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(6.0))
                        .child(name_trigger)
                        .child(header_invite_btn),
                )
        } else {
            div()
                .w_full()
                .h(px(48.0))
                .px(px(14.0))
                .border_b_1()
                .border_color(rgba(palette.border_subtle))
                .flex()
                .items_center()
                .justify_between()
                .gap(px(6.0))
                .flex_shrink_0()
                .child(name_trigger)
                .child(header_invite_btn)
        };

        let mut categories: Vec<&Channel> = guild
            .channels
            .iter()
            .filter(|c| {
                c.channel_type == ChannelType::Category && can_view_channel(&guild, c, &self_id)
            })
            .collect();
        categories.sort_by_key(|c| c.position);

        let mut uncategorized: Vec<&Channel> = guild
            .channels
            .iter()
            .filter(|c| {
                c.channel_type != ChannelType::Category
                    && c.category_id.is_none()
                    && can_view_channel(&guild, c, &self_id)
            })
            .collect();
        uncategorized.sort_by_key(|c| channel_sort_key(c));
        let has_uncategorized = !uncategorized.is_empty();

        let mut body = div()
            .id("channel-list-scroll")
            .track_scroll(&self.scroll_handle)
            .w_full()
            .flex_1()
            .min_h_0()
            .pb(px(76.0))
            .overflow_y_scroll()
            .on_scroll_wheel(cx.listener(|this, ev, window, cx| {
                SmoothScroller::handle_wheel(
                    this,
                    ev,
                    window,
                    cx,
                    |s| &mut s.smooth_scroll,
                    |s| &s.scroll_handle,
                    None,
                );
            }))
            .when(can_manage_ch, |el| {
                el.on_drop(cx.listener(|this, dragged: &DraggedChannel, _, cx| {
                    this.commit_channel_drop(dragged, ChannelDropTarget::Root { top: false }, cx);
                }))
            })
            .px(px(8.0))
            .py(px(6.0))
            .flex()
            .flex_col()
            .gap(px(2.0));

        let drag_over_snap = if cx.has_active_drag() {
            self.drag_over.clone()
        } else {
            None
        };

        // Top root drop zone: minimal height when idle so there is no dead gap above the first category
        if can_manage_ch {
            let is_top_root =
                matches!(&drag_over_snap, Some(ChannelDropTarget::Root { top: true }));
            let top_h = if cx.has_active_drag() { 8.0 } else { 2.0 };
            body = body.child(
                div()
                    .id("ch-root-drop-top")
                    .w_full()
                    .h(px(top_h))
                    .flex()
                    .items_center()
                    .when(is_top_root, |el| {
                        el.child(
                            div()
                                .w_full()
                                .h(px(3.0))
                                .rounded_full()
                                .bg(rgb(palette.brand)),
                        )
                    })
                    .on_drag_move(cx.listener(
                        |this, ev: &DragMoveEvent<DraggedChannel>, _, cx| {
                            if !ev.bounds.contains(&ev.event.position) {
                                return;
                            }
                            let next = ChannelDropTarget::Root { top: true };
                            if this.drag_over.as_ref() != Some(&next) {
                                this.drag_over = Some(next);
                                cx.notify();
                            }
                        },
                    ))
                    .on_drop(cx.listener(|this, dragged: &DraggedChannel, _, cx| {
                        cx.stop_propagation();
                        this.commit_channel_drop(
                            dragged,
                            ChannelDropTarget::Root { top: true },
                            cx,
                        );
                    })),
            );
        }
        let wrap_draggable_channel = |ch: &Channel, block: Div, cx: &mut Context<Self>| -> Div {
            if !can_manage_ch {
                return block;
            }
            let ch_id = ch.id.clone();
            let ch_cat = ch.category_id.clone();
            let ch_id_move = ch_id.clone();
            let ch_cat_move = ch_cat.clone();
            let ch_id_drop = ch_id.clone();
            let ch_cat_drop = ch_cat.clone();
            let payload = DraggedChannel {
                channel_id: ch.id.clone(),
                guild_id: guild.id.clone(),
                name: ch.name.clone(),
                is_voice: ch.channel_type == ChannelType::Voice,
            };
            let drop_pos = match &drag_over_snap {
                Some(ChannelDropTarget::Channel { id, bottom, .. }) if id == &ch_id => {
                    Some(*bottom)
                }
                _ => None,
            };

            let in_category = ch_cat.is_some();
            let line_left = if in_category { px(12.0) } else { px(0.0) };
            let line_h = if in_category { px(2.0) } else { px(3.0) };

            div()
                .relative()
                .w_full()
                .flex()
                .flex_col()
                .child(
                    div()
                        .id(SharedString::from(format!("ch-dnd-{}", ch.id)))
                        .w_full()
                        .flex()
                        .flex_col()
                        .on_drag(payload, |dragged, _offset, _window, cx| {
                            cx.new(|_| DraggedChannelGhost {
                                name: dragged.name.clone(),
                                is_voice: dragged.is_voice,
                            })
                        })
                        .on_drag_move(cx.listener(
                            move |this, ev: &DragMoveEvent<DraggedChannel>, _, cx| {
                                if !ev.bounds.contains(&ev.event.position) {
                                    return;
                                }
                                if ev.drag(cx).channel_id == ch_id_move {
                                    return;
                                }
                                let h = f32::from(ev.bounds.size.height).max(1.0);
                                let rel_y = f32::from(ev.event.position.y - ev.bounds.origin.y);
                                let bottom = rel_y > h * 0.5;
                                let next = ChannelDropTarget::Channel {
                                    id: ch_id_move.clone(),
                                    category_id: ch_cat_move.clone(),
                                    bottom,
                                };
                                if this.drag_over.as_ref() != Some(&next) {
                                    this.drag_over = Some(next);
                                    cx.notify();
                                }
                            },
                        ))
                        .on_drop(cx.listener(move |this, dragged: &DraggedChannel, _, cx| {
                            cx.stop_propagation();
                            let bottom = match &this.drag_over {
                                Some(ChannelDropTarget::Channel { id, bottom, .. })
                                    if id == &ch_id_drop =>
                                {
                                    *bottom
                                }
                                _ => true,
                            };
                            this.commit_channel_drop(
                                dragged,
                                ChannelDropTarget::Channel {
                                    id: ch_id_drop.clone(),
                                    category_id: ch_cat_drop.clone(),
                                    bottom,
                                },
                                cx,
                            );
                        }))
                        .child(block),
                )
                .when(drop_pos == Some(false), |el| {
                    el.child(
                        div()
                            .absolute()
                            .top(px(-1.0))
                            .left(line_left)
                            .right(px(0.0))
                            .h(line_h)
                            .rounded_full()
                            .bg(rgb(palette.brand)),
                    )
                })
                .when(drop_pos == Some(true), |el| {
                    el.child(
                        div()
                            .absolute()
                            .bottom(px(-1.0))
                            .left(line_left)
                            .right(px(0.0))
                            .h(line_h)
                            .rounded_full()
                            .bg(rgb(palette.brand)),
                    )
                })
        };

        for ch in uncategorized {
            let sessions = Self::channel_voice_sessions(self.bridge.read(cx), ch);
            let block = self.render_channel_block(
                &guild,
                ch,
                &self_id,
                can_manage_ch,
                active_channel_id,
                active_voice_id.as_deref(),
                voice_connecting,
                connecting_voice_id.as_deref(),
                voice_timer_str.as_deref(),
                read_states.get(&ch.id).map(|r| r.unread_count).unwrap_or(0),
                sessions,
                &speaking_ids,
                &base_url,
                palette,
            );
            body = body.child(wrap_draggable_channel(ch, block, cx));
        }

        for (cat_idx, cat) in categories.into_iter().enumerate() {
            let is_collapsed = self.collapsed_categories.contains(&cat.id);
            let cat_id = cat.id.clone();
            let cat_id_move = cat.id.clone();
            let cat_id_drop = cat.id.clone();
            let cat_id_ctx = cat.id.clone();
            let gid_ctx = guild.id.clone();
            let bridge_cat_ctx = self.bridge.clone();
            let bridge_cat_add = self.bridge.clone();
            let is_cat_drop_target = matches!(
                &drag_over_snap,
                Some(ChannelDropTarget::Category(id)) if id == &cat.id
            );
            let cat_mt = if cat_idx == 0 && !has_uncategorized {
                px(0.0)
            } else {
                px(12.0)
            };

            let mut cat_row = div()
                .id(SharedString::from(format!("cat-header-{}", cat.id)))
                .mt(cat_mt)
                .mb(px(4.0))
                .px(px(6.0))
                .py(px(2.0))
                .rounded(px(4.0))
                .when(is_cat_drop_target, |el| {
                    el.bg(rgba((palette.brand << 8) | 0x33))
                        .border_1()
                        .border_color(rgb(palette.brand))
                })
                .when(can_manage_ch, |el| {
                    el.on_drag_move(cx.listener(
                        move |this, ev: &DragMoveEvent<DraggedChannel>, _, cx| {
                            if !ev.bounds.contains(&ev.event.position) {
                                return;
                            }
                            let next = ChannelDropTarget::Category(cat_id_move.clone());
                            if this.drag_over.as_ref() != Some(&next) {
                                this.drag_over = Some(next);
                                cx.notify();
                            }
                        },
                    ))
                    .on_drop(cx.listener(
                        move |this, dragged: &DraggedChannel, _, cx| {
                            cx.stop_propagation();
                            this.commit_channel_drop(
                                dragged,
                                ChannelDropTarget::Category(cat_id_drop.clone()),
                                cx,
                            );
                        },
                    ))
                })
                .flex()
                .items_center()
                .justify_between()
                .gap(px(4.0))
                .text_color(rgb(palette.text_muted))
                .text_size(px(11.0))
                .font_weight(FontWeight::BOLD)
                .cursor_pointer()
                .hover(move |s| s.text_color(rgb(palette.text_secondary)))
                .on_click(cx.listener(move |this, _, _, cx| {
                    if !this.collapsed_categories.remove(&cat_id) {
                        this.collapsed_categories.insert(cat_id.clone());
                    }
                    cx.notify();
                }))
                .on_mouse_down(MouseButton::Right, move |ev, _, cx| {
                    cx.stop_propagation();
                    let pos = ev.position;
                    let mut entries = Vec::new();
                    if can_manage_ch {
                        entries.push(ContextMenuEntry::Item {
                            label: "Criar Canal".to_string(),
                            icon: Some("icons/plus.svg"),
                            destructive: false,
                            action: ContextMenuAction::OpenCreateChannel(gid_ctx.clone()),
                        });
                        entries.push(ContextMenuEntry::Item {
                            label: "Configurações da Categoria".to_string(),
                            icon: Some("icons/settings.svg"),
                            destructive: false,
                            action: ContextMenuAction::OpenChannelSettings(cat_id_ctx.clone()),
                        });
                        entries.push(ContextMenuEntry::Separator);
                    }
                    entries.push(ContextMenuEntry::Item {
                        label: "Copiar ID da Categoria".to_string(),
                        icon: Some("icons/copy.svg"),
                        destructive: false,
                        action: ContextMenuAction::CopyText(cat_id_ctx.clone()),
                    });
                    bridge_cat_ctx.update(cx, |b, cx| {
                        b.open_context_menu((f32::from(pos.x), f32::from(pos.y)), entries, cx);
                    });
                })
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(4.0))
                        .flex_1()
                        .overflow_hidden()
                        .child(svg_icon(
                            if is_collapsed {
                                "icons/chevron-right.svg"
                            } else {
                                "icons/chevron-down.svg"
                            },
                            12.0,
                            rgb(palette.text_muted),
                        ))
                        .child(cat.name.to_uppercase()),
                );

            if can_manage_ch {
                cat_row = cat_row.child(
                    div()
                        .id(SharedString::from(format!("cat-add-{}", cat.id)))
                        .w(px(18.0))
                        .h(px(18.0))
                        .rounded(px(4.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .hover(move |s| s.bg(rgb(palette.bg_hover)))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(move |_, _, cx| {
                            cx.stop_propagation();
                            bridge_cat_add.update(cx, |b, cx| {
                                b.open_modal(ActiveModal::CreateChannel, cx);
                            });
                        })
                        .child(svg_icon("icons/plus.svg", 12.0, rgb(palette.text_muted))),
                );
            }

            body = body.child(cat_row);

            if !is_collapsed {
                let mut children: Vec<&Channel> = guild
                    .channels
                    .iter()
                    .filter(|c| {
                        c.channel_type != ChannelType::Category
                            && c.category_id.as_deref() == Some(cat.id.as_str())
                            && can_view_channel(&guild, c, &self_id)
                    })
                    .collect();
                children.sort_by_key(|c| channel_sort_key(c));

                for ch in children {
                    let sessions = Self::channel_voice_sessions(self.bridge.read(cx), ch);
                    let block = self.render_channel_block(
                        &guild,
                        ch,
                        &self_id,
                        can_manage_ch,
                        active_channel_id,
                        active_voice_id.as_deref(),
                        voice_connecting,
                        connecting_voice_id.as_deref(),
                        voice_timer_str.as_deref(),
                        read_states.get(&ch.id).map(|r| r.unread_count).unwrap_or(0),
                        sessions,
                        &speaking_ids,
                        &base_url,
                        palette,
                    );
                    body = body.child(wrap_draggable_channel(ch, block, cx));
                }
            }
        }

        // Bottom root drop zone: invisible hit area showing only a full-width accent line when dragging out of a category
        if can_manage_ch {
            let is_bottom_root =
                matches!(&drag_over_snap, Some(ChannelDropTarget::Root { top: false }));
            body = body.child(
                div()
                    .id("ch-root-drop-bottom")
                    .w_full()
                    .flex_1()
                    .min_h(px(48.0))
                    .mt(px(4.0))
                    .flex()
                    .items_start()
                    .when(is_bottom_root, |el| {
                        el.child(
                            div()
                                .w_full()
                                .h(px(3.0))
                                .rounded_full()
                                .bg(rgb(palette.brand)),
                        )
                    })
                    .on_drag_move(cx.listener(
                        |this, ev: &DragMoveEvent<DraggedChannel>, _, cx| {
                            if !ev.bounds.contains(&ev.event.position) {
                                return;
                            }
                            let next = ChannelDropTarget::Root { top: false };
                            if this.drag_over.as_ref() != Some(&next) {
                                this.drag_over = Some(next);
                                cx.notify();
                            }
                        },
                    ))
                    .on_drop(cx.listener(|this, dragged: &DraggedChannel, _, cx| {
                        cx.stop_propagation();
                        this.commit_channel_drop(
                            dragged,
                            ChannelDropTarget::Root { top: false },
                            cx,
                        );
                    })),
            );
        }

        let mut root = div()
            .relative()
            .w_full()
            .flex_1()
            .bg(rgb(palette.bg_darker))
            .flex()
            .flex_col()
            .overflow_hidden()
            .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _, cx| {
                if this.scrollbar_state.is_dragging()
                    && this
                        .scrollbar_state
                        .apply_drag(&this.scroll_handle, f32::from(ev.position.y))
                {
                    this.smooth_scroll.cancel();
                    cx.notify();
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    if this.scrollbar_state.end_drag() {
                        cx.notify();
                    }
                }),
            )
            .child(header)
            .child(
                div()
                    .relative()
                    .w_full()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .child(body)
                    .when_some(
                        render_interactive_vertical_scrollbar(
                            "channel-list-scrollbar",
                            &self.scroll_handle,
                            self.scrollbar_state,
                            |this: &mut Self| &mut this.scrollbar_state,
                            |this: &Self| &this.scroll_handle,
                            cx,
                        ),
                        |el, sb| el.child(sb),
                    ),
            );

        if self.show_guild_menu {
            let bridge_inv = self.bridge.clone();
            let bridge_cc = self.bridge.clone();
            let bridge_srv = self.bridge.clone();

            let mut dropdown = div()
                .id("ch-guild-dropdown")
                .absolute()
                .top(px(46.0))
                .left(px(8.0))
                .right(px(8.0))
                .occlude()
                .p(px(6.0))
                .rounded(px(8.0))
                .bg(rgb(palette.bg_darkest))
                .border_1()
                .border_color(rgba(palette.border_subtle))
                .shadow_lg()
                .flex()
                .flex_col()
                .gap(px(2.0))
                .child(
                    div()
                        .id("guild-dd-invite")
                        .w_full()
                        .px(px(8.0))
                        .py(px(6.0))
                        .rounded(px(5.0))
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .text_color(rgb(palette.brand))
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .cursor_pointer()
                        .hover(move |s| s.bg(rgb(palette.bg_hover)))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.show_guild_menu = false;
                            bridge_inv.update(cx, |b, cx| {
                                b.open_modal(ActiveModal::Invite, cx);
                            });
                            cx.notify();
                        }))
                        .child(svg_icon("icons/user-plus.svg", 14.0, rgb(palette.brand)))
                        .child("Convidar Pessoas"),
                );

            if can_manage_ch {
                dropdown = dropdown.child(
                    div()
                        .id("guild-dd-create-ch")
                        .w_full()
                        .px(px(8.0))
                        .py(px(6.0))
                        .rounded(px(5.0))
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .text_color(rgb(palette.text_primary))
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .cursor_pointer()
                        .hover(move |s| s.bg(rgb(palette.bg_hover)))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.show_guild_menu = false;
                            bridge_cc.update(cx, |b, cx| {
                                b.open_modal(ActiveModal::CreateChannel, cx);
                            });
                            cx.notify();
                        }))
                        .child(svg_icon("icons/plus.svg", 14.0, rgb(palette.text_secondary)))
                        .child("Criar Canal"),
                );
            }

            if can_manage_srv {
                dropdown = dropdown.child(
                    div()
                        .id("guild-dd-settings")
                        .w_full()
                        .px(px(8.0))
                        .py(px(6.0))
                        .rounded(px(5.0))
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .text_color(rgb(palette.text_primary))
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .cursor_pointer()
                        .hover(move |s| s.bg(rgb(palette.bg_hover)))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.show_guild_menu = false;
                            bridge_srv.update(cx, |b, cx| {
                                b.open_modal(ActiveModal::ServerSettings, cx);
                            });
                            cx.notify();
                        }))
                        .child(svg_icon(
                            "icons/settings.svg",
                            14.0,
                            rgb(palette.text_secondary),
                        ))
                        .child("Configurações do Servidor"),
                );
            }

            root = root.child(dropdown);
        }

        root
    }
}

impl ChannelList {
    #[allow(clippy::too_many_arguments)]
    fn render_channel_block(
        &self,
        guild: &Guild,
        channel: &Channel,
        self_id: &str,
        can_manage_ch: bool,
        active_channel_id: Option<&str>,
        active_voice_id: Option<&str>,
        voice_connecting: bool,
        connecting_voice_id: Option<&str>,
        voice_timer_str: Option<&str>,
        unread_count: u32,
        voice_sessions: Vec<VoiceSession>,
        speaking_ids: &[String],
        base_url: &str,
        palette: ThemePalette,
    ) -> Div {
        let is_voice = channel.channel_type == ChannelType::Voice;
        let is_connecting_voice_here =
            is_voice && voice_connecting && connecting_voice_id == Some(channel.id.as_str());
        let is_connected_voice_here =
            is_voice && !voice_connecting && active_voice_id == Some(channel.id.as_str());
        let is_selected = if is_voice {
            is_connected_voice_here || is_connecting_voice_here
        } else {
            active_channel_id == Some(channel.id.as_str())
        };
        let is_private = channel.is_private.unwrap_or(false);
        let is_unread = unread_count > 0 && !is_voice && !is_selected;

        let guild_id = guild.id.clone();
        let channel_id = channel.id.clone();
        let guild_id_ctx = guild.id.clone();
        let channel_id_ctx = channel.id.clone();
        let bridge_click = self.bridge.clone();
        let bridge_ctx = self.bridge.clone();

        let prefix_icon = if is_voice {
            "icons/volume.svg"
        } else {
            "icons/hash.svg"
        };
        let row_bg = if is_selected {
            rgb(palette.bg_active)
        } else {
            rgba(0x00000000)
        };
        let text_col = if is_selected || is_unread {
            rgb(palette.text_primary)
        } else {
            rgb(palette.text_muted)
        };

        let mut name_row = div()
            .flex()
            .items_center()
            .gap(px(8.0))
            .flex_1()
            .overflow_hidden()
            .child(svg_icon(
                prefix_icon,
                15.0,
                if is_connected_voice_here {
                    rgb(SPEAKING_GREEN)
                } else if is_connecting_voice_here {
                    rgb(IDLE_YELLOW)
                } else {
                    rgb(palette.text_muted)
                },
            ))
            .child(
                div()
                    .flex_1()
                    .overflow_hidden()
                    .text_ellipsis()
                    .whitespace_nowrap()
                    .text_color(text_col)
                    .text_sm()
                    .font_weight(if is_selected || is_unread {
                        FontWeight::SEMIBOLD
                    } else {
                        FontWeight::NORMAL
                    })
                    .child(channel.name.clone()),
            );

        if is_private {
            name_row = name_row.child(svg_icon("icons/lock.svg", 13.0, rgb(palette.text_muted)));
        }

        let mut row = div()
            .id(SharedString::from(format!("channel-row-{}", channel.id)))
            .relative()
            .w_full()
            .px(px(8.0))
            .py(px(6.0))
            .rounded(px(6.0))
            .bg(row_bg)
            .flex()
            .items_center()
            .justify_between()
            .gap(px(6.0))
            .cursor_pointer()
            .hover(move |s| s.bg(rgb(palette.bg_hover)).text_color(rgb(palette.text_primary)))
            .on_click(move |_, _, cx| {
                let cid = channel_id.clone();
                let gid = guild_id.clone();
                bridge_click.update(cx, |b, cx| {
                    if is_voice {
                        b.join_voice_channel(cid, cx);
                    } else {
                        b.set_active_view(
                            ActiveView::GuildChannel {
                                guild_id: gid,
                                channel_id: cid,
                            },
                            cx,
                        );
                    }
                });
            })
            .on_mouse_down(MouseButton::Right, move |ev, _, cx| {
                cx.stop_propagation();
                let pos = ev.position;
                let mut entries = Vec::new();
                if can_manage_ch {
                    entries.push(ContextMenuEntry::Item {
                        label: "Configurações do Canal".to_string(),
                        icon: Some("icons/settings.svg"),
                        destructive: false,
                        action: ContextMenuAction::OpenChannelSettings(channel_id_ctx.clone()),
                    });
                }
                entries.push(ContextMenuEntry::Item {
                    label: "Copiar ID do Canal".to_string(),
                    icon: Some("icons/copy.svg"),
                    destructive: false,
                    action: ContextMenuAction::CopyText(channel_id_ctx.clone()),
                });
                if can_manage_ch {
                    entries.push(ContextMenuEntry::Separator);
                    entries.push(ContextMenuEntry::Item {
                        label: "Excluir Canal".to_string(),
                        icon: Some("icons/trash-2.svg"),
                        destructive: true,
                        action: ContextMenuAction::DeleteChannel {
                            guild_id: guild_id_ctx.clone(),
                            channel_id: channel_id_ctx.clone(),
                        },
                    });
                }
                bridge_ctx.update(cx, |b, cx| {
                    b.open_context_menu((f32::from(pos.x), f32::from(pos.y)), entries, cx);
                });
            })
            .child(name_row);

        if is_unread {
            row = row
                .child(
                    div()
                        .absolute()
                        .left(px(-6.0))
                        .w(px(4.0))
                        .h(px(8.0))
                        .rounded_r(px(4.0))
                        .bg(rgb(palette.text_primary)),
                )
                .child(
                    div()
                        .w(px(6.0))
                        .h(px(6.0))
                        .rounded_full()
                        .bg(rgb(palette.text_primary))
                        .flex_shrink_0(),
                );
        } else if is_connected_voice_here {
            if let Some(timer) = voice_timer_str {
                row = row.child(
                    div()
                        .text_color(rgb(SPEAKING_GREEN))
                        .text_size(px(11.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .flex_shrink_0()
                        .child(timer.to_string()),
                );
            }
        }

        let mut block = div().flex().flex_col().gap(px(2.0)).child(row);

        if is_voice && !voice_sessions.is_empty() {
            let mut participants_col = div().pl(px(22.0)).flex().flex_col().gap(px(2.0));
            for vs in voice_sessions {
                let name = vs
                    .user
                    .display_name
                    .as_deref()
                    .filter(|s| !s.is_empty())
                    .unwrap_or(&vs.user.username);
                let muted = vs.is_muted || vs.server_muted.unwrap_or(false);
                let deafened = vs.is_deafened || vs.server_deafened.unwrap_or(false);
                let is_local_connecting = is_connecting_voice_here && vs.user_id == self_id;
                let is_speaking = !is_local_connecting
                    && !muted
                    && !deafened
                    && speaking_ids.iter().any(|id| id == &vs.user_id);

                let mut state_icons = div().flex().items_center().gap(px(4.0));
                if vs.is_screensharing {
                    state_icons =
                        state_icons.child(pill_badge("LIVE", DND_RED, palette.text_primary));
                }
                if muted {
                    state_icons =
                        state_icons.child(svg_icon("icons/mic-off.svg", 12.0, rgb(DND_RED)));
                }
                if deafened {
                    state_icons =
                        state_icons.child(svg_icon("icons/headphone-off.svg", 12.0, rgb(DND_RED)));
                }

                let bridge_p = self.bridge.clone();
                let bridge_p_ctx = self.bridge.clone();
                let user_for_p = vs.user.clone();
                let user_for_p_ctx = vs.user.clone();
                let can_mute = can_moderate_member(guild, self_id, &vs.user_id, MUTE_MEMBERS);
                let can_kick = can_moderate_member(guild, self_id, &vs.user_id, KICK_MEMBERS);
                let can_ban = can_moderate_member(guild, self_id, &vs.user_id, BAN_MEMBERS);
                let gid_p = guild.id.clone();

                participants_col = participants_col.child(
                    div()
                        .id(SharedString::from(format!("vp-{}-{}", channel.id, vs.user_id)))
                        .w_full()
                        .px(px(6.0))
                        .py(px(4.0))
                        .rounded(px(5.0))
                        .when(is_local_connecting, |d| d.opacity(0.5))
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(6.0))
                        .cursor_pointer()
                        .hover(move |s| s.bg(rgb(palette.bg_hover)))
                        .on_click(move |ev, _, cx| {
                            let u = user_for_p.clone();
                            let pos = ev.position();
                            bridge_p.update(cx, |b, cx| {
                                b.open_user_profile(
                                    u,
                                    Some((f32::from(pos.x), f32::from(pos.y))),
                                    cx,
                                );
                            });
                        })
                        .on_mouse_down(MouseButton::Right, move |ev, _, cx| {
                            cx.stop_propagation();
                            let pos = ev.position;
                            let mut entries = vec![
                                ContextMenuEntry::Item {
                                    label: "Ver Perfil".to_string(),
                                    icon: Some("icons/users.svg"),
                                    destructive: false,
                                    action: ContextMenuAction::OpenUserProfile(
                                        user_for_p_ctx.clone(),
                                    ),
                                },
                                ContextMenuEntry::Item {
                                    label: "Enviar Mensagem".to_string(),
                                    icon: Some("icons/message-square.svg"),
                                    destructive: false,
                                    action: ContextMenuAction::OpenDmWithUser(
                                        user_for_p_ctx.id.clone(),
                                    ),
                                },
                            ];
                            if can_mute || can_kick || can_ban {
                                entries.push(ContextMenuEntry::Separator);
                                if can_mute {
                                    entries.push(ContextMenuEntry::Item {
                                        label: "Silenciar (5 min)".to_string(),
                                        icon: Some("icons/volume-x.svg"),
                                        destructive: false,
                                        action: ContextMenuAction::MuteMember {
                                            guild_id: gid_p.clone(),
                                            user_id: user_for_p_ctx.id.clone(),
                                            duration_secs: 300,
                                        },
                                    });
                                }
                                if can_kick {
                                    entries.push(ContextMenuEntry::Item {
                                        label: "Expulsar".to_string(),
                                        icon: Some("icons/x.svg"),
                                        destructive: true,
                                        action: ContextMenuAction::KickMember {
                                            guild_id: gid_p.clone(),
                                            user_id: user_for_p_ctx.id.clone(),
                                        },
                                    });
                                }
                                if can_ban {
                                    entries.push(ContextMenuEntry::Item {
                                        label: "Banir".to_string(),
                                        icon: Some("icons/trash-2.svg"),
                                        destructive: true,
                                        action: ContextMenuAction::BanMember {
                                            guild_id: gid_p.clone(),
                                            user_id: user_for_p_ctx.id.clone(),
                                        },
                                    });
                                }
                            }
                            entries.push(ContextMenuEntry::Separator);
                            entries.push(ContextMenuEntry::Item {
                                label: "Copiar ID".to_string(),
                                icon: Some("icons/copy.svg"),
                                destructive: false,
                                action: ContextMenuAction::CopyText(user_for_p_ctx.id.clone()),
                            });
                            bridge_p_ctx.update(cx, |b, cx| {
                                b.open_context_menu(
                                    (f32::from(pos.x), f32::from(pos.y)),
                                    entries,
                                    cx,
                                );
                            });
                        })
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(8.0))
                                .flex_1()
                                .overflow_hidden()
                                .child(avatar_circle(
                                    name,
                                    vs.user
                                        .avatar_url
                                        .as_deref()
                                        .map(|u| resolve_media_url(base_url, u))
                                        .as_deref(),
                                    22.0,
                                    is_speaking,
                                    None,
                                ))
                                .child(
                                    div()
                                        .flex_1()
                                        .overflow_hidden()
                                        .text_ellipsis()
                                        .whitespace_nowrap()
                                        .text_color(if is_local_connecting {
                                            rgb(palette.text_muted)
                                        } else if is_speaking {
                                            rgb(palette.text_primary)
                                        } else {
                                            rgb(palette.text_secondary)
                                        })
                                        .text_xs()
                                        .child(name.to_string()),
                                ),
                        )
                        .child(state_icons),
                );
            }
            block = block.child(participants_col);
        }

        block
    }
}

// ============================================================================
// DMChannelList (Friends button + DM rooms + DM groups)
// ============================================================================

enum UnifiedDmItem {
    Room(zerovc_core::types::DMRoom),
    Group(DMGroup),
}

impl UnifiedDmItem {
    fn sort_key(&self) -> &str {
        match self {
            UnifiedDmItem::Room(r) => r
                .last_message
                .as_ref()
                .map(|m| m.created_at.as_str())
                .filter(|s| !s.is_empty())
                .unwrap_or(r.created_at.as_str()),
            UnifiedDmItem::Group(g) => g
                .last_message
                .as_ref()
                .map(|m| m.created_at.as_str())
                .filter(|s| !s.is_empty())
                .unwrap_or(g.created_at.as_str()),
        }
    }
}

pub struct DMChannelList {
    bridge: Entity<AppBridge>,
    scroll_handle: ScrollHandle,
    smooth_scroll: SmoothScroller,
    scrollbar_state: VerticalScrollbarState,
    _sub: Subscription,
}

impl DMChannelList {
    pub fn new(bridge: Entity<AppBridge>, cx: &mut Context<Self>) -> Self {
        let sub = cx.observe(&bridge, |_, _, cx| cx.notify());
        Self {
            bridge,
            scroll_handle: ScrollHandle::new(),
            smooth_scroll: SmoothScroller::default(),
            scrollbar_state: VerticalScrollbarState::default(),
            _sub: sub,
        }
    }

    fn format_unread_badge(count: u32) -> String {
        if count > 99 {
            "99+".to_string()
        } else {
            count.to_string()
        }
    }
}

impl Render for DMChannelList {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (
            palette,
            dm_rooms,
            dm_groups,
            read_states,
            active_view,
            pending_count,
            current_user_id,
            base_url,
        ) = {
            let b = self.bridge.read(cx);
            (
                b.palette(),
                b.snapshot.dm_rooms.clone(),
                b.snapshot.dm_groups.clone(),
                b.snapshot.read_states.clone(),
                b.active_view.clone(),
                b.snapshot.incoming_friends.len(),
                b.snapshot.current_user.as_ref().map(|u| u.id.clone()),
                b.base_url.clone(),
            )
        };

        let is_friends_active = matches!(active_view, ActiveView::Home);
        let bridge_friends = self.bridge.clone();
        let bridge_create_group = self.bridge.clone();

        let header = div()
            .w_full()
            .h(px(48.0))
            .px(px(14.0))
            .border_b_1()
            .border_color(rgba(palette.border_subtle))
            .flex()
            .items_center()
            .flex_shrink_0()
            .child(
                div()
                    .text_color(rgb(palette.text_primary))
                    .text_sm()
                    .font_weight(FontWeight::BOLD)
                    .child("Mensagens Diretas"),
            );

        let mut friends_btn = div()
            .id("dm-friends-btn")
            .w_full()
            .px(px(10.0))
            .py(px(8.0))
            .rounded(px(8.0))
            .bg(if is_friends_active {
                rgb(palette.brand)
            } else {
                rgba(0x00000000)
            })
            .flex()
            .items_center()
            .justify_between()
            .cursor_pointer()
            .hover(move |s| {
                if is_friends_active {
                    s.bg(rgb(palette.brand))
                } else {
                    s.bg(rgb(palette.bg_hover))
                }
            })
            .on_click(move |_, _, cx| {
                bridge_friends.update(cx, |b, cx| {
                    b.set_active_view(ActiveView::Home, cx);
                });
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .child(svg_icon(
                        "icons/users.svg",
                        16.0,
                        if is_friends_active {
                            rgb(palette.text_primary)
                        } else {
                            rgb(palette.text_secondary)
                        },
                    ))
                    .child(
                        div()
                            .text_color(if is_friends_active {
                                rgb(palette.text_primary)
                            } else {
                                rgb(palette.text_secondary)
                            })
                            .text_sm()
                            .font_weight(FontWeight::MEDIUM)
                            .child("Amigos"),
                    ),
            );

        if pending_count > 0 {
            friends_btn = friends_btn.child(pill_badge(
                pending_count.to_string(),
                DND_RED,
                palette.text_primary,
            ));
        }

        let mut list = div()
            .id("dm-list-scroll")
            .track_scroll(&self.scroll_handle)
            .w_full()
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .on_scroll_wheel(cx.listener(|this, ev, window, cx| {
                SmoothScroller::handle_wheel(
                    this,
                    ev,
                    window,
                    cx,
                    |s| &mut s.smooth_scroll,
                    |s| &s.scroll_handle,
                    None,
                );
            }))
            .p(px(8.0))
            .pb(px(76.0))
            .flex()
            .flex_col()
            .gap(px(4.0))
            .child(friends_btn)
            .child(
                div()
                    .mt(px(12.0))
                    .mb(px(4.0))
                    .px(px(8.0))
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_color(rgb(palette.text_muted))
                            .text_size(px(11.0))
                            .font_weight(FontWeight::BOLD)
                            .child("MENSAGENS DIRETAS"),
                    )
                    .child(
                        div()
                            .id("dm-create-group-btn")
                            .w(px(20.0))
                            .h(px(20.0))
                            .rounded(px(4.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .hover(move |s| s.bg(rgb(palette.bg_hover)))
                            .on_click(move |_, _, cx| {
                                bridge_create_group.update(cx, |b, cx| {
                                    b.open_modal(ActiveModal::CreateDMGroup, cx);
                                });
                            })
                            .child(svg_icon("icons/plus.svg", 14.0, rgb(palette.text_muted))),
                    ),
            );

        let mut unified: Vec<UnifiedDmItem> = dm_rooms
            .into_iter()
            .map(UnifiedDmItem::Room)
            .chain(dm_groups.into_iter().map(UnifiedDmItem::Group))
            .collect();
        unified.sort_by(|a, b| b.sort_key().cmp(a.sort_key()));

        if unified.is_empty() {
            list = list.child(
                div()
                    .px(px(8.0))
                    .py(px(8.0))
                    .text_color(rgb(palette.text_muted))
                    .text_xs()
                    .child("Nenhuma conversa recente."),
            );
        }

        for item in unified {
            match item {
                UnifiedDmItem::Room(room) => {
                    let rid = room.id.clone();
                    let rid_close = room.id.clone();
                    let rid_ctx = room.id.clone();
                    let is_active =
                        matches!(&active_view, ActiveView::Dm { room_id } if room_id == &rid);
                    let unread = read_states
                        .get(&room.id)
                        .map(|r| r.unread_count)
                        .unwrap_or(0);
                    let has_unread = unread > 0 && !is_active;
                    let name = room
                        .recipient
                        .display_name
                        .as_deref()
                        .filter(|s| !s.is_empty())
                        .unwrap_or(&room.recipient.username)
                        .to_string();
                    let sub_text = if room.recipient.status != UserStatus::Offline {
                        room.recipient.custom_status.clone()
                    } else {
                        None
                    };
                    let bridge_dm = self.bridge.clone();
                    let bridge_close = self.bridge.clone();
                    let bridge_ctx = self.bridge.clone();
                    let recipient_for_ctx = room.recipient.clone();
                    let group_name = SharedString::from(format!("dm-room-grp-{}", room.id));

                    let mut row = div()
                        .id(SharedString::from(format!("dm-room-{}", room.id)))
                        .group(group_name.clone())
                        .w_full()
                        .px(px(8.0))
                        .py(px(6.0))
                        .rounded(px(6.0))
                        .bg(if is_active {
                            rgb(palette.bg_active)
                        } else {
                            rgba(0x00000000)
                        })
                        .flex()
                        .items_center()
                        .gap(px(10.0))
                        .cursor_pointer()
                        .hover(move |s| s.bg(rgb(palette.bg_hover)))
                        .on_click(move |_, _, cx| {
                            let room_id = rid.clone();
                            bridge_dm.update(cx, |b, cx| {
                                b.set_active_view(ActiveView::Dm { room_id }, cx);
                            });
                        })
                        .on_mouse_down(MouseButton::Right, move |ev, _, cx| {
                            cx.stop_propagation();
                            let pos = ev.position;
                            let entries = vec![
                                ContextMenuEntry::Item {
                                    label: "Ver Perfil".to_string(),
                                    icon: Some("icons/users.svg"),
                                    destructive: false,
                                    action: ContextMenuAction::OpenUserProfile(
                                        recipient_for_ctx.clone(),
                                    ),
                                },
                                ContextMenuEntry::Item {
                                    label: "Copiar ID".to_string(),
                                    icon: Some("icons/copy.svg"),
                                    destructive: false,
                                    action: ContextMenuAction::CopyText(
                                        recipient_for_ctx.id.clone(),
                                    ),
                                },
                                ContextMenuEntry::Separator,
                                ContextMenuEntry::Item {
                                    label: "Fechar DM".to_string(),
                                    icon: Some("icons/x.svg"),
                                    destructive: true,
                                    action: ContextMenuAction::CloseDmRoom(rid_ctx.clone()),
                                },
                            ];
                            bridge_ctx.update(cx, |b, cx| {
                                b.open_context_menu(
                                    (f32::from(pos.x), f32::from(pos.y)),
                                    entries,
                                    cx,
                                );
                            });
                        })
                        .child(avatar_circle(
                            &name,
                            room.recipient
                                .avatar_url
                                .as_deref()
                                .map(|u| resolve_media_url(&base_url, u))
                                .as_deref(),
                            32.0,
                            false,
                            Some(room.recipient.status),
                        ))
                        .child(
                            div()
                                .flex_1()
                                .overflow_hidden()
                                .flex()
                                .flex_col()
                                .child(
                                    div()
                                        .overflow_hidden()
                                        .text_ellipsis()
                                        .whitespace_nowrap()
                                        .text_color(if is_active || has_unread {
                                            rgb(palette.text_primary)
                                        } else {
                                            rgb(palette.text_secondary)
                                        })
                                        .text_sm()
                                        .font_weight(if has_unread {
                                            FontWeight::BOLD
                                        } else {
                                            FontWeight::MEDIUM
                                        })
                                        .child(name),
                                )
                                .child(
                                    div()
                                        .overflow_hidden()
                                        .text_ellipsis()
                                        .whitespace_nowrap()
                                        .text_color(rgb(palette.text_muted))
                                        .text_xs()
                                        .child(sub_text.unwrap_or_else(|| {
                                            status_label(room.recipient.status).to_string()
                                        })),
                                ),
                        );

                    if has_unread {
                        row = row.child(pill_badge(
                            Self::format_unread_badge(unread),
                            DND_RED,
                            palette.text_primary,
                        ));
                    }

                    row = row.child(
                        div()
                            .id(SharedString::from(format!("dm-close-{}", room.id)))
                            .w(px(20.0))
                            .h(px(20.0))
                            .rounded(px(4.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .opacity(0.0)
                            .group_hover(group_name, |s| s.opacity(1.0))
                            .hover(move |s| s.bg(rgb(palette.bg_active)))
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .on_click(move |_, _, cx| {
                                cx.stop_propagation();
                                let rid_c = rid_close.clone();
                                bridge_close.update(cx, |b, cx| {
                                    b.close_dm_room(rid_c, cx);
                                });
                            })
                            .child(svg_icon("icons/x.svg", 12.0, rgb(palette.text_muted))),
                    );

                    list = list.child(row);
                }
                UnifiedDmItem::Group(group) => {
                    let gid = group.id.clone();
                    let gid_ctx = group.id.clone();
                    let is_active =
                        matches!(&active_view, ActiveView::DmGroup { group_id } if group_id == &gid);
                    let unread = read_states
                        .get(&group.id)
                        .map(|r| r.unread_count)
                        .unwrap_or(0);
                    let has_unread = unread > 0 && !is_active;
                    let label = group.name.clone().unwrap_or_else(|| {
                        let names: Vec<_> = group
                            .members
                            .iter()
                            .take(3)
                            .map(|m| m.display_name.as_deref().unwrap_or(&m.username))
                            .collect();
                        if names.is_empty() {
                            "Grupo DM".to_string()
                        } else {
                            names.join(", ")
                        }
                    });
                    let member_count = group.members.len();
                    let is_owner = !group.owner_id.is_empty()
                        && current_user_id.as_deref() == Some(group.owner_id.as_str());
                    let can_leave = !(is_owner && member_count > 1);
                    let bridge_grp = self.bridge.clone();
                    let bridge_ctx = self.bridge.clone();

                    let mut row = div()
                        .id(SharedString::from(format!("dm-group-{}", group.id)))
                        .w_full()
                        .px(px(8.0))
                        .py(px(6.0))
                        .rounded(px(6.0))
                        .bg(if is_active {
                            rgb(palette.bg_active)
                        } else {
                            rgba(0x00000000)
                        })
                        .flex()
                        .items_center()
                        .gap(px(10.0))
                        .cursor_pointer()
                        .hover(move |s| s.bg(rgb(palette.bg_hover)))
                        .on_click(move |_, _, cx| {
                            let group_id = gid.clone();
                            bridge_grp.update(cx, |b, cx| {
                                b.set_active_view(ActiveView::DmGroup { group_id }, cx);
                            });
                        })
                        .on_mouse_down(MouseButton::Right, move |ev, _, cx| {
                            cx.stop_propagation();
                            let pos = ev.position;
                            let mut entries = vec![ContextMenuEntry::Item {
                                label: "Copiar ID do Grupo".to_string(),
                                icon: Some("icons/copy.svg"),
                                destructive: false,
                                action: ContextMenuAction::CopyText(gid_ctx.clone()),
                            }];
                            if can_leave {
                                entries.push(ContextMenuEntry::Separator);
                                entries.push(ContextMenuEntry::Item {
                                    label: "Sair do Grupo".to_string(),
                                    icon: Some("icons/external-link.svg"),
                                    destructive: true,
                                    action: ContextMenuAction::LeaveDmGroup(gid_ctx.clone()),
                                });
                            }
                            bridge_ctx.update(cx, |b, cx| {
                                b.open_context_menu(
                                    (f32::from(pos.x), f32::from(pos.y)),
                                    entries,
                                    cx,
                                );
                            });
                        })
                        .child(avatar_circle(
                            &label,
                            group
                                .icon_url
                                .as_deref()
                                .map(|u| resolve_media_url(&base_url, u))
                                .as_deref(),
                            32.0,
                            false,
                            None,
                        ))
                        .child(
                            div()
                                .flex_1()
                                .overflow_hidden()
                                .flex()
                                .flex_col()
                                .child(
                                    div()
                                        .overflow_hidden()
                                        .text_ellipsis()
                                        .whitespace_nowrap()
                                        .text_color(if is_active || has_unread {
                                            rgb(palette.text_primary)
                                        } else {
                                            rgb(palette.text_secondary)
                                        })
                                        .text_sm()
                                        .font_weight(if has_unread {
                                            FontWeight::BOLD
                                        } else {
                                            FontWeight::MEDIUM
                                        })
                                        .child(label),
                                )
                                .child(
                                    div()
                                        .text_color(rgb(palette.text_muted))
                                        .text_xs()
                                        .child(format!("{member_count} membros")),
                                ),
                        );

                    if has_unread {
                        row = row.child(pill_badge(
                            Self::format_unread_badge(unread),
                            DND_RED,
                            palette.text_primary,
                        ));
                    }

                    list = list.child(row);
                }
            }
        }

        div()
            .w_full()
            .flex_1()
            .bg(rgb(palette.bg_darker))
            .flex()
            .flex_col()
            .overflow_hidden()
            .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _, cx| {
                if this.scrollbar_state.is_dragging()
                    && this
                        .scrollbar_state
                        .apply_drag(&this.scroll_handle, f32::from(ev.position.y))
                {
                    this.smooth_scroll.cancel();
                    cx.notify();
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    if this.scrollbar_state.end_drag() {
                        cx.notify();
                    }
                }),
            )
            .child(header)
            .child(
                div()
                    .relative()
                    .w_full()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .child(list)
                    .when_some(
                        render_interactive_vertical_scrollbar(
                            "dm-channel-list-scrollbar",
                            &self.scroll_handle,
                            self.scrollbar_state,
                            |this: &mut Self| &mut this.scrollbar_state,
                            |this: &Self| &this.scroll_handle,
                            cx,
                        ),
                        |el, sb| el.child(sb),
                    ),
            )
    }
}

// ============================================================================
// MemberList (Hoisted Roles / Online / Offline; also supports DM Groups)
// ============================================================================

pub struct MemberList {
    bridge: Entity<AppBridge>,
    scroll_handle: ScrollHandle,
    smooth_scroll: SmoothScroller,
    scrollbar_state: VerticalScrollbarState,
    _sub: Subscription,
}

impl MemberList {
    pub fn new(bridge: Entity<AppBridge>, cx: &mut Context<Self>) -> Self {
        let sub = cx.observe(&bridge, |_, _, cx| cx.notify());
        Self {
            bridge,
            scroll_handle: ScrollHandle::new(),
            smooth_scroll: SmoothScroller::default(),
            scrollbar_state: VerticalScrollbarState::default(),
            _sub: sub,
        }
    }

    fn resolve_member_roles(member: &User, role_map: &HashMap<&str, &Role>) -> Vec<Role> {
        member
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
            .collect()
    }

    fn render_section_header(
        title: String,
        color: Option<u32>,
        top_margin: f32,
        palette: ThemePalette,
    ) -> Div {
        div()
            .mt(px(top_margin))
            .px(px(8.0))
            .pb(px(4.0))
            .text_color(rgb(color.unwrap_or(palette.text_muted)))
            .text_size(px(11.0))
            .font_weight(FontWeight::BOLD)
            .child(title)
    }

    fn format_activity(act: &zerovc_core::types::CustomActivity) -> String {
        match act.activity_type {
            ActivityType::Playing => format!("Jogando {}", act.name),
            ActivityType::Listening => format!("Ouvindo {}", act.name),
            ActivityType::Watching => format!("Assistindo {}", act.name),
            ActivityType::Streaming => format!("Transmitindo {}", act.name),
            ActivityType::Competing => format!("Competindo em {}", act.name),
            ActivityType::Custom => act.name.clone(),
        }
    }

    fn member_sort_name(u: &User) -> &str {
        u.display_name
            .as_deref()
            .filter(|s| !s.is_empty())
            .unwrap_or(&u.username)
    }

    fn build_live_user_map(snap: &CoreSnapshot) -> HashMap<String, User> {
        let self_id = snap
            .current_user
            .as_ref()
            .map(|u| u.id.as_str())
            .unwrap_or("");
        let mut map = HashMap::new();
        for f in &snap.friends {
            for u in [&f.friend, &f.user].into_iter().flatten() {
                if !u.id.is_empty() && u.id != self_id && u.status != UserStatus::Offline {
                    map.insert(u.id.clone(), u.clone());
                }
            }
        }
        for r in &snap.dm_rooms {
            if !r.recipient.id.is_empty() && r.recipient.status != UserStatus::Offline {
                map.insert(r.recipient.id.clone(), r.recipient.clone());
            }
        }
        for g in &snap.guilds {
            for m in &g.members {
                if !m.id.is_empty() && m.status != UserStatus::Offline {
                    map.insert(m.id.clone(), m.clone());
                }
            }
        }
        map
    }

    #[allow(clippy::too_many_arguments)]
    fn render_dm_group_members(
        &self,
        group: DMGroup,
        current_user: Option<&User>,
        live_users: &HashMap<String, User>,
        speaking_ids: &[String],
        voice_user_ids: &HashSet<String>,
        base_url: &str,
        palette: ThemePalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let self_id = current_user.map(|u| u.id.as_str());
        let viewer_is_group_owner =
            self_id.is_some_and(|sid| !group.owner_id.is_empty() && sid == group.owner_id);
        let total = group.members.len();

        let mut members: Vec<User> = group
            .members
            .into_iter()
            .map(|mut m| {
                if let Some(cu) = current_user {
                    if m.id == cu.id {
                        m.status = cu.status;
                        m.custom_status = cu.custom_status.clone();
                        m.custom_activity = cu.custom_activity.clone();
                        return m;
                    }
                }
                if let Some(live) = live_users.get(&m.id) {
                    m.status = live.status;
                    if live.custom_status.is_some() {
                        m.custom_status = live.custom_status.clone();
                    }
                    if live.custom_activity.is_some() {
                        m.custom_activity = live.custom_activity.clone();
                    }
                }
                m
            })
            .collect();

        members.sort_by(|a, b| {
            let a_off = a.status == UserStatus::Offline;
            let b_off = b.status == UserStatus::Offline;
            a_off
                .cmp(&b_off)
                .then_with(|| {
                    Self::member_sort_name(a)
                        .to_lowercase()
                        .cmp(&Self::member_sort_name(b).to_lowercase())
                })
                .then_with(|| Self::member_sort_name(a).cmp(Self::member_sort_name(b)))
                .then_with(|| a.id.cmp(&b.id))
        });

        let mut container = div()
            .id("member-list-scroll")
            .track_scroll(&self.scroll_handle)
            .w_full()
            .h_full()
            .bg(rgb(palette.bg_darker))
            .border_l_1()
            .border_color(rgba(palette.border_subtle))
            .px(px(10.0))
            .py(px(14.0))
            .overflow_y_scroll()
            .on_scroll_wheel(cx.listener(|this, ev, window, cx| {
                SmoothScroller::handle_wheel(
                    this,
                    ev,
                    window,
                    cx,
                    |s| &mut s.smooth_scroll,
                    |s| &s.scroll_handle,
                    None,
                );
            }))
            .flex()
            .flex_col()
            .gap(px(4.0))
            .child(Self::render_section_header(
                format!("Membros ({total})"),
                None,
                0.0,
                palette,
            ));

        for m in members {
            let is_offline = m.status == UserStatus::Offline;
            let is_speaking = !is_offline && speaking_ids.iter().any(|id| id == &m.id);
            let in_voice = !is_offline && voice_user_ids.contains(&m.id);
            let is_owner = group.owner_id == m.id;
            let dm_group_remove_id =
                (viewer_is_group_owner && self_id != Some(m.id.as_str())).then_some(group.id.as_str());
            container = container.child(self.render_member_row(
                m,
                None,
                dm_group_remove_id,
                self_id,
                is_owner,
                None,
                is_speaking,
                in_voice,
                is_offline,
                false,
                false,
                false,
                base_url,
                palette,
            ));
        }

        div()
            .relative()
            .size_full()
            .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _, cx| {
                if this.scrollbar_state.is_dragging()
                    && this
                        .scrollbar_state
                        .apply_drag(&this.scroll_handle, f32::from(ev.position.y))
                {
                    this.smooth_scroll.cancel();
                    cx.notify();
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    if this.scrollbar_state.end_drag() {
                        cx.notify();
                    }
                }),
            )
            .child(container)
            .when_some(
                render_interactive_vertical_scrollbar(
                    "member-list-scrollbar",
                    &self.scroll_handle,
                    self.scrollbar_state,
                    |this: &mut Self| &mut this.scrollbar_state,
                    |this: &Self| &this.scroll_handle,
                    cx,
                ),
                |el, sb| el.child(sb),
            )
            .into_any_element()
    }
}

impl Render for MemberList {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (
            palette,
            active_view,
            guild_opt,
            dm_groups,
            live_users,
            speaking_ids,
            voice_user_ids,
            base_url,
            current_user,
        ) = {
            let b = self.bridge.read(cx);
            let mut voice_users = HashSet::new();
            for list in b.snapshot.voice_states_by_channel.values() {
                for vs in list {
                    voice_users.insert(vs.user_id.clone());
                }
            }
            if let Some(g) = b.active_guild() {
                for ch in &g.channels {
                    if let Some(sessions) = &ch.voice_sessions {
                        for vs in sessions {
                            voice_users.insert(vs.user_id.clone());
                        }
                    }
                }
            }
            let live_users = if matches!(b.active_view, ActiveView::DmGroup { .. }) {
                Self::build_live_user_map(&b.snapshot)
            } else {
                HashMap::new()
            };
            (
                b.palette(),
                b.active_view.clone(),
                b.active_guild().cloned(),
                b.snapshot.dm_groups.clone(),
                live_users,
                b.speaking_user_ids.clone(),
                voice_users,
                b.base_url.clone(),
                b.snapshot.current_user.clone(),
            )
        };

        if let ActiveView::DmGroup { group_id } = active_view {
            if let Some(group) = dm_groups.into_iter().find(|g| g.id == group_id) {
                return self.render_dm_group_members(
                    group,
                    current_user.as_ref(),
                    &live_users,
                    &speaking_ids,
                    &voice_user_ids,
                    &base_url,
                    palette,
                    cx,
                );
            }
            return div()
                .w_full()
                .h_full()
                .bg(rgb(palette.bg_darker))
                .into_any_element();
        }

        let Some(guild) = guild_opt else {
            return div()
                .w_full()
                .h_full()
                .bg(rgb(palette.bg_darker))
                .into_any_element();
        };

        let self_id = current_user.as_ref().map(|u| u.id.as_str()).unwrap_or("");

        let mut role_map: HashMap<&str, &Role> = HashMap::new();
        for r in &guild.roles {
            role_map.entry(r.id.as_str()).or_insert(r);
        }

        let mut hoisted_roles: Vec<&Role> = role_map
            .values()
            .copied()
            .filter(|r| r.hoist.unwrap_or(false) && r.name != "@everyone")
            .collect();
        hoisted_roles.sort_by(|a, b| a.position.cmp(&b.position));

        let mut hoisted_buckets: HashMap<&str, Vec<(User, Option<u32>)>> = HashMap::new();
        let mut general_online: Vec<(User, Option<u32>)> = Vec::new();
        let mut offline: Vec<(User, Option<u32>)> = Vec::new();

        for raw_member in &guild.members {
            let mut member = raw_member.clone();
            if let Some(ref cu) = current_user {
                if member.id == cu.id {
                    member.status = cu.status;
                    if cu.custom_status.is_some() {
                        member.custom_status = cu.custom_status.clone();
                    }
                    if cu.custom_activity.is_some() {
                        member.custom_activity = cu.custom_activity.clone();
                    }
                }
            }

            let resolved_roles = Self::resolve_member_roles(&member, &role_map);
            let name_color = highest_role_color(&guild, &member.id);
            if member.status == UserStatus::Offline {
                offline.push((member, name_color));
                continue;
            }
            let top_hoisted = resolved_roles
                .iter()
                .filter(|r| r.hoist.unwrap_or(false))
                .min_by_key(|r| r.position);
            if let Some(hr) = top_hoisted {
                if let Some(role_ref) = role_map.get(hr.id.as_str()) {
                    hoisted_buckets
                        .entry(role_ref.id.as_str())
                        .or_default()
                        .push((member, name_color));
                    continue;
                }
            }
            general_online.push((member, name_color));
        }

        let mut container = div()
            .id("member-list-scroll")
            .track_scroll(&self.scroll_handle)
            .w_full()
            .h_full()
            .bg(rgb(palette.bg_darker))
            .border_l_1()
            .border_color(rgba(palette.border_subtle))
            .px(px(10.0))
            .py(px(14.0))
            .overflow_y_scroll()
            .on_scroll_wheel(cx.listener(|this, ev, window, cx| {
                SmoothScroller::handle_wheel(
                    this,
                    ev,
                    window,
                    cx,
                    |s| &mut s.smooth_scroll,
                    |s| &s.scroll_handle,
                    None,
                );
            }))
            .flex()
            .flex_col()
            .gap(px(4.0));

        let mut has_previous_section = false;

        for role in hoisted_roles {
            let Some(members_in_role) = hoisted_buckets.remove(role.id.as_str()) else {
                continue;
            };
            if members_in_role.is_empty() {
                continue;
            }
            let role_header_color = parse_role_color(&role.color);
            container = container.child(Self::render_section_header(
                format!("{} ({})", role.name.to_uppercase(), members_in_role.len()),
                role_header_color,
                if has_previous_section { 12.0 } else { 0.0 },
                palette,
            ));
            has_previous_section = true;

            for (m, name_color) in members_in_role {
                let is_speaking = speaking_ids.iter().any(|id| id == &m.id);
                let in_voice = voice_user_ids.contains(&m.id);
                let is_owner = guild.owner_id == m.id;
                let can_mute = can_moderate_member(&guild, self_id, &m.id, MUTE_MEMBERS);
                let can_kick = can_moderate_member(&guild, self_id, &m.id, KICK_MEMBERS);
                let can_ban = can_moderate_member(&guild, self_id, &m.id, BAN_MEMBERS);
                container = container.child(self.render_member_row(
                    m,
                    Some(&guild.id),
                    None,
                    (!self_id.is_empty()).then_some(self_id),
                    is_owner,
                    name_color,
                    is_speaking,
                    in_voice,
                    false,
                    can_mute,
                    can_kick,
                    can_ban,
                    &base_url,
                    palette,
                ));
            }
        }

        if !general_online.is_empty() {
            container = container.child(Self::render_section_header(
                format!("DISPONÍVEL ({})", general_online.len()),
                None,
                if has_previous_section { 12.0 } else { 0.0 },
                palette,
            ));
            has_previous_section = true;
            for (m, name_color) in general_online {
                let is_speaking = speaking_ids.iter().any(|id| id == &m.id);
                let in_voice = voice_user_ids.contains(&m.id);
                let is_owner = guild.owner_id == m.id;
                let can_mute = can_moderate_member(&guild, self_id, &m.id, MUTE_MEMBERS);
                let can_kick = can_moderate_member(&guild, self_id, &m.id, KICK_MEMBERS);
                let can_ban = can_moderate_member(&guild, self_id, &m.id, BAN_MEMBERS);
                container = container.child(self.render_member_row(
                    m,
                    Some(&guild.id),
                    None,
                    (!self_id.is_empty()).then_some(self_id),
                    is_owner,
                    name_color,
                    is_speaking,
                    in_voice,
                    false,
                    can_mute,
                    can_kick,
                    can_ban,
                    &base_url,
                    palette,
                ));
            }
        }

        if !offline.is_empty() {
            container = container.child(Self::render_section_header(
                format!("INDISPONÍVEL ({})", offline.len()),
                None,
                if has_previous_section { 12.0 } else { 0.0 },
                palette,
            ));
            for (m, name_color) in offline {
                let is_owner = guild.owner_id == m.id;
                let can_mute = can_moderate_member(&guild, self_id, &m.id, MUTE_MEMBERS);
                let can_kick = can_moderate_member(&guild, self_id, &m.id, KICK_MEMBERS);
                let can_ban = can_moderate_member(&guild, self_id, &m.id, BAN_MEMBERS);
                container = container.child(self.render_member_row(
                    m,
                    Some(&guild.id),
                    None,
                    (!self_id.is_empty()).then_some(self_id),
                    is_owner,
                    name_color,
                    false,
                    false,
                    true,
                    can_mute,
                    can_kick,
                    can_ban,
                    &base_url,
                    palette,
                ));
            }
        }

        div()
            .relative()
            .size_full()
            .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _, cx| {
                if this.scrollbar_state.is_dragging()
                    && this
                        .scrollbar_state
                        .apply_drag(&this.scroll_handle, f32::from(ev.position.y))
                {
                    this.smooth_scroll.cancel();
                    cx.notify();
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    if this.scrollbar_state.end_drag() {
                        cx.notify();
                    }
                }),
            )
            .child(container)
            .when_some(
                render_interactive_vertical_scrollbar(
                    "member-list-scrollbar",
                    &self.scroll_handle,
                    self.scrollbar_state,
                    |this: &mut Self| &mut this.scrollbar_state,
                    |this: &Self| &this.scroll_handle,
                    cx,
                ),
                |el, sb| el.child(sb),
            )
            .into_any_element()
    }
}

impl MemberList {
    #[allow(clippy::too_many_arguments)]
    fn render_member_row(
        &self,
        member: User,
        guild_id: Option<&str>,
        dm_group_remove_id: Option<&str>,
        self_user_id: Option<&str>,
        is_owner: bool,
        name_color: Option<u32>,
        is_speaking: bool,
        in_voice: bool,
        is_offline: bool,
        can_mute: bool,
        can_kick: bool,
        can_ban: bool,
        base_url: &str,
        palette: ThemePalette,
    ) -> impl IntoElement {
        let name = member
            .display_name
            .as_deref()
            .filter(|s| !s.is_empty())
            .unwrap_or(&member.username)
            .to_string();

        let is_muted = member
            .muted_until
            .as_deref()
            .is_some_and(|s| !s.trim().is_empty());
        let is_self = self_user_id == Some(member.id.as_str());

        let subtitle: Option<String> = if is_offline {
            None
        } else if let Some(ref act) = member.custom_activity {
            Some(Self::format_activity(act))
        } else if in_voice {
            Some("Em chamada".to_string())
        } else {
            member
                .custom_status
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
        };

        let bridge_profile = self.bridge.clone();
        let bridge_ctx = self.bridge.clone();
        let member_for_click = member.clone();
        let member_for_ctx = member.clone();
        let guild_id_owned = guild_id.map(str::to_string);

        let display_color = if is_offline {
            rgb(palette.text_muted)
        } else if let Some(hex) = name_color {
            rgb(hex)
        } else {
            rgb(palette.text_primary)
        };

        let mut name_row = div()
            .flex()
            .items_center()
            .gap(px(4.0))
            .overflow_hidden()
            .child(
                div()
                    .overflow_hidden()
                    .text_ellipsis()
                    .whitespace_nowrap()
                    .text_color(display_color)
                    .text_sm()
                    .font_weight(FontWeight::MEDIUM)
                    .child(name.clone()),
            );

        if is_owner {
            name_row = name_row.child(svg_icon("icons/crown.svg", 12.0, rgb(IDLE_YELLOW)));
        }
        if is_muted {
            name_row = name_row.child(svg_icon("icons/volume-x.svg", 12.0, rgb(DND_RED)));
        }

        let mut text_col = div().flex_1().overflow_hidden().flex().flex_col().child(name_row);

        if let Some(sub) = subtitle {
            text_col = text_col.child(
                div()
                    .overflow_hidden()
                    .text_ellipsis()
                    .whitespace_nowrap()
                    .text_color(rgb(palette.text_muted))
                    .text_xs()
                    .child(sub),
            );
        }

        let hover_group = SharedString::from(format!("member-row-grp-{}", member.id));
        let member_id_remove = member.id.clone();
        let bridge_remove = self.bridge.clone();

        div()
            .id(SharedString::from(format!("member-row-{}", member.id)))
            .group(hover_group.clone())
            .w_full()
            .px(px(8.0))
            .py(px(6.0))
            .rounded(px(6.0))
            .opacity(if is_offline { 0.55 } else { 1.0 })
            .flex()
            .items_center()
            .gap(px(10.0))
            .cursor_pointer()
            .hover(move |s| s.bg(rgb(palette.bg_hover)))
            .on_click(move |ev, _, cx| {
                let user = member_for_click.clone();
                let pos = ev.position();
                bridge_profile.update(cx, |b, cx| {
                    b.open_user_profile(user, Some((f32::from(pos.x), f32::from(pos.y))), cx);
                });
            })
            .on_mouse_down(MouseButton::Right, move |ev, _, cx| {
                cx.stop_propagation();
                let pos = ev.position;
                let mut entries = vec![
                    ContextMenuEntry::Item {
                        label: "Ver Perfil".to_string(),
                        icon: Some("icons/users.svg"),
                        destructive: false,
                        action: ContextMenuAction::OpenUserProfile(member_for_ctx.clone()),
                    },
                    ContextMenuEntry::Item {
                        label: "Enviar Mensagem".to_string(),
                        icon: Some("icons/message-square.svg"),
                        destructive: false,
                        action: ContextMenuAction::OpenDmWithUser(member_for_ctx.id.clone()),
                    },
                ];

                if let Some(ref gid) = guild_id_owned {
                    if !is_self && (can_mute || can_kick || can_ban) {
                        entries.push(ContextMenuEntry::Separator);
                        if can_mute {
                            entries.push(ContextMenuEntry::Item {
                                label: "Silenciar (5 min)".to_string(),
                                icon: Some("icons/volume-x.svg"),
                                destructive: false,
                                action: ContextMenuAction::MuteMember {
                                    guild_id: gid.clone(),
                                    user_id: member_for_ctx.id.clone(),
                                    duration_secs: 300,
                                },
                            });
                        }
                        if can_kick {
                            entries.push(ContextMenuEntry::Item {
                                label: "Expulsar".to_string(),
                                icon: Some("icons/x.svg"),
                                destructive: true,
                                action: ContextMenuAction::KickMember {
                                    guild_id: gid.clone(),
                                    user_id: member_for_ctx.id.clone(),
                                },
                            });
                        }
                        if can_ban {
                            entries.push(ContextMenuEntry::Item {
                                label: "Banir".to_string(),
                                icon: Some("icons/trash-2.svg"),
                                destructive: true,
                                action: ContextMenuAction::BanMember {
                                    guild_id: gid.clone(),
                                    user_id: member_for_ctx.id.clone(),
                                },
                            });
                        }
                    }
                }

                entries.push(ContextMenuEntry::Separator);
                entries.push(ContextMenuEntry::Item {
                    label: "Copiar ID".to_string(),
                    icon: Some("icons/copy.svg"),
                    destructive: false,
                    action: ContextMenuAction::CopyText(member_for_ctx.id.clone()),
                });

                bridge_ctx.update(cx, |b, cx| {
                    b.open_context_menu((f32::from(pos.x), f32::from(pos.y)), entries, cx);
                });
            })
            .child(avatar_circle(
                &name,
                member
                    .avatar_url
                    .as_deref()
                    .map(|u| resolve_media_url(base_url, u))
                    .as_deref(),
                32.0,
                is_speaking,
                Some(member.status),
            ))
            .child(text_col)
            .when_some(dm_group_remove_id.map(str::to_string), |row, gid| {
                row.child(
                    div()
                        .id(SharedString::from(format!(
                            "dm-group-kick-{}",
                            member_id_remove
                        )))
                        .w(px(20.0))
                        .h(px(20.0))
                        .rounded(px(4.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .flex_shrink_0()
                        .opacity(0.0)
                        .group_hover(hover_group, |s| s.opacity(1.0))
                        .hover(move |s| s.bg(rgb(palette.bg_active)))
                        .tooltip(move |_window, cx| {
                            cx.new(|_| RailTooltip {
                                text: "Remover do grupo".to_string(),
                                palette,
                            })
                            .into()
                        })
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(move |_, _, cx| {
                            cx.stop_propagation();
                            let gid = gid.clone();
                            let uid = member_id_remove.clone();
                            bridge_remove.update(cx, |b, cx| {
                                if let Some(grp) =
                                    b.snapshot.dm_groups.iter_mut().find(|g| g.id == gid)
                                {
                                    grp.members.retain(|u| u.id != uid);
                                }
                                cx.notify();
                                let core = Arc::clone(&b.core);
                                let gid_api = gid.clone();
                                let uid_api = uid.clone();
                                let task = b.rt.spawn(async move {
                                    core.api()
                                        .remove_dm_group_member(&gid_api, &uid_api)
                                        .await
                                        .map_err(|e| e.to_string())?;
                                    let _ = core.hydrate().await;
                                    Ok::<_, String>(())
                                });
                                cx.spawn(async move |this, cx| match task.await {
                                    Ok(Ok(())) | Ok(Err(_)) | Err(_) => {
                                        let _ = this.update(cx, |b, cx| b.refresh_snapshot(cx));
                                    }
                                })
                                .detach();
                            });
                        })
                        .child(svg_icon("icons/x.svg", 12.0, rgb(palette.text_muted))),
                )
            })
    }
}

// ============================================================================
// UserBar (Avatar w/ speaking ring, Game Activity w/ gray elapsed, Voice bar)
// ============================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AudioDropupKind {
    Input,
    Output,
}

pub struct UserBar {
    bridge: Entity<AppBridge>,
    show_status_menu: bool,
    show_voice_popout: bool,
    audio_dropup: Option<AudioDropupKind>,
    audio_device_dropdown_open: bool,
    audio_popout_outside_pos: Option<gpui::Point<gpui::Pixels>>,
    audio_devices: Vec<AudioDeviceInfo>,
    _sub: Subscription,
    _activity_timer: Option<Task<()>>,
}

impl UserBar {
    pub fn new(bridge: Entity<AppBridge>, cx: &mut Context<Self>) -> Self {
        let sub = cx.observe(&bridge, |this, _, cx| {
            this.sync_activity_timer(cx);
            cx.notify();
        });
        let mut bar = Self {
            bridge,
            show_status_menu: false,
            show_voice_popout: false,
            audio_dropup: None,
            audio_device_dropdown_open: false,
            audio_popout_outside_pos: None,
            audio_devices: Vec::new(),
            _sub: sub,
            _activity_timer: None,
        };
        bar.sync_activity_timer(cx);
        bar.refresh_audio_devices(cx);
        bar
    }

    fn refresh_audio_devices(&mut self, cx: &mut Context<Self>) {
        let rt = self.bridge.read(cx).rt.clone();
        let task = rt.spawn(async move {
            tokio::task::spawn_blocking(MediaBridge::list_devices)
                .await
                .unwrap_or_default()
        });
        cx.spawn(async move |this, cx| {
            if let Ok(devices) = task.await {
                let _ = this.update(cx, |bar, cx| {
                    bar.audio_devices = devices;
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn toggle_audio_dropup(&mut self, kind: AudioDropupKind, cx: &mut Context<Self>) {
        if self.audio_dropup == Some(kind) {
            self.audio_dropup = None;
            self.audio_device_dropdown_open = false;
        } else {
            self.show_status_menu = false;
            self.audio_dropup = Some(kind);
            self.audio_device_dropdown_open = false;
            self.refresh_audio_devices(cx);
        }
        cx.notify();
    }

    fn select_audio_device(
        &mut self,
        kind: AudioDropupKind,
        device_id: String,
        cx: &mut Context<Self>,
    ) {
        let (media, rt, mut next_settings) = {
            let b = self.bridge.read(cx);
            (
                Arc::clone(&b.media),
                b.rt.clone(),
                b.snapshot.settings.clone(),
            )
        };
        match kind {
            AudioDropupKind::Input => {
                next_settings.audio_input_device_id = device_id.clone();
                rt.spawn(async move {
                    let _ = media.set_input_device(device_id).await;
                });
            }
            AudioDropupKind::Output => {
                next_settings.audio_output_device_id = device_id.clone();
                rt.spawn(async move {
                    let _ = media.set_output_device(device_id).await;
                });
            }
        }
        self.bridge.update(cx, |b, cx| {
            b.update_settings(next_settings, cx);
        });
        self.audio_device_dropdown_open = false;
        cx.notify();
    }

    fn adjust_audio_volume(&mut self, kind: AudioDropupKind, delta: i32, cx: &mut Context<Self>) {
        let (media, rt, mut next_settings) = {
            let b = self.bridge.read(cx);
            (
                Arc::clone(&b.media),
                b.rt.clone(),
                b.snapshot.settings.clone(),
            )
        };
        match kind {
            AudioDropupKind::Input => {
                let vol = (next_settings.input_volume as i32 + delta).clamp(0, 200) as u32;
                next_settings.input_volume = vol;
                rt.spawn(async move {
                    media.set_input_volume(vol as f32).await;
                });
            }
            AudioDropupKind::Output => {
                let vol = (next_settings.output_volume as i32 + delta).clamp(0, 200) as u32;
                next_settings.output_volume = vol;
                rt.spawn(async move {
                    media.set_output_volume(vol as f32).await;
                });
            }
        }
        self.bridge.update(cx, |b, cx| {
            b.update_settings(next_settings, cx);
        });
        cx.notify();
    }

    fn set_user_status(&mut self, status: UserStatus, cx: &mut Context<Self>) {
        self.show_status_menu = false;
        let (core, rt) = self.bridge.update(cx, |b, cx| {
            if let Some(ref mut user) = b.snapshot.current_user {
                user.status = status;
            }
            cx.notify();
            (Arc::clone(&b.core), b.rt.clone())
        });

        let task = rt.spawn(async move {
            core.update_presence(Some(status), None, None)
                .await
                .map_err(|e| e.to_string())
        });

        cx.spawn(async move |this, cx| {
            match task.await {
                Ok(Ok(_)) => {
                    let _ = this.update(cx, |bar, cx| {
                        bar.bridge.update(cx, |b, cx| b.refresh_snapshot(cx));
                    });
                }
                Ok(Err(err)) => tracing::warn!("set_user_status failed: {err}"),
                Err(err) => tracing::warn!("set_user_status join failed: {err}"),
            }
        })
        .detach();
    }

    fn has_active_activity(bridge: &AppBridge) -> bool {
        bridge.voice_joined_at.is_some()
            || bridge.detected_activity.is_some()
            || bridge
                .snapshot
                .current_user
                .as_ref()
                .and_then(|u| u.custom_activity.as_ref())
                .is_some()
    }

    fn sync_activity_timer(&mut self, cx: &mut Context<Self>) {
        let active = Self::has_active_activity(self.bridge.read(cx));
        if active && self._activity_timer.is_none() {
            let task = cx.spawn(async move |this, cx| loop {
                cx.background_executor()
                    .timer(Duration::from_secs(1))
                    .await;
                let keep_going = this
                    .update(cx, |bar, cx| {
                        let still_active = Self::has_active_activity(bar.bridge.read(cx));
                        if !still_active {
                            bar._activity_timer = None;
                            return false;
                        }
                        cx.notify();
                        true
                    })
                    .unwrap_or(false);
                if !keep_going {
                    break;
                }
            });
            self._activity_timer = Some(task);
        } else if !active {
            self._activity_timer = None;
        }
    }

    fn format_elapsed(start_ms_or_sec: u64) -> String {
        let now_secs = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let start_secs = if start_ms_or_sec > 1_000_000_000_000 {
            start_ms_or_sec / 1000
        } else {
            start_ms_or_sec
        };
        let elapsed = now_secs.saturating_sub(start_secs);
        let hours = elapsed / 3600;
        let mins = (elapsed % 3600) / 60;
        let secs = elapsed % 60;
        if hours > 0 {
            format!("{hours:02}:{mins:02}:{secs:02}")
        } else {
            format!("{mins:02}:{secs:02}")
        }
    }

    fn voice_channel_label(bridge: &AppBridge, channel_id: &str) -> String {
        for g in &bridge.snapshot.guilds {
            if let Some(ch) = g.channels.iter().find(|c| c.id == channel_id) {
                return format!("{} / {}", ch.name, g.name);
            }
        }
        "Canal de Voz".to_string()
    }
}

impl Render for UserBar {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (
            palette,
            user_opt,
            voice_status,
            voice_channel_id,
            voice_label,
            voice_joined_at,
            voice_error,
            muted,
            deafened,
            cam_on,
            screenshare_on,
            activity_info,
            is_speaking,
            base_url,
            settings,
        ) = {
            let b = self.bridge.read(cx);
            let user_opt = b.snapshot.current_user.clone();
            let is_speaking = user_opt
                .as_ref()
                .map(|u| b.is_user_speaking(&u.id))
                .unwrap_or(false);
            let voice_status = b.voice_connection_status();
            let voice_channel_id = b.voice_target_channel_id().map(str::to_string);
            let voice_label = voice_channel_id
                .as_deref()
                .map(|cid| Self::voice_channel_label(b, cid));

            let activity_info: Option<(String, Option<String>)> =
                if let Some(ref det) = b.detected_activity {
                    Some((
                        det.name.clone(),
                        Some(Self::format_elapsed(det.start_time)),
                    ))
                } else if let Some(ref u) = user_opt {
                    u.custom_activity.as_ref().map(|act| {
                        let elapsed = act
                            .start_time
                            .filter(|&t| t > 0)
                            .map(|t| Self::format_elapsed(t as u64));
                        (act.name.clone(), elapsed)
                    })
                } else {
                    None
                };

            (
                b.palette(),
                user_opt,
                voice_status,
                voice_channel_id,
                voice_label,
                b.voice_joined_at,
                b.voice_error.clone(),
                b.snapshot.voice_muted,
                b.snapshot.voice_deafened,
                b.voice_camera_on,
                b.snapshot.voice_screensharing,
                activity_info,
                is_speaking,
                b.base_url.clone(),
                b.snapshot.settings.clone(),
            )
        };
        let is_voice_connected = voice_status == VoiceConnectionStatus::Connected;

        let mut card = div()
            .mx(px(6.0))
            .mb(px(6.0))
            .rounded(px(12.0))
            .bg(rgb(palette.bg_darkest))
            .border_1()
            .border_color(rgba(palette.border_subtle))
            .overflow_hidden()
            .flex()
            .flex_col();

        if let Some(err) = voice_error {
            let bridge_clear = self.bridge.clone();
            card = card.child(
                div()
                    .w_full()
                    .px(px(10.0))
                    .py(px(6.0))
                    .bg(rgba(0xda373c22))
                    .border_b_1()
                    .border_color(rgba(palette.border_subtle))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(6.0))
                    .child(
                        div()
                            .flex_1()
                            .overflow_hidden()
                            .text_color(rgb(DND_RED))
                            .text_xs()
                            .child(err),
                    )
                    .child(
                        div()
                            .id("userbar-voice-err-dismiss")
                            .p(px(2.0))
                            .rounded(px(4.0))
                            .cursor_pointer()
                            .hover(move |s| s.bg(rgb(palette.bg_hover)))
                            .on_click(move |_, _, cx| {
                                bridge_clear.update(cx, |b, cx| {
                                    b.voice_error = None;
                                    cx.notify();
                                });
                            })
                            .child(svg_icon("icons/x.svg", 12.0, rgb(palette.text_secondary))),
                    ),
            );
        }

        // 1. Game activity preview bar
        if let Some((game_name, elapsed_opt)) = activity_info {
            let mut act_row = div()
                .w_full()
                .px(px(10.0))
                .py(px(6.0))
                .border_b_1()
                .border_color(rgba(palette.border_subtle))
                .flex()
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .flex_1()
                        .overflow_hidden()
                        .child(svg_icon(
                            "icons/gamepad-2.svg",
                            13.0,
                            rgb(palette.text_secondary),
                        ))
                        .child(
                            div()
                                .flex_1()
                                .overflow_hidden()
                                .text_ellipsis()
                                .whitespace_nowrap()
                                .text_color(rgb(palette.text_secondary))
                                .text_xs()
                                .font_weight(FontWeight::MEDIUM)
                                .child(format!("Jogando {game_name}")),
                        ),
                );

            if let Some(elapsed) = elapsed_opt {
                act_row = act_row.child(
                    div()
                        .text_color(rgb(palette.text_muted))
                        .text_size(px(11.0))
                        .flex_shrink_0()
                        .child(elapsed),
                );
            }

            card = card.child(act_row);
        }

        // 2. Voice connection bar (2-column grid for Câmera & Tela + disconnect)
        if voice_channel_id.is_some() {
            let bridge_cam = self.bridge.clone();
            let bridge_screen = self.bridge.clone();
            let bridge_disc = self.bridge.clone();
            let next_cam = !cam_on;
            let status_color = if is_voice_connected {
                SPEAKING_GREEN
            } else {
                IDLE_YELLOW
            };
            let status_label = if is_voice_connected {
                "Voz Conectada"
            } else {
                "Conectando..."
            };

            let mut voice_section = div()
                .w_full()
                .px(px(10.0))
                .py(px(8.0))
                .border_b_1()
                .border_color(rgba(palette.border_subtle))
                .flex()
                .flex_col()
                .gap(px(8.0))
                .child(
                    div()
                        .w_full()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(6.0))
                        .child(
                            div()
                                .id("userbar-voice-status-btn")
                                .flex_1()
                                .overflow_hidden()
                                .rounded(px(6.0))
                                .px(px(4.0))
                                .py(px(2.0))
                                .cursor_pointer()
                                .hover(move |s| s.bg(rgb(palette.bg_hover)))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.audio_dropup = None;
                                    this.show_status_menu = false;
                                    this.show_voice_popout = !this.show_voice_popout;
                                    cx.notify();
                                }))
                                .flex()
                                .flex_col()
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(5.0))
                                        .child(
                                            div()
                                                .flex()
                                                .items_end()
                                                .gap(px(1.5))
                                                .h(px(12.0))
                                                .child(div().w(px(2.5)).h(px(4.0)).rounded(px(1.0)).bg(rgb(status_color)))
                                                .child(div().w(px(2.5)).h(px(7.0)).rounded(px(1.0)).bg(rgb(status_color)))
                                                .child(div().w(px(2.5)).h(px(10.0)).rounded(px(1.0)).bg(rgb(status_color)))
                                                .child(div().w(px(2.5)).h(px(12.0)).rounded(px(1.0)).bg(rgb(status_color))),
                                        )
                                        .child(
                                            div()
                                                .text_color(rgb(status_color))
                                                .text_xs()
                                                .font_weight(FontWeight::BOLD)
                                                .child(status_label),
                                        )
                                        .when(is_voice_connected, |d| {
                                            d.child(svg_icon(
                                                "icons/lock.svg",
                                                11.0,
                                                rgb(SPEAKING_GREEN),
                                            ))
                                        }),
                                )
                                .child(
                                    div()
                                        .overflow_hidden()
                                        .text_ellipsis()
                                        .whitespace_nowrap()
                                        .text_color(rgb(palette.text_muted))
                                        .text_size(px(11.0))
                                        .child(voice_label.clone().unwrap_or_default()),
                                ),
                        )
                        .child(
                            svg_icon_button(
                                "voice-disc-btn",
                                "icons/phone-off.svg",
                                false,
                                true,
                            )
                            .on_click(move |_, _, cx| {
                                bridge_disc.update(cx, |b, cx| {
                                    b.leave_voice(cx);
                                });
                            }),
                        ),
                );

            if is_voice_connected {
                voice_section = voice_section.child(
                    div()
                        .w_full()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .child({
                            let has_camera = self.bridge.read(cx).has_camera;
                            let can_cam = has_camera || cam_on;
                            div()
                                .id("voice-cam-btn")
                                .flex_1()
                                .h(px(30.0))
                                .rounded(px(6.0))
                                .bg(if cam_on {
                                    rgb(SPEAKING_GREEN)
                                } else {
                                    rgb(palette.bg_elevated)
                                })
                                .when(!can_cam, |d| d.opacity(0.45).cursor_not_allowed())
                                .when(can_cam, |d| {
                                    d.cursor_pointer()
                                        .hover(move |s| {
                                            if cam_on {
                                                s.opacity(0.9)
                                            } else {
                                                s.bg(rgb(palette.bg_hover))
                                            }
                                        })
                                        .on_click(move |_, _, cx| {
                                            bridge_cam.update(cx, |b, cx| {
                                                b.toggle_camera(next_cam, cx);
                                            });
                                        })
                                })
                                .flex()
                                .items_center()
                                .justify_center()
                                .gap(px(6.0))
                                .text_color(if cam_on {
                                    rgb(0xffffff)
                                } else {
                                    rgb(palette.text_primary)
                                })
                                .text_xs()
                                .font_weight(FontWeight::MEDIUM)
                                .child(svg_icon(
                                    if cam_on {
                                        "icons/video.svg"
                                    } else {
                                        "icons/video-off.svg"
                                    },
                                    14.0,
                                    if cam_on {
                                        rgb(0xffffff)
                                    } else {
                                        rgb(palette.text_primary)
                                    },
                                ))
                                .child("Câmera")
                        })
                        .child(
                            div()
                                .id("voice-screen-btn")
                                .flex_1()
                                .h(px(30.0))
                                .rounded(px(6.0))
                                .bg(if screenshare_on {
                                    rgb(SPEAKING_GREEN)
                                } else {
                                    rgb(palette.bg_elevated)
                                })
                                .hover(move |s| {
                                    if screenshare_on {
                                        s.opacity(0.9)
                                    } else {
                                        s.bg(rgb(palette.bg_hover))
                                    }
                                })
                                .flex()
                                .items_center()
                                .justify_center()
                                .gap(px(6.0))
                                .cursor_pointer()
                                .text_color(rgb(palette.text_primary))
                                .text_xs()
                                .font_weight(FontWeight::MEDIUM)
                                .on_click(move |_, _, cx| {
                                    bridge_screen.update(cx, |b, cx| {
                                        if screenshare_on {
                                            b.stop_screen_share(cx);
                                        } else {
                                            b.open_modal(ActiveModal::ScreenShare, cx);
                                        }
                                    });
                                })
                                .child(svg_icon(
                                    "icons/monitor.svg",
                                    14.0,
                                    rgb(palette.text_primary),
                                ))
                                .child("Tela"),
                        ),
                );
            }

            card = card.child(voice_section);
        }

        // 3. Local user row
        let mut root = div().relative().w_full().flex_shrink_0();

        if let Some(ref user) = user_opt {
            let display = user
                .display_name
                .as_deref()
                .filter(|s| !s.is_empty())
                .unwrap_or(&user.username)
                .to_string();
            let sub_status = if user.status != UserStatus::Offline {
                user.custom_status
                    .clone()
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or_else(|| status_label(user.status).to_string())
            } else {
                status_label(user.status).to_string()
            };

            let bridge_mute = self.bridge.clone();
            let bridge_deaf = self.bridge.clone();
            let bridge_settings = self.bridge.clone();

            card = card.child(
                div()
                    .w_full()
                    .h(px(54.0))
                    .px(px(8.0))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(6.0))
                    .child(
                        div()
                            .id("userbar-profile-btn")
                            .flex_1()
                            .px(px(4.0))
                            .py(px(4.0))
                            .rounded(px(8.0))
                            .overflow_hidden()
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .cursor_pointer()
                            .hover(move |s| s.bg(rgb(palette.bg_hover)))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.audio_dropup = None;
                                this.show_status_menu = !this.show_status_menu;
                                cx.notify();
                            }))
                            .child(avatar_circle(
                                &display,
                                user.avatar_url
                                    .as_deref()
                                    .map(|u| resolve_media_url(&base_url, u))
                                    .as_deref(),
                                34.0,
                                is_speaking,
                                Some(user.status),
                            ))
                            .child(
                                div()
                                    .flex_1()
                                    .overflow_hidden()
                                    .flex()
                                    .flex_col()
                                    .child(
                                        div()
                                            .overflow_hidden()
                                            .text_ellipsis()
                                            .whitespace_nowrap()
                                            .text_color(rgb(palette.text_primary))
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child(display),
                                    )
                                    .child(
                                        div()
                                            .overflow_hidden()
                                            .text_ellipsis()
                                            .whitespace_nowrap()
                                            .text_color(rgb(palette.text_muted))
                                            .text_size(px(11.0))
                                            .child(sub_status),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(2.0))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .child(
                                        svg_icon_button(
                                            "userbar-mute-btn",
                                            if muted {
                                                "icons/mic-off.svg"
                                            } else {
                                                "icons/mic.svg"
                                            },
                                            false,
                                            muted,
                                        )
                                        .on_click(move |_, _, cx| {
                                            bridge_mute.update(cx, |b, cx| b.toggle_mute(cx));
                                        }),
                                    )
                                    .child({
                                        let mic_open = self.audio_dropup == Some(AudioDropupKind::Input);
                                        div()
                                            .id("userbar-mic-chevron")
                                            .w(px(16.0))
                                            .h(px(28.0))
                                            .rounded(px(4.0))
                                            .when(mic_open, |d| d.bg(rgb(palette.bg_active)))
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .cursor_pointer()
                                            .hover(move |s| s.bg(rgb(palette.bg_hover)))
                                            .when(!mic_open, |d| {
                                                d.on_click(cx.listener(|this, _, _, cx| {
                                                    this.toggle_audio_dropup(
                                                        AudioDropupKind::Input,
                                                        cx,
                                                    );
                                                }))
                                            })
                                            .child(svg_icon(
                                                if mic_open {
                                                    "icons/chevron-down.svg"
                                                } else {
                                                    "icons/chevron-up.svg"
                                                },
                                                11.0,
                                                rgb(if mic_open {
                                                    palette.text_primary
                                                } else {
                                                    palette.text_muted
                                                }),
                                            ))
                                    }),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .child(
                                        svg_icon_button(
                                            "userbar-deaf-btn",
                                            if deafened {
                                                "icons/headphone-off.svg"
                                            } else {
                                                "icons/headphones.svg"
                                            },
                                            false,
                                            deafened,
                                        )
                                        .on_click(move |_, _, cx| {
                                            bridge_deaf.update(cx, |b, cx| b.toggle_deafen(cx));
                                        }),
                                    )
                                    .child({
                                        let deaf_open = self.audio_dropup == Some(AudioDropupKind::Output);
                                        div()
                                            .id("userbar-deaf-chevron")
                                            .w(px(16.0))
                                            .h(px(28.0))
                                            .rounded(px(4.0))
                                            .when(deaf_open, |d| d.bg(rgb(palette.bg_active)))
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .cursor_pointer()
                                            .hover(move |s| s.bg(rgb(palette.bg_hover)))
                                            .when(!deaf_open, |d| {
                                                d.on_click(cx.listener(|this, _, _, cx| {
                                                    this.toggle_audio_dropup(
                                                        AudioDropupKind::Output,
                                                        cx,
                                                    );
                                                }))
                                            })
                                            .child(svg_icon(
                                                if deaf_open {
                                                    "icons/chevron-down.svg"
                                                } else {
                                                    "icons/chevron-up.svg"
                                                },
                                                11.0,
                                                rgb(if deaf_open {
                                                    palette.text_primary
                                                } else {
                                                    palette.text_muted
                                                }),
                                            ))
                                    }),
                            )
                            .child(
                                svg_icon_button(
                                    "userbar-settings-btn",
                                    "icons/settings.svg",
                                    false,
                                    false,
                                )
                                .on_click(move |_, _, cx| {
                                    bridge_settings.update(cx, |b, cx| {
                                        b.open_modal(ActiveModal::Settings, cx);
                                    });
                                }),
                            ),
                    ),
            );
        }

        root = root.child(card);

        // Floating Status Menu Popover
        if self.show_status_menu {
            if let Some(ref user) = user_opt {
                let mut status_menu = div()
                    .id("userbar-status-popover")
                    .absolute()
                    .bottom(px(64.0))
                    .left(px(8.0))
                    .w(px(230.0))
                    .occlude()
                    .p(px(8.0))
                    .rounded(px(10.0))
                    .bg(rgb(palette.bg_darkest))
                    .border_1()
                    .border_color(rgba(palette.border_subtle))
                    .shadow_lg()
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                        this.show_status_menu = false;
                        cx.notify();
                    }))
                    .child(
                        div()
                            .px(px(6.0))
                            .py(px(2.0))
                            .text_color(rgb(palette.text_muted))
                            .text_size(px(10.0))
                            .font_weight(FontWeight::BOLD)
                            .child("DEFINIR STATUS"),
                    );

                let status_options = [
                    (UserStatus::Online, "Disponível", "status-opt-online"),
                    (UserStatus::Idle, "Ausente", "status-opt-idle"),
                    (UserStatus::Dnd, "Não Perturbe", "status-opt-dnd"),
                    (UserStatus::Offline, "Invisível", "status-opt-offline"),
                ];

                for (st, label, btn_id) in status_options {
                    let is_current = user.status == st;
                    let mut row = div()
                        .id(btn_id)
                        .w_full()
                        .px(px(8.0))
                        .py(px(5.0))
                        .rounded(px(6.0))
                        .bg(if is_current {
                            rgb(palette.bg_active)
                        } else {
                            rgba(0x00000000)
                        })
                        .flex()
                        .items_center()
                        .justify_between()
                        .cursor_pointer()
                        .hover(move |s| s.bg(rgb(palette.bg_hover)))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.set_user_status(st, cx);
                        }))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(8.0))
                                .child(
                                    div()
                                        .w(px(8.0))
                                        .h(px(8.0))
                                        .rounded_full()
                                        .bg(status_color(st)),
                                )
                                .child(
                                    div()
                                        .text_color(rgb(palette.text_primary))
                                        .text_xs()
                                        .font_weight(FontWeight::MEDIUM)
                                        .child(label),
                                ),
                        );

                    if is_current {
                        row = row.child(svg_icon("icons/check.svg", 13.0, rgb(palette.brand)));
                    }

                    status_menu = status_menu.child(row);
                }

                let bridge_profile = self.bridge.clone();
                let user_for_profile = user.clone();
                status_menu = status_menu
                    .child(
                        div()
                            .w_full()
                            .h(px(1.0))
                            .my(px(2.0))
                            .bg(rgba(palette.border_subtle)),
                    )
                    .child(
                        div()
                            .id("userbar-view-profile-btn")
                            .w_full()
                            .px(px(8.0))
                            .py(px(5.0))
                            .rounded(px(6.0))
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .cursor_pointer()
                            .hover(move |s| s.bg(rgb(palette.bg_hover)))
                            .on_click(cx.listener(move |this, ev: &gpui::ClickEvent, _, cx| {
                                this.show_status_menu = false;
                                let u = user_for_profile.clone();
                                let pos = ev.position();
                                bridge_profile.update(cx, |b, cx| {
                                    b.open_user_profile(
                                        u,
                                        Some((f32::from(pos.x), f32::from(pos.y))),
                                        cx,
                                    );
                                });
                                cx.notify();
                            }))
                            .child(svg_icon(
                                "icons/users.svg",
                                13.0,
                                rgb(palette.text_secondary),
                            ))
                            .child(
                                div()
                                    .text_color(rgb(palette.text_primary))
                                    .text_xs()
                                    .font_weight(FontWeight::MEDIUM)
                                    .child("Ver Perfil"),
                            ),
                    );

                root = root.child(status_menu);
            }
        }

        // Floating AudioDeviceDropup popout containing a SelectDropdown + volume controls
        if let Some(kind) = self.audio_dropup {
            let is_input = kind == AudioDropupKind::Input;
            let kind_str = if is_input { "audioinput" } else { "audiooutput" };
            let title = if is_input {
                "DISPOSITIVO DE ENTRADA"
            } else {
                "DISPOSITIVO DE SAÍDA"
            };
            let current_dev_id = if is_input {
                settings.audio_input_device_id.as_str()
            } else {
                settings.audio_output_device_id.as_str()
            };
            let current_vol = if is_input {
                settings.input_volume
            } else {
                settings.output_volume
            };

            let mut options = vec![DropdownOption::new("", "Padrão do Sistema")];
            for dev in self.audio_devices.iter().filter(|d| d.kind == kind_str) {
                options.push(DropdownOption::new(dev.device_id.clone(), dev.label.clone()));
            }

            let entity_open = cx.entity().clone();
            let entity_close_dd = cx.entity().clone();
            let entity_select = cx.entity().clone();
            let dropdown_open = self.audio_device_dropdown_open;

            let device_select = SelectDropdown::new(
                if is_input {
                    "userbar-input-select"
                } else {
                    "userbar-output-select"
                },
                options,
                current_dev_id,
                dropdown_open,
                palette,
            )
            .placeholder("Padrão do Sistema")
            .menu_width(244.0)
            .placement(DropdownPlacement::Above)
            .priority(3)
            .on_open(move |_, cx| {
                entity_open.update(cx, |this, cx| {
                    this.audio_device_dropdown_open = true;
                    cx.notify();
                });
            })
            .on_close(move |window, cx| {
                let mouse_pos = window.mouse_position();
                entity_close_dd.update(cx, |this, cx| {
                    let outside_popout = this.audio_popout_outside_pos.take() == Some(mouse_pos);
                    this.audio_device_dropdown_open = false;
                    if outside_popout {
                        this.audio_dropup = None;
                    }
                    cx.notify();
                });
            })
            .on_select(move |dev_id, _, cx| {
                entity_select.update(cx, |this, cx| {
                    this.select_audio_device(kind, dev_id, cx);
                });
            })
            .render();

            let popout = div()
                .id("userbar-audio-dropup")
                .absolute()
                .bottom(px(64.0))
                .left(px(6.0))
                .w(px(264.0))
                .occlude()
                .p(px(10.0))
                .rounded(px(10.0))
                .bg(rgb(palette.bg_darkest))
                .border_1()
                .border_color(rgba(palette.border_subtle))
                .shadow_lg()
                .flex()
                .flex_col()
                .gap(px(8.0))
                .on_mouse_down(MouseButton::Left, |_, _, cx| {
                    cx.stop_propagation();
                })
                .on_mouse_down_out(cx.listener(|this, _, window, cx| {
                    if this.audio_device_dropdown_open {
                        this.audio_popout_outside_pos = Some(window.mouse_position());
                    } else {
                        this.audio_dropup = None;
                        this.audio_popout_outside_pos = None;
                        cx.notify();
                    }
                }))
                .child(
                    div()
                        .text_color(rgb(palette.text_muted))
                        .text_size(px(10.0))
                        .font_weight(FontWeight::BOLD)
                        .child(title),
                )
                .child(device_select)
                .child(
                    div()
                        .w_full()
                        .h(px(1.0))
                        .bg(rgba(palette.border_subtle)),
                )
                .child(
                    div()
                        .w_full()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .text_color(rgb(palette.text_secondary))
                                .text_xs()
                                .font_weight(FontWeight::MEDIUM)
                                .child(if is_input {
                                    "Volume de Entrada"
                                } else {
                                    "Volume de Saída"
                                }),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(6.0))
                                .child(
                                    div()
                                        .id("audio-vol-minus")
                                        .w(px(22.0))
                                        .h(px(22.0))
                                        .rounded(px(4.0))
                                        .bg(rgb(palette.bg_elevated))
                                        .hover(move |s| s.bg(rgb(palette.bg_hover)))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .cursor_pointer()
                                        .text_color(rgb(palette.text_primary))
                                        .text_xs()
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.adjust_audio_volume(kind, -10, cx);
                                        }))
                                        .child("-"),
                                )
                                .child(
                                    div()
                                        .min_w(px(36.0))
                                        .text_center()
                                        .text_color(rgb(palette.text_primary))
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .child(format!("{current_vol}%")),
                                )
                                .child(
                                    div()
                                        .id("audio-vol-plus")
                                        .w(px(22.0))
                                        .h(px(22.0))
                                        .rounded(px(4.0))
                                        .bg(rgb(palette.bg_elevated))
                                        .hover(move |s| s.bg(rgb(palette.bg_hover)))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .cursor_pointer()
                                        .text_color(rgb(palette.text_primary))
                                        .text_xs()
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.adjust_audio_volume(kind, 10, cx);
                                        }))
                                        .child("+"),
                                ),
                        ),
                );

            root = root.child(popout);
        }

        // Floating VoiceConnectionPopout
        if self.show_voice_popout && voice_channel_id.is_some() {
            let duration_str = if is_voice_connected {
                ChannelList::format_voice_duration(voice_joined_at)
                    .unwrap_or_else(|| "00:00".to_string())
            } else {
                "--:--".to_string()
            };
            let ch_label = voice_label.unwrap_or_else(|| "Canal de Voz".to_string());
            let popout_color = if is_voice_connected {
                SPEAKING_GREEN
            } else {
                IDLE_YELLOW
            };
            let popout_status = if is_voice_connected {
                "Voz Conectada"
            } else {
                "Conectando..."
            };
            let popout = div()
                .id("voice-connection-popout")
                .absolute()
                .bottom(px(142.0))
                .left(px(8.0))
                .w(px(268.0))
                .occlude()
                .p(px(12.0))
                .rounded(px(10.0))
                .bg(rgb(palette.bg_darkest))
                .border_1()
                .border_color(rgba(palette.border_subtle))
                .shadow_lg()
                .flex()
                .flex_col()
                .gap(px(10.0))
                .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                    this.show_voice_popout = false;
                    cx.notify();
                }))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(6.0))
                                .child(
                                    div()
                                        .flex()
                                        .items_end()
                                        .gap(px(1.5))
                                        .h(px(12.0))
                                        .child(div().w(px(2.5)).h(px(4.0)).rounded(px(1.0)).bg(rgb(popout_color)))
                                        .child(div().w(px(2.5)).h(px(7.0)).rounded(px(1.0)).bg(rgb(popout_color)))
                                        .child(div().w(px(2.5)).h(px(10.0)).rounded(px(1.0)).bg(rgb(popout_color)))
                                        .child(div().w(px(2.5)).h(px(12.0)).rounded(px(1.0)).bg(rgb(popout_color))),
                                )
                                .child(
                                    div()
                                        .text_color(rgb(popout_color))
                                        .text_xs()
                                        .font_weight(FontWeight::BOLD)
                                        .child(popout_status),
                                ),
                        )
                        .child(
                            div()
                                .px(px(6.0))
                                .py(px(2.0))
                                .rounded(px(999.0))
                                .bg(rgb(palette.bg_elevated))
                                .text_color(rgb(palette.text_secondary))
                                .text_size(px(10.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(duration_str),
                        ),
                )
                .child(
                    div()
                        .text_color(rgb(palette.text_primary))
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .overflow_hidden()
                        .text_ellipsis()
                        .whitespace_nowrap()
                        .child(ch_label),
                )
                .when(is_voice_connected, |d| {
                    d.child(
                        div()
                            .px(px(8.0))
                            .py(px(6.0))
                            .rounded(px(6.0))
                            .bg(rgba((SPEAKING_GREEN << 8) | 0x1a))
                            .border_1()
                            .border_color(rgba((SPEAKING_GREEN << 8) | 0x44))
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .child(svg_icon("icons/lock.svg", 13.0, rgb(SPEAKING_GREEN)))
                            .child(
                                div()
                                    .text_color(rgb(SPEAKING_GREEN))
                                    .text_size(px(11.0))
                                    .font_weight(FontWeight::MEDIUM)
                                    .child("Criptografia Ponta-a-Ponta (E2EE)"),
                            ),
                    )
                })
                .child(
                    div()
                        .pt(px(6.0))
                        .border_t_1()
                        .border_color(rgba(palette.border_subtle))
                        .flex()
                        .flex_col()
                        .gap(px(4.0))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .text_size(px(11.0))
                                .child(div().text_color(rgb(palette.text_muted)).child("Microfone"))
                                .child(
                                    div()
                                        .text_color(if muted { rgb(DND_RED) } else { rgb(SPEAKING_GREEN) })
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .child(if muted { "Mutado" } else { "Ativo" }),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .text_size(px(11.0))
                                .child(div().text_color(rgb(palette.text_muted)).child("Áudio"))
                                .child(
                                    div()
                                        .text_color(if deafened { rgb(DND_RED) } else { rgb(SPEAKING_GREEN) })
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .child(if deafened { "Ensurdecido" } else { "Ativo" }),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .text_size(px(11.0))
                                .child(div().text_color(rgb(palette.text_muted)).child("Câmera"))
                                .child(
                                    div()
                                        .text_color(if cam_on { rgb(SPEAKING_GREEN) } else { rgb(palette.text_secondary) })
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .child(if cam_on { "Ligada" } else { "Desligada" }),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .text_size(px(11.0))
                                .child(div().text_color(rgb(palette.text_muted)).child("Transmissão"))
                                .child(
                                    div()
                                        .text_color(if screenshare_on { rgb(SPEAKING_GREEN) } else { rgb(palette.text_secondary) })
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .child(if screenshare_on { "Ao vivo" } else { "Inativa" }),
                                ),
                        ),
                );
            root = root.child(popout);
        }

        root
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn server_drop_reorders_creates_folders_and_pulls_out() {
        let all = vec!["g1".into(), "g2".into(), "g3".into()];

        // 1. Reorder g3 above g1
        let (folders, pos) = apply_server_drop(
            "g3",
            &ServerDropTarget::Guild {
                id: "g1".into(),
                folder_id: None,
                zone: DropZone::Top,
            },
            &[],
            &all,
            &all,
        );
        assert!(folders.is_empty());
        assert_eq!(pos, vec!["g3", "g1", "g2"]);

        // 2. Drop g2 onto center of g1 -> creates folder [g1, g2]
        let (folders, pos) = apply_server_drop(
            "g2",
            &ServerDropTarget::Guild {
                id: "g1".into(),
                folder_id: None,
                zone: DropZone::Center,
            },
            &folders,
            &pos,
            &all,
        );
        assert_eq!(folders.len(), 1);
        assert_eq!(folders[0].guild_ids, vec!["g1", "g2"]);
        let fid = folders[0].id.clone();

        // 3. Drop g3 onto folder header -> joins folder [g1, g2, g3]
        let (folders, pos) = apply_server_drop(
            "g3",
            &ServerDropTarget::Folder(fid.clone()),
            &folders,
            &pos,
            &all,
        );
        assert_eq!(folders[0].guild_ids, vec!["g1", "g2", "g3"]);

        // 4. Reorder g3 above g1 inside same folder -> [g3, g1, g2]
        let (folders, pos) = apply_server_drop(
            "g3",
            &ServerDropTarget::Guild {
                id: "g1".into(),
                folder_id: Some(fid.clone()),
                zone: DropZone::Top,
            },
            &folders,
            &pos,
            &all,
        );
        assert_eq!(folders[0].guild_ids, vec!["g3", "g1", "g2"]);

        // 5. Pull g3 and g1 out to root -> remaining 1-guild folder dissolves
        let (folders, pos) = apply_server_drop("g3", &ServerDropTarget::Root, &folders, &pos, &all);
        assert_eq!(folders[0].guild_ids, vec!["g1", "g2"]);
        let (folders, pos) = apply_server_drop("g1", &ServerDropTarget::Root, &folders, &pos, &all);
        assert!(folders.is_empty());
        assert_eq!(pos.last().map(String::as_str), Some("g1"));
    }

    #[test]
    fn channel_reorder_moves_between_categories_and_root() {
        let mk = |id: &str, pos: i32, cat: Option<&str>, kind: ChannelType| Channel {
            id: id.into(),
            name: id.into(),
            channel_type: kind,
            position: pos,
            category_id: cat.map(str::to_string),
            ..Default::default()
        };
        let channels = vec![
            mk("cat1", 0, None, ChannelType::Category),
            mk("c1", 0, Some("cat1"), ChannelType::Text),
            mk("c2", 1, Some("cat1"), ChannelType::Text),
            mk("root1", 0, None, ChannelType::Text),
        ];

        // Move root1 above c1 inside cat1
        let updates = compute_channel_reorder(
            "root1",
            &ChannelDropTarget::Channel {
                id: "c1".into(),
                category_id: Some("cat1".into()),
                bottom: false,
            },
            &channels,
        );
        let ids: Vec<&str> = updates.iter().map(|u| u.id.as_str()).collect();
        assert_eq!(ids, vec!["root1", "c1", "c2"]);
        assert!(updates.iter().all(|u| u.category_id.as_deref() == Some("cat1") && !u.clear_category));

        // Drop c2 onto root -> clears category
        let root_updates = compute_channel_reorder(
            "c2",
            &ChannelDropTarget::Root { top: false },
            &channels,
        );
        let root_ids: Vec<&str> = root_updates.iter().map(|u| u.id.as_str()).collect();
        assert_eq!(root_ids, vec!["root1", "c2"]);
        assert!(root_updates.iter().all(|u| u.category_id.is_none() && u.clear_category));

        // Voice channels always stay below text channels (chat > call)
        let mixed = vec![
            mk("cat1", 0, None, ChannelType::Category),
            mk("v1", 0, Some("cat1"), ChannelType::Voice),
            mk("t1", 1, Some("cat1"), ChannelType::Text),
            mk("v2", 2, Some("cat1"), ChannelType::Voice),
        ];
        let mixed_updates = compute_channel_reorder(
            "v2",
            &ChannelDropTarget::Channel {
                id: "t1".into(),
                category_id: Some("cat1".into()),
                bottom: false,
            },
            &mixed,
        );
        let mixed_ids: Vec<&str> = mixed_updates.iter().map(|u| u.id.as_str()).collect();
        assert_eq!(mixed_ids, vec!["t1", "v2", "v1"]);
    }
}
