use std::sync::Arc;

use gpui::prelude::FluentBuilder;
use gpui::{
    div, img, px, rgb, rgba, App, AppContext, Context, Entity, FocusHandle, Focusable, FontWeight,
    InteractiveElement, IntoElement, KeyDownEvent, MouseButton, ObjectFit, ParentElement,
    PathPromptOptions, Render, SharedString, StatefulInteractiveElement, Styled, StyledImage,
    Subscription, Window,
};
use zerovc_core::types::{Friendship, FriendshipStatus, User};

use crate::bridge::{ActiveView, AppBridge};
use crate::modals::image_crop::{
    render_image_crop_overlay, CropKind, ImageCropResult, ImageCropState,
};
use crate::theme::{
    avatar_circle, handle_text_input_key_with_clipboard, resolve_media_url, svg_icon, DND_RED,
};
use crate::views::text_input::{TextInput, TextInputEvent};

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

pub struct EditDMGroupModal {
    bridge: Entity<AppBridge>,
    group_id: String,
    name_input: Entity<TextInput>,
    icon_url: Option<String>,
    pending_icon: Option<ImageCropResult>,
    crop_state: Option<ImageCropState>,
    icon_changed: bool,
    is_uploading_icon: bool,
    is_saving: bool,
    error: Option<String>,
    needs_initial_focus: bool,
    _input_sub: Subscription,
    _sub: Subscription,
}

impl Focusable for EditDMGroupModal {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.name_input.read(cx).focus_handle()
    }
}

impl EditDMGroupModal {
    pub fn new(bridge: Entity<AppBridge>, group_id: String, cx: &mut Context<Self>) -> Self {
        let (current_name, current_icon) = bridge
            .read(cx)
            .snapshot
            .dm_groups
            .iter()
            .find(|g| g.id == group_id)
            .map(|g| {
                (
                    g.name.clone().unwrap_or_default(),
                    g.icon_url
                        .clone()
                        .filter(|u| !u.trim().is_empty()),
                )
            })
            .unwrap_or_default();

        let name_input = cx.new(|cx| {
            TextInput::new(cx, "Nome do grupo")
                .with_height(38.0)
                .with_max_len(64)
                .with_content(current_name)
        });

        let _input_sub = cx.subscribe(&name_input, |this, _, ev: &TextInputEvent, cx| match ev {
            TextInputEvent::Submit => this.submit(cx),
            TextInputEvent::Cancel => this.close(cx),
            TextInputEvent::Changed => {
                if this.error.is_some() {
                    this.error = None;
                    cx.notify();
                }
            }
            TextInputEvent::FocusNext | TextInputEvent::FocusPrev => {}
        });

        let _sub = cx.observe(&bridge, |_, _, cx| cx.notify());

        Self {
            bridge,
            group_id,
            name_input,
            icon_url: current_icon,
            pending_icon: None,
            crop_state: None,
            icon_changed: false,
            is_uploading_icon: false,
            is_saving: false,
            error: None,
            needs_initial_focus: true,
            _input_sub,
            _sub,
        }
    }

    fn close(&self, cx: &mut Context<Self>) {
        self.bridge.update(cx, |b, cx| b.close_modal(cx));
    }

