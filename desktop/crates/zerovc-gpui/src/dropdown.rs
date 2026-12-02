use std::rc::Rc;

use gpui::prelude::FluentBuilder;
use gpui::{
    anchored, deferred, div, px, rgb, rgba, AnyElement, Corner, Div, FontWeight,
    InteractiveElement, IntoElement, MouseButton, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, Window, App,
};

use crate::theme::{svg_icon, ThemePalette};

/// Single selectable option inside a dropdown menu.
#[derive(Clone, Debug)]
pub struct DropdownOption {
    pub value: String,
    pub label: String,
}

impl DropdownOption {
    pub fn new(value: impl Into<String>, label: impl Into<String>) -> Self {
        Self {
            value: value.into(),
            label: label.into(),
        }
    }
}

/// Direction in which a floating dropdown menu opens relative to its anchor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DropdownPlacement {
    /// Opens below the anchor (aligned to the anchor's left edge).
    Below,
    /// Opens above the anchor (aligned to the anchor's left edge).
    Above,
}

/// Reusable floating dropdown/dropup menu rendered via `deferred` + `anchored`
/// so it floats cleanly above scroll containers and `overflow_hidden` ancestors.
pub struct DropdownMenu {
    id: SharedString,
    title: Option<SharedString>,
    options: Vec<DropdownOption>,
    selected_value: String,
    width: f32,
    max_list_height: f32,
    placement: DropdownPlacement,
    priority: usize,
    palette: ThemePalette,
    footer: Option<AnyElement>,
    on_select: Option<Rc<dyn Fn(String, &mut Window, &mut App)>>,
    on_close: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
}

#[allow(dead_code)]
impl DropdownMenu {
    pub fn new(
        id: impl Into<SharedString>,
        options: Vec<DropdownOption>,
        selected_value: impl Into<String>,
        palette: ThemePalette,
    ) -> Self {
        Self {
            id: id.into(),
            title: None,
            options,
            selected_value: selected_value.into(),
            width: 280.0,
            max_list_height: 220.0,
            placement: DropdownPlacement::Below,
            priority: 2,
            palette,
            footer: None,
            on_select: None,
            on_close: None,
        }
    }

    pub fn title(mut self, title: impl Into<SharedString>) -> Self {
        self.title = Some(title.into());
        self
    }

    pub fn width(mut self, width: f32) -> Self {
        self.width = width;
        self
    }

    pub fn max_list_height(mut self, max_h: f32) -> Self {
        self.max_list_height = max_h;
        self
    }

    pub fn placement(mut self, placement: DropdownPlacement) -> Self {
        self.placement = placement;
        self
    }

    pub fn priority(mut self, priority: usize) -> Self {
        self.priority = priority;
        self
    }

    pub fn footer(mut self, footer: impl IntoElement) -> Self {
        self.footer = Some(footer.into_any_element());
        self
    }

    pub fn on_select(
        mut self,
        handler: impl Fn(String, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_select = Some(Rc::new(handler));
        self
    }

    pub fn on_close(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_close = Some(Rc::new(handler));
        self
    }

    pub fn into_deferred(self) -> AnyElement {
        let palette = self.palette;
        let on_select = self.on_select;
        let on_close = self.on_close;
        let menu_id = self.id.clone();
        let list_id: SharedString = format!("{}-list", self.id).into();

        let mut panel = div()
            .id(menu_id)
            .w(px(self.width))
            .occlude()
            .p(px(6.0))
            .rounded(px(10.0))
            .bg(rgb(palette.bg_darkest))
            .border_1()
            .border_color(rgba(palette.border_subtle))
            .shadow_lg()
            .flex()
            .flex_col()
            .gap(px(4.0))
            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                cx.stop_propagation();
            });

        if let Some(close_cb) = on_close {
            panel = panel.on_mouse_down_out(move |_, window, cx| {
                close_cb(window, cx);
            });
        }

        if let Some(title) = self.title {
            panel = panel.child(
                div()
                    .px(px(8.0))
                    .py(px(3.0))
                    .text_color(rgb(palette.text_muted))
                    .text_size(px(10.0))
                    .font_weight(FontWeight::BOLD)
                    .child(title),
            );
        }

        let mut list = div()
            .id(list_id)
            .w_full()
            .max_h(px(self.max_list_height))
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap(px(2.0));

        for (idx, opt) in self.options.into_iter().enumerate() {
            let is_selected = opt.value == self.selected_value
                || (opt.value.is_empty() && self.selected_value == "default");
            let opt_id: SharedString = format!("{}-opt-{idx}", self.id).into();
            let opt_value = opt.value;
            let select_cb = on_select.clone();

            list = list.child(
                div()
                    .id(opt_id)
                    .w_full()
                    .px(px(8.0))
                    .py(px(6.0))
                    .rounded(px(6.0))
                    .bg(if is_selected {
                        rgb(palette.bg_active)
                    } else {
                        rgba(0x00000000)
                    })
                    .hover(move |s| s.bg(rgb(palette.bg_hover)))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .cursor_pointer()
                    .on_click(move |_, window, cx| {
                        if let Some(ref cb) = select_cb {
                            cb(opt_value.clone(), window, cx);
                        }
                    })
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .text_ellipsis()
                            .whitespace_nowrap()
                            .text_color(rgb(palette.text_primary))
                            .text_xs()
                            .font_weight(if is_selected {
                                FontWeight::SEMIBOLD
                            } else {
                                FontWeight::NORMAL
                            })
                            .child(opt.label),
                    )
                    .when(is_selected, |el| {
                        el.child(
                            div()
                                .flex_shrink_0()
                                .child(svg_icon("icons/check.svg", 13.0, rgb(palette.brand))),
                        )
                    }),
            );
        }

        panel = panel.child(list);

        if let Some(footer) = self.footer {
            panel = panel.child(footer);
        }

        let (corner, wrapper) = match self.placement {
            DropdownPlacement::Below => (Corner::TopLeft, div().pt(px(4.0)).child(panel)),
            DropdownPlacement::Above => (Corner::BottomLeft, div().pb(px(6.0)).child(panel)),
        };

        deferred(
            anchored()
                .anchor(corner)
                .snap_to_window_with_margin(px(8.0))
                .child(wrapper),
        )
        .with_priority(self.priority)
        .into_any_element()
    }
}

