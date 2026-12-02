use std::rc::Rc;

use gpui::{
    div, px, rgb, rgba, App, AppContext, Context, Entity, EventEmitter, FocusHandle, Focusable,
    FontWeight, InteractiveElement, IntoElement, KeyDownEvent, MouseButton, ParentElement, Render,
    StatefulInteractiveElement, Styled, Window,
};

use crate::theme::{handle_text_input_key, DND_RED};

#[allow(dead_code)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DialogMode {
    Confirm { destructive: bool },
    Alert,
    SingleInput {
        placeholder: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DialogEvent {
    Confirmed(Option<String>),
    Dismissed,
}

type ConfirmCallback = Rc<dyn Fn(Option<String>, &mut Window, &mut App)>;
type DismissCallback = Rc<dyn Fn(&mut Window, &mut App)>;

pub struct DialogView {
    title: String,
    message: String,
    confirm_label: String,
    cancel_label: String,
    mode: DialogMode,
    input_value: String,
    error: Option<String>,
    focus_handle: FocusHandle,
    input_focus: FocusHandle,
    on_confirm: Option<ConfirmCallback>,
    on_dismiss: Option<DismissCallback>,
}

impl EventEmitter<DialogEvent> for DialogView {}

impl Focusable for DialogView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        match self.mode {
            DialogMode::SingleInput { .. } => self.input_focus.clone(),
            _ => self.focus_handle.clone(),
        }
    }
}

#[allow(dead_code)]
impl DialogView {
    pub fn confirm(
        title: impl Into<String>,
        message: impl Into<String>,
        confirm_label: impl Into<String>,
        destructive: bool,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            title: title.into(),
            message: message.into(),
            confirm_label: confirm_label.into(),
            cancel_label: "Cancelar".to_string(),
            mode: DialogMode::Confirm { destructive },
            input_value: String::new(),
            error: None,
            focus_handle: cx.focus_handle(),
            input_focus: cx.focus_handle(),
            on_confirm: None,
            on_dismiss: None,
        }
    }

    pub fn alert(
        title: impl Into<String>,
        message: impl Into<String>,
        ok_label: impl Into<String>,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            title: title.into(),
            message: message.into(),
            confirm_label: ok_label.into(),
            cancel_label: "Fechar".to_string(),
            mode: DialogMode::Alert,
            input_value: String::new(),
            error: None,
            focus_handle: cx.focus_handle(),
            input_focus: cx.focus_handle(),
            on_confirm: None,
            on_dismiss: None,
        }
    }

    pub fn single_input(
        title: impl Into<String>,
        message: impl Into<String>,
        placeholder: impl Into<String>,
        initial_value: impl Into<String>,
        confirm_label: impl Into<String>,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            title: title.into(),
            message: message.into(),
            confirm_label: confirm_label.into(),
            cancel_label: "Cancelar".to_string(),
            mode: DialogMode::SingleInput {
                placeholder: placeholder.into(),
            },
            input_value: initial_value.into(),
            error: None,
            focus_handle: cx.focus_handle(),
            input_focus: cx.focus_handle(),
            on_confirm: None,
            on_dismiss: None,
        }
    }

    pub fn with_cancel_label(mut self, label: impl Into<String>) -> Self {
        self.cancel_label = label.into();
        self
    }

    pub fn with_on_confirm(
        mut self,
        cb: impl Fn(Option<String>, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_confirm = Some(Rc::new(cb));
        self
    }

    pub fn with_on_dismiss(mut self, cb: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_dismiss = Some(Rc::new(cb));
        self
    }

    pub fn set_error(&mut self, error: Option<String>, cx: &mut Context<Self>) {
        self.error = error;
        cx.notify();
    }

    pub fn input_value(&self) -> &str {
        &self.input_value
    }

    fn trigger_confirm(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let payload = match &self.mode {
            DialogMode::SingleInput { .. } => Some(self.input_value.clone()),
            _ => None,
        };
        if let Some(cb) = self.on_confirm.clone() {
            cb(payload.clone(), window, cx);
        }
        cx.emit(DialogEvent::Confirmed(payload));
    }

    fn trigger_dismiss(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(cb) = self.on_dismiss.clone() {
            cb(window, cx);
        }
        cx.emit(DialogEvent::Dismissed);
    }

    pub fn open_confirm(
        title: impl Into<String>,
        message: impl Into<String>,
        confirm_label: impl Into<String>,
        destructive: bool,
        on_confirm: impl Fn(Option<String>, &mut Window, &mut App) + 'static,
        on_dismiss: impl Fn(&mut Window, &mut App) + 'static,
        cx: &mut App,
    ) -> Entity<Self> {
        cx.new(|cx| {
            Self::confirm(title, message, confirm_label, destructive, cx)
                .with_on_confirm(on_confirm)
                .with_on_dismiss(on_dismiss)
        })
    }
}

