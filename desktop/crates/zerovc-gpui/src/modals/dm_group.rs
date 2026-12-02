use std::sync::Arc;

use gpui::prelude::FluentBuilder;
use gpui::{
    div, px, rgb, rgba, App, Context, Entity, FocusHandle, Focusable, FontWeight,
    InteractiveElement, IntoElement, KeyDownEvent, MouseButton, ParentElement, Render,
    SharedString, StatefulInteractiveElement, Styled, Subscription, Window,
};
use zerovc_core::types::{Friendship, FriendshipStatus, User};

use crate::bridge::{ActiveView, AppBridge};
use crate::theme::{avatar_circle, handle_text_input_key_with_clipboard, svg_icon, DND_RED};

const MAX_GROUP_MEMBERS: usize = 14;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ActiveField {
    None,
    GroupName,
    Search,
}

fn peer_user<'a>(f: &'a Friendship, my_id: &str) -> Option<&'a User> {
    match (&f.friend, &f.user) {
        (Some(fr), _) if fr.id != my_id => Some(fr),
        (_, Some(us)) if us.id != my_id => Some(us),
        (Some(fr), _) => Some(fr),
        (_, Some(us)) => Some(us),
        _ => None,
    }
}

pub struct CreateDMGroupModal {
    bridge: Entity<AppBridge>,
    name_input: String,
    search_input: String,
    selected_ids: Vec<String>,
    is_creating: bool,
    error: Option<String>,
    active_field: ActiveField,
    card_focus: FocusHandle,
    name_focus: FocusHandle,
    search_focus: FocusHandle,
    _sub: Subscription,
}

impl Focusable for CreateDMGroupModal {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.card_focus.clone()
    }
}

impl CreateDMGroupModal {
    pub fn new(bridge: Entity<AppBridge>, cx: &mut Context<Self>) -> Self {
        let sub = cx.observe(&bridge, |_, _, cx| cx.notify());
        Self {
            bridge,
            name_input: String::new(),
            search_input: String::new(),
            selected_ids: Vec::new(),
            is_creating: false,
            error: None,
            active_field: ActiveField::None,
            card_focus: cx.focus_handle(),
            name_focus: cx.focus_handle(),
            search_focus: cx.focus_handle(),
            _sub: sub,
        }
    }

    fn close(&self, cx: &mut Context<Self>) {
        self.bridge.update(cx, |b, cx| b.close_modal(cx));
    }

    fn toggle_friend(&mut self, user_id: String, cx: &mut Context<Self>) {
        if let Some(pos) = self.selected_ids.iter().position(|id| id == &user_id) {
            self.selected_ids.remove(pos);
        } else if self.selected_ids.len() < MAX_GROUP_MEMBERS {
            self.selected_ids.push(user_id);
        }
        self.error = None;
        cx.notify();
    }

