use gpui::{
    div, px, rgb, rgba, AppContext, Context, Div, Entity, FocusHandle, FontWeight,
    InteractiveElement, IntoElement, MouseButton, ParentElement, Render,
    StatefulInteractiveElement, Styled, Subscription, Window,
};
use zerovc_core::types::ChannelType;

use crate::bridge::{ActiveModal, ActiveView, AppBridge};
use crate::theme::{
    avatar_circle, handle_text_input_key, pill_badge, status_label, BG_ACTIVE, BG_DARK,
    BG_DARKER, BG_DARKEST, BG_ELEVATED, BG_HOVER, BORDER_SUBTLE, BRAND, BRAND_HOVER, DND_RED,
    SPEAKING_GREEN, STREAMER_PURPLE, TEXT_MUTED, TEXT_PRIMARY, TEXT_SECONDARY,
};
use crate::views::auth::AuthView;
use crate::views::chat::ConversationView;
use crate::views::friends::FriendsView;
use crate::views::sidebar::{ChannelList, DMChannelList, MemberList, ServerList, UserBar};
use crate::views::titlebar::TitleBar;

pub struct MainShell {
    bridge: Entity<AppBridge>,
    auth_view: Entity<AuthView>,
    titlebar: Entity<TitleBar>,
    server_list: Entity<ServerList>,
    channel_list: Entity<ChannelList>,
    dm_list: Entity<DMChannelList>,
    member_list: Entity<MemberList>,
    user_bar: Entity<UserBar>,
    friends_view: Entity<FriendsView>,
    conversation_view: Entity<ConversationView>,
    modal_input: String,
    modal_channel_type: ChannelType,
    modal_focus: FocusHandle,
    _sub: Subscription,
}

impl MainShell {
    pub fn new(bridge: Entity<AppBridge>, cx: &mut Context<Self>) -> Self {
        let auth_view = cx.new(|cx| AuthView::new(bridge.clone(), cx));
        let titlebar = cx.new(|cx| TitleBar::new(bridge.clone(), cx));
        let server_list = cx.new(|cx| ServerList::new(bridge.clone(), cx));
        let channel_list = cx.new(|cx| ChannelList::new(bridge.clone(), cx));
        let dm_list = cx.new(|cx| DMChannelList::new(bridge.clone(), cx));
        let member_list = cx.new(|cx| MemberList::new(bridge.clone(), cx));
        let user_bar = cx.new(|cx| UserBar::new(bridge.clone(), cx));
        let friends_view = cx.new(|cx| FriendsView::new(bridge.clone(), cx));
        let conversation_view = cx.new(|cx| ConversationView::new(bridge.clone(), cx));

        let sub = cx.observe(&bridge, |this, b, cx| {
            if b.read(cx).active_modal.is_none() {
                this.modal_input.clear();
            }
            cx.notify();
        });

        Self {
            bridge,
            auth_view,
            titlebar,
            server_list,
            channel_list,
            dm_list,
            member_list,
            user_bar,
            friends_view,
            conversation_view,
            modal_input: String::new(),
            modal_channel_type: ChannelType::Text,
            modal_focus: cx.focus_handle(),
            _sub: sub,
        }
    }

