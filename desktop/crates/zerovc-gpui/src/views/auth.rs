use std::time::Duration;

use gpui::{
    div, ease_out_quint, px, rgb, rgba, Animation, AnimationExt, App, AppContext, Context, Div,
    Entity, FocusHandle, FontWeight, InteractiveElement, IntoElement, ParentElement, Render,
    SharedString, StatefulInteractiveElement, Styled, Subscription, Window,
};

use crate::bridge::{AppBridge, AuthStep, ServerHealthState};
use crate::theme::{active_palette, DND_RED, SPEAKING_GREEN};
use crate::views::text_input::{TextInput, TextInputEvent};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AuthField {
    ServerUrl,
    Email,
    Password,
    Username,
    TwoFaCode,
    VerifyCode,
    ResetCode,
    NewPassword,
    ConfirmPassword,
}

pub struct AuthView {
    bridge: Entity<AppBridge>,
    _sub: Subscription,
    _input_subs: Vec<Subscription>,
    last_step: AuthStep,
    server_confirmed: bool,
    last_health_online: bool,
    expand_gen: u64,
    server_url_input: Entity<TextInput>,
    email_input: Entity<TextInput>,
    password_input: Entity<TextInput>,
    username_input: Entity<TextInput>,
    twofa_code_input: Entity<TextInput>,
    verify_code_input: Entity<TextInput>,
    reset_code_input: Entity<TextInput>,
    new_password_input: Entity<TextInput>,
    confirm_password_input: Entity<TextInput>,
    local_error: Option<String>,
    show_password: bool,
}

impl AuthView {
    pub fn new(bridge: Entity<AppBridge>, cx: &mut Context<Self>) -> Self {
        let initial_server_url = bridge.read(cx).server_url.clone();
        let sub = cx.observe(&bridge, |_, _, cx| cx.notify());

        let server_url_input = cx.new(|cx| {
            TextInput::new(cx, "Ex: 26.x.x.x:8080 ou https://...")
                .with_height(42.0)
                .with_max_len(256)
                .with_content(initial_server_url)
        });
        let email_input = cx.new(|cx| {
            TextInput::new(cx, "voce@exemplo.com")
                .with_height(40.0)
                .with_max_len(254)
        });
        let password_input = cx.new(|cx| {
            TextInput::new(cx, "Digite sua senha")
                .with_height(40.0)
                .with_max_len(256)
                .with_masked(true)
        });
        let username_input = cx.new(|cx| {
            TextInput::new(cx, "seunome")
                .with_height(40.0)
                .with_max_len(64)
        });
        let twofa_code_input = cx.new(|cx| {
            TextInput::new(cx, "000000")
                .with_height(40.0)
                .with_max_len(6)
        });
        let verify_code_input = cx.new(|cx| {
            TextInput::new(cx, "Digite o código recebido")
                .with_height(40.0)
                .with_max_len(12)
        });
        let reset_code_input = cx.new(|cx| {
            TextInput::new(cx, "Digite o código recebido")
                .with_height(40.0)
                .with_max_len(12)
        });
        let new_password_input = cx.new(|cx| {
            TextInput::new(cx, "Mínimo 6 caracteres")
                .with_height(40.0)
                .with_max_len(256)
                .with_masked(true)
        });
        let confirm_password_input = cx.new(|cx| {
            TextInput::new(cx, "Repita a nova senha")
                .with_height(40.0)
                .with_max_len(256)
                .with_masked(true)
        });

        Self {
            bridge,
            _sub: sub,
            _input_subs: Vec::new(),
            last_step: AuthStep::Login,
            server_confirmed: false,
            last_health_online: false,
            expand_gen: 0,
            server_url_input,
            email_input,
            password_input,
            username_input,
            twofa_code_input,
            verify_code_input,
            reset_code_input,
            new_password_input,
            confirm_password_input,
            local_error: None,
            show_password: false,
        }
    }

