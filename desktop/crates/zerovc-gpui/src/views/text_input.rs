use std::ops::Range;
use std::time::{Duration, Instant};

use gpui::{
    actions, div, fill, point, prelude::*, px, rgb, rgba, size, App, Bounds, ClipboardItem,
    Context, CursorStyle, Element, ElementId, ElementInputHandler, Entity, EntityInputHandler,
    EventEmitter, FocusHandle, Focusable, GlobalElementId, Hsla, KeyBinding, KeyDownEvent,
    LayoutId, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, PaintQuad, Pixels, Point,
    ShapedLine, SharedString, Style, Task, TextRun, UTF16Selection, UnderlineStyle, Window,
};

use crate::theme::active_palette;

const KEY_CONTEXT: &str = "TextInput";
const BULLET_CHAR: char = '•';
const BULLET_UTF8_LEN: usize = BULLET_CHAR.len_utf8();
const BLINK_PERIOD_MS: u128 = 1060;
const BLINK_ON_MS: u128 = 550;
const BLINK_TICK_MS: u64 = 530;

actions!(
    zerovc_text_input,
    [
        Backspace,
        Delete,
        DeleteWordBackward,
        Left,
        Right,
        SelectLeft,
        SelectRight,
        SelectAll,
        Home,
        End,
        SelectHome,
        SelectEnd,
        Paste,
        Cut,
        Copy,
        Submit,
        Cancel,
        FocusNext,
        FocusPrev,
    ]
);

/// Events emitted by [`TextInput`] to its parent view.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextInputEvent {
    Submit,
    Cancel,
    FocusNext,
    FocusPrev,
    Changed,
}

/// Registers keyboard bindings for all [`TextInput`] instances.
pub fn register_key_bindings(cx: &mut App) {
    let ctx = Some(KEY_CONTEXT);
    cx.bind_keys([
        KeyBinding::new("backspace", Backspace, ctx),
        KeyBinding::new("delete", Delete, ctx),
        KeyBinding::new("ctrl-backspace", DeleteWordBackward, ctx),
        KeyBinding::new("alt-backspace", DeleteWordBackward, ctx),
        KeyBinding::new("left", Left, ctx),
        KeyBinding::new("right", Right, ctx),
        KeyBinding::new("shift-left", SelectLeft, ctx),
        KeyBinding::new("shift-right", SelectRight, ctx),
        KeyBinding::new("home", Home, ctx),
        KeyBinding::new("end", End, ctx),
        KeyBinding::new("shift-home", SelectHome, ctx),
        KeyBinding::new("shift-end", SelectEnd, ctx),
        KeyBinding::new("ctrl-a", SelectAll, ctx),
        KeyBinding::new("ctrl-c", Copy, ctx),
        KeyBinding::new("ctrl-x", Cut, ctx),
        KeyBinding::new("ctrl-v", Paste, ctx),
        KeyBinding::new("cmd-a", SelectAll, ctx),
        KeyBinding::new("cmd-c", Copy, ctx),
        KeyBinding::new("cmd-x", Cut, ctx),
        KeyBinding::new("cmd-v", Paste, ctx),
        KeyBinding::new("enter", Submit, ctx),
        KeyBinding::new("escape", Cancel, ctx),
        KeyBinding::new("tab", FocusNext, ctx),
        KeyBinding::new("shift-tab", FocusPrev, ctx),
    ]);
}

/// Reusable single-line text input with full IME (`EntityInputHandler`),
/// cursor movement, mouse/keyboard selection, clipboard, and masking support.
pub struct TextInput {
    focus_handle: FocusHandle,
    content: String,
    placeholder: SharedString,
    masked: bool,
    height: f32,
    max_len: Option<usize>,
    selected_range: Range<usize>,
    selection_reversed: bool,
    marked_range: Option<Range<usize>>,
    last_layout: Option<ShapedLine>,
    last_bounds: Option<Bounds<Pixels>>,
    is_selecting: bool,
    scroll_offset_x: Pixels,
    blink_epoch: Instant,
    _blink_task: Option<Task<()>>,
}