    fn submit(&mut self, cx: &mut Context<Self>) {
        if self.is_creating {
            return;
        }
        if self.selected_ids.is_empty() {
            self.error = Some("Selecione pelo menos um amigo para o grupo.".to_string());
            cx.notify();
            return;
        }

        self.is_creating = true;
        self.error = None;
        cx.notify();

        let (core, rt) = {
            let b = self.bridge.read(cx);
            (Arc::clone(&b.core), b.rt.clone())
        };
        let group_name = {
            let trimmed = self.name_input.trim();
            if trimmed.is_empty() {
                None
            } else {
                Some(trimmed.to_string())
            }
        };
        let member_ids = self.selected_ids.clone();

        let task = rt.spawn(async move {
            let group = core
                .api()
                .create_dm_group(group_name.as_deref(), &member_ids)
                .await
                .map_err(|e| e.to_string())?;
            let _ = core.api().e2ee_enable_dm_group(&group.id).await;
            let _ = core.hydrate().await;
            Ok::<String, String>(group.id)
        });

        cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |modal, cx| {
                modal.is_creating = false;
                match res {
                    Ok(Ok(group_id)) => {
                        modal.bridge.update(cx, |b, cx| {
                            b.set_active_view(ActiveView::DmGroup { group_id }, cx);
                            b.close_modal(cx);
                            b.refresh_snapshot(cx);
                        });
                    }
                    Ok(Err(err)) => {
                        modal.error = Some(err);
                        cx.notify();
                    }
                    Err(err) => {
                        modal.error = Some(err.to_string());
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }
}

impl Render for CreateDMGroupModal {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (my_id, friends) = {
            let b = self.bridge.read(cx);
            let uid = b
                .snapshot
                .current_user
                .as_ref()
                .map(|u| u.id.clone())
                .unwrap_or_default();
            (uid, b.snapshot.friends.clone())
        };

        let query = self.search_input.trim().to_lowercase();
        let accepted_friends: Vec<User> = friends
            .iter()
            .filter(|f| f.status == FriendshipStatus::Accepted)
            .filter_map(|f| peer_user(f, &my_id).cloned())
            .filter(|u| {
                if query.is_empty() {
                    return true;
                }
                let dn = u.display_name.as_deref().unwrap_or("").to_lowercase();
                u.username.to_lowercase().contains(&query) || dn.contains(&query)
            })
            .collect();

        let total_friends = friends
            .iter()
            .filter(|f| f.status == FriendshipStatus::Accepted)
            .count();

        let name_focused =
            self.name_focus.is_focused(window) && self.active_field == ActiveField::GroupName;
        let search_focused =
            self.search_focus.is_focused(window) && self.active_field == ActiveField::Search;

        let selected_count = self.selected_ids.len();
        let can_create = selected_count > 0 && !self.is_creating;

        let header = div()
            .px(px(20.0))
            .py(px(16.0))
            .border_b_1()
            .border_color(rgba(crate::theme::active_palette().border_subtle))
            .flex()
            .items_center()
            .justify_between()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .child(svg_icon("icons/users.svg", 18.0, rgb(crate::theme::active_palette().text_secondary)))
                    .child(
                        div()
                            .text_color(rgb(crate::theme::active_palette().text_primary))
                            .text_base()
                            .font_weight(FontWeight::BOLD)
                            .child("Criar Grupo de DM"),
                    ),
            )
            .child(
                div()
                    .id("dm-group-close")
                    .w(px(28.0))
                    .h(px(28.0))
                    .rounded(px(6.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .hover(|s| s.bg(rgb(crate::theme::active_palette().bg_hover)))
                    .on_click(cx.listener(|this, _, _, cx| this.close(cx)))
                    .child(svg_icon("icons/x.svg", 16.0, rgb(crate::theme::active_palette().text_muted))),
            );

        let name_display = if self.name_input.is_empty() {
            "Nome do grupo (opcional)".to_string()
        } else {
            self.name_input.clone()
        };

        let search_display = if self.search_input.is_empty() {
            "Buscar amigos...".to_string()
        } else {
            self.search_input.clone()
        };

        let mut list = div()
            .id("dm-group-friends-list")
            .h(px(230.0))
            .overflow_y_scroll()
            .rounded(px(8.0))
            .bg(rgb(crate::theme::active_palette().bg_darkest))
            .border_1()
            .border_color(rgba(crate::theme::active_palette().border_subtle))
            .p(px(6.0))
            .flex()
            .flex_col()
            .gap(px(2.0));

        if accepted_friends.is_empty() {
            list = list.child(
                div()
                    .flex_1()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_color(rgb(crate::theme::active_palette().text_muted))
                    .text_xs()
                    .child(if total_friends == 0 {
                        "Você ainda não tem amigos adicionados."
                    } else {
                        "Nenhum amigo encontrado."
                    }),
            );
        } else {
            for (idx, friend) in accepted_friends.into_iter().enumerate() {
                let fid = friend.id.clone();
                let is_selected = self.selected_ids.iter().any(|id| id == &fid);
                let at_limit = !is_selected && selected_count >= MAX_GROUP_MEMBERS;
                let label = friend
                    .display_name
                    .as_deref()
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or(&friend.username)
                    .to_string();

                list = list.child(
                    div()
                        .id(SharedString::from(format!("dm-group-friend-{idx}")))
                        .px(px(8.0))
                        .py(px(6.0))
                        .rounded(px(6.0))
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(10.0))
                        .when(is_selected, |d| d.bg(rgba(0x5865f226)))
                        .when(!at_limit, |d| {
                            d.cursor_pointer()
                                .hover(|s| s.bg(rgb(crate::theme::active_palette().bg_hover)))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.toggle_friend(fid.clone(), cx);
                                }))
                        })
                        .when(at_limit, |d| d.opacity(0.45))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .items_center()
                                .gap(px(10.0))
                                .child(avatar_circle(
                                    &label,
                                    friend.avatar_url.as_deref(),
                                    28.0,
                                    false,
                                    Some(friend.status),
                                ))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .flex()
                                        .flex_col()
                                        .child(
                                            div()
                                                .text_color(rgb(crate::theme::active_palette().text_primary))
                                                .text_xs()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .truncate()
                                                .child(label),
                                        )
                                        .child(
                                            div()
                                                .text_color(rgb(crate::theme::active_palette().text_muted))
                                                .text_size(px(11.0))
                                                .truncate()
                                                .child(format!("@{}", friend.username)),
                                        ),
                                ),
                        )
                        .child(
                            div()
                                .w(px(18.0))
                                .h(px(18.0))
                                .rounded(px(4.0))
                                .border_1()
                                .border_color(if is_selected {
                                    rgb(crate::theme::active_palette().brand)
                                } else {
                                    rgba(0xffffff33)
                                })
                                .bg(if is_selected {
                                    rgb(crate::theme::active_palette().brand)
                                } else {
                                    rgb(crate::theme::active_palette().bg_darker)
                                })
                                .flex()
                                .items_center()
                                .justify_center()
                                .flex_shrink_0()
                                .when(is_selected, |d| {
                                    d.child(svg_icon("icons/check.svg", 12.0, rgb(crate::theme::active_palette().text_primary)))
                                }),
                        ),
                );
            }
        }

        let mut body = div()
            .p(px(20.0))
            .flex()
            .flex_col()
            .gap(px(12.0))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.0))
                    .child(
                        div()
                            .text_color(rgb(crate::theme::active_palette().text_muted))
                            .text_xs()
                            .font_weight(FontWeight::BOLD)
                            .child("NOME DO GRUPO"),
                    )
                    .child(
                        div()
                            .id("dm-group-name-input")
                            .track_focus(&self.name_focus)
                            .h(px(36.0))
                            .px(px(12.0))
                            .rounded(px(8.0))
                            .bg(rgb(crate::theme::active_palette().bg_darkest))
                            .border_1()
                            .border_color(if name_focused {
                                rgb(crate::theme::active_palette().brand)
                            } else {
                                rgba(crate::theme::active_palette().border_subtle)
                            })
                            .flex()
                            .items_center()
                            .text_sm()
                            .text_color(if self.name_input.is_empty() {
                                rgb(crate::theme::active_palette().text_muted)
                            } else {
                                rgb(crate::theme::active_palette().text_primary)
                            })
                            .overflow_hidden()
                            .cursor_text()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, window, cx| {
                                    cx.stop_propagation();
                                    this.active_field = ActiveField::GroupName;
                                    window.focus(&this.name_focus);
                                    cx.notify();
                                }),
                            )
                            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, _, cx| {
                                if ev.keystroke.key == "escape" {
                                    this.close(cx);
                                    return;
                                }
                                let clipboard_text =
                                    cx.read_from_clipboard().and_then(|item| item.text());
                                if handle_text_input_key_with_clipboard(
                                    &mut this.name_input,
                                    ev,
                                    64,
                                    clipboard_text.as_deref(),
                                ) {
                                    this.submit(cx);
                                } else {
                                    cx.notify();
                                }
                            }))
                            .child(name_display),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_color(rgb(crate::theme::active_palette().text_muted))
                            .text_xs()
                            .font_weight(FontWeight::BOLD)
                            .child("SELECIONAR AMIGOS"),
                    )
                    .child(
                        div()
                            .text_color(rgb(crate::theme::active_palette().text_secondary))
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .child(format!("{selected_count}/{MAX_GROUP_MEMBERS} selecionados")),
                    ),
            )
            .child(
                div()
                    .id("dm-group-search-input")
                    .track_focus(&self.search_focus)
                    .h(px(34.0))
                    .px(px(10.0))
                    .rounded(px(8.0))
                    .bg(rgb(crate::theme::active_palette().bg_darkest))
                    .border_1()
                    .border_color(if search_focused {
                        rgb(crate::theme::active_palette().brand)
                    } else {
                        rgba(crate::theme::active_palette().border_subtle)
                    })
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .cursor_text()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, window, cx| {
                            cx.stop_propagation();
                            this.active_field = ActiveField::Search;
                            window.focus(&this.search_focus);
                            cx.notify();
                        }),
                    )
                    .on_key_down(cx.listener(|this, ev: &KeyDownEvent, _, cx| {
                        if ev.keystroke.key == "escape" {
                            this.close(cx);
                            return;
                        }
                        let clipboard_text =
                            cx.read_from_clipboard().and_then(|item| item.text());
                        let _ = handle_text_input_key_with_clipboard(
                            &mut this.search_input,
                            ev,
                            64,
                            clipboard_text.as_deref(),
                        );
                        cx.notify();
                    }))
                    .child(svg_icon("icons/search.svg", 14.0, rgb(crate::theme::active_palette().text_muted)))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_xs()
                            .text_color(if self.search_input.is_empty() {
                                rgb(crate::theme::active_palette().text_muted)
                            } else {
                                rgb(crate::theme::active_palette().text_primary)
                            })
                            .truncate()
                            .child(search_display),
                    ),
            )
            .child(list);

        if let Some(err) = &self.error {
            body = body.child(
                div()
                    .p(px(10.0))
                    .rounded(px(6.0))
                    .bg(rgba(0xda373c22))
                    .text_color(rgb(DND_RED))
                    .text_xs()
                    .child(err.clone()),
            );
        }

        let footer = div()
            .px(px(20.0))
            .py(px(14.0))
            .bg(rgb(crate::theme::active_palette().bg_darker))
            .border_t_1()
            .border_color(rgba(crate::theme::active_palette().border_subtle))
            .flex()
            .items_center()
            .justify_end()
            .gap(px(8.0))
            .child(
                div()
                    .id("dm-group-cancel")
                    .h(px(34.0))
                    .px(px(14.0))
                    .rounded(px(8.0))
                    .bg(rgb(crate::theme::active_palette().bg_elevated))
                    .hover(|s| s.bg(rgb(crate::theme::active_palette().bg_hover)))
                    .text_color(rgb(crate::theme::active_palette().text_primary))
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, _, cx| this.close(cx)))
                    .child("Cancelar"),
            )
            .child(
                div()
                    .id("dm-group-create")
                    .h(px(34.0))
                    .px(px(16.0))
                    .rounded(px(8.0))
                    .bg(rgb(crate::theme::active_palette().brand))
                    .text_color(rgb(crate::theme::active_palette().text_primary))
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .flex()
                    .items_center()
                    .justify_center()
                    .when(can_create, |d| {
                        d.cursor_pointer()
                            .hover(|s| s.bg(rgb(crate::theme::active_palette().brand_hover)))
                            .on_click(cx.listener(|this, _, _, cx| this.submit(cx)))
                    })
                    .when(!can_create, |d| d.opacity(0.5))
                    .child(if self.is_creating {
                        "Criando..."
                    } else {
                        "Criar Grupo"
                    }),
            );

        div()
            .id("dm-group-modal-card")
            .track_focus(&self.card_focus)
            .w(px(460.0))
            .bg(rgb(crate::theme::active_palette().bg_dark))
            .rounded(px(12.0))
            .border_1()
            .border_color(rgba(0xffffff18))
            .shadow_lg()
            .overflow_hidden()
            .flex()
            .flex_col()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, _, cx| {
                if ev.keystroke.key == "escape" {
                    this.close(cx);
                }
            }))
            .child(header)
            .child(body)
            .child(footer)
    }
}
