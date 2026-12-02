use std::collections::HashSet;
use std::sync::Arc;
use std::time::Duration;

use gpui::prelude::FluentBuilder;
use gpui::{
    div, img, px, rgb, rgba, Context, ElementId, Entity, EventEmitter, FocusHandle, Focusable,
    FontWeight, InteractiveElement, IntoElement, KeyDownEvent, ObjectFit, ParentElement, Render,
    ScrollHandle, SharedString, StatefulInteractiveElement, Styled, StyledImage, Task, Window,
};
use zerovc_core::types::{FavoriteGif, GifItem, ServerEmoji};

use crate::bridge::AppBridge;
use crate::theme::{handle_text_input_key_with_clipboard, render_unicode_emoji, render_vertical_scrollbar, resolve_media_url, svg_icon, DND_RED, IDLE_YELLOW};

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
        title: "Rostos & Emoções",
        items: &[
            EmojiEntry { glyph: "😀", keywords: "grinning sorriso feliz happy" },
            EmojiEntry { glyph: "😃", keywords: "smiley sorridente" },
            EmojiEntry { glyph: "😄", keywords: "smile feliz" },
            EmojiEntry { glyph: "😁", keywords: "grin" },
            EmojiEntry { glyph: "😆", keywords: "laughing gargalhada" },
            EmojiEntry { glyph: "😅", keywords: "sweat_smile" },
            EmojiEntry { glyph: "🤣", keywords: "rofl rolando_de_rir gargalhada" },
            EmojiEntry { glyph: "😂", keywords: "joy chorando_de_rir risada lol" },
            EmojiEntry { glyph: "🙂", keywords: "slightly_smiling_face smile_soft" },
            EmojiEntry { glyph: "🙃", keywords: "upside_down_face" },
            EmojiEntry { glyph: "😉", keywords: "wink piscadela" },
            EmojiEntry { glyph: "😊", keywords: "blush envergonhado sorriso" },
            EmojiEntry { glyph: "😇", keywords: "innocent angel anjo" },
            EmojiEntry { glyph: "😍", keywords: "heart_eyes apaixonado amor" },
            EmojiEntry { glyph: "🤩", keywords: "star_struck estrelas" },
            EmojiEntry { glyph: "😘", keywords: "kissing_heart beijo kiss" },
            EmojiEntry { glyph: "😗", keywords: "kissing" },
            EmojiEntry { glyph: "😋", keywords: "yum delicia gostoso" },
            EmojiEntry { glyph: "😛", keywords: "stuck_out_tongue lingua" },
            EmojiEntry { glyph: "😜", keywords: "stuck_out_tongue_winking_eye" },
            EmojiEntry { glyph: "🤪", keywords: "zany_face doido" },
            EmojiEntry { glyph: "😝", keywords: "stuck_out_tongue_closed_eyes" },
            EmojiEntry { glyph: "🤑", keywords: "money_mouth_face dinheiro rico" },
            EmojiEntry { glyph: "🤗", keywords: "hugging_face abraco hug" },
            EmojiEntry { glyph: "🤭", keywords: "hand_over_mouth eita ops" },
            EmojiEntry { glyph: "🤫", keywords: "shushing_face silencio shh" },
            EmojiEntry { glyph: "🤔", keywords: "thinking pensando pensativo duvida" },
            EmojiEntry { glyph: "🤐", keywords: "zipper_mouth_face bico_calado" },
            EmojiEntry { glyph: "🤨", keywords: "raised_eyebrow desconfiado" },
            EmojiEntry { glyph: "😐", keywords: "neutral_face neutro" },
            EmojiEntry { glyph: "😑", keywords: "expressionless" },
            EmojiEntry { glyph: "😶", keywords: "no_mouth" },
            EmojiEntry { glyph: "😏", keywords: "smirk safado" },
            EmojiEntry { glyph: "😒", keywords: "unamused chateado" },
            EmojiEntry { glyph: "🙄", keywords: "roll_eyes revirando_olhos" },
            EmojiEntry { glyph: "😬", keywords: "grimacing careta" },
            EmojiEntry { glyph: "🤥", keywords: "lying_face mentiroso" },
            EmojiEntry { glyph: "😌", keywords: "relieved aliviado" },
            EmojiEntry { glyph: "😔", keywords: "pensive triste" },
            EmojiEntry { glyph: "😪", keywords: "sleepy sono" },
            EmojiEntry { glyph: "🤤", keywords: "drooling_face babando" },
            EmojiEntry { glyph: "😴", keywords: "sleeping dormindo zzz sono" },
            EmojiEntry { glyph: "😷", keywords: "mask mascara" },
            EmojiEntry { glyph: "🤒", keywords: "face_with_thermometer febre doente" },
            EmojiEntry { glyph: "🤕", keywords: "face_with_head_bandage machucado" },
            EmojiEntry { glyph: "🤢", keywords: "nauseated_face enjoado" },
            EmojiEntry { glyph: "🤮", keywords: "vomiting_face vomito" },
            EmojiEntry { glyph: "🤧", keywords: "sneezing_face espirro" },
            EmojiEntry { glyph: "🥵", keywords: "hot_face calor quente" },
            EmojiEntry { glyph: "🥶", keywords: "cold_face frio gelado" },
            EmojiEntry { glyph: "🥴", keywords: "woozy_face bebado tonto" },
            EmojiEntry { glyph: "😵", keywords: "dizzy_face" },
            EmojiEntry { glyph: "🤯", keywords: "exploding_head mente_explodida mindblown" },
            EmojiEntry { glyph: "🤠", keywords: "cowboy" },
            EmojiEntry { glyph: "🥳", keywords: "partying_face festa comemorando" },
            EmojiEntry { glyph: "😎", keywords: "sunglasses oculos estilo cool" },
            EmojiEntry { glyph: "🤓", keywords: "nerd geek oculos" },
            EmojiEntry { glyph: "🧐", keywords: "monocle" },
            EmojiEntry { glyph: "😕", keywords: "confused confuso" },
            EmojiEntry { glyph: "😟", keywords: "worried preocupado" },
            EmojiEntry { glyph: "🙁", keywords: "slight_frown" },
            EmojiEntry { glyph: "😮", keywords: "open_mouth boca_aberta" },
            EmojiEntry { glyph: "😯", keywords: "hushed" },
            EmojiEntry { glyph: "😲", keywords: "astonished chocado" },
            EmojiEntry { glyph: "😳", keywords: "flushed corado" },
            EmojiEntry { glyph: "🥺", keywords: "pleading_face por_favor fofo" },
            EmojiEntry { glyph: "😦", keywords: "frowning" },
            EmojiEntry { glyph: "😧", keywords: "anguished" },
            EmojiEntry { glyph: "😨", keywords: "fearful medo" },
            EmojiEntry { glyph: "😰", keywords: "cold_sweat suor_frio" },
            EmojiEntry { glyph: "😥", keywords: "disappointed_relieved" },
            EmojiEntry { glyph: "😢", keywords: "cry chorando choro" },
            EmojiEntry { glyph: "😭", keywords: "sob pranto chorando" },
            EmojiEntry { glyph: "😱", keywords: "scream grito panico" },
            EmojiEntry { glyph: "😖", keywords: "confounded" },
            EmojiEntry { glyph: "😣", keywords: "persevere" },
            EmojiEntry { glyph: "😞", keywords: "disappointed decepcionado" },
            EmojiEntry { glyph: "😓", keywords: "sweat" },
            EmojiEntry { glyph: "😩", keywords: "weary" },
            EmojiEntry { glyph: "😫", keywords: "tired_face cansado" },
            EmojiEntry { glyph: "🥱", keywords: "yawn bocejo" },
            EmojiEntry { glyph: "😤", keywords: "triumph bravo" },
            EmojiEntry { glyph: "😡", keywords: "rage raiva bravo" },
            EmojiEntry { glyph: "😠", keywords: "angry raiva furioso" },
            EmojiEntry { glyph: "🤬", keywords: "cursing_face xingamento" },
            EmojiEntry { glyph: "💀", keywords: "skull caveira morto" },
            EmojiEntry { glyph: "☠️", keywords: "skull_crossbones" },
            EmojiEntry { glyph: "💩", keywords: "poop coco" },
            EmojiEntry { glyph: "🤡", keywords: "clown palhaco" },
            EmojiEntry { glyph: "👻", keywords: "ghost fantasma" },
            EmojiEntry { glyph: "👽", keywords: "alien et" },
            EmojiEntry { glyph: "🤖", keywords: "robot robo" },
            EmojiEntry { glyph: "🫠", keywords: "melting derretendo" },
            EmojiEntry { glyph: "✨", keywords: "sparkles brilho estrelas" },
            EmojiEntry { glyph: "🔥", keywords: "fire fogo chama lit" },
            EmojiEntry { glyph: "💯", keywords: "100 cem perfeito" },
            EmojiEntry { glyph: "❤️", keywords: "heart coracao love" },
            EmojiEntry { glyph: "🧡", keywords: "orange_heart coracao laranja" },
            EmojiEntry { glyph: "💛", keywords: "yellow_heart coracao amarelo" },
            EmojiEntry { glyph: "💚", keywords: "green_heart coracao verde" },
            EmojiEntry { glyph: "💙", keywords: "blue_heart coracao azul" },
            EmojiEntry { glyph: "💜", keywords: "purple_heart coracao roxo" },
            EmojiEntry { glyph: "🖤", keywords: "black_heart coracao preto" },
            EmojiEntry { glyph: "🤍", keywords: "white_heart coracao branco" },
            EmojiEntry { glyph: "💔", keywords: "broken_heart coracao_partido" },
            EmojiEntry { glyph: "💖", keywords: "sparkling_heart" },
            EmojiEntry { glyph: "💕", keywords: "two_hearts" },
        ],
    },
    EmojiGroup {
        title: "Gestos & Pessoas",
        items: &[
            EmojiEntry { glyph: "👍", keywords: "thumbsup like joinha curtir ok" },
            EmojiEntry { glyph: "👎", keywords: "thumbsdown dislike nao" },
            EmojiEntry { glyph: "👏", keywords: "clap palmas aplauso" },
            EmojiEntry { glyph: "🙌", keywords: "raised_hands aleluia comemorar" },
            EmojiEntry { glyph: "🙏", keywords: "pray rezar obrigado por_favor" },
            EmojiEntry { glyph: "🤝", keywords: "handshake aperto_de_mao acordo" },
            EmojiEntry { glyph: "✊", keywords: "fist punho soco" },
            EmojiEntry { glyph: "👋", keywords: "wave tchau ola acenando" },
            EmojiEntry { glyph: "👀", keywords: "eyes olhos olhando" },
            EmojiEntry { glyph: "🫡", keywords: "salute continencia" },
            EmojiEntry { glyph: "💪", keywords: "muscle forca musculo" },
            EmojiEntry { glyph: "☝️", keywords: "point_up apontar_cima" },
            EmojiEntry { glyph: "👇", keywords: "point_down apontar_baixo" },
            EmojiEntry { glyph: "👈", keywords: "point_left" },
            EmojiEntry { glyph: "👉", keywords: "point_right" },
            EmojiEntry { glyph: "🖕", keywords: "middle_finger" },
            EmojiEntry { glyph: "🤙", keywords: "call_me shaka hang loose" },
            EmojiEntry { glyph: "👌", keywords: "ok_hand ok" },
            EmojiEntry { glyph: "🤌", keywords: "pinched_fingers chef_kiss" },
            EmojiEntry { glyph: "✌️", keywords: "peace paz vitoria" },
            EmojiEntry { glyph: "🤞", keywords: "crossed_fingers sorte" },
            EmojiEntry { glyph: "🫶", keywords: "heart_hands coracao maos" },
        ],
    },
    EmojiGroup {
        title: "Animais & Natureza",
        items: &[
            EmojiEntry { glyph: "🐶", keywords: "dog cachorro cao" },
            EmojiEntry { glyph: "🐱", keywords: "cat gato" },
            EmojiEntry { glyph: "🐭", keywords: "mouse rato" },
            EmojiEntry { glyph: "🐹", keywords: "hamster" },
            EmojiEntry { glyph: "🐰", keywords: "rabbit coelho" },
            EmojiEntry { glyph: "🦊", keywords: "fox raposa" },
            EmojiEntry { glyph: "🐻", keywords: "bear urso" },
            EmojiEntry { glyph: "🐼", keywords: "panda" },
            EmojiEntry { glyph: "🐨", keywords: "koala" },
            EmojiEntry { glyph: "🐯", keywords: "tiger tigre" },
            EmojiEntry { glyph: "🦁", keywords: "lion leao" },
            EmojiEntry { glyph: "🐮", keywords: "cow vaca" },
            EmojiEntry { glyph: "🐷", keywords: "pig porco" },
            EmojiEntry { glyph: "🐸", keywords: "frog sapo" },
            EmojiEntry { glyph: "🐵", keywords: "monkey macaco" },
            EmojiEntry { glyph: "🙈", keywords: "see_no_evil macaco_olhos" },
            EmojiEntry { glyph: "🙉", keywords: "hear_no_evil macaco_ouvidos" },
            EmojiEntry { glyph: "🙊", keywords: "speak_no_evil macaco_boca" },
            EmojiEntry { glyph: "🐧", keywords: "penguin pinguim" },
            EmojiEntry { glyph: "🐦", keywords: "bird passaro" },
            EmojiEntry { glyph: "🦅", keywords: "eagle aguia" },
            EmojiEntry { glyph: "🦆", keywords: "duck pato" },
            EmojiEntry { glyph: "🦉", keywords: "owl coruja" },
            EmojiEntry { glyph: "🦇", keywords: "bat morcego" },
            EmojiEntry { glyph: "🐺", keywords: "wolf lobo" },
            EmojiEntry { glyph: "🦄", keywords: "unicorn unicornio" },
            EmojiEntry { glyph: "🐝", keywords: "bee abelha" },
            EmojiEntry { glyph: "🐛", keywords: "bug inseto" },
            EmojiEntry { glyph: "🦋", keywords: "butterfly borboleta" },
            EmojiEntry { glyph: "🕷️", keywords: "spider aranha" },
            EmojiEntry { glyph: "🐍", keywords: "snake cobra" },
            EmojiEntry { glyph: "🐢", keywords: "turtle tartaruga" },
            EmojiEntry { glyph: "🦖", keywords: "dinosaur trex dinossauro" },
            EmojiEntry { glyph: "🐙", keywords: "octopus polvo" },
            EmojiEntry { glyph: "🐟", keywords: "fish peixe" },
            EmojiEntry { glyph: "🦈", keywords: "shark tubarao" },
            EmojiEntry { glyph: "🐬", keywords: "dolphin golfinho" },
            EmojiEntry { glyph: "🐳", keywords: "whale baleia" },
        ],
    },
    EmojiGroup {
        title: "Comida & Bebida",
        items: &[
            EmojiEntry { glyph: "🍕", keywords: "pizza" },
            EmojiEntry { glyph: "🍔", keywords: "burger hamburger hamburguer" },
            EmojiEntry { glyph: "🍟", keywords: "fries batata_frita" },
            EmojiEntry { glyph: "🌭", keywords: "hotdog cachorro_quente" },
            EmojiEntry { glyph: "🍿", keywords: "popcorn pipoca" },
            EmojiEntry { glyph: "🥓", keywords: "bacon" },
            EmojiEntry { glyph: "🥚", keywords: "egg ovo" },
            EmojiEntry { glyph: "🌮", keywords: "taco" },
            EmojiEntry { glyph: "🌯", keywords: "burrito" },
            EmojiEntry { glyph: "🍣", keywords: "sushi" },
            EmojiEntry { glyph: "🍜", keywords: "ramen miojo" },
            EmojiEntry { glyph: "🍪", keywords: "cookie biscoito" },
            EmojiEntry { glyph: "🍰", keywords: "cake bolo" },
            EmojiEntry { glyph: "🎂", keywords: "birthday bolo_aniversario" },
            EmojiEntry { glyph: "🍩", keywords: "donut rosquinha" },
            EmojiEntry { glyph: "🍫", keywords: "chocolate" },
            EmojiEntry { glyph: "☕", keywords: "coffee cafe" },
            EmojiEntry { glyph: "🍵", keywords: "tea cha" },
            EmojiEntry { glyph: "🍺", keywords: "beer cerveja" },
            EmojiEntry { glyph: "🍻", keywords: "beers brinde cervejas" },
            EmojiEntry { glyph: "🍷", keywords: "wine vinho" },
            EmojiEntry { glyph: "🍸", keywords: "cocktail drink" },
        ],
    },
    EmojiGroup {
        title: "Atividades & Jogos",
        items: &[
            EmojiEntry { glyph: "🎉", keywords: "tada party festa confete" },
            EmojiEntry { glyph: "🎮", keywords: "game videogame controle gaming" },
            EmojiEntry { glyph: "🕹️", keywords: "joystick" },
            EmojiEntry { glyph: "🏆", keywords: "trophy trofeu campeao" },
            EmojiEntry { glyph: "🥇", keywords: "medal medalha" },
            EmojiEntry { glyph: "⚽", keywords: "soccer futebol bola" },
            EmojiEntry { glyph: "🏀", keywords: "basketball basquete" },
            EmojiEntry { glyph: "🎧", keywords: "headphones fone musica" },
            EmojiEntry { glyph: "🎤", keywords: "microphone mic microfone" },
            EmojiEntry { glyph: "🎵", keywords: "musical_note nota_musical" },
            EmojiEntry { glyph: "🎸", keywords: "guitar violao guitarra" },
            EmojiEntry { glyph: "🎈", keywords: "balloon balao" },
            EmojiEntry { glyph: "🎁", keywords: "gift presente" },
        ],
    },
    EmojiGroup {
        title: "Objetos, Viagem & Símbolos",
        items: &[
            EmojiEntry { glyph: "🚀", keywords: "rocket foguete" },
            EmojiEntry { glyph: "💎", keywords: "gem diamante joia" },
            EmojiEntry { glyph: "👑", keywords: "crown coroa rei" },
            EmojiEntry { glyph: "💰", keywords: "moneybag dinheiro" },
            EmojiEntry { glyph: "⚡", keywords: "zap lightning raio" },
            EmojiEntry { glyph: "🔔", keywords: "bell sino notificacao" },
            EmojiEntry { glyph: "⚠️", keywords: "warning aviso alerta" },
            EmojiEntry { glyph: "✅", keywords: "check certo sim" },
            EmojiEntry { glyph: "❌", keywords: "x errado nao" },
            EmojiEntry { glyph: "❓", keywords: "question duvida" },
            EmojiEntry { glyph: "❗", keywords: "exclamation exclamacao" },
            EmojiEntry { glyph: "🌈", keywords: "rainbow arco_iris" },
            EmojiEntry { glyph: "⭐", keywords: "star estrela" },
            EmojiEntry { glyph: "🌟", keywords: "star2 glowing_star" },
            EmojiEntry { glyph: "☀️", keywords: "sun sol" },
            EmojiEntry { glyph: "🌙", keywords: "moon lua" },
            EmojiEntry { glyph: "❄️", keywords: "snowflake neve" },
            EmojiEntry { glyph: "☁️", keywords: "cloud nuvem" },
            EmojiEntry { glyph: "🌍", keywords: "earth terra mundo" },
            EmojiEntry { glyph: "💻", keywords: "computer computador pc code" },
            EmojiEntry { glyph: "📱", keywords: "phone celular telefone" },
            EmojiEntry { glyph: "🛡️", keywords: "shield escudo" },
            EmojiEntry { glyph: "⚔️", keywords: "sword espada" },
            EmojiEntry { glyph: "💣", keywords: "bomb bomba" },
            EmojiEntry { glyph: "🔨", keywords: "hammer martelo" },
            EmojiEntry { glyph: "🔧", keywords: "wrench chave_inglesa" },
            EmojiEntry { glyph: "⚙️", keywords: "gear engrenagem" },
            EmojiEntry { glyph: "🔒", keywords: "lock cadeado" },
            EmojiEntry { glyph: "🔑", keywords: "key chave" },
            EmojiEntry { glyph: "🔗", keywords: "link elo" },
            EmojiEntry { glyph: "📷", keywords: "camera foto" },
            EmojiEntry { glyph: "📌", keywords: "pin alfinete" },
            EmojiEntry { glyph: "⏳", keywords: "hourglass ampulheta" },
            EmojiEntry { glyph: "♻️", keywords: "recycle reciclar" },
        ],
    },
];

