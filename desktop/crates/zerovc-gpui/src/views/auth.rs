use gpui::{
    div, px, rgb, rgba, App, Context, Div, Entity, FocusHandle, FontWeight, InteractiveElement,
    IntoElement, KeyDownEvent, MouseButton, ParentElement, Render, SharedString,
    StatefulInteractiveElement, Styled, Subscription, Window,
};

use crate::bridge::{AppBridge, AuthStep};
use crate::theme::{
    active_palette, handle_text_input_key_with_clipboard, svg_icon, DND_RED, SPEAKING_GREEN,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AuthField {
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
    last_step: AuthStep,
    email: String,
    password: String,
    username: String,
    twofa_code: String,
    verify_code: String,
    reset_code: String,
    new_password: String,
    confirm_password: String,
    local_error: Option<String>,
    show_password: bool,
    focused_field: Option<AuthField>,
    focus_email: FocusHandle,
    focus_password: FocusHandle,
    focus_username: FocusHandle,
    focus_twofa: FocusHandle,
    focus_verify: FocusHandle,
    focus_reset_code: FocusHandle,
    focus_new_password: FocusHandle,
    focus_confirm_password: FocusHandle,
}

impl AuthView {
    pub fn new(bridge: Entity<AppBridge>, cx: &mut Context<Self>) -> Self {
        let sub = cx.observe(&bridge, |_, _, cx| cx.notify());
        Self {
            bridge,
            _sub: sub,
            last_step: AuthStep::Login,
            email: String::new(),
            password: String::new(),
            username: String::new(),
            twofa_code: String::new(),
            verify_code: String::new(),
            reset_code: String::new(),
            new_password: String::new(),
            confirm_password: String::new(),
            local_error: None,
            show_password: false,
            focused_field: Some(AuthField::Email),
            focus_email: cx.focus_handle(),
            focus_password: cx.focus_handle(),
            focus_username: cx.focus_handle(),
            focus_twofa: cx.focus_handle(),
            focus_verify: cx.focus_handle(),
            focus_reset_code: cx.focus_handle(),
            focus_new_password: cx.focus_handle(),
            focus_confirm_password: cx.focus_handle(),
        }
    }

    fn focus_handle_for(&self, field: AuthField) -> FocusHandle {
        match field {
            AuthField::Email => self.focus_email.clone(),
            AuthField::Password => self.focus_password.clone(),
            AuthField::Username => self.focus_username.clone(),
            AuthField::TwoFaCode => self.focus_twofa.clone(),
            AuthField::VerifyCode => self.focus_verify.clone(),
            AuthField::ResetCode => self.focus_reset_code.clone(),
            AuthField::NewPassword => self.focus_new_password.clone(),
            AuthField::ConfirmPassword => self.focus_confirm_password.clone(),
        }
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

    fn sync_step_transition(&mut self, step: AuthStep, pending_email: Option<&str>, window: &mut Window) {
        if step == self.last_step {
            return;
        }
        let prev = self.last_step;
        self.last_step = step;
        self.local_error = None;
        self.show_password = false;

        if let Some(em) = pending_email.filter(|s| !s.trim().is_empty()) {
            if self.email.trim().is_empty() || matches!(step, AuthStep::VerifyEmail | AuthStep::ForgotPasswordCode) {
                self.email = em.to_string();
            }
        }

        match step {
            AuthStep::TwoFactor => self.twofa_code.clear(),
            AuthStep::VerifyEmail => self.verify_code.clear(),
            AuthStep::ForgotPasswordCode => self.reset_code.clear(),
            AuthStep::ForgotPasswordNewPassword => {
                self.new_password.clear();
                self.confirm_password.clear();
            }
            AuthStep::Login if prev == AuthStep::ForgotPasswordNewPassword => {
                self.password.clear();
                self.new_password.clear();
                self.confirm_password.clear();
                self.reset_code.clear();
            }
            AuthStep::Login if prev == AuthStep::TwoFactor => {
                self.twofa_code.clear();
            }
            _ => {}
        }

        if let Some(&first) = Self::fields_for_step(step).first() {
            self.focused_field = Some(first);
            let fh = self.focus_handle_for(first);
            window.focus(&fh);
        }
    }

    fn cycle_focus(&mut self, step: AuthStep, reverse: bool, window: &mut Window) {
        let fields = Self::fields_for_step(step);
        if fields.is_empty() {
            return;
        }
        let cur_idx = self
            .focused_field
            .and_then(|f| fields.iter().position(|&item| item == f))
            .unwrap_or(0);
        let next_idx = if reverse {
            (cur_idx + fields.len() - 1) % fields.len()
        } else {
            (cur_idx + 1) % fields.len()
        };
        let next = fields[next_idx];
        self.focused_field = Some(next);
        let fh = self.focus_handle_for(next);
        window.focus(&fh);
    }

    fn navigate(&mut self, step: AuthStep, window: &mut Window, cx: &mut Context<Self>) {
        self.local_error = None;
        self.bridge.update(cx, |b, cx| {
            b.set_auth_step(step, cx);
        });
        let pending_email = self.bridge.read(cx).pending_email.clone();
        self.sync_step_transition(step, pending_email.as_deref(), window);
        cx.notify();
    }

    fn handle_field_key(
        &mut self,
        field: AuthField,
        ev: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let step = self.bridge.read(cx).auth_step;
        if ev.keystroke.key == "tab" {
            self.cycle_focus(step, ev.keystroke.modifiers.shift, window);
            cx.notify();
            return;
        }

        let clipboard_text = cx.read_from_clipboard().and_then(|item| item.text());
        let (buf, max_len) = match field {
            AuthField::Email => (&mut self.email, 254),
            AuthField::Password => (&mut self.password, 256),
            AuthField::Username => (&mut self.username, 64),
            AuthField::TwoFaCode => (&mut self.twofa_code, 6),
            AuthField::VerifyCode => (&mut self.verify_code, 12),
            AuthField::ResetCode => (&mut self.reset_code, 12),
            AuthField::NewPassword => (&mut self.new_password, 256),
            AuthField::ConfirmPassword => (&mut self.confirm_password, 256),
        };

        let is_enter =
            handle_text_input_key_with_clipboard(buf, ev, max_len, clipboard_text.as_deref());
        if is_enter {
            self.submit_current(cx);
        } else {
            self.local_error = None;
        }
        cx.notify();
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
                let email = self.email.trim().to_string();
                let password = self.password.clone();
                if email.is_empty() || password.is_empty() {
                    self.local_error = Some("Preencha seu e-mail e sua senha.".to_string());
                    cx.notify();
                    return;
                }
                self.bridge.update(cx, |b, cx| {
                    b.login_with_credentials(email, password, None, None, cx);
                });
            }
            AuthStep::TwoFactor => {
                let code = self.twofa_code.trim().to_string();
                if code.len() < 6 {
                    self.local_error =
                        Some("Digite o código de 6 dígitos do seu autenticador.".to_string());
                    cx.notify();
                    return;
                }
                let email = pending_email.unwrap_or_else(|| self.email.trim().to_string());
                let password = self.password.clone();
                self.bridge.update(cx, |b, cx| {
                    b.login_with_credentials(email, password, Some(code), pending_twofa, cx);
                });
            }
            AuthStep::Register => {
                let username = self.username.trim().to_string();
                let email = self.email.trim().to_string();
                let password = self.password.clone();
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
                    b.register_account(username, email, password, cx);
                });
            }
            AuthStep::VerifyEmail => {
                let code = self.verify_code.trim().to_string();
                if code.is_empty() {
                    self.local_error = Some("Digite o código de verificação.".to_string());
                    cx.notify();
                    return;
                }
                let email = pending_email.unwrap_or_else(|| self.email.trim().to_string());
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
                let email = self.email.trim().to_string();
                if email.is_empty() || !email.contains('@') {
                    self.local_error = Some("Digite um e-mail válido.".to_string());
                    cx.notify();
                    return;
                }
                self.bridge.update(cx, |b, cx| {
                    b.request_password_reset(email, cx);
                });
            }
            AuthStep::ForgotPasswordCode => {
                let code = self.reset_code.trim().to_string();
                if code.is_empty() {
                    self.local_error = Some("Digite o código de recuperação.".to_string());
                    cx.notify();
                    return;
                }
                let email = pending_email.unwrap_or_else(|| self.email.trim().to_string());
                self.bridge.update(cx, |b, cx| {
                    b.verify_password_reset_code(email, code, cx);
                });
            }
            AuthStep::ForgotPasswordNewPassword => {
                let new_password = self.new_password.clone();
                let confirm = self.confirm_password.clone();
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
                let email = pending_email.unwrap_or_else(|| self.email.trim().to_string());
                let code = pending_reset_code.unwrap_or_else(|| self.reset_code.trim().to_string());
                self.bridge.update(cx, |b, cx| {
                    b.confirm_password_reset(email, code, new_password, cx);
                });
            }
        }
    }

    fn render_field(
        &self,
        id: &'static str,
        label: &'static str,
        placeholder: &'static str,
        field: AuthField,
        value: &str,
        masked: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let palette = active_palette();
        let focused = self.focused_field == Some(field);
        let focus = self.focus_handle_for(field);
        let is_empty = value.is_empty();
        let show_password = self.show_password;

        let display = if is_empty {
            placeholder.to_string()
        } else if masked && !show_password {
            "•".repeat(value.chars().count())
        } else {
            value.to_string()
        };

        let on_focus = cx.listener(move |this, _: &(), _window, cx| {
            this.focused_field = Some(field);
            cx.notify();
        });
        let on_key = cx.listener(move |this, ev: &KeyDownEvent, window, cx| {
            this.handle_field_key(field, ev, window, cx);
        });
        let toggle_pw = if masked {
            Some(cx.listener(|this, _: &gpui::ClickEvent, _window, cx| {
                this.show_password = !this.show_password;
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
                            .text_xs()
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
            .child(
                div()
                    .id(id)
                    .track_focus(&focus)
                    .h(px(40.0))
                    .px(px(12.0))
                    .rounded(px(8.0))
                    .bg(rgb(palette.bg_darkest))
                    .border_1()
                    .border_color(if focused {
                        rgb(palette.brand)
                    } else {
                        rgba(palette.border_subtle)
                    })
                    .flex()
                    .items_center()
                    .text_sm()
                    .text_color(if is_empty {
                        rgb(palette.text_muted)
                    } else {
                        rgb(palette.text_primary)
                    })
                    .overflow_hidden()
                    .cursor_text()
                    .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                        cx.stop_propagation();
                        window.focus(&focus);
                        on_focus(&(), window, cx);
                    })
                    .on_key_down(move |ev, window, cx| {
                        on_key(ev, window, cx);
                        cx.stop_propagation();
                    })
                    .child(display),
            )
    }

    fn render_primary_button(
        &self,
        id: &'static str,
        label: &'static str,
        loading_label: &'static str,
        is_loading: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let palette = active_palette();
        let on_submit = cx.listener(|this, _: &gpui::ClickEvent, _window, cx| {
            this.submit_current(cx);
        });
        div().child(
            div()
                .id(id)
                .h(px(42.0))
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
                .child(if is_loading { loading_label } else { label }),
        )
    }

    fn render_secondary_button(
        &self,
        id: &'static str,
        label: &'static str,
        is_loading: bool,
        on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Div {
        let palette = active_palette();
        div().child(
            div()
                .id(id)
                .h(px(38.0))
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
                .child(label),
        )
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
        let (step, is_loading, auth_error, auth_notice, pending_email) = {
            let b = self.bridge.read(cx);
            (
                b.auth_step,
                b.is_loading_auth,
                b.auth_error.clone(),
                b.auth_notice.clone(),
                b.pending_email.clone(),
            )
        };

        self.sync_step_transition(step, pending_email.as_deref(), window);

        let palette = active_palette();
        let display_error = self.local_error.clone().or(auth_error);

        let (title, subtitle) = match step {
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
        };

        let form_body: Div = match step {
            AuthStep::Login => {
                let email_field = self.render_field(
                    "auth-login-email",
                    "E-mail",
                    "voce@exemplo.com",
                    AuthField::Email,
                    &self.email,
                    false,
                    cx,
                );
                let password_field = self.render_field(
                    "auth-login-password",
                    "Senha",
                    "Digite sua senha",
                    AuthField::Password,
                    &self.password,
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
                    "000000",
                    AuthField::TwoFaCode,
                    &self.twofa_code,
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
                    "seunome",
                    AuthField::Username,
                    &self.username,
                    false,
                    cx,
                );
                let email_field = self.render_field(
                    "auth-reg-email",
                    "E-mail",
                    "voce@exemplo.com",
                    AuthField::Email,
                    &self.email,
                    false,
                    cx,
                );
                let password_field = self.render_field(
                    "auth-reg-password",
                    "Senha",
                    "Mínimo 6 caracteres",
                    AuthField::Password,
                    &self.password,
                    true,
                    cx,
                );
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
                    "Digite o código recebido",
                    AuthField::VerifyCode,
                    &self.verify_code,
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
                    .unwrap_or_else(|| self.email.trim().to_string());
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
                let email_field = self.render_field(
                    "auth-forgot-email",
                    "E-mail",
                    "voce@exemplo.com",
                    AuthField::Email,
                    &self.email,
                    false,
                    cx,
                );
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
                    "Digite o código recebido",
                    AuthField::ResetCode,
                    &self.reset_code,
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
                    "Mínimo 6 caracteres",
                    AuthField::NewPassword,
                    &self.new_password,
                    true,
                    cx,
                );
                let confirm_pw_field = self.render_field(
                    "auth-reset-confirm-password",
                    "Confirmar nova senha",
                    "Repita a nova senha",
                    AuthField::ConfirmPassword,
                    &self.confirm_password,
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
                    .w(px(420.0))
                    .p(px(32.0))
                    .rounded(px(12.0))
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
                            .gap(px(10.0))
                            .child(
                                div()
                                    .w(px(56.0))
                                    .h(px(56.0))
                                    .rounded(px(16.0))
                                    .bg(rgb(palette.brand))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(svg_icon(
                                        "icons/zerovc-logo.svg",
                                        32.0,
                                        rgb(palette.text_primary),
                                    )),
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
                    .when_some(auth_notice, |el, notice| {
                        el.child(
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
                    .when_some(display_error, |el, err| {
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
                    .child(form_body),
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