    fn ensure_input_subscriptions(&mut self, window: &Window, cx: &mut Context<Self>) {
        if !self._input_subs.is_empty() {
            return;
        }
        let entries = [
            (AuthField::ServerUrl, self.server_url_input.clone()),
            (AuthField::Email, self.email_input.clone()),
            (AuthField::Password, self.password_input.clone()),
            (AuthField::Username, self.username_input.clone()),
            (AuthField::TwoFaCode, self.twofa_code_input.clone()),
            (AuthField::VerifyCode, self.verify_code_input.clone()),
            (AuthField::ResetCode, self.reset_code_input.clone()),
            (AuthField::NewPassword, self.new_password_input.clone()),
            (AuthField::ConfirmPassword, self.confirm_password_input.clone()),
        ];
        for (field, entity) in entries {
            let sub = cx.subscribe_in(
                &entity,
                window,
                move |this: &mut Self, _, ev: &TextInputEvent, window, cx| match ev {
                    TextInputEvent::Submit => {
                        if field == AuthField::ServerUrl {
                            this.test_server_connection(cx);
                        } else {
                            this.submit_current(cx);
                        }
                    }
                    TextInputEvent::FocusNext => {
                        if this.server_confirmed {
                            let step = this.bridge.read(cx).auth_step;
                            this.cycle_focus(step, false, window, cx);
                        }
                    }
                    TextInputEvent::FocusPrev => {
                        if this.server_confirmed {
                            let step = this.bridge.read(cx).auth_step;
                            this.cycle_focus(step, true, window, cx);
                        }
                    }
                    TextInputEvent::Changed => {
                        if this.local_error.is_some() {
                            this.local_error = None;
                            cx.notify();
                        }
                    }
                    TextInputEvent::Cancel => {}
                },
            );
            self._input_subs.push(sub);
        }
    }

    fn input_for(&self, field: AuthField) -> &Entity<TextInput> {
        match field {
            AuthField::ServerUrl => &self.server_url_input,
            AuthField::Email => &self.email_input,
            AuthField::Password => &self.password_input,
            AuthField::Username => &self.username_input,
            AuthField::TwoFaCode => &self.twofa_code_input,
            AuthField::VerifyCode => &self.verify_code_input,
            AuthField::ResetCode => &self.reset_code_input,
            AuthField::NewPassword => &self.new_password_input,
            AuthField::ConfirmPassword => &self.confirm_password_input,
        }
    }

    fn focus_handle_for(&self, field: AuthField, cx: &App) -> FocusHandle {
        self.input_for(field).read(cx).focus_handle()
    }