    fn render_streamer_banner(apps: &[String]) -> Div {
        let joined = apps.join(", ");
        div()
            .w_full()
            .px(px(16.0))
            .py(px(6.0))
            .bg(rgb(STREAMER_PURPLE))
            .border_b_1()
            .border_color(rgba(BORDER_SUBTLE))
            .flex()
            .items_center()
            .justify_between()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(pill_badge("STREAMER", BG_DARKEST, TEXT_PRIMARY))
                    .child(
                        div()
                            .text_color(rgb(TEXT_PRIMARY))
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .child(format!(
                                "Modo Streamer ativado automaticamente ({joined}). Dados sensíveis ocultos."
                            )),
                    ),
            )
    }

    fn render_modal_overlay(
        &mut self,
        modal: ActiveModal,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let (modal_err, invite_code, active_guild, current_user) = {
            let b = self.bridge.read(cx);
            (
                b.modal_error.clone(),
                b.invite_code_preview.clone(),
                b.active_guild().cloned(),
                b.snapshot.current_user.clone(),
            )
        };

        let bridge_close = self.bridge.clone();
        let bridge_close_x = self.bridge.clone();

        let (title, body): (&str, Div) = match modal {
            ActiveModal::CreateServer => {
                let focus = self.modal_focus.clone();
                let focused = focus.is_focused(window);
                let placeholder = if self.modal_input.is_empty() {
                    "Nome do servidor".to_string()
                } else {
                    self.modal_input.clone()
                };
                let is_empty = self.modal_input.is_empty();

                let body = div()
                    .flex()
                    .flex_col()
                    .gap(px(12.0))
                    .child(
                        div()
                            .text_color(rgb(TEXT_MUTED))
                            .text_xs()
                            .child("Dê um nome ao seu novo servidor ZeroVC."),
                    )
                    .child(
                        div()
                            .id("modal-create-server-input")
                            .track_focus(&focus)
                            .h(px(40.0))
                            .px(px(12.0))
                            .rounded(px(8.0))
                            .bg(rgb(BG_DARKEST))
                            .border_1()
                            .border_color(if focused {
                                rgb(BRAND)
                            } else {
                                rgba(BORDER_SUBTLE)
                            })
                            .flex()
                            .items_center()
                            .text_sm()
                            .text_color(if is_empty {
                                rgb(TEXT_MUTED)
                            } else {
                                rgb(TEXT_PRIMARY)
                            })
                            .on_mouse_down(MouseButton::Left, move |_, window, _| {
                                window.focus(&focus);
                            })
                            .on_key_down(cx.listener(|this, ev, _, cx| {
                                if handle_text_input_key(&mut this.modal_input, ev) {
                                    let name = this.modal_input.clone();
                                    this.bridge.update(cx, |b, cx| b.create_guild(name, cx));
                                } else {
                                    cx.notify();
                                }
                            }))
                            .child(placeholder),
                    )
                    .child(
                        div()
                            .id("modal-create-server-submit")
                            .h(px(38.0))
                            .rounded(px(8.0))
                            .bg(rgb(BRAND))
                            .text_color(rgb(TEXT_PRIMARY))
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .hover(|s| s.bg(rgb(BRAND_HOVER)))
                            .on_click(cx.listener(|this, _, _, cx| {
                                let name = this.modal_input.clone();
                                this.bridge.update(cx, |b, cx| b.create_guild(name, cx));
                            }))
                            .child("Criar Servidor"),
                    );
                ("Criar Servidor", body)
            }
            ActiveModal::CreateChannel => {
                let focus = self.modal_focus.clone();
                let focused = focus.is_focused(window);
                let placeholder = if self.modal_input.is_empty() {
                    "novo-canal".to_string()
                } else {
                    self.modal_input.clone()
                };
                let is_empty = self.modal_input.is_empty();
                let guild_id = active_guild.map(|g| g.id).unwrap_or_default();
                let is_voice = self.modal_channel_type == ChannelType::Voice;

                let body = div()
                    .flex()
                    .flex_col()
                    .gap(px(12.0))
                    .child(
                        div()
                            .flex()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .id("modal-ch-type-text")
                                    .flex_1()
                                    .h(px(36.0))
                                    .rounded(px(6.0))
                                    .bg(if !is_voice { rgb(BG_ACTIVE) } else { rgb(BG_DARKER) })
                                    .text_color(rgb(TEXT_PRIMARY))
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.modal_channel_type = ChannelType::Text;
                                        cx.notify();
                                    }))
                                    .child("# Texto"),
                            )
                            .child(
                                div()
                                    .id("modal-ch-type-voice")
                                    .flex_1()
                                    .h(px(36.0))
                                    .rounded(px(6.0))
                                    .bg(if is_voice { rgb(BG_ACTIVE) } else { rgb(BG_DARKER) })
                                    .text_color(rgb(TEXT_PRIMARY))
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.modal_channel_type = ChannelType::Voice;
                                        cx.notify();
                                    }))
                                    .child("🔊 Voz"),
                            ),
                    )
                    .child(
                        div()
                            .id("modal-create-channel-input")
                            .track_focus(&focus)
                            .h(px(40.0))
                            .px(px(12.0))
                            .rounded(px(8.0))
                            .bg(rgb(BG_DARKEST))
                            .border_1()
                            .border_color(if focused {
                                rgb(BRAND)
                            } else {
                                rgba(BORDER_SUBTLE)
                            })
                            .flex()
                            .items_center()
                            .text_sm()
                            .text_color(if is_empty {
                                rgb(TEXT_MUTED)
                            } else {
                                rgb(TEXT_PRIMARY)
                            })
                            .on_mouse_down(MouseButton::Left, move |_, window, _| {
                                window.focus(&focus);
                            })
                            .on_key_down(cx.listener({
                                let gid = guild_id.clone();
                                move |this, ev, _, cx| {
                                    if handle_text_input_key(&mut this.modal_input, ev) {
                                        let name = this.modal_input.clone();
                                        let ctype = this.modal_channel_type;
                                        let gid = gid.clone();
                                        this.bridge.update(cx, |b, cx| {
                                            b.create_channel(gid, name, ctype, cx);
                                        });
                                    } else {
                                        cx.notify();
                                    }
                                }
                            }))
                            .child(placeholder),
                    )
                    .child(
                        div()
                            .id("modal-create-channel-submit")
                            .h(px(38.0))
                            .rounded(px(8.0))
                            .bg(rgb(BRAND))
                            .text_color(rgb(TEXT_PRIMARY))
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .hover(|s| s.bg(rgb(BRAND_HOVER)))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let name = this.modal_input.clone();
                                let ctype = this.modal_channel_type;
                                let gid = guild_id.clone();
                                this.bridge.update(cx, |b, cx| {
                                    b.create_channel(gid, name, ctype, cx);
                                });
                            }))
                            .child("Criar Canal"),
                    );
                ("Criar Canal", body)
            }
            ActiveModal::Invite => {
                let gid = active_guild.map(|g| g.id).unwrap_or_default();
                let bridge_gen = self.bridge.clone();
                let mut body = div()
                    .flex()
                    .flex_col()
                    .gap(px(12.0))
                    .child(
                        div()
                            .text_color(rgb(TEXT_MUTED))
                            .text_xs()
                            .child("Gere um código de convite para compartilhar com seus amigos."),
                    );
                if let Some(code) = invite_code {
                    body = body.child(
                        div()
                            .p(px(12.0))
                            .rounded(px(8.0))
                            .bg(rgb(BG_DARKEST))
                            .border_1()
                            .border_color(rgb(SPEAKING_GREEN))
                            .text_color(rgb(TEXT_PRIMARY))
                            .text_sm()
                            .font_weight(FontWeight::BOLD)
                            .child(format!("Código: {code}")),
                    );
                }
                body = body.child(
                    div()
                        .id("modal-gen-invite")
                        .h(px(38.0))
                        .rounded(px(8.0))
                        .bg(rgb(BRAND))
                        .text_color(rgb(TEXT_PRIMARY))
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .hover(|s| s.bg(rgb(BRAND_HOVER)))
                        .on_click(move |_, _, cx| {
                            let id = gid.clone();
                            bridge_gen.update(cx, |b, cx| {
                                b.generate_invite(id, cx);
                            });
                        })
                        .child("Gerar Convite"),
                );
                ("Convidar Pessoas", body)
            }
            ActiveModal::UserProfile(user) => {
                let name = user
                    .display_name
                    .as_deref()
                    .filter(|s| !s.is_empty())
                    .unwrap_or(&user.username)
                    .to_string();
                let bio = user
                    .bio
                    .clone()
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or_else(|| "Sem biografia.".to_string());
                let bridge_dm = self.bridge.clone();
                let is_me = current_user
                    .as_ref()
                    .map(|me| me.id == user.id)
                    .unwrap_or(false);
                let uid = user.id.clone();

                let mut body = div()
                    .flex()
                    .flex_col()
                    .gap(px(14.0))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(14.0))
                            .child(avatar_circle(
                                &name,
                                user.avatar_url.as_deref(),
                                56.0,
                                false,
                                Some(user.status),
                            ))
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(2.0))
                                    .child(
                                        div()
                                            .text_color(rgb(TEXT_PRIMARY))
                                            .text_base()
                                            .font_weight(FontWeight::BOLD)
                                            .child(name),
                                    )
                                    .child(
                                        div()
                                            .text_color(rgb(TEXT_MUTED))
                                            .text_xs()
                                            .child(format!(
                                                "@{} • {}",
                                                user.username,
                                                status_label(user.status)
                                            )),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .p(px(12.0))
                            .rounded(px(8.0))
                            .bg(rgb(BG_DARKEST))
                            .text_color(rgb(TEXT_SECONDARY))
                            .text_xs()
                            .child(bio),
                    );

                if !is_me {
                    body = body.child(
                        div()
                            .id("modal-profile-dm")
                            .h(px(36.0))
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
                            .on_click(move |_, _, cx| {
                                let id = uid.clone();
                                bridge_dm.update(cx, |b, cx| {
                                    b.open_dm_with_user(id, cx);
                                });
                            })
                            .child("Enviar Mensagem Direta"),
                    );
                }
                ("Perfil do Usuário", body)
            }
            ActiveModal::Settings => {
                let bridge_logout = self.bridge.clone();
                let user_label = current_user
                    .map(|u| format!("Conectado como @{}", u.username))
                    .unwrap_or_else(|| "Configurações".to_string());
                let body = div()
                    .flex()
                    .flex_col()
                    .gap(px(12.0))
                    .child(
                        div()
                            .text_color(rgb(TEXT_SECONDARY))
                            .text_xs()
                            .child(user_label),
                    )
                    .child(
                        div()
                            .id("modal-settings-logout")
                            .h(px(38.0))
                            .rounded(px(8.0))
                            .bg(rgb(DND_RED))
                            .text_color(rgb(TEXT_PRIMARY))
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .hover(|s| s.opacity(0.9))
                            .on_click(move |_, _, cx| {
                                bridge_logout.update(cx, |b, cx| b.logout(cx));
                            })
                            .child("Sair da conta"),
                    );
                ("Configurações", body)
            }
            ActiveModal::ServerSettings => {
                let name = active_guild
                    .map(|g| g.name)
                    .unwrap_or_else(|| "Servidor".to_string());
                (
                    "Configurações do Servidor",
                    div()
                        .text_color(rgb(TEXT_SECONDARY))
                        .text_sm()
                        .child(format!("Servidor ativo: {name}")),
                )
            }
            ActiveModal::ScreenShare => (
                "Compartilhar Tela",
                div()
                    .text_color(rgb(TEXT_SECONDARY))
                    .text_sm()
                    .child("Selecione uma fonte de vídeo nas configurações de mídia para iniciar o compartilhamento nativo."),
            ),
            ActiveModal::RecoveryKey => (
                "Chave de Recuperação E2EE",
                div()
                    .text_color(rgb(TEXT_SECONDARY))
                    .text_sm()
                    .child("Gerencie o backup criptografado de suas chaves de conversa."),
            ),
        };

        let mut card = div()
            .id("modal-card")
            .w(px(420.0))
            .p(px(20.0))
            .rounded(px(12.0))
            .bg(rgb(BG_DARK))
            .border_1()
            .border_color(rgba(BORDER_SUBTLE))
            .flex()
            .flex_col()
            .gap(px(14.0))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_color(rgb(TEXT_PRIMARY))
                            .text_base()
                            .font_weight(FontWeight::BOLD)
                            .child(title),
                    )
                    .child(
                        div()
                            .id("modal-close-x")
                            .w(px(28.0))
                            .h(px(28.0))
                            .rounded(px(6.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_color(rgb(TEXT_MUTED))
                            .cursor_pointer()
                            .hover(|s| s.bg(rgb(BG_HOVER)).text_color(rgb(TEXT_PRIMARY)))
                            .on_click(move |_, _, cx| {
                                bridge_close_x.update(cx, |b, cx| b.close_modal(cx));
                            })
                            .child("✕"),
                    ),
            )
            .child(body);

        if let Some(err) = modal_err {
            card = card.child(
                div()
                    .p(px(10.0))
                    .rounded(px(6.0))
                    .bg(rgba(0xda373c22))
                    .text_color(rgb(DND_RED))
                    .text_xs()
                    .child(err),
            );
        }

        div()
            .id("modal-backdrop")
            .absolute()
            .inset_0()
            .bg(rgba(0x00000099))
            .flex()
            .items_center()
            .justify_center()
            .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                bridge_close.update(cx, |b, cx| b.close_modal(cx));
            })
            .child(card)
    }
}

