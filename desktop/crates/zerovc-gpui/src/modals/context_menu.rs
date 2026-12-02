use gpui::{
    div, px, rgb, rgba, AnyElement, Entity, InteractiveElement, IntoElement, MouseButton,
    ParentElement, SharedString, StatefulInteractiveElement, Styled, Window,
};
use zerovc_core::types::User;

use crate::bridge::AppBridge;
use crate::theme::{svg_icon, DND_RED};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ContextMenuAction {
    CopyText(String),
    OpenUserProfile(User),
    OpenDmWithUser(String),
    RemoveFriend(String),
    BlockUser(String),
    CloseDmRoom(String),
    LeaveDmGroup(String),
    LeaveGuild(String),
    OpenChannelSettings(String),
    DeleteChannel { guild_id: String, channel_id: String },
    OpenCreateChannel(String),
    OpenServerSettings(String),
    OpenInvite(String),
    KickMember { guild_id: String, user_id: String },
    MuteMember {
        guild_id: String,
        user_id: String,
        duration_secs: i64,
    },
    BanMember { guild_id: String, user_id: String },
    PinMessage {
        channel_id: String,
        message_id: String,
        currently_pinned: bool,
    },
    ReplyMessage(String),
    EditMessage(String),
    DeleteMessage { channel_id: String, message_id: String },
    OpenVoiceVolumePopover { user_id: String, position: (i32, i32) },
}

#[derive(Clone, Debug)]
pub enum ContextMenuEntry {
    Item {
        label: String,
        icon: Option<&'static str>,
        destructive: bool,
        action: ContextMenuAction,
    },
    Separator,
}

#[derive(Clone, Debug)]
pub struct ContextMenuState {
    pub position: (f32, f32),
    pub entries: Vec<ContextMenuEntry>,
}

pub fn render_context_menu(
    state: &ContextMenuState,
    bridge: Entity<AppBridge>,
    window: &Window,
) -> AnyElement {
    let est_h: f32 = 14.0
        + state
            .entries
            .iter()
            .map(|entry| match entry {
                ContextMenuEntry::Item { .. } => 30.0,
                ContextMenuEntry::Separator => 9.0,
            })
            .sum::<f32>();

    let vp = window.viewport_size();
    let vp_w = f32::from(vp.width).max(320.0);
    let vp_h = f32::from(vp.height).max(240.0);
    let left = state.position.0.clamp(8.0, (vp_w - 222.0).max(8.0));
    let top = state.position.1.clamp(8.0, (vp_h - est_h - 12.0).max(8.0));

    let mut card = div()
        .id("context-menu-card")
        .absolute()
        .left(px(left))
        .top(px(top))
        .w(px(210.0))
        .bg(rgb(0x111214))
        .rounded(px(8.0))
        .border_1()
        .border_color(rgba(0xffffff1a))
        .p(px(6.0))
        .shadow_lg()
        .flex()
        .flex_col()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation());

    for (idx, entry) in state.entries.iter().enumerate() {
        match entry {
            ContextMenuEntry::Separator => {
                card = card.child(
                    div()
                        .w_full()
                        .h(px(1.0))
                        .my(px(4.0))
                        .bg(rgba(0xffffff14)),
                );
            }
            ContextMenuEntry::Item {
                label,
                icon,
                destructive,
                action,
            } => {
                let text_color = if *destructive {
                    rgb(DND_RED)
                } else {
                    rgb(crate::theme::active_palette().text_primary)
                };
                let hover_bg = if *destructive {
                    rgba(0xda373c2e)
                } else {
                    rgb(crate::theme::active_palette().bg_hover)
                };
                let bridge_item = bridge.clone();
                let action_clone = action.clone();

                let mut row = div()
                    .id(SharedString::from(format!("ctx-menu-item-{idx}")))
                    .w_full()
                    .rounded(px(4.0))
                    .px(px(8.0))
                    .py(px(6.0))
                    .text_xs()
                    .text_color(text_color)
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .cursor_pointer()
                    .hover(move |s| s.bg(hover_bg))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(move |_, _, cx| {
                        let act = action_clone.clone();
                        bridge_item.update(cx, |b, cx| {
                            b.close_context_menu(cx);
                            b.execute_context_menu_action(act, cx);
                        });
                    });

                if let Some(icon_path) = icon {
                    row = row.child(svg_icon(icon_path, 14.0, text_color));
                }

                row = row.child(label.clone());
                card = card.child(row);
            }
        }
    }

    let bridge_left = bridge.clone();
    let bridge_right = bridge;

    div()
        .id("context-menu-backdrop")
        .absolute()
        .inset_0()
        .occlude()
        .bg(rgba(0x00000000))
        .on_mouse_down(MouseButton::Left, move |_, _, cx| {
            cx.stop_propagation();
            bridge_left.update(cx, |b, cx| b.close_context_menu(cx));
        })
        .on_mouse_down(MouseButton::Right, move |_, _, cx| {
            cx.stop_propagation();
            bridge_right.update(cx, |b, cx| b.close_context_menu(cx));
        })
        .child(card)
        .into_any_element()
}