impl EventEmitter<TextInputEvent> for TextInput {}

impl Focusable for TextInput {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl TextInput {
    pub fn new(cx: &mut Context<Self>, placeholder: impl Into<SharedString>) -> Self {
        Self {
            focus_handle: cx.focus_handle(),
            content: String::new(),
            placeholder: placeholder.into(),
            masked: false,
            height: 40.0,
            max_len: None,
            selected_range: 0..0,
            selection_reversed: false,
            marked_range: None,
            last_layout: None,
            last_bounds: None,
            is_selecting: false,
            scroll_offset_x: px(0.0),
            blink_epoch: Instant::now(),
            _blink_task: None,
        }
    }

    pub fn with_masked(mut self, masked: bool) -> Self {
        self.masked = masked;
        self
    }

    pub fn with_height(mut self, height: f32) -> Self {
        self.height = height;
        self
    }

    pub fn with_max_len(mut self, max_len: usize) -> Self {
        self.max_len = Some(max_len);
        self
    }

    pub fn with_content(mut self, content: impl Into<String>) -> Self {
        let s = sanitize_single_line(&content.into());
        self.content = match self.max_len {
            Some(max) => truncate_chars(&s, max).to_string(),
            None => s,
        };
        let len = self.content.len();
        self.selected_range = len..len;
        self
    }

    pub fn set_masked(&mut self, masked: bool, cx: &mut Context<Self>) {
        if self.masked != masked {
            self.masked = masked;
            self.last_layout = None;
            cx.notify();
        }
    }

    pub fn set_content(&mut self, content: impl Into<String>, cx: &mut Context<Self>) {
        let s = sanitize_single_line(&content.into());
        let final_s = match self.max_len {
            Some(max) => truncate_chars(&s, max).to_string(),
            None => s,
        };
        self.content = final_s;
        let len = self.content.len();
        self.selected_range = len..len;
        self.selection_reversed = false;
        self.marked_range = None;
        self.scroll_offset_x = px(0.0);
        self.reset_blink();
        cx.notify();
    }

    pub fn content(&self) -> String {
        self.content.clone()
    }

    pub fn clear(&mut self, cx: &mut Context<Self>) {
        self.content.clear();
        self.selected_range = 0..0;
        self.selection_reversed = false;
        self.marked_range = None;
        self.last_layout = None;
        self.last_bounds = None;
        self.is_selecting = false;
        self.scroll_offset_x = px(0.0);
        self.reset_blink();
        cx.notify();
    }

    pub fn focus_handle(&self) -> FocusHandle {
        self.focus_handle.clone()
    }

    fn reset_blink(&mut self) {
        self.blink_epoch = Instant::now();
    }

