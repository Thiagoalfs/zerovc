use std::collections::HashMap;

use gpui::{
    div, px, rgb, rgba, Context, Div, FontWeight, InteractiveElement, ParentElement,
    ScrollHandle, StatefulInteractiveElement, Styled, Window,
};
use zerovc_core::types::Message;

use crate::theme::{
    active_palette, avatar_circle, pill_badge, resolve_media_url, svg_icon, svg_icon_button,
    ThemePalette,
};
use crate::views::chat::time::format_relative_timestamp;

pub const SEARCH_PAGE_SIZE: usize = 25;
const SNIPPET_MAX_CHARS: usize = 220;

const SORT_OPTIONS: [(u8, &str); 3] = [
    (0, "Recentes"),
    (1, "Antigas"),
    (2, "Relevantes"),
];

pub struct SearchPanelProps<'a> {
    pub raw_query: &'a str,
    pub free_text: &'a str,
    pub page_messages: &'a [Message],
    pub total_results: usize,
    pub active_filter_count: usize,
    pub current_page: usize,
    pub total_pages: usize,
    pub sort_idx: u8, // 0 = Mais recentes, 1 = Mais antigas, 2 = Mais relevantes
    pub is_loading: bool,
    pub base_url: &'a str,
    pub channel_names: &'a HashMap<String, String>,
    pub scroll_handle: &'a ScrollHandle,
}

/// Truncates `content` to at most `max_chars` Unicode scalar values, appending `"..."` if cut.
fn truncate_snippet(content: &str, max_chars: usize) -> String {
    let trimmed = content.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let mut chars = trimmed.chars();
    let collected: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{}...", collected.trim_end())
    } else {
        collected
    }
}

/// Renders the right-hand search results sidebar panel.
pub fn render_search_results_panel<V: 'static>(
    props: SearchPanelProps<'_>,
    on_close: impl Fn(&mut V, &mut Window, &mut Context<V>) + 'static,
    on_select_sort: impl Fn(&mut V, u8, &mut Context<V>) + Clone + 'static,
    on_change_page: impl Fn(&mut V, usize, &mut Context<V>) + Clone + 'static,
    on_jump_to_message: impl Fn(&mut V, String, String, &mut Context<V>) + Clone + 'static,
    cx: &mut Context<V>,
) -> Div {
    let palette = active_palette();

    let count_label = if props.is_loading {
        "Buscando...".to_string()
    } else {
        format!("{} resultado(s)", props.total_results)
    };

    let mut title_group = div()
        .flex()
        .items_center()
        .gap(px(8.0))
        .min_w_0()
        .child(
            div()
                .text_sm()
                .font_weight(FontWeight::BOLD)
                .text_color(rgb(palette.text_primary))
                .truncate()
                .child(count_label),
        );

    if props.active_filter_count > 0 {
        title_group = title_group.child(pill_badge(
            format!("{} filtro(s)", props.active_filter_count),
            palette.brand,
            0xffffff,
        ));
    }

    let mut top_row = div()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(8.0))
        .child(title_group);

    top_row = top_row.child(
        svg_icon_button("search-panel-close", "icons/x.svg", false, false)
            .on_click(cx.listener(move |this, _, window, cx| on_close(this, window, cx))),
    );

    let sort_row = render_sort_pills(palette, props.sort_idx, on_select_sort, cx);

    let header = div()
        .px(px(12.0))
        .py(px(10.0))
        .bg(rgb(palette.bg_darkest))
        .border_b_1()
        .border_color(rgba(palette.border_subtle))
        .flex()
        .flex_col()
        .gap(px(8.0))
        .child(top_row)
        .child(sort_row);

    let mut body = div()
        .id("search-results-scroll")
        .track_scroll(props.scroll_handle)
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .p(px(10.0))
        .flex()
        .flex_col()
        .gap(px(8.0));

    if props.is_loading {
        body = body.child(
            div()
                .flex_1()
                .py(px(48.0))
                .flex()
                .items_center()
                .justify_center()
                .child(
                    div()
                        .text_xs()
                        .text_color(rgb(palette.text_muted))
                        .child("Buscando mensagens..."),
                ),
        );
    } else if props.page_messages.is_empty() {
        body = body.child(render_empty_state(palette, props.raw_query, props.free_text));
    } else {
        for (idx, msg) in props.page_messages.iter().enumerate() {
            body = body.child(render_result_card(
                idx,
                msg,
                palette,
                props.base_url,
                props.channel_names,
                on_jump_to_message.clone(),
                cx,
            ));
        }
    }

    let mut root = div()
        .size_full()
        .bg(rgb(palette.bg_darker))
        .border_l_1()
        .border_color(rgba(palette.border_subtle))
        .flex()
        .flex_col()
        .child(header)
        .child(body);

    if props.total_pages > 1 {
        root = root.child(render_pagination_footer(
            palette,
            props.current_page,
            props.total_pages,
            on_change_page,
            cx,
        ));
    }

    root
}

