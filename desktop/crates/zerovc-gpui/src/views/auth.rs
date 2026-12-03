use gpui::{
    div, px, rgb, rgba, Context, Entity, FontWeight, InteractiveElement, IntoElement,
    ParentElement, Render, StatefulInteractiveElement, Styled, Subscription, Window,
};

use crate::bridge::AppBridge;
use crate::theme::DND_RED;

pub struct AuthView {
    bridge: Entity<AppBridge>,
    _sub: Subscription,
}

impl AuthView {
    pub fn new(bridge: Entity<AppBridge>, cx: &mut Context<Self>) -> Self {
        let sub = cx.observe(&bridge, |_, _, cx| cx.notify());
        Self { bridge, _sub: sub }
    }
}

impl Render for AuthView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (is_loading, auth_error) = {
            let b = self.bridge.read(cx);
            (b.is_loading_auth, b.auth_error.clone())
        };

        let bridge_login = self.bridge.clone();
        let bridge_register = self.bridge.clone();

        div()
            .size_full()
            .bg(rgb(crate::theme::active_palette().bg_darkest))
            .flex()
            .items_center()
            .justify_center()
            .child(
                div()
                    .w(px(420.0))
                    .p(px(32.0))
                    .rounded(px(12.0))
                    .bg(rgb(crate::theme::active_palette().bg_dark))
                    .border_1()
                    .border_color(rgba(crate::theme::active_palette().border_subtle))
                    .flex()
                    .flex_col()
                    .gap(px(20.0))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .items_center()
                            .gap(px(10.0))
                            .child(
                                div()
                                    .w(px(56.0))
                                    .h(px(56.0))
                                    .rounded(px(16.0))
                                    .bg(rgb(crate::theme::active_palette().brand))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_color(rgb(crate::theme::active_palette().text_primary))
                                    .text_2xl()
                                    .font_weight(FontWeight::BOLD)
                                    .child("Z"),
                            )
                            .child(
                                div()
                                    .text_color(rgb(crate::theme::active_palette().text_primary))
                                    .text_xl()
                                    .font_weight(FontWeight::BOLD)
                                    .child("Bem-vindo ao ZeroVC"),
                            )
                            .child(
                                div()
                                    .text_color(rgb(crate::theme::active_palette().text_muted))
                                    .text_sm()
                                    .text_center()
                                    .child("Autentique-se no navegador para acessar seus servidores, DMs e chamadas de voz."),
                            ),
                    )
                    .when_some(auth_error, |el, err| {
                        el.child(
                            div()
                                .p(px(12.0))
                                .rounded(px(8.0))
                                .bg(rgba(0xda373c24))
                                .border_1()
                                .border_color(rgb(DND_RED))
                                .text_color(rgb(crate::theme::active_palette().text_primary))
                                .text_xs()
                                .child(format!("Falha ao autenticar: {err}")),
                        )
                    })
                    .when(is_loading, |el| {
                        el.child(
                            div()
                                .p(px(12.0))
                                .rounded(px(8.0))
                                .bg(rgb(crate::theme::active_palette().bg_darker))
                                .border_1()
                                .border_color(rgba(crate::theme::active_palette().border_subtle))
                                .flex()
                                .items_center()
                                .justify_center()
                                .gap(px(10.0))
                                .child(
                                    div()
                                        .w(px(12.0))
                                        .h(px(12.0))
                                        .rounded_full()
                                        .border_2()
                                        .border_color(rgb(crate::theme::active_palette().brand)),
                                )
                                .child(
                                    div()
                                        .text_color(rgb(crate::theme::active_palette().text_secondary))
                                        .text_sm()
                                        .child("Aguardando callback do navegador..."),
                                ),
                        )
                    })
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(10.0))
                            .child(
                                div()
                                    .id("auth-login-browser")
                                    .h(px(42.0))
                                    .rounded(px(8.0))
                                    .bg(if is_loading { rgb(crate::theme::active_palette().bg_elevated) } else { rgb(crate::theme::active_palette().brand) })
                                    .text_color(rgb(crate::theme::active_palette().text_primary))
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer()
                                    .when(!is_loading, |btn| {
                                        btn.hover(|s| s.bg(rgb(crate::theme::active_palette().brand_hover)))
                                            .on_click(move |_, _, cx| {
                                                bridge_login.update(cx, |b, cx| {
                                                    b.login_with_browser(None, cx);
                                                });
                                            })
                                    })
                                    .child(if is_loading {
                                        "Conectando..."
                                    } else {
                                        "Entrar pelo navegador"
                                    }),
                            )
                            .child(
                                div()
                                    .id("auth-register-browser")
                                    .h(px(40.0))
                                    .rounded(px(8.0))
                                    .bg(rgb(crate::theme::active_palette().bg_darker))
                                    .border_1()
                                    .border_color(rgba(crate::theme::active_palette().border_subtle))
                                    .text_color(rgb(crate::theme::active_palette().text_secondary))
                                    .text_sm()
                                    .font_weight(FontWeight::MEDIUM)
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer()
                                    .when(!is_loading, |btn| {
                                        btn.hover(|s| s.bg(rgb(crate::theme::active_palette().bg_hover)).text_color(rgb(crate::theme::active_palette().text_primary)))
                                            .on_click(move |_, _, cx| {
                                                bridge_register.update(cx, |b, cx| {
                                                    b.login_with_browser(Some("register"), cx);
                                                });
                                            })
                                    })
                                    .child("Criar conta"),
                            ),
                    ),
            )
    }
}

trait FluentWhen: Sized {
    fn when(self, cond: bool, f: impl FnOnce(Self) -> Self) -> Self {
        if cond {
            f(self)
        } else {
            self
        }
    }

    fn when_some<T>(self, opt: Option<T>, f: impl FnOnce(Self, T) -> Self) -> Self {
        if let Some(val) = opt {
            f(self, val)
        } else {
            self
        }
    }
}

impl<T: Sized> FluentWhen for T {}