    fn ensure_blink_task(&mut self, window: &Window, cx: &mut Context<Self>) {
        if !self.focus_handle.is_focused(window) {
            self._blink_task = None;
            return;
        }
        if self._blink_task.is_some() {
            return;
        }
        self._blink_task = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(BLINK_TICK_MS))
                    .await;
                let keep_going = this
                    .update(cx, |_input, cx| {
                        cx.notify();
                        true
                    })
                    .unwrap_or(false);
                if !keep_going {
                    break;
                }
            }
        }));
    }

    fn caret_visible(&self) -> bool {
        (self.blink_epoch.elapsed().as_millis() % BLINK_PERIOD_MS) < BLINK_ON_MS
    }

    fn display_text(&self) -> SharedString {
        if self.masked {
            let count = self.content.chars().count();
            std::iter::repeat(BULLET_CHAR).take(count).collect::<String>().into()
        } else {
            self.content.clone().into()
        }
    }

    fn content_offset_to_display(&self, offset: usize) -> usize {
        let clamped = offset.min(self.content.len());
        if !self.masked {
            return clamped;
        }
        self.content[..clamped].chars().count() * BULLET_UTF8_LEN
    }

    fn display_offset_to_content(&self, display_offset: usize) -> usize {
        if !self.masked {
            return self.clamp_to_char_boundary(display_offset);
        }
        let char_idx = display_offset / BULLET_UTF8_LEN;
        self.content
            .char_indices()
            .nth(char_idx)
            .map(|(idx, _)| idx)
            .unwrap_or(self.content.len())
    }

    fn clamp_to_char_boundary(&self, offset: usize) -> usize {
        let mut o = offset.min(self.content.len());
        while o > 0 && !self.content.is_char_boundary(o) {
            o -= 1;
        }
        o
    }

    // --- Actions ---

    fn left(&mut self, _: &Left, _: &mut Window, cx: &mut Context<Self>) {
        self.do_left(cx);
    }

    fn right(&mut self, _: &Right, _: &mut Window, cx: &mut Context<Self>) {
        self.do_right(cx);
    }

    fn select_left(&mut self, _: &SelectLeft, _: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.previous_boundary(self.cursor_offset()), cx);
    }

    fn select_right(&mut self, _: &SelectRight, _: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.next_boundary(self.cursor_offset()), cx);
    }

    fn select_all(&mut self, _: &SelectAll, _: &mut Window, cx: &mut Context<Self>) {
        self.do_select_all(cx);
    }

    fn home(&mut self, _: &Home, _: &mut Window, cx: &mut Context<Self>) {
        self.move_to(0, cx);
    }

    fn end(&mut self, _: &End, _: &mut Window, cx: &mut Context<Self>) {
        self.move_to(self.content.len(), cx);
    }

    fn select_home(&mut self, _: &SelectHome, _: &mut Window, cx: &mut Context<Self>) {
        self.select_to(0, cx);
    }

    fn select_end(&mut self, _: &SelectEnd, _: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.content.len(), cx);
    }

    fn backspace(&mut self, _: &Backspace, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected_range.is_empty() {
            let prev = self.previous_boundary(self.cursor_offset());
            self.select_to(prev, cx);
        }
        self.replace_text_in_range(None, "", window, cx);
    }

    fn delete(&mut self, _: &Delete, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected_range.is_empty() {
            let next = self.next_boundary(self.cursor_offset());
            self.select_to(next, cx);
        }
        self.replace_text_in_range(None, "", window, cx);
    }

    fn delete_word_backward(
        &mut self,
        _: &DeleteWordBackward,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.do_delete_word_backward(window, cx);
    }

    fn paste(&mut self, _: &Paste, window: &mut Window, cx: &mut Context<Self>) {
        self.do_paste(window, cx);
    }

    fn copy(&mut self, _: &Copy, _: &mut Window, cx: &mut Context<Self>) {
        self.do_copy(cx);
    }

    fn cut(&mut self, _: &Cut, window: &mut Window, cx: &mut Context<Self>) {
        self.do_cut(window, cx);
    }

    fn submit(&mut self, _: &Submit, _: &mut Window, cx: &mut Context<Self>) {
        cx.emit(TextInputEvent::Submit);
    }

    fn cancel(&mut self, _: &Cancel, _: &mut Window, cx: &mut Context<Self>) {
        cx.emit(TextInputEvent::Cancel);
    }

    fn focus_next(&mut self, _: &FocusNext, _: &mut Window, cx: &mut Context<Self>) {
        cx.emit(TextInputEvent::FocusNext);
    }

    fn focus_prev(&mut self, _: &FocusPrev, _: &mut Window, cx: &mut Context<Self>) {
        cx.emit(TextInputEvent::FocusPrev);
    }

    // --- Reusable action helpers (also used by Wayland on_key_down fallback) ---

    fn do_left(&mut self, cx: &mut Context<Self>) {
        if self.selected_range.is_empty() {
            self.move_to(self.previous_boundary(self.cursor_offset()), cx);
        } else {
            self.move_to(self.selected_range.start, cx);
        }
    }

    fn do_right(&mut self, cx: &mut Context<Self>) {
        if self.selected_range.is_empty() {
            self.move_to(self.next_boundary(self.selected_range.end), cx);
        } else {
            self.move_to(self.selected_range.end, cx);
        }
    }

    fn do_select_all(&mut self, cx: &mut Context<Self>) {
        self.selected_range = 0..self.content.len();
        self.selection_reversed = false;
        self.reset_blink();
        cx.notify();
    }

    fn do_delete_word_backward(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected_range.is_empty() {
            let start = self.previous_word_boundary(self.cursor_offset());
            self.select_to(start, cx);
        }
        self.replace_text_in_range(None, "", window, cx);
    }

    fn do_paste(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
            let sanitized = sanitize_single_line(&text);
            self.replace_text_in_range(None, &sanitized, window, cx);
        }
    }

    fn do_copy(&self, cx: &mut Context<Self>) {
        if self.masked || self.selected_range.is_empty() {
            return;
        }
        cx.write_to_clipboard(ClipboardItem::new_string(
            self.content[self.selected_range.clone()].to_string(),
        ));
    }

    fn do_cut(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.masked || self.selected_range.is_empty() {
            return;
        }
        cx.write_to_clipboard(ClipboardItem::new_string(
            self.content[self.selected_range.clone()].to_string(),
        ));
        self.replace_text_in_range(None, "", window, cx);
    }

    /// Fallback for Linux Wayland where some `ctrl-*` combos may bypass `KeyBinding` dispatch.
    fn on_key_down(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let mods = &ev.keystroke.modifiers;
        let key = ev.keystroke.key.as_str();
        let has_cmd = (mods.control || mods.platform) && !mods.alt;

        if has_cmd {
            match key.to_ascii_lowercase().as_str() {
                "a" => {
                    self.do_select_all(cx);
                    cx.stop_propagation();
                    return;
                }
                "c" => {
                    self.do_copy(cx);
                    cx.stop_propagation();
                    return;
                }
                "x" => {
                    self.do_cut(window, cx);
                    cx.stop_propagation();
                    return;
                }
                "v" => {
                    self.do_paste(window, cx);
                    cx.stop_propagation();
                    return;
                }
                "backspace" => {
                    self.do_delete_word_backward(window, cx);
                    cx.stop_propagation();
                    return;
                }
                _ => {}
            }
        }

        if key == "enter" {
            cx.emit(TextInputEvent::Submit);
            cx.stop_propagation();
        } else if key == "escape" {
            cx.emit(TextInputEvent::Cancel);
            cx.stop_propagation();
        } else if key == "tab" {
            if mods.shift {
                cx.emit(TextInputEvent::FocusPrev);
            } else {
                cx.emit(TextInputEvent::FocusNext);
            }
            cx.stop_propagation();
        } else if key == "home" {
            if mods.shift {
                self.select_to(0, cx);
            } else {
                self.move_to(0, cx);
            }
            cx.stop_propagation();
        } else if key == "end" {
            let end = self.content.len();
            if mods.shift {
                self.select_to(end, cx);
            } else {
                self.move_to(end, cx);
            }
            cx.stop_propagation();
        }
    }

    // --- Mouse ---

    fn on_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.stop_propagation();
        window.focus(&self.focus_handle);
        self.reset_blink();
        self.ensure_blink_task(window, cx);

        let idx = self.index_for_mouse_position(event.position);
        match event.click_count {
            3.. => {
                self.is_selecting = false;
                self.do_select_all(cx);
            }
            2 => {
                self.is_selecting = false;
                let range = self.word_range_at(idx);
                self.selected_range = range;
                self.selection_reversed = false;
                cx.notify();
            }
            _ => {
                self.is_selecting = true;
                if event.modifiers.shift {
                    self.select_to(idx, cx);
                } else {
                    self.move_to(idx, cx);
                }
            }
        }
    }

    fn on_mouse_up(&mut self, _: &MouseUpEvent, _window: &mut Window, _: &mut Context<Self>) {
        self.is_selecting = false;
    }

    fn on_mouse_move(&mut self, event: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.is_selecting {
            self.select_to(self.index_for_mouse_position(event.position), cx);
        }
    }

    // --- Navigation & boundary helpers ---

    fn move_to(&mut self, offset: usize, cx: &mut Context<Self>) {
        let o = self.clamp_to_char_boundary(offset);
        self.selected_range = o..o;
        self.selection_reversed = false;
        self.reset_blink();
        cx.notify();
    }

    fn select_to(&mut self, offset: usize, cx: &mut Context<Self>) {
        let o = self.clamp_to_char_boundary(offset);
        if self.selection_reversed {
            self.selected_range.start = o;
        } else {
            self.selected_range.end = o;
        }
        if self.selected_range.end < self.selected_range.start {
            self.selection_reversed = !self.selection_reversed;
            self.selected_range = self.selected_range.end..self.selected_range.start;
        }
        self.reset_blink();
        cx.notify();
    }

    fn cursor_offset(&self) -> usize {
        if self.selection_reversed {
            self.selected_range.start
        } else {
            self.selected_range.end
        }
    }

    fn index_for_mouse_position(&self, position: Point<Pixels>) -> usize {
        if self.content.is_empty() {
            return 0;
        }
        let (Some(bounds), Some(line)) = (self.last_bounds.as_ref(), self.last_layout.as_ref())
        else {
            return 0;
        };
        if position.y < bounds.top() {
            return 0;
        }
        if position.y > bounds.bottom() {
            return self.content.len();
        }
        let display_x = position.x - bounds.left() + self.scroll_offset_x;
        let display_idx = line.closest_index_for_x(display_x);
        self.display_offset_to_content(display_idx)
    }

    fn previous_boundary(&self, offset: usize) -> usize {
        self.content[..offset.min(self.content.len())]
            .char_indices()
            .next_back()
            .map(|(idx, _)| idx)
            .unwrap_or(0)
    }

    fn next_boundary(&self, offset: usize) -> usize {
        let clamped = offset.min(self.content.len());
        self.content[clamped..]
            .chars()
            .next()
            .map(|ch| clamped + ch.len_utf8())
            .unwrap_or(self.content.len())
    }

    fn previous_word_boundary(&self, offset: usize) -> usize {
        let clamped = offset.min(self.content.len());
        let mut iter = self.content[..clamped].char_indices().rev().peekable();
        // Skip trailing whitespace/punctuation.
        while let Some(&(_, ch)) = iter.peek() {
            if is_word_char(ch) {
                break;
            }
            iter.next();
        }
        // Walk backwards over the word characters.
        let mut result = 0;
        for (idx, ch) in iter {
            if !is_word_char(ch) {
                break;
            }
            result = idx;
        }
        result
    }

    fn word_range_at(&self, offset: usize) -> Range<usize> {
        if self.masked || self.content.is_empty() {
            return 0..self.content.len();
        }
        let clamped = self.clamp_to_char_boundary(offset);
        let target_is_word = self.content[clamped..]
            .chars()
            .next()
            .or_else(|| self.content[..clamped].chars().next_back())
            .map(is_word_char)
            .unwrap_or(false);

        let mut start = clamped;
        for (idx, ch) in self.content[..clamped].char_indices().rev() {
            if is_word_char(ch) != target_is_word {
                break;
            }
            start = idx;
        }

        let mut end = clamped;
        for (idx, ch) in self.content[clamped..].char_indices() {
            if is_word_char(ch) != target_is_word {
                break;
            }
            end = clamped + idx + ch.len_utf8();
        }

        start..end
    }

    fn offset_from_utf16(&self, offset: usize) -> usize {
        let mut utf8_offset = 0;
        let mut utf16_count = 0;
        for ch in self.content.chars() {
            if utf16_count >= offset {
                break;
            }
            utf16_count += ch.len_utf16();
            utf8_offset += ch.len_utf8();
        }
        utf8_offset
    }

    fn offset_to_utf16(&self, offset: usize) -> usize {
        let mut utf16_offset = 0;
        let mut utf8_count = 0;
        for ch in self.content.chars() {
            if utf8_count >= offset {
                break;
            }
            utf8_count += ch.len_utf8();
            utf16_offset += ch.len_utf16();
        }
        utf16_offset
    }

    fn range_to_utf16(&self, range: &Range<usize>) -> Range<usize> {
        self.offset_to_utf16(range.start)..self.offset_to_utf16(range.end)
    }

    fn range_from_utf16(&self, range_utf16: &Range<usize>) -> Range<usize> {
        self.offset_from_utf16(range_utf16.start)..self.offset_from_utf16(range_utf16.end)
    }

    fn apply_max_len(&self, range: &Range<usize>, new_text: &str) -> String {
        let Some(max) = self.max_len else {
            return new_text.to_string();
        };
        let current_chars = self.content.chars().count();
        let removed_chars = self.content[range.clone()].chars().count();
        let remaining = max.saturating_sub(current_chars.saturating_sub(removed_chars));
        truncate_chars(new_text, remaining).to_string()
    }
}