fn render_sort_pills<V: 'static>(
    palette: ThemePalette,
    active_sort: u8,
    on_select_sort: impl Fn(&mut V, u8, &mut Context<V>) + Clone + 'static,
    cx: &mut Context<V>,
) -> Div {
    let mut row = div().flex().items_center().gap(px(6.0));

    for (idx, label) in SORT_OPTIONS {
        let is_active = idx == active_sort;
        let on_select = on_select_sort.clone();
        let bg = if is_active {
            rgb(palette.brand)
        } else {
            rgb(palette.bg_elevated)
        };
        let text = if is_active {
            rgb(0xffffff)
        } else {
            rgb(palette.text_secondary)
        };
        let hover_bg = if is_active {
            rgb(palette.brand_hover)
        } else {
            rgb(palette.bg_hover)
        };
        let hover_text = if is_active {
            rgb(0xffffff)
        } else {
            rgb(palette.text_primary)
        };

        row = row.child(
            div()
                .id(("search-sort-pill", idx as usize))
                .px(px(10.0))
                .py(px(4.0))
                .rounded_full()
                .bg(bg)
                .text_color(text)
                .text_xs()
                .font_weight(FontWeight::SEMIBOLD)
                .cursor_pointer()
                .hover(move |s| s.bg(hover_bg).text_color(hover_text))
                .on_click(cx.listener(move |this, _, _, cx| on_select(this, idx, cx)))
                .child(label),
        );
    }

    row
}

fn render_empty_state(palette: ThemePalette, raw_query: &str, free_text: &str) -> Div {
    let _ = (raw_query, free_text);
    div()
        .flex_1()
        .py(px(48.0))
        .px(px(16.0))
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(10.0))
        .child(
            div()
                .w(px(44.0))
                .h(px(44.0))
                .rounded_full()
                .bg(rgb(palette.bg_elevated))
                .flex()
                .items_center()
                .justify_center()
                .child(svg_icon(
                    "icons/search.svg",
                    20.0,
                    rgb(palette.text_muted),
                )),
        )
        .child(
            div()
                .text_sm()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(palette.text_primary))
                .child("Nenhum resultado encontrado"),
        )
        .child(
            div()
                .text_xs()
                .text_color(rgb(palette.text_muted))
                .text_center()
                .child("Tente outros termos ou filtros como de:, tem:, fixado:sim"),
        )
}

fn render_result_card<V: 'static>(
    idx: usize,
    msg: &Message,
    palette: ThemePalette,
    base_url: &str,
    channel_names: &HashMap<String, String>,
    on_jump_to_message: impl Fn(&mut V, String, String, &mut Context<V>) + Clone + 'static,
    cx: &mut Context<V>,
) -> impl gpui::IntoElement {
    let channel_name = msg
        .channel_id
        .as_deref()
        .and_then(|cid| channel_names.get(cid))
        .map(String::as_str);

    let jump_channel_id = msg
        .channel_id
        .clone()
        .or_else(|| msg.dm_room_id.clone())
        .or_else(|| msg.group_id.clone())
        .unwrap_or_default();
    let jump_message_id = msg.id.clone();

    let author_name = msg
        .author
        .display_name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| {
            let uname = msg.author.username.trim();
            if uname.is_empty() {
                "Usuário"
            } else {
                uname
            }
        });

    let resolved_avatar = msg
        .author
        .avatar_url
        .as_deref()
        .map(|raw| resolve_media_url(base_url, raw))
        .filter(|s| !s.is_empty());

    let timestamp_label = format_relative_timestamp(&msg.created_at);
    let snippet = truncate_snippet(&msg.content, SNIPPET_MAX_CHARS);

    let mut top_row = div().flex().items_center().justify_between().gap(px(8.0));

    let channel_slot = if let Some(name) = channel_name {
        pill_badge(format!("#{name}"), palette.bg_elevated, palette.text_secondary)
    } else {
        div()
    };

    let jump_btn = div()
        .id(("search-jump-btn", idx))
        .px(px(8.0))
        .py(px(3.0))
        .rounded(px(6.0))
        .bg(rgb(palette.bg_elevated))
        .text_color(rgb(palette.text_primary))
        .text_xs()
        .font_weight(FontWeight::SEMIBOLD)
        .cursor_pointer()
        .hover(move |s| s.bg(rgb(palette.brand)).text_color(rgb(0xffffff)))
        .on_click(cx.listener(move |this, _, _, cx| {
            on_jump_to_message(this, jump_channel_id.clone(), jump_message_id.clone(), cx);
        }))
        .child("Ir");

    top_row = top_row.child(channel_slot).child(jump_btn);

    let author_row = div()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(8.0))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .min_w_0()
                .child(avatar_circle(
                    author_name,
                    resolved_avatar.as_deref(),
                    24.0,
                    false,
                    None,
                ))
                .child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::BOLD)
                        .text_color(rgb(palette.text_primary))
                        .truncate()
                        .child(author_name.to_string()),
                ),
        )
        .child(
            div()
                .text_xs()
                .text_color(rgb(palette.text_muted))
                .flex_shrink_0()
                .child(timestamp_label),
        );

    let mut card = div()
        .id(("search-result-card", idx))
        .bg(rgb(palette.bg_dark))
        .hover(move |s| s.bg(rgb(palette.bg_hover)))
        .rounded(px(8.0))
        .border_1()
        .border_color(rgba(palette.border_subtle))
        .p(px(10.0))
        .flex()
        .flex_col()
        .gap(px(6.0))
        .child(top_row)
        .child(author_row);

    if !snippet.is_empty() {
        card = card.child(
            div()
                .w_full()
                .text_xs()
                .text_color(rgb(palette.text_secondary))
                .child(snippet),
        );
    }

    if msg.is_pinned || !msg.attachments.is_empty() {
        let mut meta_row = div().flex().items_center().flex_wrap().gap(px(6.0)).pt(px(2.0));

        if msg.is_pinned {
            meta_row = meta_row.child(
                div()
                    .px(px(6.0))
                    .py(px(2.0))
                    .rounded_full()
                    .bg(rgb(palette.bg_elevated))
                    .flex()
                    .items_center()
                    .gap(px(4.0))
                    .child(svg_icon("icons/pin.svg", 11.0, rgb(palette.text_muted)))
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(palette.text_muted))
                            .child("Fixada"),
                    ),
            );
        }

        if !msg.attachments.is_empty() {
            let count = msg.attachments.len();
            let label = if count == 1 {
                "1 anexo".to_string()
            } else {
                format!("{count} anexos")
            };
            meta_row = meta_row.child(
                div()
                    .px(px(6.0))
                    .py(px(2.0))
                    .rounded_full()
                    .bg(rgb(palette.bg_elevated))
                    .flex()
                    .items_center()
                    .gap(px(4.0))
                    .child(svg_icon(
                        "icons/paperclip.svg",
                        11.0,
                        rgb(palette.text_muted),
                    ))
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(palette.text_muted))
                            .child(label),
                    ),
            );
        }

        card = card.child(meta_row);
    }

    card
}