impl Render for MainShell {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (is_authenticated, active_view, active_modal, streamer_apps, channel_width, member_width) = {
            let b = self.bridge.read(cx);
            (
                b.snapshot.current_user.is_some(),
                b.active_view.clone(),
                b.active_modal.clone(),
                b.streamer_apps.clone(),
                (b.snapshot.settings.channel_list_width as f32).clamp(200.0, 340.0),
                (b.snapshot.settings.member_list_width as f32).clamp(200.0, 320.0),
            )
        };

        if !is_authenticated {
            return div()
                .size_full()
                .bg(rgb(BG_DARKEST))
                .flex()
                .flex_col()
                .overflow_hidden()
                .child(self.titlebar.clone())
                .child(div().flex_1().overflow_hidden().child(self.auth_view.clone()));
        }

        let is_guild_view = matches!(active_view, ActiveView::GuildChannel { .. });

        let center_pane: Div = match active_view {
            ActiveView::Home => div()
                .flex_1()
                .h_full()
                .overflow_hidden()
                .child(self.friends_view.clone()),
            ActiveView::VoiceStage => div()
                .flex_1()
                .h_full()
                .bg(rgb(BG_ELEVATED))
                .flex()
                .items_center()
                .justify_center()
                .text_color(rgb(TEXT_MUTED))
                .text_sm()
                .child("Palco de Voz"),
            ActiveView::GuildChannel { .. }
            | ActiveView::Dm { .. }
            | ActiveView::DmGroup { .. } => div()
                .flex_1()
                .h_full()
                .overflow_hidden()
                .child(self.conversation_view.clone()),
        };