impl EntityInputHandler for TextInput {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        actual_range: &mut Option<Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        let range = self.range_from_utf16(&range_utf16);
        actual_range.replace(self.range_to_utf16(&range));
        Some(self.content[range].to_string())
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.range_to_utf16(&self.selected_range),
            reversed: self.selection_reversed,
        })
    }

    fn marked_text_range(
        &self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Range<usize>> {
        self.marked_range
            .as_ref()
            .map(|range| self.range_to_utf16(range))
    }

    fn unmark_text(&mut self, _window: &mut Window, _cx: &mut Context<Self>) {
        self.marked_range = None;
    }

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = range_utf16
            .as_ref()
            .map(|r| self.range_from_utf16(r))
            .or_else(|| self.marked_range.clone())
            .unwrap_or_else(|| self.selected_range.clone());

        let sanitized = sanitize_single_line(new_text);
        let limited = self.apply_max_len(&range, &sanitized);
        let before = self.content[..range.start].to_owned();
        let after = &self.content[range.end..];
        let new_cursor = range.start + limited.len();

        self.content = before + &limited + after;
        self.selected_range = new_cursor..new_cursor;
        self.selection_reversed = false;
        self.marked_range = None;
        self.reset_blink();
        cx.emit(TextInputEvent::Changed);
        cx.notify();
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        new_selected_range_utf16: Option<Range<usize>>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = range_utf16
            .as_ref()
            .map(|r| self.range_from_utf16(r))
            .or_else(|| self.marked_range.clone())
            .unwrap_or_else(|| self.selected_range.clone());

        let sanitized = sanitize_single_line(new_text);
        let limited = self.apply_max_len(&range, &sanitized);
        let before = self.content[..range.start].to_owned();
        let after = &self.content[range.end..];
        self.content = before + &limited + after;

        if !limited.is_empty() {
            self.marked_range = Some(range.start..range.start + limited.len());
        } else {
            self.marked_range = None;
        }
        self.selected_range = new_selected_range_utf16
            .as_ref()
            .map(|r| self.range_from_utf16(r))
            .map(|nr| {
                let s = (range.start + nr.start).min(self.content.len());
                let e = (range.start + nr.end).min(self.content.len());
                s..e
            })
            .unwrap_or_else(|| {
                let end = range.start + limited.len();
                end..end
            });

        self.reset_blink();
        cx.emit(TextInputEvent::Changed);
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        bounds: Bounds<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let last_layout = self.last_layout.as_ref()?;
        let range = self.range_from_utf16(&range_utf16);
        let disp_start = self.content_offset_to_display(range.start);
        let disp_end = self.content_offset_to_display(range.end);
        Some(Bounds::from_corners(
            point(
                bounds.left() - self.scroll_offset_x + last_layout.x_for_index(disp_start),
                bounds.top(),
            ),
            point(
                bounds.left() - self.scroll_offset_x + last_layout.x_for_index(disp_end),
                bounds.bottom(),
            ),
        ))
    }

    fn character_index_for_point(
        &mut self,
        pt: Point<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        let bounds = self.last_bounds?;
        let last_layout = self.last_layout.as_ref()?;
        let display_x = pt.x - bounds.left() + self.scroll_offset_x;
        let display_idx = last_layout.index_for_x(display_x)?;
        let content_idx = self.display_offset_to_content(display_idx);
        Some(self.offset_to_utf16(content_idx))
    }
}