    fn pick_icon(&mut self, cx: &mut Context<Self>) {
        if self.is_uploading_icon || self.is_saving {
            return;
        }
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Selecionar foto do grupo".into()),
        });

        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = rx.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            let _ = this.update(cx, |modal, cx| {
                let ext = path
                    .extension()
                    .and_then(|e| e.to_str())
                    .map(|s| s.to_ascii_lowercase());
                if !matches!(ext.as_deref(), Some("png" | "jpg" | "jpeg" | "webp" | "gif")) {
                    modal.error = Some("Formato inválido. Use PNG, JPG, WebP ou GIF.".to_string());
                    cx.notify();
                    return;
                }
                modal.error = None;
                modal.crop_state = Some(ImageCropState::for_kind(path, CropKind::Avatar));
                cx.notify();
            });
        })
        .detach();
    }

    fn remove_icon(&mut self, cx: &mut Context<Self>) {
        if self.is_uploading_icon || self.is_saving {
            return;
        }
        self.icon_url = None;
        self.pending_icon = None;
        self.crop_state = None;
        self.icon_changed = true;
        self.error = None;
        cx.notify();
    }

    fn submit(&mut self, cx: &mut Context<Self>) {
        if self.is_saving || self.is_uploading_icon {
            return;
        }
        let name = self.name_input.read(cx).content().trim().to_string();
        if name.is_empty() {
            self.error = Some("Informe um nome para o grupo.".to_string());
            cx.notify();
            return;
        }

        self.is_saving = true;
        self.error = None;
        cx.notify();

        let (core, rt) = {
            let b = self.bridge.read(cx);
            (Arc::clone(&b.core), b.rt.clone())
        };
        let group_id = self.group_id.clone();
        let pending_icon = self.pending_icon.clone();
        let icon_changed = self.icon_changed;
        let current_icon_url = self.icon_url.clone();

        let task = rt.spawn(async move {
            let icon_url_patch: Option<String> = if let Some(cropped) = pending_icon {
                let filename = cropped.filename("group-icon");
                let res = core
                    .api()
                    .upload_guild_icon(cropped.png_bytes, &filename, cropped.mime_type)
                    .await
                    .map_err(|e| e.to_string())?;
                Some(res.url)
            } else if icon_changed {
                Some(current_icon_url.unwrap_or_default())
            } else {
                None
            };
            core.api()
                .update_dm_group(&group_id, Some(&name), icon_url_patch.as_deref())
                .await
                .map_err(|e| e.to_string())?;
            let _ = core.hydrate().await;
            Ok::<(), String>(())
        });

        cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |modal, cx| {
                modal.is_saving = false;
                match res {
                    Ok(Ok(())) => {
                        modal.bridge.update(cx, |b, cx| {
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

impl Render for EditDMGroupModal {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.needs_initial_focus {
            self.needs_initial_focus = false;
            let fh = self.name_input.read(cx).focus_handle();
            window.focus(&fh);
        }

        let palette = crate::theme::active_palette();
        let can_save = !self.is_saving && !self.is_uploading_icon;
        let base_url = self.bridge.read(cx).base_url.clone();
        let preview_label = {
            let trimmed = self.name_input.read(cx).content().trim().to_string();
            if trimmed.is_empty() {
                "Grupo".to_string()
            } else {
                trimmed
            }
        };
        let resolved_icon = self
            .icon_url
            .as_deref()
            .filter(|u| !u.trim().is_empty())
            .map(|u| resolve_media_url(&base_url, u));
        let has_icon = self.pending_icon.is_some() || resolved_icon.is_some();

        let preview_avatar = if let Some(ref cropped) = self.pending_icon {
            div()
                .w(px(56.0))
                .h(px(56.0))
                .rounded_full()
                .overflow_hidden()
                .flex_shrink_0()
                .child(
                    img(cropped.temp_path.clone())
                        .size_full()
                        .rounded_full()
                        .object_fit(ObjectFit::Cover),
                )
        } else {
            avatar_circle(
                &preview_label,
                resolved_icon.as_deref(),
                56.0,
                false,
                None,
            )
        };

        let header = div()
            .px(px(20.0))
            .py(px(16.0))
            .border_b_1()
            .border_color(rgba(palette.border_subtle))
            .flex()
            .items_center()
            .justify_between()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .child(svg_icon(
                        "icons/pencil.svg",
                        16.0,
                        rgb(palette.text_secondary),
                    ))
                    .child(
                        div()
                            .text_color(rgb(palette.text_primary))
                            .text_base()
                            .font_weight(FontWeight::BOLD)
                            .child("Editar grupo"),
                    ),
            )
            .child(
                div()
                    .id("edit-dm-group-close")
                    .w(px(28.0))
                    .h(px(28.0))
                    .rounded(px(6.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .hover(move |s| s.bg(rgb(palette.bg_hover)))
                    .on_click(cx.listener(|this, _, _, cx| this.close(cx)))
                    .child(svg_icon("icons/x.svg", 16.0, rgb(palette.text_muted))),
            );

        let icon_section = div()
            .flex()
            .items_center()
            .gap(px(14.0))
            .child(preview_avatar)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.0))
                    .child(
                        div()
                            .text_color(rgb(palette.text_muted))
                            .text_xs()
                            .font_weight(FontWeight::BOLD)
                            .child("FOTO DO GRUPO"),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .id("edit-dm-group-change-icon")
                                    .h(px(30.0))
                                    .px(px(12.0))
                                    .rounded(px(6.0))
                                    .bg(rgb(palette.bg_elevated))
                                    .border_1()
                                    .border_color(rgba(palette.border_subtle))
                                    .text_color(rgb(palette.text_primary))
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .when(can_save, |d| {
                                        d.cursor_pointer()
                                            .hover(move |s| s.bg(rgb(palette.bg_hover)))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.pick_icon(cx);
                                            }))
                                    })
                                    .when(!can_save, |d| d.opacity(0.5))
                                    .child(if self.is_uploading_icon {
                                        "Enviando..."
                                    } else {
                                        "Alterar foto"
                                    }),
                            )
                            .when(has_icon, |d| {
                                d.child(
                                    div()
                                        .id("edit-dm-group-remove-icon")
                                        .h(px(30.0))
                                        .px(px(10.0))
                                        .rounded(px(6.0))
                                        .text_color(rgb(DND_RED))
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .when(can_save, |d| {
                                            d.cursor_pointer()
                                                .hover(|s| s.bg(rgba(0xda373c22)))
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.remove_icon(cx);
                                                }))
                                        })
                                        .when(!can_save, |d| d.opacity(0.5))
                                        .child("Remover foto"),
                                )
                            }),
                    ),
            );

        let mut body = div()
            .p(px(20.0))
            .flex()
            .flex_col()
            .gap(px(16.0))
            .child(icon_section)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.0))
                    .child(
                        div()
                            .text_color(rgb(palette.text_muted))
                            .text_xs()
                            .font_weight(FontWeight::BOLD)
                            .child("NOME DO GRUPO"),
                    )
                    .child(self.name_input.clone()),
            );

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
            .bg(rgb(palette.bg_darker))
            .border_t_1()
            .border_color(rgba(palette.border_subtle))
            .flex()
            .items_center()
            .justify_end()
            .gap(px(8.0))
            .child(
                div()
                    .id("edit-dm-group-cancel")
                    .h(px(34.0))
                    .px(px(14.0))
                    .rounded(px(8.0))
                    .bg(rgb(palette.bg_elevated))
                    .hover(move |s| s.bg(rgb(palette.bg_hover)))
                    .text_color(rgb(palette.text_primary))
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
                    .id("edit-dm-group-save")
                    .h(px(34.0))
                    .px(px(16.0))
                    .rounded(px(8.0))
                    .bg(rgb(palette.brand))
                    .text_color(rgb(palette.text_primary))
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .flex()
                    .items_center()
                    .justify_center()
                    .when(can_save, |d| {
                        d.cursor_pointer()
                            .hover(move |s| s.bg(rgb(palette.brand_hover)))
                            .on_click(cx.listener(|this, _, _, cx| this.submit(cx)))
                    })
                    .when(!can_save, |d| d.opacity(0.5))
                    .child(if self.is_saving {
                        "Salvando..."
                    } else {
                        "Salvar"
                    }),
            );

        let card = div()
            .id("edit-dm-group-modal-card")
            .w(px(420.0))
            .bg(rgb(palette.bg_dark))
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
                    if this.crop_state.is_some() {
                        this.crop_state = None;
                        cx.notify();
                    } else {
                        this.close(cx);
                    }
                }
            }))
            .child(header)
            .child(body)
            .child(footer);

        let mut root = div()
            .relative()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .child(card);

        if let Some(ref crop) = self.crop_state {
            root = root.child(render_image_crop_overlay(
                crop,
                |view: &mut Self| view.crop_state.as_mut(),
                |view, _, cx| {
                    view.crop_state = None;
                    cx.notify();
                },
                |view, res, _, cx| {
                    view.crop_state = None;
                    view.pending_icon = Some(res);
                    view.icon_changed = true;
                    view.error = None;
                    cx.notify();
                },
                cx,
            ));
        }

        root
    }
}