        let left_sidebar = div()
            .w(px(channel_width))
            .h_full()
            .bg(rgb(BG_DARKER))
            .border_r_1()
            .border_color(rgba(BORDER_SUBTLE))
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(if is_guild_view {
                div()
                    .flex_1()
                    .w_full()
                    .overflow_hidden()
                    .flex()
                    .flex_col()
                    .child(self.channel_list.clone())
            } else {
                div()
                    .flex_1()
                    .w_full()
                    .overflow_hidden()
                    .flex()
                    .flex_col()
                    .child(self.dm_list.clone())
            })
            .child(self.user_bar.clone());

        let mut workspace_row = div()
            .flex_1()
            .w_full()
            .flex()
            .flex_row()
            .overflow_hidden()
            .child(self.server_list.clone())
            .child(left_sidebar)
            .child(center_pane);

        if is_guild_view {
            workspace_row = workspace_row.child(
                div()
                    .w(px(member_width))
                    .h_full()
                    .overflow_hidden()
                    .child(self.member_list.clone()),
            );
        }

        let mut root = div()
            .relative()
            .size_full()
            .bg(rgb(BG_DARKEST))
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(self.titlebar.clone());

        if !streamer_apps.is_empty() {
            root = root.child(Self::render_streamer_banner(&streamer_apps));
        }

        root = root.child(workspace_row);

        if let Some(modal) = active_modal {
            root = root.child(self.render_modal_overlay(modal, window, cx));
        }

        root
    }
}