impl Render for DialogView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let is_destructive = matches!(self.mode, DialogMode::Confirm { destructive: true });
        let is_alert = matches!(self.mode, DialogMode::Alert);

        let confirm_bg = if is_destructive {
            rgb(DND_RED)
        } else {
            rgb(crate::theme::active_palette().brand)
        };

        let mut card = div()
            .id("dialog-card")
            .track_focus(&self.focus_handle)
            .w(px(420.0))
            .max_w(px(480.0))
            .p(px(20.0))
            .rounded(px(12.0))
            .bg(rgb(crate::theme::active_palette().bg_dark))
            .border_1()
            .border_color(rgba(crate::theme::active_palette().border_subtle))
            .flex()
            .flex_col()
            .gap(px(14.0))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                if ev.keystroke.key == "escape" {
                    this.trigger_dismiss(window, cx);
                } else if ev.keystroke.key == "enter"
                    && !matches!(this.mode, DialogMode::SingleInput { .. })
                {
                    this.trigger_confirm(window, cx);
                }
            }))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .child(
                        div()
                            .text_color(rgb(crate::theme::active_palette().text_primary))
                            .text_base()
                            .font_weight(FontWeight::BOLD)
                            .child(self.title.clone()),
                    )
                    .child(
                        div()
                            .id("dialog-close-x")
                            .w(px(28.0))
                            .h(px(28.0))
                            .rounded(px(6.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_color(rgb(crate::theme::active_palette().text_muted))
                            .cursor_pointer()
                            .hover(|s| s.bg(rgb(crate::theme::active_palette().bg_hover)).text_color(rgb(crate::theme::active_palette().text_primary)))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.trigger_dismiss(window, cx);
                            }))
                            .child("✕"),
                    ),
            );

        if !self.message.trim().is_empty() {
            card = card.child(
                div()
                    .text_color(rgb(crate::theme::active_palette().text_secondary))
                    .text_sm()
                    .child(self.message.clone()),
            );
        }

        if let DialogMode::SingleInput { ref placeholder } = self.mode {
            let focus = self.input_focus.clone();
            let focused = focus.is_focused(window);
            let is_empty = self.input_value.is_empty();
            let display_text = if is_empty {
                placeholder.clone()
            } else {
                self.input_value.clone()
            };

            card = card.child(
                div()
                    .id("dialog-single-input")
                    .track_focus(&focus)
                    .h(px(40.0))
                    .px(px(12.0))
                    .rounded(px(8.0))
                    .bg(rgb(crate::theme::active_palette().bg_darkest))
                    .border_1()
                    .border_color(if focused {
                        rgb(crate::theme::active_palette().brand)
                    } else {
                        rgba(crate::theme::active_palette().border_subtle)
                    })
                    .flex()
                    .items_center()
                    .text_sm()
                    .text_color(if is_empty {
                        rgb(crate::theme::active_palette().text_muted)
                    } else {
                        rgb(crate::theme::active_palette().text_primary)
                    })
                    .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                        cx.stop_propagation();
                        window.focus(&focus);
                    })
                    .on_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                        if ev.keystroke.key == "escape" {
                            this.trigger_dismiss(window, cx);
                            return;
                        }
                        if handle_text_input_key(&mut this.input_value, ev) {
                            this.trigger_confirm(window, cx);
                        } else {
                            cx.notify();
                        }
                    }))
                    .child(display_text),
            );
        }

        if let Some(ref err) = self.error {
            card = card.child(
                div()
                    .p(px(10.0))
                    .rounded(px(6.0))
                    .bg(rgba(0xda373c22))
                    .text_color(rgb(DND_RED))
                    .text_xs()
                    .child(err.clone()),
            );
        }

        let mut actions = div().flex().items_center().justify_end().gap(px(10.0)).pt(px(4.0));

        if !is_alert {
            actions = actions.child(
                div()
                    .id("dialog-cancel-btn")
                    .h(px(36.0))
                    .px(px(14.0))
                    .rounded(px(8.0))
                    .bg(rgb(crate::theme::active_palette().bg_darker))
                    .text_color(rgb(crate::theme::active_palette().text_secondary))
                    .text_sm()
                    .font_weight(FontWeight::MEDIUM)
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .hover(|s| s.bg(rgb(crate::theme::active_palette().bg_active)).text_color(rgb(crate::theme::active_palette().text_primary)))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.trigger_dismiss(window, cx);
                    }))
                    .child(self.cancel_label.clone()),
            );
        }

        actions = actions.child(
            div()
                .id("dialog-confirm-btn")
                .h(px(36.0))
                .px(px(16.0))
                .rounded(px(8.0))
                .bg(confirm_bg)
                .text_color(rgb(crate::theme::active_palette().text_primary))
                .text_sm()
                .font_weight(FontWeight::SEMIBOLD)
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .hover(move |s| {
                    if is_destructive {
                        s.opacity(0.9)
                    } else {
                        s.bg(rgb(crate::theme::active_palette().brand_hover))
                    }
                })
                .on_click(cx.listener(|this, _, window, cx| {
                    this.trigger_confirm(window, cx);
                }))
                .child(self.confirm_label.clone()),
        );

        card = card.child(actions);

        div()
            .id("dialog-backdrop")
            .absolute()
            .inset_0()
            .occlude()
            .bg(rgba(0x0000009e))
            .flex()
            .items_center()
            .justify_center()
            .on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| {
                cx.stop_propagation();
                this.trigger_dismiss(window, cx);
            }))
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .child(card)
    }
}
