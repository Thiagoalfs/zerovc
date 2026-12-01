use std::collections::HashSet;
use std::sync::Arc;

use gpui::prelude::FluentBuilder;
use gpui::{
    div, img, px, rgb, rgba, Context, ElementId, Entity, EventEmitter, FocusHandle, Focusable,
    FontWeight, InteractiveElement, IntoElement, KeyDownEvent, ObjectFit, ParentElement, Render,
    SharedString, StatefulInteractiveElement, Styled, StyledImage, Window,
};
use zerovc_core::types::{FavoriteGif, GifItem};

use crate::bridge::AppBridge;
use crate::theme::{
    handle_text_input_key, BG_ACTIVE, BG_DARK, BG_DARKER, BG_DARKEST, BG_ELEVATED, BG_HOVER,
    BORDER_SUBTLE, BRAND, BRAND_HOVER, DND_RED, IDLE_YELLOW, TEXT_MUTED, TEXT_PRIMARY,
    TEXT_SECONDARY,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PickerTab {
    Emojis,
    Gifs,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum GifFilterMode {
    Trending,
    Favorites,
    Search,
}

#[derive(Debug, Clone)]
pub enum PickerEvent {
    SelectEmoji(String),
    SelectGif(String),
    Close,
}

struct EmojiEntry {
    glyph: &'static str,
    keywords: &'static str,
}

struct EmojiGroup {
    title: &'static str,
    items: &'static [EmojiEntry],
}

const EMOJI_GROUPS: &[EmojiGroup] = &[
    EmojiGroup {
        title: "Frequentes",
        items: &[
            EmojiEntry { glyph: "😀", keywords: "feliz sorriso grin happy" },
            EmojiEntry { glyph: "😂", keywords: "risada chorando rir lol" },
            EmojiEntry { glyph: "🤣", keywords: "rofl gargalhada rindo" },
            EmojiEntry { glyph: "😍", keywords: "amor apaixonado coracao heart" },
            EmojiEntry { glyph: "🔥", keywords: "fogo fire lit top" },
            EmojiEntry { glyph: "👍", keywords: "joinha curtir ok like thumbs" },
            EmojiEntry { glyph: "❤️", keywords: "coracao amor heart red" },
            EmojiEntry { glyph: "🎉", keywords: "festa comemoracao party" },
            EmojiEntry { glyph: "😎", keywords: "oculos legal cool" },
            EmojiEntry { glyph: "🚀", keywords: "foguete rocket lancar" },
            EmojiEntry { glyph: "👀", keywords: "olhos olhando eyes" },
            EmojiEntry { glyph: "✨", keywords: "brilho estrelas sparkles" },
            EmojiEntry { glyph: "💀", keywords: "caveira skull morreu" },
            EmojiEntry { glyph: "💯", keywords: "cem 100 perfeito" },
            EmojiEntry { glyph: "🤔", keywords: "pensando duvida thinking" },
            EmojiEntry { glyph: "😭", keywords: "chorando triste cry" },
        ],
    },
    EmojiGroup {
        title: "Rostos & Emoções",
        items: &[
            EmojiEntry { glyph: "😊", keywords: "sorriso timido smile" },
            EmojiEntry { glyph: "🥳", keywords: "festa aniversario party" },
            EmojiEntry { glyph: "🥺", keywords: "pidindo fofo puppy" },
            EmojiEntry { glyph: "🤯", keywords: "mente explodindo mindblown" },
            EmojiEntry { glyph: "😴", keywords: "sono dormindo sleep" },
            EmojiEntry { glyph: "😤", keywords: "bravo raiva hmph" },
            EmojiEntry { glyph: "😡", keywords: "raiva bravo angry" },
            EmojiEntry { glyph: "🥶", keywords: "frio gelado cold" },
            EmojiEntry { glyph: "🥵", keywords: "calor quente hot" },
            EmojiEntry { glyph: "🤡", keywords: "palhaco clown" },
            EmojiEntry { glyph: "👻", keywords: "fantasma ghost" },
            EmojiEntry { glyph: "😈", keywords: "diabo travesso devil" },
            EmojiEntry { glyph: "🤓", keywords: "nerd oculos geek" },
            EmojiEntry { glyph: "🫠", keywords: "derretendo melting" },
            EmojiEntry { glyph: "🫡", keywords: "continencia salute" },
            EmojiEntry { glyph: "🤫", keywords: "silencio shh" },
        ],
    },
    EmojiGroup {
        title: "Gestos & Pessoas",
        items: &[
            EmojiEntry { glyph: "👋", keywords: "oi tchau aceno wave" },
            EmojiEntry { glyph: "🙌", keywords: "maos comemorar aleluia" },
            EmojiEntry { glyph: "👏", keywords: "palmas aplauso clap" },
            EmojiEntry { glyph: "🤝", keywords: "acordo aperto maos handshake" },
            EmojiEntry { glyph: "🙏", keywords: "por favor obrigado pray" },
            EmojiEntry { glyph: "💪", keywords: "forca musculo strong" },
            EmojiEntry { glyph: "✌️", keywords: "paz vitoria peace" },
            EmojiEntry { glyph: "🤞", keywords: "dedos cruzados sorte" },
            EmojiEntry { glyph: "🫶", keywords: "coracao maos love" },
            EmojiEntry { glyph: "👎", keywords: "nao dislike thumbs down" },
            EmojiEntry { glyph: "☝️", keywords: "dedo cima um" },
            EmojiEntry { glyph: "🤙", keywords: "hang loose call" },
        ],
    },
    EmojiGroup {
        title: "Símbolos & Cores",
        items: &[
            EmojiEntry { glyph: "💜", keywords: "coracao roxo purple" },
            EmojiEntry { glyph: "💙", keywords: "coracao azul blue" },
            EmojiEntry { glyph: "💚", keywords: "coracao verde green" },
            EmojiEntry { glyph: "💛", keywords: "coracao amarelo yellow" },
            EmojiEntry { glyph: "🖤", keywords: "coracao preto black" },
            EmojiEntry { glyph: "⚡", keywords: "raio energia zap" },
            EmojiEntry { glyph: "🌟", keywords: "estrela star" },
            EmojiEntry { glyph: "🌈", keywords: "arco iris rainbow" },
            EmojiEntry { glyph: "💎", keywords: "diamante gem" },
            EmojiEntry { glyph: "👑", keywords: "coroa rei crown" },
            EmojiEntry { glyph: "✅", keywords: "certo check sim" },
            EmojiEntry { glyph: "❌", keywords: "erro x nao" },
        ],
    },
    EmojiGroup {
        title: "Jogos, Comida & Diversos",
        items: &[
            EmojiEntry { glyph: "🎮", keywords: "jogo controle gaming" },
            EmojiEntry { glyph: "🎧", keywords: "fone musica audio" },
            EmojiEntry { glyph: "🎤", keywords: "microfone voz mic" },
            EmojiEntry { glyph: "🏆", keywords: "trofeu vitoria win" },
            EmojiEntry { glyph: "🍕", keywords: "pizza comida" },
            EmojiEntry { glyph: "🍔", keywords: "hamburguer lanche" },
            EmojiEntry { glyph: "🍿", keywords: "pipoca filme" },
            EmojiEntry { glyph: "☕", keywords: "cafe coffee" },
            EmojiEntry { glyph: "🍻", keywords: "cerveja brinde beer" },
            EmojiEntry { glyph: "💻", keywords: "computador pc code" },
            EmojiEntry { glyph: "📱", keywords: "celular phone" },
            EmojiEntry { glyph: "🎵", keywords: "musica nota som" },
        ],
    },
];

pub struct EmojiGifPickerView {
    bridge: Entity<AppBridge>,
    tab: PickerTab,
    gif_mode: GifFilterMode,
    search_query: String,
    focus_handle: FocusHandle,
    trending_gifs: Vec<GifItem>,
    search_results: Vec<GifItem>,
    favorite_gifs: Vec<FavoriteGif>,
    is_loading_gifs: bool,
    gif_error: Option<String>,
    gifs_loaded_once: bool,
}

impl EventEmitter<PickerEvent> for EmojiGifPickerView {}

impl Focusable for EmojiGifPickerView {
    fn focus_handle(&self, _cx: &gpui::App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl EmojiGifPickerView {
    pub fn new(bridge: Entity<AppBridge>, cx: &mut Context<Self>) -> Self {
        Self {
            bridge,
            tab: PickerTab::Emojis,
            gif_mode: GifFilterMode::Trending,
            search_query: String::new(),
            focus_handle: cx.focus_handle(),
            trending_gifs: Vec::new(),
            search_results: Vec::new(),
            favorite_gifs: Vec::new(),
            is_loading_gifs: false,
            gif_error: None,
            gifs_loaded_once: false,
        }
    }

    pub fn tab(&self) -> PickerTab {
        self.tab
    }

    pub fn set_tab(&mut self, tab: PickerTab, cx: &mut Context<Self>) {
        self.tab = tab;
        if tab == PickerTab::Gifs && !self.gifs_loaded_once {
            self.load_initial_gifs(cx);
        }
        cx.notify();
    }

    pub fn focus_search(&self, window: &mut Window) {
        window.focus(&self.focus_handle);
    }

    fn load_initial_gifs(&mut self, cx: &mut Context<Self>) {
        if self.is_loading_gifs {
            return;
        }
        self.gifs_loaded_once = true;
        self.is_loading_gifs = true;
        self.gif_error = None;
        cx.notify();

        let (core, rt) = {
            let b = self.bridge.read(cx);
            (Arc::clone(&b.core), b.rt.clone())
        };

        let task = rt.spawn(async move {
            let (trending_res, favs_res) = tokio::join!(
                core.api().trending_gifs(24, 1),
                core.api().get_favorite_gifs(),
            );
            (trending_res.map_err(|e| e.to_string()), favs_res.unwrap_or_default())
        });

        cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |view, cx| {
                view.is_loading_gifs = false;
                match res {
                    Ok((Ok(trending), favs)) => {
                        view.trending_gifs = trending;
                        view.favorite_gifs = favs;
                        view.gif_error = None;
                    }
                    Ok((Err(err), favs)) => {
                        view.favorite_gifs = favs;
                        view.gif_error = Some(err);
                    }
                    Err(err) => {
                        view.gif_error = Some(err.to_string());
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn submit_gif_search(&mut self, cx: &mut Context<Self>) {
        let query = self.search_query.trim().to_string();
        if query.is_empty() {
            self.gif_mode = GifFilterMode::Trending;
            if self.trending_gifs.is_empty() {
                self.load_initial_gifs(cx);
            } else {
                cx.notify();
            }
            return;
        }

        self.gif_mode = GifFilterMode::Search;
        self.is_loading_gifs = true;
        self.gif_error = None;
        cx.notify();

        let (core, rt) = {
            let b = self.bridge.read(cx);
            (Arc::clone(&b.core), b.rt.clone())
        };

        let task = rt.spawn(async move {
            core.api()
                .search_gifs(&query, 24, 1)
                .await
                .map_err(|e| e.to_string())
        });

        cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |view, cx| {
                view.is_loading_gifs = false;
                match res {
                    Ok(Ok(items)) => {
                        view.search_results = items;
                        view.gif_error = None;
                    }
                    Ok(Err(err)) => {
                        view.gif_error = Some(err);
                    }
                    Err(err) => {
                        view.gif_error = Some(err.to_string());
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn toggle_favorite_gif(&mut self, gif: GifItem, cx: &mut Context<Self>) {
        let is_fav = self.favorite_gifs.iter().any(|f| f.gif_url == gif.url);
        let (core, rt) = {
            let b = self.bridge.read(cx);
            (Arc::clone(&b.core), b.rt.clone())
        };

        let task = rt.spawn(async move {
            if is_fav {
                core.api()
                    .remove_favorite_gif(&gif.url)
                    .await
                    .map_err(|e| e.to_string())?;
            } else {
                let preview = if gif.preview.is_empty() {
                    None
                } else {
                    Some(gif.preview.as_str())
                };
                let title = if gif.title.is_empty() {
                    None
                } else {
                    Some(gif.title.as_str())
                };
                core.api()
                    .add_favorite_gif(&gif.url, preview, title)
                    .await
                    .map_err(|e| e.to_string())?;
            }
            core.api()
                .get_favorite_gifs()
                .await
                .map_err(|e| e.to_string())
        });

        cx.spawn(async move |this, cx| {
            if let Ok(Ok(favs)) = task.await {
                let _ = this.update(cx, |view, cx| {
                    view.favorite_gifs = favs;
                    cx.notify();
                });
            }
        })
        .detach();
    }
}

impl Render for EmojiGifPickerView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let is_focused = self.focus_handle.is_focused(window);
        let search_lower = self.search_query.trim().to_lowercase();
        let fav_urls: HashSet<String> = self
            .favorite_gifs
            .iter()
            .map(|f| f.gif_url.clone())
            .collect();

        let displayed_gifs: Vec<GifItem> = match self.gif_mode {
            GifFilterMode::Trending => self.trending_gifs.clone(),
            GifFilterMode::Search => self.search_results.clone(),
            GifFilterMode::Favorites => self
                .favorite_gifs
                .iter()
                .map(|f| GifItem {
                    id: f.id.clone(),
                    title: f.title.clone().unwrap_or_else(|| "GIF".to_string()),
                    url: f.gif_url.clone(),
                    preview: f
                        .preview_url
                        .clone()
                        .unwrap_or_else(|| f.gif_url.clone()),
                })
                .collect(),
        };

        div()
            .w(px(380.0))
            .h(px(410.0))
            .rounded(px(10.0))
            .bg(rgb(BG_DARK))
            .border_1()
            .border_color(rgba(BORDER_SUBTLE))
            .shadow_lg()
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(
                // Top Tabs + Close button
                div()
                    .px(px(10.0))
                    .py(px(8.0))
                    .bg(rgb(BG_DARKER))
                    .border_b_1()
                    .border_color(rgba(BORDER_SUBTLE))
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .child(tab_button(
                                "picker-tab-emojis",
                                "😀 Emojis",
                                self.tab == PickerTab::Emojis,
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.set_tab(PickerTab::Emojis, cx);
                            })))
                            .child(tab_button(
                                "picker-tab-gifs",
                                "GIFs",
                                self.tab == PickerTab::Gifs,
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.set_tab(PickerTab::Gifs, cx);
                            }))),
                    )
                    .child(
                        div()
                            .id("picker-close")
                            .w(px(26.0))
                            .h(px(26.0))
                            .rounded(px(6.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_xs()
                            .text_color(rgb(TEXT_MUTED))
                            .hover(|s| s.bg(rgb(BG_HOVER)).text_color(rgb(TEXT_PRIMARY)))
                            .cursor_pointer()
                            .on_click(cx.listener(|_, _, _, cx| {
                                cx.emit(PickerEvent::Close);
                            }))
                            .child("✕"),
                    ),
            )
            .child(
                // Search Bar
                div()
                    .px(px(10.0))
                    .py(px(8.0))
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .child(
                        div()
                            .id("picker-search-input")
                            .track_focus(&self.focus_handle)
                            .flex_1()
                            .h(px(32.0))
                            .px(px(10.0))
                            .rounded(px(6.0))
                            .bg(rgb(BG_DARKEST))
                            .border_1()
                            .border_color(if is_focused {
                                rgb(BRAND)
                            } else {
                                rgba(BORDER_SUBTLE)
                            })
                            .flex()
                            .items_center()
                            .text_xs()
                            .text_color(if self.search_query.is_empty() {
                                rgb(TEXT_MUTED)
                            } else {
                                rgb(TEXT_PRIMARY)
                            })
                            .cursor_text()
                            .on_click(cx.listener(|this, _, window, _| {
                                this.focus_search(window);
                            }))
                            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, _, cx| {
                                if ev.keystroke.key == "escape" {
                                    cx.emit(PickerEvent::Close);
                                    return;
                                }
                                let enter = handle_text_input_key(&mut this.search_query, ev);
                                if this.tab == PickerTab::Gifs && enter {
                                    this.submit_gif_search(cx);
                                } else {
                                    cx.notify();
                                }
                            }))
                            .child(if self.search_query.is_empty() {
                                if self.tab == PickerTab::Emojis {
                                    "Buscar emoji...".to_string()
                                } else {
                                    "Buscar GIFs no Klipy (Enter)...".to_string()
                                }
                            } else {
                                self.search_query.clone()
                            }),
                    )
                    .when(self.tab == PickerTab::Gifs, |el| {
                        el.child(
                            div()
                                .id("picker-gif-search-btn")
                                .px(px(10.0))
                                .h(px(32.0))
                                .rounded(px(6.0))
                                .bg(rgb(BRAND))
                                .hover(|s| s.bg(rgb(BRAND_HOVER)))
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(TEXT_PRIMARY))
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.submit_gif_search(cx);
                                }))
                                .child("Buscar"),
                        )
                    }),
            )
            .when(self.tab == PickerTab::Emojis, |el| {
                el.child(
                    div()
                        .id("picker-emoji-scroll")
                        .flex_1()
                        .overflow_y_scroll()
                        .px(px(10.0))
                        .pb(px(10.0))
                        .flex()
                        .flex_col()
                        .gap(px(10.0))
                        .children(EMOJI_GROUPS.iter().filter_map(|group| {
                            let matched: Vec<&EmojiEntry> = group
                                .items
                                .iter()
                                .filter(|entry| {
                                    search_lower.is_empty()
                                        || entry.keywords.contains(&search_lower)
                                        || entry.glyph.contains(&search_lower)
                                })
                                .collect();
                            if matched.is_empty() {
                                return None;
                            }
                            Some(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(4.0))
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(rgb(TEXT_MUTED))
                                            .child(group.title),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .flex_wrap()
                                            .gap(px(4.0))
                                            .children(matched.into_iter().enumerate().map(
                                                |(idx, entry)| {
                                                    let glyph = entry.glyph;
                                                    let eid: ElementId = SharedString::from(
                                                        format!("emoji-{}-{idx}", group.title),
                                                    )
                                                    .into();
                                                    div()
                                                        .id(eid)
                                                        .w(px(34.0))
                                                        .h(px(34.0))
                                                        .rounded(px(6.0))
                                                        .hover(|s| s.bg(rgb(BG_HOVER)))
                                                        .flex()
                                                        .items_center()
                                                        .justify_center()
                                                        .text_lg()
                                                        .cursor_pointer()
                                                        .on_click(cx.listener(move |_, _, _, cx| {
                                                            cx.emit(PickerEvent::SelectEmoji(
                                                                glyph.to_string(),
                                                            ));
                                                        }))
                                                        .child(glyph)
                                                },
                                            )),
                                    ),
                            )
                        })),
                )
            })
            .when(self.tab == PickerTab::Gifs, |el| {
                el.child(
                    div()
                        .px(px(10.0))
                        .pb(px(6.0))
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .child(
                            gif_mode_pill(
                                "gif-mode-trending",
                                "🔥 Em Alta",
                                self.gif_mode == GifFilterMode::Trending,
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.gif_mode = GifFilterMode::Trending;
                                if this.trending_gifs.is_empty() {
                                    this.load_initial_gifs(cx);
                                } else {
                                    cx.notify();
                                }
                            })),
                        )
                        .child(
                            gif_mode_pill(
                                "gif-mode-favs",
                                format!("★ Favoritos ({})", self.favorite_gifs.len()),
                                self.gif_mode == GifFilterMode::Favorites,
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.gif_mode = GifFilterMode::Favorites;
                                cx.notify();
                            })),
                        ),
                )
                .child(
                    div()
                        .id("picker-gif-scroll")
                        .flex_1()
                        .overflow_y_scroll()
                        .px(px(10.0))
                        .pb(px(10.0))
                        .when(self.is_loading_gifs, |el| {
                            el.child(
                                div()
                                    .py(px(24.0))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_xs()
                                    .text_color(rgb(TEXT_MUTED))
                                    .child("Carregando GIFs..."),
                            )
                        })
                        .when_some(self.gif_error.clone(), |el, err| {
                            el.child(
                                div()
                                    .p(px(10.0))
                                    .rounded(px(6.0))
                                    .bg(rgba(0xda373c22))
                                    .text_xs()
                                    .text_color(rgb(DND_RED))
                                    .child(format!("Erro ao carregar GIFs: {err}")),
                            )
                        })
                        .when(!self.is_loading_gifs && displayed_gifs.is_empty(), |el| {
                            el.child(
                                div()
                                    .py(px(24.0))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_xs()
                                    .text_color(rgb(TEXT_MUTED))
                                    .child(match self.gif_mode {
                                        GifFilterMode::Favorites => {
                                            "Nenhum GIF favorito salvo ainda."
                                        }
                                        GifFilterMode::Search => {
                                            "Nenhum GIF encontrado para essa busca."
                                        }
                                        GifFilterMode::Trending => "Nenhum GIF disponível.",
                                    }),
                            )
                        })
                        .child(
                            div()
                                .flex()
                                .flex_wrap()
                                .gap(px(6.0))
                                .children(displayed_gifs.into_iter().enumerate().map(|(idx, gif)| {
                                    let is_fav = fav_urls.contains(&gif.url);
                                    let gif_url = gif.url.clone();
                                    let preview = if gif.preview.is_empty() {
                                        gif.url.clone()
                                    } else {
                                        gif.preview.clone()
                                    };
                                    let gif_for_fav = gif.clone();
                                    let card_id: ElementId =
                                        SharedString::from(format!("gif-card-{idx}")).into();
                                    let fav_id: ElementId =
                                        SharedString::from(format!("gif-fav-{idx}")).into();

                                    div()
                                        .id(card_id)
                                        .w(px(172.0))
                                        .h(px(104.0))
                                        .rounded(px(8.0))
                                        .overflow_hidden()
                                        .bg(rgb(BG_ELEVATED))
                                        .border_1()
                                        .border_color(rgba(BORDER_SUBTLE))
                                        .hover(|s| s.border_color(rgb(BRAND)))
                                        .relative()
                                        .cursor_pointer()
                                        .on_click(cx.listener(move |_, _, _, cx| {
                                            cx.emit(PickerEvent::SelectGif(gif_url.clone()));
                                        }))
                                        .child(
                                            img(preview)
                                                .size_full()
                                                .object_fit(ObjectFit::Cover),
                                        )
                                        .child(
                                            div()
                                                .id(fav_id)
                                                .absolute()
                                                .top(px(4.0))
                                                .right(px(4.0))
                                                .w(px(24.0))
                                                .h(px(24.0))
                                                .rounded(px(5.0))
                                                .bg(rgba(0x111214cc))
                                                .hover(|s| s.bg(rgba(0x111214ff)))
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .text_xs()
                                                .text_color(rgb(if is_fav {
                                                    IDLE_YELLOW
                                                } else {
                                                    TEXT_SECONDARY
                                                }))
                                                .cursor_pointer()
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    cx.stop_propagation();
                                                    this.toggle_favorite_gif(
                                                        gif_for_fav.clone(),
                                                        cx,
                                                    );
                                                }))
                                                .child(if is_fav { "★" } else { "☆" }),
                                        )
                                })),
                        ),
                )
            })
    }
}

fn tab_button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    active: bool,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .px(px(10.0))
        .py(px(5.0))
        .rounded(px(6.0))
        .bg(rgb(if active { BG_ACTIVE } else { BG_DARKER }))
        .hover(|s| s.bg(rgb(BG_HOVER)))
        .text_xs()
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(rgb(if active {
            TEXT_PRIMARY
        } else {
            TEXT_SECONDARY
        }))
        .cursor_pointer()
        .child(label.into())
}

fn gif_mode_pill(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    active: bool,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .px(px(9.0))
        .py(px(4.0))
        .rounded_full()
        .bg(rgb(if active { BRAND } else { BG_ELEVATED }))
        .hover(|s| s.bg(rgb(if active { BRAND_HOVER } else { BG_HOVER })))
        .text_xs()
        .font_weight(FontWeight::MEDIUM)
        .text_color(rgb(if active {
            TEXT_PRIMARY
        } else {
            TEXT_SECONDARY
        }))
        .cursor_pointer()
        .child(label.into())
}
