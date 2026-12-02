use gpui::{
    div, px, rgb, rgba, Context, Div, Entity, FocusHandle, Focusable, FontWeight,
    InteractiveElement, IntoElement, MouseButton, ParentElement, Render, SharedString,
    StatefulInteractiveElement, Styled, Subscription, Window,
};
use zerovc_core::types::{Friendship, User, UserStatus};

use crate::bridge::AppBridge;
use crate::theme::{
    avatar_circle, handle_text_input_key, pill_badge, status_label, svg_icon, svg_icon_button,
    BG_ACTIVE, BG_DARK, BG_DARKER, BG_ELEVATED, BG_HOVER, BORDER_SUBTLE, BRAND, BRAND_HOVER,
    DND_RED, SPEAKING_GREEN, TEXT_MUTED, TEXT_PRIMARY, TEXT_SECONDARY,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FriendsTab {
    Online,
    Todos,
    Pendentes,
    Bloqueados,
}

pub struct FriendsView {
    bridge: Entity<AppBridge>,
    active_tab: FriendsTab,
    add_username: String,
    show_add_form: bool,
    input_focus: FocusHandle,
    _sub: Subscription,
}

impl Focusable for FriendsView {
    fn focus_handle(&self, _cx: &gpui::App) -> FocusHandle {
        self.input_focus.clone()
    }
}

impl FriendsView {
    pub fn new(bridge: Entity<AppBridge>, cx: &mut Context<Self>) -> Self {
        let sub = cx.observe(&bridge, |_, _, cx| cx.notify());
        Self {
            bridge,
            active_tab: FriendsTab::Online,
            add_username: String::new(),
            show_add_form: false,
            input_focus: cx.focus_handle(),
            _sub: sub,
        }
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

    fn submit_friend_request(&mut self, cx: &mut Context<Self>) {
        let username = self.add_username.trim().to_string();
        if username.is_empty() {
            return;
        }
        self.add_username.clear();
        self.bridge.update(cx, |b, cx| {
            b.send_friend_request(username, cx);
        });
        cx.notify();
    }
}

impl Render for FriendsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (
            my_id,
            friends,
            pending,
            incoming,
            blocked,
            action_error,
            action_status,
        ) = {
            let b = self.bridge.read(cx);
            (
                b.snapshot
                    .current_user
                    .as_ref()
                    .map(|u| u.id.clone())
                    .unwrap_or_default(),
                b.snapshot.friends.clone(),
                b.snapshot.pending_friends.clone(),
                b.snapshot.incoming_friends.clone(),
                b.blocked_users.clone(),
                b.friend_action_error.clone(),
                b.friend_action_status.clone(),
            )
        };

        let pending_total = incoming.len() + pending.len();
        let is_input_focused = self.input_focus.is_focused(window);

        let header = div()
            .w_full()
            .h(px(48.0))
            .px(px(16.0))
            .border_b_1()
            .border_color(rgba(BORDER_SUBTLE))
            .flex()
            .items_center()
            .justify_between()
            .flex_shrink_0()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(12.0))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .text_color(rgb(TEXT_PRIMARY))
                            .text_sm()
                            .font_weight(FontWeight::BOLD)
                            .child(svg_icon("icons/users.svg", 18.0, rgb(TEXT_SECONDARY)))
                            .child("Amigos"),
                    )
                    .child(div().w(px(1.0)).h(px(20.0)).bg(rgba(BORDER_SUBTLE)))
                    .child(self.render_tab_btn("Online", FriendsTab::Online, None, cx))
                    .child(self.render_tab_btn("Todos", FriendsTab::Todos, None, cx))
                    .child(self.render_tab_btn(
                        "Pendentes",
                        FriendsTab::Pendentes,
                        (pending_total > 0).then_some(pending_total),
                        cx,
                    ))
                    .child(self.render_tab_btn("Bloqueados", FriendsTab::Bloqueados, None, cx)),
            )
            .child(
                div()
                    .id("friends-add-toggle")
                    .px(px(12.0))
                    .py(px(6.0))
                    .rounded(px(6.0))
                    .bg(if self.show_add_form {
                        rgb(BG_ACTIVE)
                    } else {
                        rgb(SPEAKING_GREEN)
                    })
                    .text_color(rgb(TEXT_PRIMARY))
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .cursor_pointer()
                    .hover(|s| s.opacity(0.9))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.show_add_form = !this.show_add_form;
                        if this.show_add_form {
                            window.focus(&this.input_focus);
                        }
                        cx.notify();
                    }))
                    .child(svg_icon("icons/user-plus.svg", 14.0, rgb(TEXT_PRIMARY)))
                    .child("Adicionar Amigo"),
            );

        let mut content = div()
            .id("friends-content-scroll")
            .w_full()
            .flex_1()
            .overflow_y_scroll()
            .p(px(20.0))
            .flex()
            .flex_col()
            .gap(px(12.0));

        if self.show_add_form {
            let focus_handle = self.input_focus.clone();
            let display_text = if self.add_username.is_empty() {
                "Digite o nome de usuário (ex: joao)".to_string()
            } else {
                self.add_username.clone()
            };
            let is_empty = self.add_username.is_empty();

            let mut add_box = div()
                .p(px(16.0))
                .rounded(px(10.0))
                .bg(rgb(BG_DARK))
                .border_1()
                .border_color(rgba(BORDER_SUBTLE))
                .flex()
                .flex_col()
                .gap(px(10.0))
                .child(
                    div()
                        .text_color(rgb(TEXT_PRIMARY))
                        .text_sm()
                        .font_weight(FontWeight::BOLD)
                        .child("ADICIONAR AMIGO"),
                )
                .child(
                    div()
                        .text_color(rgb(TEXT_MUTED))
                        .text_xs()
                        .child("Você pode adicionar amigos usando o nome de usuário do ZeroVC."),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(10.0))
                        .child(
                            div()
                                .id("add-friend-input")
                                .track_focus(&focus_handle)
                                .flex_1()
                                .h(px(40.0))
                                .px(px(12.0))
                                .rounded(px(8.0))
                                .bg(rgb(BG_DARKER))
                                .border_1()
                                .border_color(if is_input_focused {
                                    rgb(BRAND)
                                } else {
                                    rgba(BORDER_SUBTLE)
                                })
                                .flex()
                                .items_center()
                                .text_size(px(13.0))
                                .text_color(if is_empty {
                                    rgb(TEXT_MUTED)
                                } else {
                                    rgb(TEXT_PRIMARY)
                                })
                                .on_mouse_down(MouseButton::Left, move |_, window, _| {
                                    window.focus(&focus_handle);
                                })
                                .on_key_down(cx.listener(|this, ev, _, cx| {
                                    if handle_text_input_key(&mut this.add_username, ev) {
                                        this.submit_friend_request(cx);
                                    } else {
                                        cx.notify();
                                    }
                                }))
                                .child(display_text),
                        )
                        .child(
                            div()
                                .id("add-friend-submit")
                                .h(px(40.0))
                                .px(px(16.0))
                                .rounded(px(8.0))
                                .bg(rgb(BRAND))
                                .text_color(rgb(TEXT_PRIMARY))
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor_pointer()
                                .hover(|s| s.bg(rgb(BRAND_HOVER)))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.submit_friend_request(cx);
                                }))
                                .child("Enviar Pedido"),
                        ),
                );

            if let Some(err) = action_error {
                add_box = add_box.child(
                    div()
                        .text_color(rgb(DND_RED))
                        .text_xs()
                        .child(err),
                );
            } else if let Some(ok) = action_status {
                add_box = add_box.child(
                    div()
                        .text_color(rgb(SPEAKING_GREEN))
                        .text_xs()
                        .child(ok),
                );
            }

            content = content.child(add_box);
        }

        match self.active_tab {
            FriendsTab::Online => {
                let online_list: Vec<(Friendship, User)> = friends
                    .into_iter()
                    .filter_map(|f| {
                        let u = Self::peer_user(&f, &my_id)?.clone();
                        if u.status != UserStatus::Offline {
                            Some((f, u))
                        } else {
                            None
                        }
                    })
                    .collect();

                content = content.child(section_label(format!(
                    "ONLINE — {}",
                    online_list.len()
                )));
                if online_list.is_empty() {
                    content = content.child(self.render_empty_state(
                        "empty-online",
                        "Nenhum amigo online no momento.",
                        true,
                        cx,
                    ));
                } else {
                    for (f, u) in online_list {
                        content = content.child(self.render_friend_row(f.id, u, false));
                    }
                }
            }
            FriendsTab::Todos => {
                let all_list: Vec<(Friendship, User)> = friends
                    .into_iter()
                    .filter_map(|f| {
                        let u = Self::peer_user(&f, &my_id)?.clone();
                        Some((f, u))
                    })
                    .collect();

                content = content.child(section_label(format!(
                    "TODOS OS AMIGOS — {}",
                    all_list.len()
                )));
                if all_list.is_empty() {
                    content = content.child(self.render_empty_state(
                        "empty-all",
                        "Você ainda não adicionou nenhum amigo.",
                        true,
                        cx,
                    ));
                } else {
                    for (f, u) in all_list {
                        content = content.child(self.render_friend_row(f.id, u, false));
                    }
                }
            }
            FriendsTab::Pendentes => {
                content = content.child(section_label(format!(
                    "PEDIDOS RECEBIDOS — {}",
                    incoming.len()
                )));
                if incoming.is_empty() {
                    content = content.child(self.render_empty_state(
                        "empty-incoming",
                        "Nenhum pedido de amizade recebido.",
                        false,
                        cx,
                    ));
                } else {
                    for f in incoming {
                        if let Some(u) = Self::peer_user(&f, &my_id).cloned() {
                            content = content.child(self.render_pending_row(f.id, u, true));
                        }
                    }
                }

                content = content.child(
                    div()
                        .mt(px(10.0))
                        .child(section_label(format!(
                            "PEDIDOS ENVIADOS — {}",
                            pending.len()
                        ))),
                );
                if pending.is_empty() {
                    content = content.child(self.render_empty_state(
                        "empty-pending",
                        "Nenhum pedido pendente enviado.",
                        false,
                        cx,
                    ));
                } else {
                    for f in pending {
                        if let Some(u) = Self::peer_user(&f, &my_id).cloned() {
                            content = content.child(self.render_pending_row(f.id, u, false));
                        }
                    }
                }
            }
            FriendsTab::Bloqueados => {
                content = content.child(section_label(format!(
                    "USUÁRIOS BLOQUEADOS — {}",
                    blocked.len()
                )));
                if blocked.is_empty() {
                    content = content.child(self.render_empty_state(
                        "empty-blocked",
                        "Nenhum usuário bloqueado.",
                        false,
                        cx,
                    ));
                } else {
                    for u in blocked {
                        content = content.child(self.render_blocked_row(u));
                    }
                }
            }
        }

        div()
            .size_full()
            .bg(rgb(BG_ELEVATED))
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(header)
            .child(content)
    }
}