fn render_pagination_footer<V: 'static>(
    palette: ThemePalette,
    current_page: usize,
    total_pages: usize,
    on_change_page: impl Fn(&mut V, usize, &mut Context<V>) + Clone + 'static,
    cx: &mut Context<V>,
) -> Div {
    let can_prev = current_page > 1;
    let can_next = current_page < total_pages;

    let prev_btn = {
        let mut btn = div()
            .id("search-page-prev")
            .px(px(10.0))
            .py(px(4.0))
            .rounded(px(6.0))
            .bg(rgb(palette.bg_elevated))
            .text_xs()
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(if can_prev {
                rgb(palette.text_primary)
            } else {
                rgb(palette.text_muted)
            })
            .child("Anterior");

        if can_prev {
            let on_prev = on_change_page.clone();
            let target = current_page.saturating_sub(1).max(1);
            btn = btn
                .cursor_pointer()
                .hover(move |s| s.bg(rgb(palette.bg_hover)))
                .on_click(cx.listener(move |this, _, _, cx| on_prev(this, target, cx)));
        } else {
            btn = btn.opacity(0.45);
        }
        btn
    };

    let next_btn = {
        let mut btn = div()
            .id("search-page-next")
            .px(px(10.0))
            .py(px(4.0))
            .rounded(px(6.0))
            .bg(rgb(palette.bg_elevated))
            .text_xs()
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(if can_next {
                rgb(palette.text_primary)
            } else {
                rgb(palette.text_muted)
            })
            .child("Próxima");

        if can_next {
            let target = (current_page + 1).min(total_pages);
            btn = btn
                .cursor_pointer()
                .hover(move |s| s.bg(rgb(palette.bg_hover)))
                .on_click(cx.listener(move |this, _, _, cx| on_change_page(this, target, cx)));
        } else {
            btn = btn.opacity(0.45);
        }
        btn
    };

    div()
        .px(px(12.0))
        .py(px(8.0))
        .bg(rgb(palette.bg_darkest))
        .border_t_1()
        .border_color(rgba(palette.border_subtle))
        .flex()
        .items_center()
        .justify_between()
        .gap(px(8.0))
        .child(prev_btn)
        .child(
            div()
                .text_xs()
                .text_color(rgb(palette.text_secondary))
                .child(format!("Página {current_page} de {total_pages}")),
        )
        .child(next_btn)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn truncate_snippet_preserves_short_and_cuts_utf8_safely() {
        assert_eq!(truncate_snippet("  olá mundo  ", 220), "olá mundo");
        assert_eq!(truncate_snippet("", 220), "");
        assert_eq!(truncate_snippet("áéíóú", 3), "áéí...");
        assert_eq!(truncate_snippet("abc", 3), "abc");
    }
}