    fn fields_for_step(step: AuthStep) -> &'static [AuthField] {
        match step {
            AuthStep::Login => &[AuthField::Email, AuthField::Password],
            AuthStep::TwoFactor => &[AuthField::TwoFaCode],
            AuthStep::Register => &[AuthField::Username, AuthField::Email, AuthField::Password],
            AuthStep::VerifyEmail => &[AuthField::VerifyCode],
            AuthStep::ForgotPasswordEmail => &[AuthField::Email],
            AuthStep::ForgotPasswordCode => &[AuthField::ResetCode],
            AuthStep::ForgotPasswordNewPassword => {
                &[AuthField::NewPassword, AuthField::ConfirmPassword]
            }
        }
    }

    fn set_all_password_masking(&mut self, masked: bool, cx: &mut Context<Self>) {
        self.password_input.update(cx, |i, cx| i.set_masked(masked, cx));
        self.new_password_input.update(cx, |i, cx| i.set_masked(masked, cx));
        self.confirm_password_input
            .update(cx, |i, cx| i.set_masked(masked, cx));
    }

    fn sync_step_transition(
        &mut self,
        step: AuthStep,
        pending_email: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if step == self.last_step {
            return;
        }
        let prev = self.last_step;
        self.last_step = step;
        self.local_error = None;
        self.show_password = false;
        self.set_all_password_masking(true, cx);

        if let Some(em) = pending_email.filter(|s| !s.trim().is_empty()) {
            let cur_email = self.email_input.read(cx).content();
            if cur_email.trim().is_empty()
                || matches!(step, AuthStep::VerifyEmail | AuthStep::ForgotPasswordCode)
            {
                let email_str = em.to_string();
                self.email_input
                    .update(cx, |i, cx| i.set_content(email_str, cx));
            }
        }

        match step {
            AuthStep::TwoFactor => self.twofa_code_input.update(cx, |i, cx| i.clear(cx)),
            AuthStep::VerifyEmail => self.verify_code_input.update(cx, |i, cx| i.clear(cx)),
            AuthStep::ForgotPasswordCode => self.reset_code_input.update(cx, |i, cx| i.clear(cx)),
            AuthStep::ForgotPasswordNewPassword => {
                self.new_password_input.update(cx, |i, cx| i.clear(cx));
                self.confirm_password_input.update(cx, |i, cx| i.clear(cx));
            }
            AuthStep::Login if prev == AuthStep::ForgotPasswordNewPassword => {
                self.password_input.update(cx, |i, cx| i.clear(cx));
                self.new_password_input.update(cx, |i, cx| i.clear(cx));
                self.confirm_password_input.update(cx, |i, cx| i.clear(cx));
                self.reset_code_input.update(cx, |i, cx| i.clear(cx));
            }
            AuthStep::Login if prev == AuthStep::TwoFactor => {
                self.twofa_code_input.update(cx, |i, cx| i.clear(cx));
            }
            _ => {}
        }

        if let Some(&first) = Self::fields_for_step(step).first() {
            let fh = self.focus_handle_for(first, cx);
            window.focus(&fh);
        }
    }

    fn cycle_focus(
        &mut self,
        step: AuthStep,
        reverse: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let fields = Self::fields_for_step(step);
        if fields.is_empty() {
            return;
        }
        let cur_idx = fields
            .iter()
            .position(|&f| self.focus_handle_for(f, cx).is_focused(window))
            .unwrap_or(0);
        let next_idx = if reverse {
            (cur_idx + fields.len() - 1) % fields.len()
        } else {
            (cur_idx + 1) % fields.len()
        };
        let fh = self.focus_handle_for(fields[next_idx], cx);
        window.focus(&fh);
    }

    fn navigate(&mut self, step: AuthStep, window: &mut Window, cx: &mut Context<Self>) {
        self.local_error = None;
        self.bridge.update(cx, |b, cx| {
            b.set_auth_step(step, cx);
        });
        let pending_email = self.bridge.read(cx).pending_email.clone();
        self.sync_step_transition(step, pending_email.as_deref(), window, cx);
        cx.notify();
    }

    fn test_server_connection(&mut self, cx: &mut Context<Self>) {
        let raw = self.server_url_input.read(cx).content().trim().to_string();
        if raw.is_empty() {
            self.local_error = Some("Digite o IP ou URL do servidor.".to_string());
            cx.notify();
            return;
        }
        self.local_error = None;
        self.bridge.update(cx, |b, cx| {
            b.check_server_health(raw, cx);
        });
    }

    fn submit_current(&mut self, cx: &mut Context<Self>) {
        let (step, is_loading, pending_twofa, pending_email, pending_reset_code) = {
            let b = self.bridge.read(cx);
            (
                b.auth_step,
                b.is_loading_auth,
                b.pending_twofa_challenge.clone(),
                b.pending_email.clone(),
                b.pending_reset_code.clone(),
            )
        };
        if is_loading {
            return;
        }
        self.local_error = None;

        match step {
            AuthStep::Login => {
                let server_url = self.server_url_input.read(cx).content().trim().to_string();
                let email = self.email_input.read(cx).content().trim().to_string();
                let password = self.password_input.read(cx).content();
                if email.is_empty() || password.is_empty() {
                    self.local_error = Some("Preencha seu e-mail e sua senha.".to_string());
                    cx.notify();
                    return;
                }
                self.bridge.update(cx, |b, cx| {
                    b.login_with_credentials(server_url, email, password, None, None, cx);
                });
            }
            AuthStep::TwoFactor => {
                let code = self.twofa_code_input.read(cx).content().trim().to_string();
                if code.len() < 6 {
                    self.local_error =
                        Some("Digite o código de 6 dígitos do seu autenticador.".to_string());
                    cx.notify();
                    return;
                }
                let email = pending_email
                    .unwrap_or_else(|| self.email_input.read(cx).content().trim().to_string());
                let password = self.password_input.read(cx).content();
                self.bridge.update(cx, |b, cx| {
                    b.login_with_credentials(
                        String::new(),
                        email,
                        password,
                        Some(code),
                        pending_twofa,
                        cx,
                    );
                });
            }
            AuthStep::Register => {
                let server_url = self.server_url_input.read(cx).content().trim().to_string();
                let username = self.username_input.read(cx).content().trim().to_string();
                let email = self.email_input.read(cx).content().trim().to_string();
                let password = self.password_input.read(cx).content();
                if username.len() < 2 {
                    self.local_error =
                        Some("O nome de usuário deve ter pelo menos 2 caracteres.".to_string());
                    cx.notify();
                    return;
                }
                if email.is_empty() || !email.contains('@') {
                    self.local_error = Some("Digite um e-mail válido.".to_string());
                    cx.notify();
                    return;
                }
                if password.len() < 6 {
                    self.local_error =
                        Some("A senha deve ter pelo menos 6 caracteres.".to_string());
                    cx.notify();
                    return;
                }
                self.bridge.update(cx, |b, cx| {
                    b.register_account(server_url, username, email, password, cx);
                });
            }
            AuthStep::VerifyEmail => {
                let code = self.verify_code_input.read(cx).content().trim().to_string();
                if code.is_empty() {
                    self.local_error = Some("Digite o código de verificação.".to_string());
                    cx.notify();
                    return;
                }
                let email = pending_email
                    .unwrap_or_else(|| self.email_input.read(cx).content().trim().to_string());
                if email.is_empty() {
                    self.local_error = Some("E-mail não informado.".to_string());
                    cx.notify();
                    return;
                }
                self.bridge.update(cx, |b, cx| {
                    b.verify_email_code(email, code, cx);
                });
            }
            AuthStep::ForgotPasswordEmail => {
                let server_url = self.server_url_input.read(cx).content().trim().to_string();
                let email = self.email_input.read(cx).content().trim().to_string();
                if email.is_empty() || !email.contains('@') {
                    self.local_error = Some("Digite um e-mail válido.".to_string());
                    cx.notify();
                    return;
                }
                self.bridge.update(cx, |b, cx| {
                    b.request_password_reset(server_url, email, cx);
                });
            }
            AuthStep::ForgotPasswordCode => {
                let code = self.reset_code_input.read(cx).content().trim().to_string();
                if code.is_empty() {
                    self.local_error = Some("Digite o código de recuperação.".to_string());
                    cx.notify();
                    return;
                }
                let email = pending_email
                    .unwrap_or_else(|| self.email_input.read(cx).content().trim().to_string());
                self.bridge.update(cx, |b, cx| {
                    b.verify_password_reset_code(email, code, cx);
                });
            }
            AuthStep::ForgotPasswordNewPassword => {
                let new_password = self.new_password_input.read(cx).content();
                let confirm = self.confirm_password_input.read(cx).content();
                if new_password.len() < 6 {
                    self.local_error =
                        Some("A nova senha deve ter pelo menos 6 caracteres.".to_string());
                    cx.notify();
                    return;
                }
                if new_password != confirm {
                    self.local_error = Some("As senhas não coincidem.".to_string());
                    cx.notify();
                    return;
                }
                let email = pending_email
                    .unwrap_or_else(|| self.email_input.read(cx).content().trim().to_string());
                let code = pending_reset_code
                    .unwrap_or_else(|| self.reset_code_input.read(cx).content().trim().to_string());
                self.bridge.update(cx, |b, cx| {
                    b.confirm_password_reset(email, code, new_password, cx);
                });
            }
        }
    }

    fn change_server(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.server_confirmed = false;
        self.last_health_online = false;
        self.local_error = None;
        self.bridge.update(cx, |b, cx| {
            b.server_health = ServerHealthState::Idle;
            b.set_auth_step(AuthStep::Login, cx);
        });
        let fh = self.focus_handle_for(AuthField::ServerUrl, cx);
        window.focus(&fh);
        cx.notify();
    }

    fn render_connected_server_chip(&self, cx: &mut Context<Self>) -> Div {
        let palette = active_palette();
        let on_change = cx.listener(|this, _: &gpui::ClickEvent, window, cx| {
            this.change_server(window, cx);
        });
        let display_url = self.server_url_input.read(cx).content();
        div()
            .w_full()
            .px(px(12.0))
            .py(px(8.0))
            .rounded(px(8.0))
            .bg(rgb(palette.bg_darker))
            .border_1()
            .border_color(rgba(palette.border_subtle))
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .min_w(px(0.0))
                    .overflow_hidden()
                    .child(
                        div()
                            .w(px(8.0))
                            .h(px(8.0))
                            .rounded_full()
                            .flex_shrink_0()
                            .bg(rgb(SPEAKING_GREEN)),
                    )
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(palette.text_secondary))
                            .overflow_hidden()
                            .child(display_url),
                    ),
            )
            .child(
                div()
                    .id("auth-change-server-btn")
                    .px(px(8.0))
                    .py(px(4.0))
                    .rounded(px(6.0))
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(palette.brand))
                    .flex_shrink_0()
                    .cursor_pointer()
                    .hover(|s| {
                        s.bg(rgb(palette.bg_hover))
                            .text_color(rgb(palette.text_primary))
                    })
                    .on_click(on_change)
                    .child("Trocar"),
            )
    }

    fn render_server_connect_card(
        &self,
        server_health: &ServerHealthState,
        cx: &mut Context<Self>,
    ) -> Div {
        let palette = active_palette();
        let is_checking = matches!(server_health, ServerHealthState::Checking);
        let on_connect = cx.listener(|this, _: &gpui::ClickEvent, _window, cx| {
            this.test_server_connection(cx);
        });
        let error_msg = self.local_error.clone().or_else(|| match server_health {
            ServerHealthState::Offline(err) => Some(err.clone()),
            _ => None,
        });

        div()
            .flex()
            .flex_col()
            .gap(px(14.0))
            .when_some(error_msg, |el, err| {
                el.child(
                    div()
                        .p(px(12.0))
                        .rounded(px(8.0))
                        .bg(rgba(0xda373c24))
                        .border_1()
                        .border_color(rgb(DND_RED))
                        .text_color(rgb(palette.text_primary))
                        .text_xs()
                        .child(err),
                )
            })
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.0))
                    .child(
                        div()
                            .text_color(rgb(palette.text_muted))
                            .text_size(px(10.0))
                            .font_weight(FontWeight::BOLD)
                            .child("SERVIDOR (IP OU URL)"),
                    )
                    .child(self.server_url_input.clone()),
            )
            .child(
                div()
                    .id("auth-server-connect-btn")
                    .w_full()
                    .h(px(42.0))
                    .px(px(16.0))
                    .rounded(px(8.0))
                    .bg(if is_checking {
                        rgb(palette.bg_elevated)
                    } else {
                        rgb(palette.brand)
                    })
                    .text_color(rgb(palette.text_primary))
                    .text_sm()
                    .font_weight(FontWeight::SEMIBOLD)
                    .flex()
                    .items_center()
                    .justify_center()
                    .when(!is_checking, |btn| {
                        btn.cursor_pointer()
                            .hover(|s| s.bg(rgb(palette.brand_hover)))
                            .on_click(on_connect)
                    })
                    .child(if is_checking {
                        "Verificando..."
                    } else {
                        "Conectar"
                    }),
            )
    }

    fn render_field(
        &self,
        id: &'static str,
        label: &'static str,
        field: AuthField,
        masked: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let palette = active_palette();
        let show_password = self.show_password;
        let toggle_pw = if masked {
            Some(cx.listener(|this, _: &gpui::ClickEvent, _window, cx| {
                this.show_password = !this.show_password;
                this.set_all_password_masking(!this.show_password, cx);
                cx.notify();
            }))
        } else {
            None
        };

        div()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_color(rgb(palette.text_muted))
                            .text_size(px(10.0))
                            .font_weight(FontWeight::BOLD)
                            .child(label.to_uppercase()),
                    )
                    .when_some(toggle_pw, |el, handler| {
                        el.child(
                            div()
                                .id(SharedString::from(format!("{id}-toggle-pw")))
                                .text_color(rgb(palette.brand))
                                .text_xs()
                                .font_weight(FontWeight::MEDIUM)
                                .cursor_pointer()
                                .hover(|s| s.text_color(rgb(palette.text_primary)))
                                .on_click(handler)
                                .child(if show_password { "Ocultar" } else { "Mostrar" }),
                        )
                    }),
            )
            .child(self.input_for(field).clone())
    }

    fn render_primary_button(
        &self,
        id: &'static str,
        label: &'static str,
        loading_label: &'static str,
        is_loading: bool,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<Div> {
        let palette = active_palette();
        let on_submit = cx.listener(|this, _: &gpui::ClickEvent, _window, cx| {
            this.submit_current(cx);
        });
        div()
            .id(id)
            .w_full()
            .h(px(42.0))
            .px(px(16.0))
            .rounded(px(8.0))
            .bg(if is_loading {
                rgb(palette.bg_elevated)
            } else {
                rgb(palette.brand)
            })
            .text_color(rgb(palette.text_primary))
            .text_sm()
            .font_weight(FontWeight::SEMIBOLD)
            .flex()
            .items_center()
            .justify_center()
            .when(!is_loading, |btn| {
                btn.cursor_pointer()
                    .hover(|s| s.bg(rgb(palette.brand_hover)))
                    .on_click(on_submit)
            })
            .child(if is_loading { loading_label } else { label })
    }

    fn render_secondary_button(
        &self,
        id: &'static str,
        label: &'static str,
        is_loading: bool,
        on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static,
    ) -> gpui::Stateful<Div> {
        let palette = active_palette();
        div()
            .id(id)
            .w_full()
            .h(px(40.0))
            .px(px(16.0))
            .rounded(px(8.0))
            .bg(rgb(palette.bg_darker))
            .border_1()
            .border_color(rgba(palette.border_subtle))
            .text_color(rgb(palette.text_secondary))
            .text_sm()
            .font_weight(FontWeight::MEDIUM)
            .flex()
            .items_center()
            .justify_center()
            .when(!is_loading, |btn| {
                btn.cursor_pointer()
                    .hover(|s| {
                        s.bg(rgb(palette.bg_hover))
                            .text_color(rgb(palette.text_primary))
                    })
                    .on_click(on_click)
            })
            .when(is_loading, |btn| btn.opacity(0.6))
            .child(label)
    }

    fn render_link(
        id: &'static str,
        label: &'static str,
        on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Div {
        let palette = active_palette();
        div().child(
            div()
                .id(id)
                .text_color(rgb(palette.brand))
                .text_xs()
                .font_weight(FontWeight::MEDIUM)
                .cursor_pointer()
                .hover(|s| s.text_color(rgb(palette.text_primary)))
                .on_click(on_click)
                .child(label),
        )
    }
}

impl Render for AuthView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.ensure_input_subscriptions(window, cx);

        let (step, is_loading, auth_error, auth_notice, pending_email, server_health) = {
            let b = self.bridge.read(cx);
            (
                b.auth_step,
                b.is_loading_auth,
                b.auth_error.clone(),
                b.auth_notice.clone(),
                b.pending_email.clone(),
                b.server_health.clone(),
            )
        };

        self.sync_step_transition(step, pending_email.as_deref(), window, cx);

        let is_online = matches!(server_health, ServerHealthState::Online { .. });
        if is_online && !self.last_health_online {
            if let ServerHealthState::Online { normalized_url, .. } = &server_health {
                let normalized = normalized_url.clone();
                self.server_url_input
                    .update(cx, |i, cx| i.set_content(normalized, cx));
            }
            if !self.server_confirmed {
                self.server_confirmed = true;
                self.expand_gen = self.expand_gen.wrapping_add(1);
                self.local_error = None;
                let fh = self.focus_handle_for(AuthField::Email, cx);
                window.focus(&fh);
            }
        }
        self.last_health_online = is_online;

        let palette = active_palette();
        let display_error = self.local_error.clone().or(auth_error);

        let (title, subtitle) = if !self.server_confirmed {
            (
                "Conectar a um servidor",
                "Informe o IP ou URL do servidor ZeroVC para continuar.".to_string(),
            )
        } else {
            match step {
                AuthStep::Login => (
                    "Bem-vindo de volta!",
                    "Entre com sua conta ZeroVC para continuar.".to_string(),
                ),
                AuthStep::TwoFactor => (
                    "Autenticação em 2 etapas",
                    "Informe o código de 6 dígitos do seu aplicativo autenticador.".to_string(),
                ),
                AuthStep::Register => (
                    "Criar uma conta",
                    "Preencha seus dados para começar no ZeroVC.".to_string(),
                ),
                AuthStep::VerifyEmail => {
                    let target = pending_email
                        .clone()
                        .filter(|s| !s.trim().is_empty())
                        .unwrap_or_else(|| "seu e-mail".to_string());
                    (
                        "Verifique seu e-mail",
                        format!("Digite o código enviado para {target}."),
                    )
                }
                AuthStep::ForgotPasswordEmail => (
                    "Recuperar senha",
                    "Informe seu e-mail para receber um código de recuperação.".to_string(),
                ),
                AuthStep::ForgotPasswordCode => {
                    let target = pending_email
                        .clone()
                        .filter(|s| !s.trim().is_empty())
                        .unwrap_or_else(|| "seu e-mail".to_string());
                    (
                        "Código de recuperação",
                        format!("Digite o código enviado para {target}."),
                    )
                }
                AuthStep::ForgotPasswordNewPassword => (
                    "Definir nova senha",
                    "Escolha uma nova senha segura para sua conta.".to_string(),
                ),
            }
        };

        let form_body: Div = match step {
            AuthStep::Login => {
                let email_field =
                    self.render_field("auth-login-email", "E-mail", AuthField::Email, false, cx);
                let password_field = self.render_field(
                    "auth-login-password",
                    "Senha",
                    AuthField::Password,
                    true,
                    cx,
                );
                let forgot_link = Self::render_link(
                    "auth-go-forgot",
                    "Esqueci minha senha",
                    cx.listener(|this, _, window, cx| {
                        this.navigate(AuthStep::ForgotPasswordEmail, window, cx);
                    }),
                );
                let submit_btn = self.render_primary_button(
                    "auth-login-submit",
                    "Entrar",
                    "Entrando...",
                    is_loading,
                    cx,
                );
                let register_link = Self::render_link(
                    "auth-go-register",
                    "Criar conta",
                    cx.listener(|this, _, window, cx| {
                        this.navigate(AuthStep::Register, window, cx);
                    }),
                );

                div()
                    .flex()
                    .flex_col()
                    .gap(px(14.0))
                    .child(email_field)
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(6.0))
                            .child(password_field)
                            .child(forgot_link),
                    )
                    .child(submit_btn)
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .text_xs()
                            .text_color(rgb(palette.text_muted))
                            .child("Precisa de uma conta?")
                            .child(register_link),
                    )
            }
            AuthStep::TwoFactor => {
                let code_field = self.render_field(
                    "auth-2fa-code",
                    "Código TOTP (6 dígitos)",
                    AuthField::TwoFaCode,
                    false,
                    cx,
                );
                let submit_btn = self.render_primary_button(
                    "auth-2fa-submit",
                    "Verificar",
                    "Verificando...",
                    is_loading,
                    cx,
                );
                let back_btn = self.render_secondary_button(
                    "auth-2fa-back",
                    "Voltar ao login",
                    is_loading,
                    cx.listener(|this, _, window, cx| {
                        this.navigate(AuthStep::Login, window, cx);
                    }),
                );

                div()
                    .flex()
                    .flex_col()
                    .gap(px(14.0))
                    .child(code_field)
                    .child(submit_btn)
                    .child(back_btn)
            }
            AuthStep::Register => {
                let username_field = self.render_field(
                    "auth-reg-username",
                    "Nome de usuário",
                    AuthField::Username,
                    false,
                    cx,
                );
                let email_field =
                    self.render_field("auth-reg-email", "E-mail", AuthField::Email, false, cx);
                let password_field =
                    self.render_field("auth-reg-password", "Senha", AuthField::Password, true, cx);
                let submit_btn = self.render_primary_button(
                    "auth-reg-submit",
                    "Criar conta",
                    "Criando conta...",
                    is_loading,
                    cx,
                );
                let login_link = Self::render_link(
                    "auth-go-login",
                    "Já tenho conta",
                    cx.listener(|this, _, window, cx| {
                        this.navigate(AuthStep::Login, window, cx);
                    }),
                );

                div()
                    .flex()
                    .flex_col()
                    .gap(px(14.0))
                    .child(username_field)
                    .child(email_field)
                    .child(password_field)
                    .child(submit_btn)
                    .child(div().flex().justify_center().child(login_link))
            }
            AuthStep::VerifyEmail => {
                let code_field = self.render_field(
                    "auth-verify-code",
                    "Código de verificação",
                    AuthField::VerifyCode,
                    false,
                    cx,
                );
                let submit_btn = self.render_primary_button(
                    "auth-verify-submit",
                    "Confirmar",
                    "Confirmando...",
                    is_loading,
                    cx,
                );
                let resend_email = pending_email
                    .clone()
                    .unwrap_or_else(|| self.email_input.read(cx).content().trim().to_string());
                let bridge_resend = self.bridge.clone();
                let resend_btn = self.render_secondary_button(
                    "auth-verify-resend",
                    "Reenviar código",
                    is_loading,
                    move |_, _, cx| {
                        let email = resend_email.clone();
                        if !email.trim().is_empty() {
                            bridge_resend.update(cx, |b, cx| {
                                b.resend_verification_code(email, cx);
                            });
                        }
                    },
                );
                let back_link = Self::render_link(
                    "auth-verify-back",
                    "Voltar",
                    cx.listener(|this, _, window, cx| {
                        this.navigate(AuthStep::Login, window, cx);
                    }),
                );

                div()
                    .flex()
                    .flex_col()
                    .gap(px(14.0))
                    .child(code_field)
                    .child(submit_btn)
                    .child(resend_btn)
                    .child(div().flex().justify_center().child(back_link))
            }
            AuthStep::ForgotPasswordEmail => {
                let email_field =
                    self.render_field("auth-forgot-email", "E-mail", AuthField::Email, false, cx);
                let submit_btn = self.render_primary_button(
                    "auth-forgot-send",
                    "Enviar código",
                    "Enviando...",
                    is_loading,
                    cx,
                );
                let back_btn = self.render_secondary_button(
                    "auth-forgot-back",
                    "Voltar ao login",
                    is_loading,
                    cx.listener(|this, _, window, cx| {
                        this.navigate(AuthStep::Login, window, cx);
                    }),
                );

                div()
                    .flex()
                    .flex_col()
                    .gap(px(14.0))
                    .child(email_field)
                    .child(submit_btn)
                    .child(back_btn)
            }
            AuthStep::ForgotPasswordCode => {
                let code_field = self.render_field(
                    "auth-reset-code",
                    "Código de recuperação",
                    AuthField::ResetCode,
                    false,
                    cx,
                );
                let submit_btn = self.render_primary_button(
                    "auth-reset-verify",
                    "Verificar código",
                    "Verificando...",
                    is_loading,
                    cx,
                );
                let back_btn = self.render_secondary_button(
                    "auth-reset-code-back",
                    "Voltar",
                    is_loading,
                    cx.listener(|this, _, window, cx| {
                        this.navigate(AuthStep::ForgotPasswordEmail, window, cx);
                    }),
                );

                div()
                    .flex()
                    .flex_col()
                    .gap(px(14.0))
                    .child(code_field)
                    .child(submit_btn)
                    .child(back_btn)
            }
            AuthStep::ForgotPasswordNewPassword => {
                let new_pw_field = self.render_field(
                    "auth-reset-new-password",
                    "Nova senha",
                    AuthField::NewPassword,
                    true,
                    cx,
                );
                let confirm_pw_field = self.render_field(
                    "auth-reset-confirm-password",
                    "Confirmar nova senha",
                    AuthField::ConfirmPassword,
                    true,
                    cx,
                );
                let submit_btn = self.render_primary_button(
                    "auth-reset-confirm",
                    "Redefinir senha",
                    "Redefinindo...",
                    is_loading,
                    cx,
                );
                let back_btn = self.render_secondary_button(
                    "auth-reset-pw-back",
                    "Voltar ao login",
                    is_loading,
                    cx.listener(|this, _, window, cx| {
                        this.navigate(AuthStep::Login, window, cx);
                    }),
                );

                div()
                    .flex()
                    .flex_col()
                    .gap(px(14.0))
                    .child(new_pw_field)
                    .child(confirm_pw_field)
                    .child(submit_btn)
                    .child(back_btn)
            }
        };

        div()
            .size_full()
            .bg(rgb(palette.bg_darkest))
            .flex()
            .items_center()
            .justify_center()
            .p(px(24.0))
            .child(
                div()
                    .w(px(440.0))
                    .p(px(32.0))
                    .rounded(px(16.0))
                    .bg(rgb(palette.bg_dark))
                    .border_1()
                    .border_color(rgba(palette.border_subtle))
                    .flex()
                    .flex_col()
                    .gap(px(18.0))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .items_center()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .w(px(52.0))
                                    .h(px(52.0))
                                    .rounded(px(14.0))
                                    .bg(rgb(palette.brand))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_color(rgb(palette.text_primary))
                                    .text_2xl()
                                    .font_weight(FontWeight::EXTRA_BOLD)
                                    .child("Z"),
                            )
                            .child(
                                div()
                                    .text_color(rgb(palette.text_primary))
                                    .text_xl()
                                    .font_weight(FontWeight::BOLD)
                                    .child(title),
                            )
                            .child(
                                div()
                                    .text_color(rgb(palette.text_muted))
                                    .text_sm()
                                    .text_center()
                                    .child(subtitle),
                            ),
                    )
                    .when(!self.server_confirmed, |el| {
                        el.child(self.render_server_connect_card(&server_health, cx))
                    })
                    .when(self.server_confirmed, |el| {
                        let expand_id =
                            SharedString::from(format!("auth-expand-{}", self.expand_gen));
                        let server_chip = self.render_connected_server_chip(cx);
                        let expanded_content = div()
                            .flex()
                            .flex_col()
                            .gap(px(16.0))
                            .child(server_chip)
                            .when_some(auth_notice, |inner, notice| {
                                inner.child(
                                    div()
                                        .p(px(12.0))
                                        .rounded(px(8.0))
                                        .bg(rgba(0x23a55a24))
                                        .border_1()
                                        .border_color(rgb(SPEAKING_GREEN))
                                        .text_color(rgb(palette.text_primary))
                                        .text_xs()
                                        .child(notice),
                                )
                            })
                            .when_some(display_error, |inner, err| {
                                inner.child(
                                    div()
                                        .p(px(12.0))
                                        .rounded(px(8.0))
                                        .bg(rgba(0xda373c24))
                                        .border_1()
                                        .border_color(rgb(DND_RED))
                                        .text_color(rgb(palette.text_primary))
                                        .text_xs()
                                        .child(err),
                                )
                            })
                            .child(form_body)
                            .overflow_hidden()
                            .with_animation(
                                expand_id,
                                Animation::new(Duration::from_millis(320))
                                    .with_easing(ease_out_quint()),
                                |container, delta| {
                                    container
                                        .max_h(px(40.0 + delta * 520.0))
                                        .opacity(delta.clamp(0.0, 1.0))
                                },
                            );
                        el.child(expanded_content)
                    }),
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