struct TextElement {
    input: Entity<TextInput>,
}

struct PrepaintState {
    line: Option<ShapedLine>,
    cursor: Option<PaintQuad>,
    selection: Option<PaintQuad>,
    scroll_offset_x: Pixels,
}

impl IntoElement for TextElement {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

impl Element for TextElement {
    type RequestLayoutState = ();
    type PrepaintState = PrepaintState;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let mut style = Style::default();
        style.size.width = gpui::relative(1.0).into();
        style.size.height = window.line_height().into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let palette = active_palette();
        let input = self.input.read(cx);
        let is_empty = input.content.is_empty();
        let selected_range = input.selected_range.clone();
        let cursor = input.cursor_offset();
        let marked_range = input.marked_range.clone();
        let caret_visible = input.caret_visible();
        let style = window.text_style();

        let (display_text, text_color): (SharedString, Hsla) = if is_empty {
            (input.placeholder.clone(), rgb(palette.text_muted).into())
        } else {
            (input.display_text(), style.color)
        };

        let run = TextRun {
            len: display_text.len(),
            font: style.font(),
            color: text_color,
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let runs = if !is_empty {
            if let Some(mr) = marked_range.as_ref() {
                let disp_start = input.content_offset_to_display(mr.start);
                let disp_end = input.content_offset_to_display(mr.end);
                vec![
                    TextRun {
                        len: disp_start,
                        ..run.clone()
                    },
                    TextRun {
                        len: disp_end.saturating_sub(disp_start),
                        underline: Some(UnderlineStyle {
                            color: Some(run.color),
                            thickness: px(1.0),
                            wavy: false,
                        }),
                        ..run.clone()
                    },
                    TextRun {
                        len: display_text.len().saturating_sub(disp_end),
                        ..run
                    },
                ]
                .into_iter()
                .filter(|r| r.len > 0)
                .collect()
            } else {
                vec![run]
            }
        } else {
            vec![run]
        };

        let font_size = style.font_size.to_pixels(window.rem_size());
        let line = window
            .text_system()
            .shape_line(display_text, font_size, &runs, None);

        let disp_cursor = if is_empty {
            0
        } else {
            input.content_offset_to_display(cursor)
        };
        let cursor_x = line.x_for_index(disp_cursor);

        // Horizontal scroll so the cursor stays visible inside the box.
        let mut scroll_offset_x = input.scroll_offset_x;
        let visible_width = bounds.size.width;
        let caret_margin = px(2.0);
        if cursor_x - scroll_offset_x > visible_width - caret_margin {
            scroll_offset_x = (cursor_x - visible_width + caret_margin).max(px(0.0));
        } else if cursor_x < scroll_offset_x {
            scroll_offset_x = cursor_x.max(px(0.0));
        }
        if is_empty || line.width <= visible_width {
            scroll_offset_x = px(0.0);
        }

        let (selection, cursor_quad) = if selected_range.is_empty() {
            let quad = if caret_visible {
                Some(fill(
                    Bounds::new(
                        point(bounds.left() + cursor_x - scroll_offset_x, bounds.top()),
                        size(px(1.5), bounds.bottom() - bounds.top()),
                    ),
                    rgb(palette.brand),
                ))
            } else {
                None
            };
            (None, quad)
        } else {
            let disp_start = input.content_offset_to_display(selected_range.start);
            let disp_end = input.content_offset_to_display(selected_range.end);
            (
                Some(fill(
                    Bounds::from_corners(
                        point(
                            bounds.left() + line.x_for_index(disp_start) - scroll_offset_x,
                            bounds.top(),
                        ),
                        point(
                            bounds.left() + line.x_for_index(disp_end) - scroll_offset_x,
                            bounds.bottom(),
                        ),
                    ),
                    rgba(0x5865f273),
                )),
                None,
            )
        };

        PrepaintState {
            line: Some(line),
            cursor: cursor_quad,
            selection,
            scroll_offset_x,
        }
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let focus_handle = self.input.read(cx).focus_handle.clone();
        window.handle_input(
            &focus_handle,
            ElementInputHandler::new(bounds, self.input.clone()),
            cx,
        );

        let scroll_offset_x = prepaint.scroll_offset_x;
        let line = prepaint.line.take().unwrap();
        let line_origin = point(bounds.origin.x - scroll_offset_x, bounds.origin.y);

        window.with_content_mask(Some(gpui::ContentMask { bounds }), |window| {
            if let Some(selection) = prepaint.selection.take() {
                window.paint_quad(selection);
            }
            let _ = line.paint(line_origin, window.line_height(), window, cx);
            if focus_handle.is_focused(window) {
                if let Some(cursor) = prepaint.cursor.take() {
                    window.paint_quad(cursor);
                }
            }
        });

        self.input.update(cx, |input, _cx| {
            input.last_layout = Some(line);
            input.last_bounds = Some(bounds);
            input.scroll_offset_x = scroll_offset_x;
        });
    }
}

impl Render for TextInput {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = active_palette();
        let focused = self.focus_handle.is_focused(window);
        if focused {
            self.ensure_blink_task(window, cx);
        } else {
            self._blink_task = None;
        }

