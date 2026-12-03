use std::sync::{
    atomic::{AtomicU64, AtomicUsize, Ordering},
    Arc,
};
use std::time::{Duration, Instant};

use gpui::{
    div, px, rgb, rgba, AnyElement, Context, FontWeight, InteractiveElement, IntoElement,
    MouseButton, ParentElement, StatefulInteractiveElement, Styled, Window,
};

use crate::theme::{DND_RED, SPEAKING_GREEN};

const SHAKE_STEP_DURATION: Duration = Duration::from_millis(65);
const SHAKE_OFFSETS: [f32; 5] = [8.0, -8.0, 5.0, -4.0, 0.0];
const SHAKE_DURATION: Duration = Duration::from_millis(360);

/// Guards modal closing when there are unsaved changes, triggering a brief
/// shake and red border highlight on [`render_unsaved_changes_bar`].
#[derive(Debug, Clone, Default)]
pub struct UnsavedGuard {
    pub shaking: bool,
    shake_seq: u64,
    shake_until: Option<Instant>,
    active_seq: Arc<AtomicU64>,
    shake_step: Arc<AtomicUsize>,
}

impl UnsavedGuard {
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns `true` while the shake animation is actively running (~325ms window).
    pub fn is_shaking(&self) -> bool {
        self.shaking
            && self.shake_step.load(Ordering::Relaxed) < SHAKE_OFFSETS.len()
            && self.shake_until.is_some_and(|until| Instant::now() < until)
    }

    fn current_offset_px(&self) -> f32 {
        if !self.is_shaking() {
            return 0.0;
        }
        let step = self.shake_step.load(Ordering::Relaxed);
        SHAKE_OFFSETS.get(step).copied().unwrap_or(0.0)
    }

    /// Runs a 4-step horizontal shake sequence (`+8 -> -8 -> +5 -> -4 -> 0`)
    /// over ~325ms using 65ms timer steps.
    pub fn trigger_shake<V: 'static>(&mut self, cx: &mut Context<V>) {
        self.shake_seq = self.shake_seq.wrapping_add(1);
        let seq = self.shake_seq;
        self.active_seq.store(seq, Ordering::Relaxed);
        self.shake_step.store(0, Ordering::Relaxed);
        self.shaking = true;
        self.shake_until = Some(Instant::now() + SHAKE_DURATION);
        cx.notify();

        let active_seq = Arc::clone(&self.active_seq);
        let shake_step = Arc::clone(&self.shake_step);

        cx.spawn(async move |this, cx| {
            for step in 1..=SHAKE_OFFSETS.len() {
                cx.background_executor().timer(SHAKE_STEP_DURATION).await;
                if active_seq.load(Ordering::Relaxed) != seq {
                    return;
                }
                shake_step.store(step, Ordering::Relaxed);
                if this.update(cx, |_, cx| cx.notify()).is_err() {
                    return;
                }
            }
        })
        .detach();
    }
}

/// Renders the floating unsaved-changes confirmation bar anchored at the bottom
/// of a settings modal, matching the ZeroVC web `UnsavedChangesBar`.
pub fn render_unsaved_changes_bar<V: 'static>(
    guard: &UnsavedGuard,
    is_saving: bool,
    on_reset: impl Fn(&mut V, &mut Window, &mut Context<V>) + 'static,
    on_save: impl Fn(&mut V, &mut Window, &mut Context<V>) + 'static,
    cx: &mut Context<V>,
) -> AnyElement {
    let shaking = guard.is_shaking();
    let shake_offset_x = px(guard.current_offset_px());

    let mut card = div()
        .relative()
        .left(shake_offset_x)
        .w_full()
        .rounded(px(12.0))
        .bg(rgb(crate::theme::active_palette().bg_darkest))
        .px(px(16.0))
        .py(px(12.0))
        .shadow_lg()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(12.0))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());

    if shaking {
        card = card.border_2().border_color(rgb(DND_RED));
    } else {
        card = card.border_1().border_color(rgba(0xffffff26));
    }

    let mut reset_btn = div()
        .id("unsaved-bar-reset-btn")
        .px(px(12.0))
        .py(px(6.0))
        .rounded(px(6.0))
        .bg(rgb(crate::theme::active_palette().bg_elevated))
        .text_color(rgb(crate::theme::active_palette().text_primary))
        .text_size(px(13.0))
        .font_weight(FontWeight::MEDIUM)
        .child("Reverter");

    if is_saving {
        reset_btn = reset_btn.opacity(0.5).cursor_default();
    } else {
        reset_btn = reset_btn
            .cursor_pointer()
            .hover(|s| s.bg(rgb(crate::theme::active_palette().bg_hover)))
            .on_click(cx.listener(move |view, _, window, cx| {
                on_reset(view, window, cx);
            }));
    }

    let save_label = if is_saving {
        "Salvando..."
    } else {
        "Salvar Alterações"
    };

    let mut save_btn = div()
        .id("unsaved-bar-save-btn")
        .px(px(14.0))
        .py(px(6.0))
        .rounded(px(6.0))
        .bg(rgb(SPEAKING_GREEN))
        .text_color(rgb(0xffffff))
        .text_size(px(13.0))
        .font_weight(FontWeight::SEMIBOLD)
        .child(save_label);

    if is_saving {
        save_btn = save_btn.opacity(0.7).cursor_default();
    } else {
        save_btn = save_btn
            .cursor_pointer()
            .hover(|s| s.opacity(0.9))
            .on_click(cx.listener(move |view, _, window, cx| {
                on_save(view, window, cx);
            }));
    }

    div()
        .absolute()
        .bottom(px(16.0))
        .left(px(20.0))
        .right(px(20.0))
        .child(
            card.child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_color(rgb(crate::theme::active_palette().text_primary))
                    .text_size(px(13.0))
                    .font_weight(FontWeight::MEDIUM)
                    .child("Cuidado — você tem alterações não salvas!"),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(reset_btn)
                    .child(save_btn),
            ),
        )
        .into_any_element()
}