/// Complete select-style dropdown (trigger button + floating `DropdownMenu`).
///
/// The parent view owns the open/closed boolean so opening one dropdown can
/// close any other.
pub struct SelectDropdown {
    id: SharedString,
    options: Vec<DropdownOption>,
    selected_value: String,
    placeholder: SharedString,
    is_open: bool,
    menu_width: f32,
    placement: DropdownPlacement,
    priority: usize,
    palette: ThemePalette,
    on_open: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
    on_close: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
    on_select: Option<Rc<dyn Fn(String, &mut Window, &mut App)>>,
}

impl SelectDropdown {
    pub fn new(
        id: impl Into<SharedString>,
        options: Vec<DropdownOption>,
        selected_value: impl Into<String>,
        is_open: bool,
        palette: ThemePalette,
    ) -> Self {
        Self {
            id: id.into(),
            options,
            selected_value: selected_value.into(),
            placeholder: "Selecionar...".into(),
            is_open,
            menu_width: 360.0,
            placement: DropdownPlacement::Below,
            priority: 2,
            palette,
            on_open: None,
            on_close: None,
            on_select: None,
        }
    }

    pub fn placeholder(mut self, placeholder: impl Into<SharedString>) -> Self {
        self.placeholder = placeholder.into();
        self
    }

    pub fn menu_width(mut self, width: f32) -> Self {
        self.menu_width = width;
        self
    }

    pub fn placement(mut self, placement: DropdownPlacement) -> Self {
        self.placement = placement;
        self
    }

    pub fn priority(mut self, priority: usize) -> Self {
        self.priority = priority;
        self
    }

    pub fn on_open(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_open = Some(Rc::new(handler));
        self
    }

    pub fn on_close(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_close = Some(Rc::new(handler));
        self
    }

    pub fn on_select(
        mut self,
        handler: impl Fn(String, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_select = Some(Rc::new(handler));
        self
    }

    pub fn render(self) -> Div {
        let palette = self.palette;
        let is_open = self.is_open;
        let selected_label = self
            .options
            .iter()
            .find(|o| {
                o.value == self.selected_value
                    || (o.value.is_empty() && self.selected_value == "default")
            })
            .map(|o| o.label.clone())
            .unwrap_or_else(|| self.placeholder.to_string());

        let trigger_id: SharedString = format!("{}-trigger", self.id).into();
        let on_open = self.on_open;

        // When already open, clicking the trigger lets the menu's `on_mouse_down_out`
        // close it without immediately re-opening on mouse-up.
        let trigger = div()
            .id(trigger_id)
            .w_full()
            .px(px(12.0))
            .py(px(9.0))
            .rounded(px(8.0))
            .bg(rgb(palette.bg_darker))
            .border_1()
            .border_color(if is_open {
                rgb(palette.brand)
            } else {
                rgba(palette.border_subtle)
            })
            .hover(move |s| s.bg(rgb(palette.bg_hover)))
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.0))
            .cursor_pointer()
            .when(!is_open, |el| {
                el.on_click(move |_, window, cx| {
                    if let Some(ref cb) = on_open {
                        cb(window, cx);
                    }
                })
            })
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .text_ellipsis()
                    .whitespace_nowrap()
                    .text_color(rgb(palette.text_primary))
                    .text_xs()
                    .child(selected_label),
            )
            .child(
                div().flex_shrink_0().child(svg_icon(
                    if is_open {
                        "icons/chevron-up.svg"
                    } else {
                        "icons/chevron-down.svg"
                    },
                    14.0,
                    rgb(palette.text_muted),
                )),
            );

        let mut container = div().w_full().flex().flex_col();

        let menu_anchor = if is_open {
            let menu_id: SharedString = format!("{}-menu", self.id).into();
            let mut menu = DropdownMenu::new(menu_id, self.options, self.selected_value, palette)
                .width(self.menu_width)
                .placement(self.placement)
                .priority(self.priority);
            if let Some(cb) = self.on_select {
                menu = menu.on_select(move |val, window, cx| cb(val, window, cx));
            }
            if let Some(cb) = self.on_close {
                menu = menu.on_close(move |window, cx| cb(window, cx));
            }
            Some(
                div()
                    .relative()
                    .w_full()
                    .h(px(0.0))
                    .child(menu.into_deferred()),
            )
        } else {
            None
        };

        match self.placement {
            DropdownPlacement::Above => {
                if let Some(anchor) = menu_anchor {
                    container = container.child(anchor);
                }
                container = container.child(trigger);
            }
            DropdownPlacement::Below => {
                container = container.child(trigger);
                if let Some(anchor) = menu_anchor {
                    container = container.child(anchor);
                }
            }
        }

        container
    }
}