        div()
            .w_full()
            .h(px(self.height))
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
            .text_color(rgb(palette.text_primary))
            .overflow_hidden()
            .cursor(CursorStyle::IBeam)
            .key_context(KEY_CONTEXT)
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(Self::backspace))
            .on_action(cx.listener(Self::delete))
            .on_action(cx.listener(Self::delete_word_backward))
            .on_action(cx.listener(Self::left))
            .on_action(cx.listener(Self::right))
            .on_action(cx.listener(Self::select_left))
            .on_action(cx.listener(Self::select_right))
            .on_action(cx.listener(Self::select_all))
            .on_action(cx.listener(Self::home))
            .on_action(cx.listener(Self::end))
            .on_action(cx.listener(Self::select_home))
            .on_action(cx.listener(Self::select_end))
            .on_action(cx.listener(Self::paste))
            .on_action(cx.listener(Self::cut))
            .on_action(cx.listener(Self::copy))
            .on_action(cx.listener(Self::submit))
            .on_action(cx.listener(Self::cancel))
            .on_action(cx.listener(Self::focus_next))
            .on_action(cx.listener(Self::focus_prev))
            .on_key_down(cx.listener(Self::on_key_down))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_move(cx.listener(Self::on_mouse_move))
            .child(TextElement { input: cx.entity() })
    }
}

fn sanitize_single_line(s: &str) -> String {
    s.chars()
        .filter(|ch| *ch != '\r' && *ch != '\n' && !ch.is_control())
        .collect()
}

fn truncate_chars(s: &str, max_chars: usize) -> &str {
    match s.char_indices().nth(max_chars) {
        Some((idx, _)) => &s[..idx],
        None => s,
    }
}

fn is_word_char(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_'
}