pub struct EmojiGifPickerView {
    bridge: Entity<AppBridge>,
    tab: PickerTab,
    reaction_mode: bool,
    gif_mode: GifFilterMode,
    search_query: String,
    focus_handle: FocusHandle,
    emoji_scroll_handle: ScrollHandle,
    gif_scroll_handle: ScrollHandle,
    trending_gifs: Vec<GifItem>,
    search_results: Vec<GifItem>,
    favorite_gifs: Vec<FavoriteGif>,
    is_loading_gifs: bool,
    gif_error: Option<String>,
    gifs_loaded_once: bool,
    gif_search_generation: u64,
    _gif_search_task: Option<Task<()>>,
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
            reaction_mode: false,
            gif_mode: GifFilterMode::Trending,
            search_query: String::new(),
            focus_handle: cx.focus_handle(),
            emoji_scroll_handle: ScrollHandle::new(),
            gif_scroll_handle: ScrollHandle::new(),
            trending_gifs: Vec::new(),
            search_results: Vec::new(),
            favorite_gifs: Vec::new(),
            is_loading_gifs: false,
            gif_error: None,
            gifs_loaded_once: false,
            gif_search_generation: 0,
            _gif_search_task: None,
        }
    }

    pub fn tab(&self) -> PickerTab {
        self.tab
    }

    #[allow(dead_code)]
    pub fn set_reaction_mode(&mut self, enabled: bool, cx: &mut Context<Self>) {
        self.reaction_mode = enabled;
        if enabled {
            self.tab = PickerTab::Emojis;
        }
        cx.notify();
    }

    pub fn set_tab(&mut self, tab: PickerTab, cx: &mut Context<Self>) {
        if self.reaction_mode && tab == PickerTab::Gifs {
            return;
        }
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

    fn schedule_debounced_gif_search(&mut self, cx: &mut Context<Self>) {
        self.gif_search_generation = self.gif_search_generation.wrapping_add(1);
        let gen = self.gif_search_generation;
        self._gif_search_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(300))
                .await;
            let _ = this.update(cx, |view, cx| {
                if view.gif_search_generation == gen && view.tab == PickerTab::Gifs {
                    view.submit_gif_search(cx);
                }
            });
        }));
    }

    fn submit_gif_search(&mut self, cx: &mut Context<Self>) {
        self.gif_search_generation = self.gif_search_generation.wrapping_add(1);
        self._gif_search_task = None;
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
        let reaction_mode = self.reaction_mode;
        let search_lower = self.search_query.trim().to_lowercase();
        let (base_url, server_emoji_groups, autoplay_gifs): (
            String,
            Vec<(String, Vec<ServerEmoji>)>,
            bool,
        ) = {
            let b = self.bridge.read(cx);
            let active_gid = b.active_guild().map(|g| g.id.clone());
            let mut seen_ids = HashSet::new();
            let mut groups = Vec::new();
            for guild in b
                .active_guild()
                .into_iter()
                .chain(b.snapshot.guilds.iter().filter(|g| Some(&g.id) != active_gid.as_ref()))
            {
                let matched: Vec<ServerEmoji> = guild
                    .emojis
                    .iter()
                    .filter(|e| {
                        (search_lower.is_empty() || e.name.to_lowercase().contains(&search_lower))
                            && seen_ids.insert(e.id.clone())
                    })
                    .cloned()
                    .collect();
                if !matched.is_empty() {
                    let label = if guild.name.trim().is_empty() {
                        "Servidor".to_string()
                    } else {
                        guild.name.clone()
                    };
                    groups.push((label, matched));
                }
            }
            (b.base_url.clone(), groups, b.snapshot.settings.autoplay_gifs)
        };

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
            .bg(rgb(crate::theme::active_palette().bg_dark))
            .border_1()
            .border_color(rgba(crate::theme::active_palette().border_subtle))
            .shadow_lg()
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(
                // Top Tabs + Close button
                div()
                    .px(px(10.0))
                    .py(px(8.0))
                    .bg(rgb(crate::theme::active_palette().bg_darker))
                    .border_b_1()
                    .border_color(rgba(crate::theme::active_palette().border_subtle))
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
                            .when(!self.reaction_mode, |el| {
                                el.child(
                                    tab_button(
                                        "picker-tab-gifs",
                                        "GIFs",
                                        self.tab == PickerTab::Gifs,
                                    )
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.set_tab(PickerTab::Gifs, cx);
                                    })),
                                )
                            }),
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
                            .text_color(rgb(crate::theme::active_palette().text_muted))
                            .hover(|s| s.bg(rgb(crate::theme::active_palette().bg_hover)).text_color(rgb(crate::theme::active_palette().text_primary)))
                            .cursor_pointer()
                            .on_click(cx.listener(|_, _, _, cx| {
                                cx.emit(PickerEvent::Close);
                            }))
                            .child(svg_icon("icons/x.svg", 14.0, rgb(crate::theme::active_palette().text_muted))),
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
                            .bg(rgb(crate::theme::active_palette().bg_darkest))
                            .border_1()
                            .border_color(if is_focused {
                                rgb(crate::theme::active_palette().brand)
                            } else {
                                rgba(crate::theme::active_palette().border_subtle)
                            })
                            .flex()
                            .items_center()
                            .text_xs()
                            .text_color(if self.search_query.is_empty() {
                                rgb(crate::theme::active_palette().text_muted)
                            } else {
                                rgb(crate::theme::active_palette().text_primary)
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
                                let prev_query = this.search_query.clone();
                                let clipboard_text =
                                    cx.read_from_clipboard().and_then(|item| item.text());
                                let enter = handle_text_input_key_with_clipboard(
                                    &mut this.search_query,
                                    ev,
                                    128,
                                    clipboard_text.as_deref(),
                                );
                                if this.tab == PickerTab::Gifs {
                                    if enter {
                                        this.submit_gif_search(cx);
                                    } else if this.search_query != prev_query {
                                        this.schedule_debounced_gif_search(cx);
                                        cx.notify();
                                    } else {
                                        cx.notify();
                                    }
                                } else {
                                    cx.notify();
                                }
                            }))
                            .child(if self.search_query.is_empty() {
                                if self.tab == PickerTab::Emojis {
                                    "Buscar emoji...".to_string()
                                } else {
                                    "Buscar GIFs no Klipy...".to_string()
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
                                .bg(rgb(crate::theme::active_palette().brand))
                                .hover(|s| s.bg(rgb(crate::theme::active_palette().brand_hover)))
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(crate::theme::active_palette().text_primary))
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
                        .relative()
                        .flex_1()
                        .min_h_0()
                        .flex()
                        .flex_col()
                        .child(
                            div()
                                .id("picker-emoji-scroll")
                                .track_scroll(&self.emoji_scroll_handle)
                                .flex_1()
                                .min_h_0()
                                .overflow_y_scroll()
                                .on_scroll_wheel(cx.listener(|_, _, _, cx| cx.notify()))
                                .px(px(10.0))
                                .pb(px(10.0))
                                .flex()
                                .flex_col()
                                .gap(px(10.0))
                                .children(server_emoji_groups.into_iter().enumerate().map(
                                    |(g_idx, (guild_name, emojis))| {
                                        div()
                                            .flex()
                                            .flex_col()
                                            .gap(px(4.0))
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(rgb(crate::theme::active_palette().text_muted))
                                                    .child(guild_name),
                                            )
                                            .child(
                                                div()
                                                    .flex()
                                                    .flex_wrap()
                                                    .gap(px(4.0))
                                                    .children(emojis.into_iter().enumerate().map(
                                                        |(idx, emoji)| {
                                                            let payload = if reaction_mode {
                                                                emoji.name.clone()
                                                            } else {
                                                                format!(":{}: ", emoji.name)
                                                            };
                                                            let img_url = resolve_media_url(
                                                                &base_url,
                                                                &emoji.image_url,
                                                            );
                                                            let eid: ElementId = SharedString::from(
                                                                format!(
                                                                    "srv-emoji-{g_idx}-{idx}-{}",
                                                                    emoji.id
                                                                ),
                                                            )
                                                            .into();
                                                            div()
                                                                .id(eid)
                                                                .w(px(34.0))
                                                                .h(px(34.0))
                                                                .rounded(px(6.0))
                                                                .hover(|s| s.bg(rgb(crate::theme::active_palette().bg_hover)))
                                                                .flex()
                                                                .items_center()
                                                                .justify_center()
                                                                .cursor_pointer()
                                                                .on_click(cx.listener(
                                                                    move |_, _, _, cx| {
                                                                        cx.emit(
                                                                            PickerEvent::SelectEmoji(
                                                                                payload.clone(),
                                                                            ),
                                                                        );
                                                                    },
                                                                ))
                                                                .child(
                                                                    img(img_url)
                                                                        .w(px(24.0))
                                                                        .h(px(24.0))
                                                                        .object_fit(
                                                                            ObjectFit::Contain,
                                                                        ),
                                                                )
                                                        },
                                                    )),
                                            )
                                    },
                                ))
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
                                            .text_color(rgb(crate::theme::active_palette().text_muted))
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
                                                        .hover(|s| s.bg(rgb(crate::theme::active_palette().bg_hover)))
                                                        .flex()
                                                        .items_center()
                                                        .justify_center()
                                                        .text_color(rgb(crate::theme::active_palette().text_primary))
                                                        .cursor_pointer()
                                                        .on_click(cx.listener(move |_, _, _, cx| {
                                                            cx.emit(PickerEvent::SelectEmoji(
                                                                glyph.to_string(),
                                                            ));
                                                        }))
                                                        .child(render_unicode_emoji(glyph, 22.0))
                                                },
                                            )),
                                    ),
                            )
                        })),
                        )
                        .when_some(
                            render_vertical_scrollbar(&self.emoji_scroll_handle),
                            |el, sb| el.child(sb),
                        ),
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
                        .child({
                            let fav_active = self.gif_mode == GifFilterMode::Favorites;
                            let fav_color = rgb(if fav_active {
                                crate::theme::active_palette().text_primary
                            } else {
                                crate::theme::active_palette().text_secondary
                            });
                            div()
                                .id("gif-mode-favs")
                                .px(px(9.0))
                                .py(px(4.0))
                                .rounded_full()
                                .bg(rgb(if fav_active { crate::theme::active_palette().brand } else { crate::theme::active_palette().bg_elevated }))
                                .hover(|s| {
                                    s.bg(rgb(if fav_active {
                                        crate::theme::active_palette().brand_hover
                                    } else {
                                        crate::theme::active_palette().bg_hover
                                    }))
                                })
                                .flex()
                                .items_center()
                                .gap(px(4.0))
                                .text_xs()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(fav_color)
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.gif_mode = GifFilterMode::Favorites;
                                    cx.notify();
                                }))
                                .child(svg_icon(
                                    "icons/star.svg",
                                    12.0,
                                    rgb(if fav_active {
                                        crate::theme::active_palette().text_primary
                                    } else {
                                        IDLE_YELLOW
                                    }),
                                ))
                                .child(format!("Favoritos ({})", self.favorite_gifs.len()))
                        }),
                )
                .child(
                    div()
                        .relative()
                        .flex_1()
                        .min_h_0()
                        .flex()
                        .flex_col()
                        .child(
                            div()
                                .id("picker-gif-scroll")
                                .track_scroll(&self.gif_scroll_handle)
                                .flex_1()
                                .min_h_0()
                                .overflow_y_scroll()
                                .on_scroll_wheel(cx.listener(|_, _, _, cx| cx.notify()))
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
                                    .text_color(rgb(crate::theme::active_palette().text_muted))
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
                                    .text_color(rgb(crate::theme::active_palette().text_muted))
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
                                        .bg(rgb(crate::theme::active_palette().bg_elevated))
                                        .border_1()
                                        .border_color(rgba(crate::theme::active_palette().border_subtle))
                                        .hover(|s| s.border_color(rgb(crate::theme::active_palette().brand)))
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
                                        .when(!autoplay_gifs, |el| {
                                            el.child(
                                                div()
                                                    .absolute()
                                                    .top(px(4.0))
                                                    .left(px(4.0))
                                                    .px(px(4.0))
                                                    .py(px(1.0))
                                                    .rounded(px(4.0))
                                                    .bg(rgba(0x111214cc))
                                                    .text_size(px(9.0))
                                                    .font_weight(FontWeight::BOLD)
                                                    .text_color(rgb(crate::theme::active_palette().text_primary))
                                                    .child("GIF"),
                                            )
                                        })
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
                                                    crate::theme::active_palette().text_secondary
                                                }))
                                                .cursor_pointer()
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    cx.stop_propagation();
                                                    this.toggle_favorite_gif(
                                                        gif_for_fav.clone(),
                                                        cx,
                                                    );
                                                }))
                                                .child(svg_icon(
                                                    "icons/star.svg",
                                                    13.0,
                                                    rgb(if is_fav {
                                                        IDLE_YELLOW
                                                    } else {
                                                        crate::theme::active_palette().text_secondary
                                                    }),
                                                )),
                                        )
                                })),
                        ),
                        )
                        .when_some(
                            render_vertical_scrollbar(&self.gif_scroll_handle),
                            |el, sb| el.child(sb),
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
        .bg(rgb(if active { crate::theme::active_palette().bg_active } else { crate::theme::active_palette().bg_darker }))
        .hover(|s| s.bg(rgb(crate::theme::active_palette().bg_hover)))
        .text_xs()
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(rgb(if active {
            crate::theme::active_palette().text_primary
        } else {
            crate::theme::active_palette().text_secondary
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
        .bg(rgb(if active { crate::theme::active_palette().brand } else { crate::theme::active_palette().bg_elevated }))
        .hover(|s| s.bg(rgb(if active { crate::theme::active_palette().brand_hover } else { crate::theme::active_palette().bg_hover })))
        .text_xs()
        .font_weight(FontWeight::MEDIUM)
        .text_color(rgb(if active {
            crate::theme::active_palette().text_primary
        } else {
            crate::theme::active_palette().text_secondary
        }))
        .cursor_pointer()
        .child(label.into())
}