impl FriendsView {
    fn render_tab_btn(
        &self,
        label: &'static str,
        tab: FriendsTab,
        badge: Option<usize>,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<Div> {
        let is_active = self.active_tab == tab;
        let mut el = div()
            .id(SharedString::from(format!("friends-tab-{label}")))
            .px(px(10.0))
            .py(px(5.0))
            .rounded(px(6.0))
            .bg(if is_active {
                rgb(BG_ACTIVE)
            } else {
                rgba(0x00000000)
            })
            .text_color(if is_active {
                rgb(TEXT_PRIMARY)
            } else {
                rgb(TEXT_SECONDARY)
            })
            .text_xs()
            .font_weight(FontWeight::SEMIBOLD)
            .flex()
            .items_center()
            .gap(px(6.0))
            .cursor_pointer()
            .hover(|s| s.bg(rgb(BG_HOVER)).text_color(rgb(TEXT_PRIMARY)))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.active_tab = tab;
                if tab == FriendsTab::Bloqueados {
                    this.bridge.update(cx, |b, cx| b.refresh_blocked_users(cx));
                }
                cx.notify();
            }))
            .child(label);

        if let Some(count) = badge {
            el = el.child(pill_badge(count.to_string(), DND_RED, TEXT_PRIMARY));
        }

        el
    }

    fn render_friend_row(&self, friendship_id: String, user: User, _compact: bool) -> impl IntoElement {
        let name = user
            .display_name
            .as_deref()
            .filter(|s| !s.is_empty())
            .unwrap_or(&user.username)
            .to_string();
        let subtitle = if user.status != UserStatus::Offline {
            user.custom_status
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .unwrap_or_else(|| status_label(user.status).to_string())
        } else {
            status_label(user.status).to_string()
        };

        let bridge_row = self.bridge.clone();
        let bridge_dm = self.bridge.clone();
        let bridge_remove = self.bridge.clone();
        let bridge_profile = self.bridge.clone();
        let uid_for_row = user.id.clone();
        let uid_for_dm = user.id.clone();
        let fid_for_rm = friendship_id.clone();
        let user_for_profile = user.clone();

        div()
            .id(SharedString::from(format!("friend-row-{}", user.id)))
            .w_full()
            .px(px(12.0))
            .py(px(10.0))
            .rounded(px(8.0))
            .border_t_1()
            .border_color(rgba(BORDER_SUBTLE))
            .flex()
            .items_center()
            .justify_between()
            .gap(px(10.0))
            .cursor_pointer()
            .hover(|s| s.bg(rgb(BG_HOVER)))
            .on_click(move |_, _, cx| {
                let uid = uid_for_row.clone();
                bridge_row.update(cx, |b, cx| {
                    b.open_dm_with_user(uid, cx);
                });
            })
            .child(
                div()
                    .flex_1()
                    .flex()
                    .items_center()
                    .gap(px(12.0))
                    .child(
                        div()
                            .id(SharedString::from(format!("friend-prof-{}", user.id)))
                            .cursor_pointer()
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .on_click(move |ev, _, cx| {
                                cx.stop_propagation();
                                let u = user_for_profile.clone();
                                let pos = ev.position();
                                bridge_profile.update(cx, |b, cx| {
                                    b.open_user_profile(
                                        u,
                                        Some((f32::from(pos.x), f32::from(pos.y))),
                                        cx,
                                    );
                                });
                            })
                            .child(avatar_circle(
                                &name,
                                user.avatar_url.as_deref(),
                                36.0,
                                false,
                                Some(user.status),
                            )),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.0))
                                    .child(
                                        div()
                                            .text_color(rgb(TEXT_PRIMARY))
                                            .text_sm()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child(name),
                                    )
                                    .child(
                                        div()
                                            .text_color(rgb(TEXT_MUTED))
                                            .text_xs()
                                            .child(format!("@{}", user.username)),
                                    ),
                            )
                            .child(
                                div()
                                    .text_color(rgb(TEXT_MUTED))
                                    .text_xs()
                                    .child(subtitle),
                            ),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(
                        svg_icon_button(
                            SharedString::from(format!("friend-dm-{}", user.id)),
                            "icons/message-square.svg",
                            false,
                            false,
                        )
                        .on_click(move |_, _, cx| {
                            cx.stop_propagation();
                            let uid = uid_for_dm.clone();
                            bridge_dm.update(cx, |b, cx| {
                                b.open_dm_with_user(uid, cx);
                            });
                        }),
                    )
                    .child(
                        svg_icon_button(
                            SharedString::from(format!("friend-rm-{friendship_id}")),
                            "icons/trash-2.svg",
                            false,
                            true,
                        )
                        .on_click(move |_, _, cx| {
                            cx.stop_propagation();
                            let fid = fid_for_rm.clone();
                            bridge_remove.update(cx, |b, cx| {
                                b.remove_friend(fid, cx);
                            });
                        }),
                    ),
            )
    }

    fn render_pending_row(&self, friendship_id: String, user: User, is_incoming: bool) -> Div {
        let name = user
            .display_name
            .as_deref()
            .filter(|s| !s.is_empty())
            .unwrap_or(&user.username)
            .to_string();
        let bridge_accept = self.bridge.clone();
        let bridge_reject = self.bridge.clone();
        let fid_accept = friendship_id.clone();
        let fid_reject = friendship_id.clone();

        let mut actions = div().flex().items_center().gap(px(6.0));
        if is_incoming {
            actions = actions.child(
                svg_icon_button(
                    SharedString::from(format!("friend-accept-{friendship_id}")),
                    "icons/check.svg",
                    true,
                    false,
                )
                .on_click(move |_, _, cx| {
                    let fid = fid_accept.clone();
                    bridge_accept.update(cx, |b, cx| {
                        b.accept_friend_request(fid, cx);
                    });
                }),
            );
        }
        actions = actions.child(
            svg_icon_button(
                SharedString::from(format!("friend-reject-{friendship_id}")),
                "icons/x.svg",
                false,
                true,
            )
            .on_click(move |_, _, cx| {
                let fid = fid_reject.clone();
                bridge_reject.update(cx, |b, cx| {
                    b.remove_friend(fid, cx);
                });
            }),
        );

        div()
            .w_full()
            .px(px(12.0))
            .py(px(10.0))
            .rounded(px(8.0))
            .border_t_1()
            .border_color(rgba(BORDER_SUBTLE))
            .flex()
            .items_center()
            .justify_between()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(12.0))
                    .child(avatar_circle(
                        &name,
                        user.avatar_url.as_deref(),
                        36.0,
                        false,
                        None,
                    ))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .text_color(rgb(TEXT_PRIMARY))
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(name),
                            )
                            .child(
                                div()
                                    .text_color(rgb(TEXT_MUTED))
                                    .text_xs()
                                    .child(if is_incoming {
                                        "Pedido de amizade recebido"
                                    } else {
                                        "Pedido de amizade enviado"
                                    }),
                            ),
                    ),
            )
            .child(actions)
    }

    fn render_blocked_row(&self, user: User) -> Div {
        let name = user
            .display_name
            .as_deref()
            .filter(|s| !s.is_empty())
            .unwrap_or(&user.username)
            .to_string();
        let uid = user.id.clone();
        let bridge_unblock = self.bridge.clone();

        div()
            .w_full()
            .px(px(12.0))
            .py(px(10.0))
            .rounded(px(8.0))
            .border_t_1()
            .border_color(rgba(BORDER_SUBTLE))
            .flex()
            .items_center()
            .justify_between()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(12.0))
                    .child(avatar_circle(
                        &name,
                        user.avatar_url.as_deref(),
                        36.0,
                        false,
                        None,
                    ))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .text_color(rgb(TEXT_PRIMARY))
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(name),
                            )
                            .child(
                                div()
                                    .text_color(rgb(TEXT_MUTED))
                                    .text_xs()
                                    .child(format!("@{} • Bloqueado", user.username)),
                            ),
                    ),
            )
            .child(
                div()
                    .id(SharedString::from(format!("unblock-btn-{}", user.id)))
                    .px(px(12.0))
                    .py(px(6.0))
                    .rounded(px(6.0))
                    .bg(rgb(BG_DARK))
                    .border_1()
                    .border_color(rgba(BORDER_SUBTLE))
                    .text_color(rgb(TEXT_PRIMARY))
                    .text_xs()
                    .font_weight(FontWeight::MEDIUM)
                    .cursor_pointer()
                    .hover(|s| s.bg(rgb(BG_HOVER)))
                    .on_click(move |_, _, cx| {
                        let id = uid.clone();
                        bridge_unblock.update(cx, |b, cx| {
                            b.unblock_user(id, cx);
                        });
                    })
                    .child("Desbloquear"),
            )
    }
    fn render_empty_state(
        &self,
        id: &'static str,
        text: &'static str,
        show_add_btn: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let mut box_el = div()
            .py(px(32.0))
            .px(px(16.0))
            .rounded(px(8.0))
            .bg(rgb(BG_DARK))
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(10.0))
            .child(svg_icon("icons/users.svg", 36.0, rgb(TEXT_MUTED)))
            .child(
                div()
                    .text_color(rgb(TEXT_MUTED))
                    .text_sm()
                    .text_center()
                    .child(text),
            );

        if show_add_btn {
            box_el = box_el.child(
                div()
                    .id(id)
                    .mt(px(4.0))
                    .px(px(14.0))
                    .py(px(7.0))
                    .rounded(px(6.0))
                    .bg(rgb(BRAND))
                    .hover(|s| s.bg(rgb(BRAND_HOVER)))
                    .text_color(rgb(TEXT_PRIMARY))
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.show_add_form = true;
                        window.focus(&this.input_focus);
                        cx.notify();
                    }))
                    .child(svg_icon("icons/user-plus.svg", 14.0, rgb(TEXT_PRIMARY)))
                    .child("Adicionar Amigo"),
            );
        }

        box_el
    }
}

fn section_label(text: impl Into<SharedString>) -> Div {
    div()
        .text_color(rgb(TEXT_MUTED))
        .text_size(px(11.0))
        .font_weight(FontWeight::BOLD)
        .child(text.into())
}
