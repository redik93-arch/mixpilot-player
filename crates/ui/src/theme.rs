//! Вид окна: цвета, шрифты, размеры.
//!
//! Окна MixPilot оформлены так же, как сайты Malitta и MChat («жидкое стекло»): серая «земля»,
//! на ней белые плитки с мягкой тенью, стеклянные полупрозрачные панели со светлой каймой,
//! бирюзовый акцент Malitta (#537274) и шрифт Tilda Sans. Тем две — светлая и тёмная, как в
//! MChat; человек выбирает «Как в системе», «Светлая» или «Тёмная» ([`Choice`]), выбор один на все
//! окна MixPilot ([`Look`]). Пока ничего не выбрано, окна светлые.
//!
//! Цвета берутся функциями (`theme::text()`, `theme::accent()`): что вернёт функция, зависит от
//! темы, которая стоит в окне сейчас. Тему ставит [`Look::follow`] в начале каждого кадра.

use crate::os::Os;
use egui::epaint::Shadow;
use egui::style::{Selection, WidgetVisuals, Widgets};
use egui::{
    Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Frame, Margin, Stroke, TextStyle,
    Theme, ThemePreference, Visuals,
};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

/// Все цвета одной темы. Имена — по месту в окне, а не по оттенку: «панель», «дорожка»,
/// «включённое соло».
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Palette {
    /// Светлая это тема или тёмная.
    pub light: bool,

    /// «Земля»: фон окна, лента под дорожками, всё, на чём стоят плитки.
    pub window: Color32,
    /// Меню, линейка, микшер, панель урока: белая плитка в светлой теме.
    pub panel: Color32,
    /// Шов между панелями.
    pub panel_edge: Color32,
    /// Строка состояния, панель инструментов в углу над дорожками, строка транспорта.
    pub bar: Color32,
    /// Место под панелями дорожек.
    pub tracks: Color32,
    /// Панель дорожки.
    pub track_panel: Color32,
    /// Панель выбранной дорожки.
    pub panel_selected: Color32,
    /// Строка мастера над дорожками и его столбик в микшере.
    pub master_panel: Color32,
    /// Полоска с номером дорожки у левого края её панели. У выбранной дорожки она цвета `accent`.
    pub strip: Color32,
    pub ruler: Color32,
    /// Полоса маркеров и регионов в верхней части линейки.
    pub ruler_band: Color32,
    /// Риски и цифры линейки.
    pub tick: Color32,
    pub lane: Color32,
    /// Полоса выбранной дорожки.
    pub lane_selected: Color32,
    pub lane_line: Color32,

    pub text: Color32,
    pub text_dim: Color32,
    pub text_faint: Color32,
    /// Тёмный текст на светлом в обеих темах: на включённом соло, на флажках маркеров, на
    /// ручке ползунка.
    pub ink: Color32,
    /// Текст и значки на цвете акцента: белые в светлой теме, тёмные в тёмной (как в MChat).
    pub on_accent: Color32,

    /// Кнопка в покое: M, S, FX, кнопки транспорта.
    pub button: Color32,
    /// Кнопка панели инструментов в покое.
    pub tool: Color32,
    /// Под указателем.
    pub button_hover: Color32,
    /// Нажатая: серее «земли», как нажатая плитка MChat.
    pub button_down: Color32,
    /// Включённый переключатель: привязка, автокроссфейд, микшер.
    pub toggle_on: Color32,
    /// Включённые M (заглушить), S (соло) и FX (на дорожке есть эффекты).
    pub mute_on: Color32,
    pub solo_on: Color32,
    pub fx_on: Color32,
    /// Запись со входа: кнопка записи, дорожка, готовая к ней, и сама запись, пока она идёт.
    pub record: Color32,

    /// Жёлоб ползунка, фон индикатора уровня, табло часов.
    pub well: Color32,
    /// Ручка ползунка и фейдера.
    pub thumb: Color32,
    /// Ручка ползунка под указателем.
    pub thumb_hover: Color32,
    /// Ручка панорамы: круг и его край.
    pub knob: Color32,
    pub knob_edge: Color32,
    /// Рамка поля: имя дорожки, табло часов.
    pub field_edge: Color32,
    /// Поле с числом или именем: утоплено в тёмной теме, белое в светлой.
    pub field: Color32,

    pub item: Color32,
    pub item_selected: Color32,
    pub item_title: Color32,
    pub item_title_selected: Color32,
    pub item_edge: Color32,
    pub item_edge_selected: Color32,
    pub wave: Color32,
    pub wave_muted: Color32,
    pub item_muted: Color32,
    /// Огибающая громкости: её линия и точки.
    pub envelope: Color32,
    /// Полоса огибающей под дорожкой.
    pub envelope_lane: Color32,
    /// Столбик возврата эффекта в пульте урока.
    pub fx_panel: Color32,
    /// Экран графика обработки: кривая эквалайзера, график компрессора и гейта.
    pub screen: Color32,
    /// Сетка на экране графика.
    pub screen_grid: Color32,
    /// Цвета полос эквалайзера по порядку: ручка полосы на кривой, её «колокол» и её
    /// ручки-крутилки. Цвета подобраны так, чтобы соседние различались и при дальтонизме; полосы
    /// дальше восьмой — серые ([`band`]), их отличает номер.
    pub bands: [Color32; 8],
    /// Цифра на ручке полосы.
    pub on_band: Color32,

    pub cursor: Color32,
    pub playhead: Color32,
    pub marker: Color32,
    /// Акцент Malitta: главные кнопки, выбранное, ссылки.
    pub accent: Color32,
    /// Мягкая подложка цвета акцента: выбранная строка, подсказка, плашка.
    pub accent_tint: Color32,
    /// Решение преподавателя на ленте ученика.
    pub ghost: Color32,
    /// Выделение времени: полоса на линейке и лёгкая заливка поверх дорожек.
    pub time_sel: Color32,

    pub ok: Color32,
    pub warning: Color32,
    pub error: Color32,
    /// Подложка и кайма плашек «сдано», «внимание», «ошибка» и подсказки.
    pub ok_fill: Color32,
    pub ok_edge: Color32,
    pub warn_fill: Color32,
    pub warn_edge: Color32,
    pub bad_fill: Color32,
    pub bad_edge: Color32,
    pub info_fill: Color32,
    pub info_edge: Color32,
    /// Фон кода и путей в тексте урока.
    pub code_fill: Color32,

    /// Плитка: карточка, окно поверх экрана, выбранная кнопка.
    pub tile: Color32,
    /// Нажатая плитка.
    pub tile_pressed: Color32,
    /// Дорожка переключателя «Как в системе · Светлая · Тёмная» и вкладок.
    pub rail: Color32,
    /// Тонкая рамка: поле ввода, блок внутри белой карточки.
    pub border: Color32,
    /// Стекло: полупрозрачная панель поверх «земли» и её светлая кайма.
    pub glass: Color32,
    pub glass_edge: Color32,
    /// Мягкая тень под плиткой и под поднятой плиткой (окно, всплывающее меню).
    pub shadow: Shadow,
    pub shadow_raised: Shadow,
}

/// Тёмная тема: «земля» — ЧёрныйМалитта, плитки чуть светлее, акцент светлее, чем в светлой
/// теме, чтобы читался на тёмном (тёмная тема MChat, `.dark` в его `globals.css`).
pub const DARK: Palette = Palette {
    light: false,

    window: Color32::from_rgb(0x25, 0x25, 0x23),
    panel: Color32::from_rgb(0x2d, 0x2d, 0x2a),
    panel_edge: Color32::from_rgb(0x1a, 0x1a, 0x18),
    bar: Color32::from_rgb(0x30, 0x30, 0x2d),
    tracks: Color32::from_rgb(0x28, 0x28, 0x26),
    track_panel: Color32::from_rgb(0x30, 0x30, 0x2d),
    panel_selected: Color32::from_rgb(0x33, 0x3f, 0x40),
    master_panel: Color32::from_rgb(0x35, 0x35, 0x31),
    strip: Color32::from_rgb(0x27, 0x27, 0x25),
    ruler: Color32::from_rgb(0x2d, 0x2d, 0x2a),
    ruler_band: Color32::from_rgb(0x34, 0x34, 0x31),
    tick: Color32::from_rgb(0x91, 0x91, 0x8c),
    lane: Color32::from_rgb(0x21, 0x21, 0x1f),
    lane_selected: Color32::from_rgb(0x25, 0x2b, 0x2b),
    lane_line: Color32::from_rgb(0x18, 0x18, 0x16),

    text: Color32::from_rgb(0xed, 0xed, 0xed),
    text_dim: Color32::from_rgb(0xaa, 0xaa, 0xa7),
    text_faint: Color32::from_rgb(0x86, 0x86, 0x82),
    ink: Color32::from_rgb(0x1a, 0x1a, 0x19),
    on_accent: Color32::from_rgb(0x1a, 0x1a, 0x19),

    button: Color32::from_rgb(0x3a, 0x3a, 0x36),
    tool: Color32::from_rgb(0x35, 0x35, 0x31),
    button_hover: Color32::from_rgb(0x45, 0x45, 0x40),
    button_down: Color32::from_rgb(0x18, 0x18, 0x16),
    toggle_on: Color32::from_rgb(0x4f, 0x7f, 0x83),
    mute_on: Color32::from_rgb(0xe0, 0x5a, 0x48),
    solo_on: Color32::from_rgb(0xe9, 0xbb, 0x3c),
    fx_on: Color32::from_rgb(0x3f, 0x9a, 0x5c),
    record: Color32::from_rgb(0xec, 0x52, 0x52),

    well: Color32::from_rgb(0x1b, 0x1b, 0x19),
    thumb: Color32::from_rgb(0xdc, 0xdc, 0xd8),
    thumb_hover: Color32::from_rgb(0xff, 0xff, 0xff),
    knob: Color32::from_rgb(0x26, 0x26, 0x24),
    knob_edge: Color32::from_rgb(0x5c, 0x5c, 0x57),
    field_edge: Color32::from_rgb(0x4a, 0x4a, 0x45),
    field: Color32::from_rgb(0x1b, 0x1b, 0x19),

    item: Color32::from_rgb(0x34, 0x55, 0x58),
    item_selected: Color32::from_rgb(0x41, 0x68, 0x6b),
    item_title: Color32::from_rgb(0x2b, 0x47, 0x49),
    item_title_selected: Color32::from_rgb(0x4f, 0x7c, 0x7f),
    item_edge: Color32::from_rgb(0x5a, 0x8b, 0x8f),
    item_edge_selected: Color32::from_rgb(0xa9, 0xd6, 0xd9),
    wave: Color32::from_rgb(0xb7, 0xdd, 0xdf),
    wave_muted: Color32::from_rgb(0x7a, 0x7a, 0x75),
    item_muted: Color32::from_rgb(0x3a, 0x3a, 0x36),
    envelope: Color32::from_rgb(0xb8, 0x9c, 0xff),
    envelope_lane: Color32::from_rgb(0x27, 0x26, 0x2e),
    fx_panel: Color32::from_rgb(0x2e, 0x2c, 0x35),
    screen: Color32::from_rgb(0x1b, 0x1b, 0x19),
    screen_grid: Color32::from_rgb(0x2e, 0x2e, 0x2b),
    bands: [
        Color32::from_rgb(0xe7, 0x66, 0x24),
        Color32::from_rgb(0x00, 0xa8, 0x88),
        Color32::from_rgb(0xd2, 0x8e, 0x05),
        Color32::from_rgb(0x33, 0x8c, 0xed),
        Color32::from_rgb(0xe2, 0x4d, 0x8b),
        Color32::from_rgb(0x0a, 0xac, 0x23),
        Color32::from_rgb(0x98, 0x87, 0xef),
        Color32::from_rgb(0xeb, 0x62, 0x63),
    ],
    on_band: Color32::from_rgb(0x1a, 0x1a, 0x19),

    cursor: Color32::from_rgb(0xf2, 0xf2, 0xf0),
    playhead: Color32::from_rgb(0x5c, 0xc2, 0x7c),
    marker: Color32::from_rgb(0xe3, 0xb3, 0x41),
    accent: Color32::from_rgb(0x77, 0xa8, 0xac),
    accent_tint: Color32::from_rgb(0x2e, 0x3d, 0x3e),
    ghost: Color32::from_rgb(0xff, 0x7e, 0xc8),
    time_sel: Color32::from_rgb(0x6c, 0xc6, 0xcb),

    ok: Color32::from_rgb(0x5c, 0xc2, 0x7c),
    warning: Color32::from_rgb(0xe8, 0xb5, 0x4a),
    error: Color32::from_rgb(0xee, 0x68, 0x68),
    ok_fill: Color32::from_rgb(0x22, 0x33, 0x27),
    ok_edge: Color32::from_rgb(0x34, 0x5c, 0x40),
    warn_fill: Color32::from_rgb(0x34, 0x2e, 0x20),
    warn_edge: Color32::from_rgb(0x66, 0x55, 0x2b),
    bad_fill: Color32::from_rgb(0x36, 0x23, 0x23),
    bad_edge: Color32::from_rgb(0x6e, 0x3a, 0x3a),
    info_fill: Color32::from_rgb(0x2b, 0x37, 0x38),
    info_edge: Color32::from_rgb(0x41, 0x5a, 0x5c),
    code_fill: Color32::from_rgb(0x1d, 0x1d, 0x1b),

    tile: Color32::from_rgb(0x2d, 0x2d, 0x2a),
    tile_pressed: Color32::from_rgb(0x18, 0x18, 0x16),
    rail: Color32::from_rgb(0x1d, 0x1d, 0x1b),
    border: Color32::from_rgb(0x44, 0x44, 0x40),
    glass: Color32::from_rgba_premultiplied(0x29, 0x29, 0x27, 0xe6),
    glass_edge: Color32::from_rgba_premultiplied(0x14, 0x14, 0x14, 0x14),
    shadow: Shadow {
        offset: [0, 3],
        blur: 10,
        spread: 0,
        color: Color32::from_rgba_premultiplied(0, 0, 0, 0x55),
    },
    shadow_raised: Shadow {
        offset: [0, 10],
        blur: 30,
        spread: 0,
        color: Color32::from_rgba_premultiplied(0, 0, 0, 0x73),
    },
};

/// Светлая тема: «земля» #F4F4F3, белые плитки с мягкой тенью, текст — ЧёрныйМалитта, акцент —
/// ЗелёныйМалитта (светлая тема MChat и сайт Malitta).
pub const LIGHT: Palette = Palette {
    light: true,

    window: Color32::from_rgb(0xf4, 0xf4, 0xf3),
    panel: Color32::from_rgb(0xff, 0xff, 0xff),
    panel_edge: Color32::from_rgb(0xe3, 0xe3, 0xe0),
    bar: Color32::from_rgb(0xfb, 0xfb, 0xfa),
    tracks: Color32::from_rgb(0xef, 0xef, 0xed),
    track_panel: Color32::from_rgb(0xff, 0xff, 0xff),
    panel_selected: Color32::from_rgb(0xe7, 0xef, 0xef),
    master_panel: Color32::from_rgb(0xf8, 0xf8, 0xf7),
    strip: Color32::from_rgb(0xee, 0xee, 0xec),
    ruler: Color32::from_rgb(0xff, 0xff, 0xff),
    ruler_band: Color32::from_rgb(0xf4, 0xf4, 0xf3),
    tick: Color32::from_rgb(0x86, 0x87, 0x83),
    lane: Color32::from_rgb(0xec, 0xec, 0xea),
    lane_selected: Color32::from_rgb(0xe3, 0xec, 0xec),
    lane_line: Color32::from_rgb(0xd9, 0xd9, 0xd6),

    text: Color32::from_rgb(0x24, 0x25, 0x23),
    text_dim: Color32::from_rgb(0x5e, 0x5f, 0x5c),
    text_faint: Color32::from_rgb(0x7a, 0x7b, 0x77),
    ink: Color32::from_rgb(0x24, 0x25, 0x23),
    on_accent: Color32::from_rgb(0xff, 0xff, 0xff),

    button: Color32::from_rgb(0xff, 0xff, 0xff),
    tool: Color32::from_rgb(0xff, 0xff, 0xff),
    button_hover: Color32::from_rgb(0xee, 0xf3, 0xf3),
    button_down: Color32::from_rgb(0xe1, 0xe1, 0xdf),
    toggle_on: Color32::from_rgb(0x53, 0x72, 0x74),
    mute_on: Color32::from_rgb(0xdc, 0x4a, 0x38),
    solo_on: Color32::from_rgb(0xf0, 0xc0, 0x2a),
    fx_on: Color32::from_rgb(0x2f, 0x96, 0x52),
    record: Color32::from_rgb(0xd6, 0x2f, 0x2f),

    well: Color32::from_rgb(0xe6, 0xe6, 0xe3),
    thumb: Color32::from_rgb(0xff, 0xff, 0xff),
    thumb_hover: Color32::from_rgb(0xe7, 0xef, 0xef),
    knob: Color32::from_rgb(0xff, 0xff, 0xff),
    knob_edge: Color32::from_rgb(0xb9, 0xba, 0xb5),
    field_edge: Color32::from_rgb(0xdc, 0xdc, 0xd9),
    field: Color32::from_rgb(0xff, 0xff, 0xff),

    item: Color32::from_rgb(0xd3, 0xe3, 0xe4),
    item_selected: Color32::from_rgb(0xb6, 0xd0, 0xd2),
    item_title: Color32::from_rgb(0xc1, 0xd6, 0xd7),
    item_title_selected: Color32::from_rgb(0x9c, 0xbf, 0xc1),
    item_edge: Color32::from_rgb(0x93, 0xb4, 0xb6),
    item_edge_selected: Color32::from_rgb(0x3b, 0x5f, 0x62),
    wave: Color32::from_rgb(0x3b, 0x62, 0x65),
    wave_muted: Color32::from_rgb(0xa2, 0xa3, 0x9e),
    item_muted: Color32::from_rgb(0xe4, 0xe4, 0xe1),
    envelope: Color32::from_rgb(0x7b, 0x57, 0xe0),
    envelope_lane: Color32::from_rgb(0xef, 0xec, 0xf8),
    fx_panel: Color32::from_rgb(0xf1, 0xee, 0xf7),
    screen: Color32::from_rgb(0xf7, 0xf7, 0xf5),
    screen_grid: Color32::from_rgb(0xe4, 0xe4, 0xe1),
    bands: [
        Color32::from_rgb(0xd9, 0x59, 0x1f),
        Color32::from_rgb(0x00, 0x8f, 0x74),
        Color32::from_rgb(0xb9, 0x7f, 0x00),
        Color32::from_rgb(0x1f, 0x6f, 0xcb),
        Color32::from_rgb(0xd6, 0x45, 0x7f),
        Color32::from_rgb(0x00, 0x8a, 0x17),
        Color32::from_rgb(0x6a, 0x4c, 0xe2),
        Color32::from_rgb(0xdc, 0x3c, 0x3d),
    ],
    on_band: Color32::from_rgb(0xff, 0xff, 0xff),

    cursor: Color32::from_rgb(0x24, 0x25, 0x23),
    playhead: Color32::from_rgb(0x1f, 0x9a, 0x53),
    marker: Color32::from_rgb(0xc9, 0x8a, 0x12),
    accent: Color32::from_rgb(0x53, 0x72, 0x74),
    accent_tint: Color32::from_rgb(0xe7, 0xee, 0xee),
    ghost: Color32::from_rgb(0xd0, 0x3f, 0x9b),
    time_sel: Color32::from_rgb(0x2a, 0x9f, 0xa8),

    ok: Color32::from_rgb(0x1f, 0x9a, 0x53),
    warning: Color32::from_rgb(0xb9, 0x77, 0x0e),
    error: Color32::from_rgb(0xd9, 0x2d, 0x2d),
    ok_fill: Color32::from_rgb(0xea, 0xf6, 0xee),
    ok_edge: Color32::from_rgb(0xb9, 0xdf, 0xc6),
    warn_fill: Color32::from_rgb(0xfc, 0xf4, 0xe3),
    warn_edge: Color32::from_rgb(0xec, 0xd5, 0xa1),
    bad_fill: Color32::from_rgb(0xfc, 0xec, 0xec),
    bad_edge: Color32::from_rgb(0xf0, 0xc2, 0xc2),
    info_fill: Color32::from_rgb(0xee, 0xf3, 0xf3),
    info_edge: Color32::from_rgb(0xcf, 0xdf, 0xe0),
    code_fill: Color32::from_rgb(0xef, 0xef, 0xed),

    tile: Color32::from_rgb(0xff, 0xff, 0xff),
    tile_pressed: Color32::from_rgb(0xe1, 0xe1, 0xdf),
    rail: Color32::from_rgb(0xeb, 0xeb, 0xea),
    border: Color32::from_rgb(0xe6, 0xe6, 0xe4),
    glass: Color32::from_rgba_premultiplied(0xff, 0xff, 0xff, 0xd6),
    glass_edge: Color32::from_rgba_premultiplied(0xff, 0xff, 0xff, 0xd9),
    shadow: Shadow {
        offset: [0, 2],
        blur: 9,
        spread: 0,
        color: Color32::from_rgba_premultiplied(0x02, 0x02, 0x02, 0x18),
    },
    shadow_raised: Shadow {
        offset: [0, 8],
        blur: 26,
        spread: 0,
        color: Color32::from_rgba_premultiplied(0x04, 0x04, 0x04, 0x22),
    },
};

/// Тема окна сейчас: светлая или тёмная. Одна на все окна программы; её ставит
/// [`Look::follow`] в начале каждого кадра, а тесты снимков — сами.
static LIGHT_ON: AtomicBool = AtomicBool::new(false);

/// Цвета темы, которая стоит сейчас.
pub fn palette() -> &'static Palette {
    if LIGHT_ON.load(Ordering::Relaxed) {
        &LIGHT
    } else {
        &DARK
    }
}

/// Сейчас светлая тема.
pub fn is_light() -> bool {
    LIGHT_ON.load(Ordering::Relaxed)
}

/// Поставить светлую или тёмную тему цветам окна. Сами виджеты egui берут вид из
/// `ctx.theme()`; этим ставится остальное — то, что окно рисует само.
pub fn set_light(light: bool) {
    LIGHT_ON.store(light, Ordering::Relaxed);
}

macro_rules! colours {
    ($($name:ident),* $(,)?) => {
        $(
            #[doc = concat!("Цвет `", stringify!($name), "` темы, которая стоит сейчас (см. [`Palette`]).")]
            pub fn $name() -> Color32 {
                palette().$name
            }
        )*
    };
}

colours!(
    window,
    panel,
    panel_edge,
    bar,
    tracks,
    track_panel,
    panel_selected,
    master_panel,
    strip,
    ruler,
    ruler_band,
    tick,
    lane,
    lane_selected,
    lane_line,
    text,
    text_dim,
    text_faint,
    ink,
    on_accent,
    button,
    tool,
    button_hover,
    button_down,
    toggle_on,
    mute_on,
    solo_on,
    fx_on,
    record,
    well,
    thumb,
    thumb_hover,
    knob,
    knob_edge,
    field_edge,
    field,
    item,
    item_selected,
    item_title,
    item_title_selected,
    item_edge,
    item_edge_selected,
    wave,
    wave_muted,
    item_muted,
    envelope,
    envelope_lane,
    fx_panel,
    screen,
    screen_grid,
    on_band,
    cursor,
    playhead,
    marker,
    accent,
    accent_tint,
    ghost,
    time_sel,
    ok,
    warning,
    error,
    ok_fill,
    ok_edge,
    warn_fill,
    warn_edge,
    bad_fill,
    bad_edge,
    info_fill,
    info_edge,
    code_fill,
    tile,
    tile_pressed,
    rail,
    border,
    glass,
    glass_edge,
);

/// Цвет полосы эквалайзера с номером `index` (с нуля) в теме, которая стоит сейчас. Своих цветов
/// восемь; полосы дальше — серые: девятый цвет уже не отличить от первых, полосу узнают по номеру.
pub fn band(index: usize) -> Color32 {
    palette().band(index)
}

impl Palette {
    /// Цвет полосы эквалайзера с номером `index` (с нуля) в этой теме, см. [`band`].
    pub fn band(&self, index: usize) -> Color32 {
        self.bands.get(index).copied().unwrap_or(self.text_dim)
    }
}

/// Скругление кнопок и полей, как у плиток MChat (12 точек).
pub const RADIUS: u8 = 10;
/// Скругление карточек, окон поверх экрана и стеклянных панелей (16 точек).
pub const RADIUS_CARD: u8 = 14;

/// Тень под плиткой.
pub fn shadow() -> Shadow {
    palette().shadow
}

/// Тень под поднятой плиткой: окно поверх экрана, всплывающее меню, подсказка.
pub fn shadow_raised() -> Shadow {
    palette().shadow_raised
}

/// Белая плитка с мягкой тенью: карточка на «земле». В тёмной теме у плитки ещё тонкая светлая
/// кайма — без неё край тёмной плитки теряется.
pub fn tile_frame() -> Frame {
    let p = palette();
    Frame::NONE
        .fill(p.tile)
        .stroke(if p.light {
            Stroke::NONE
        } else {
            Stroke::new(1.0, Color32::from_white_alpha(12))
        })
        .corner_radius(RADIUS_CARD)
        .shadow(p.shadow)
        .inner_margin(Margin::symmetric(16, 14))
}

/// Стеклянная панель: полупрозрачная, со светлой каймой и мягкой тенью (шапка сайта Malitta).
/// Размывать то, что под стеклом, egui не умеет; под панелями окна ровная «земля», и стекло на
/// ней выглядит так же, как размытое.
pub fn glass_frame() -> Frame {
    let p = palette();
    Frame::NONE
        .fill(p.glass)
        .stroke(Stroke::new(1.0, p.glass_edge))
        .corner_radius(RADIUS_CARD)
        .shadow(Shadow {
            offset: [0, 4],
            blur: 18,
            ..p.shadow
        })
}

/// Карточка, которую можно нажать (режим занятий, задание): белая плитка, под мышью тень
/// глубже, а сама карточка чуть приподнимается, как `.tile-card` в MChat. Высота места под
/// карточкой не меняется: поднимается только рисунок.
pub fn card_frame(hovered: bool) -> Frame {
    let p = palette();
    let lift: i8 = if hovered { 2 } else { 0 };
    tile_frame()
        .shadow(if hovered { p.shadow_raised } else { p.shadow })
        .outer_margin(Margin {
            left: 0,
            right: 0,
            top: 2 - lift,
            bottom: lift,
        })
}

/// Кружок выбора с точкой цвета акцента, как переключатели MChat.
pub fn radio(ui: &mut egui::Ui, checked: bool, text: impl Into<egui::WidgetText>) -> egui::Response {
    ui.scope(|ui| {
        accent_marks(ui, checked);
        ui.radio(checked, text)
    })
    .inner
}

/// Флажок с галочкой цвета акцента.
pub fn checkbox(ui: &mut egui::Ui, checked: &mut bool, text: impl Into<egui::WidgetText>) -> egui::Response {
    let on = *checked;
    ui.scope(|ui| {
        accent_marks(ui, on);
        ui.checkbox(checked, text)
    })
    .inner
}

/// Точка кружка и галочка флажка — цветом акцента, у выбранного и рамка акцентом. Подпись egui
/// пишет цветом текста окна, его это не трогает.
fn accent_marks(ui: &mut egui::Ui, on: bool) {
    let accent = accent();
    let widgets = &mut ui.visuals_mut().widgets;
    for w in [&mut widgets.inactive, &mut widgets.hovered, &mut widgets.active] {
        w.fg_stroke.color = accent;
        if on {
            w.bg_stroke = Stroke::new(1.5, accent);
        }
    }
}

/// Плашка своего цвета: подсказка, «сдано», предупреждение, ошибка.
pub fn notice_frame(fill: Color32, edge: Color32) -> Frame {
    Frame::NONE
        .fill(fill)
        .stroke(Stroke::new(1.0, edge))
        .corner_radius(RADIUS + 2)
        .inner_margin(Margin::symmetric(14, 10))
}

/// Главная кнопка: заливка акцентом, текст белый в светлой теме и тёмный в тёмной.
pub fn primary_button<'a>(text: impl Into<egui::WidgetText>) -> egui::Button<'a> {
    let text = match text.into() {
        egui::WidgetText::Text(text) => egui::WidgetText::RichText(Arc::new(egui::RichText::new(text))),
        other => other,
    };
    let text = match text {
        egui::WidgetText::RichText(rich) => {
            egui::WidgetText::RichText(Arc::new((*rich).clone().color(on_accent())))
        }
        other => other,
    };
    egui::Button::new(text).fill(accent()).stroke(Stroke::NONE)
}

/// Имя семейства с полужирным начертанием: заголовки и имена дорожек.
pub const STRONG: &str = "strong";
/// Имя семейства с жирным начертанием: крупные заголовки экранов.
pub const HEAVY: &str = "heavy";

pub fn strong(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(STRONG.into()))
}

/// Жирный шрифт крупного заголовка («MixPilot» на первом экране), как заголовки Malitta.
pub fn heavy(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(HEAVY.into()))
}

/// У Tilda Sans буквы на глаз мельче, чем у прежнего Inter того же кегля: высота строчных у неё
/// 0,44 кегля против 0,55. Буквы рисуются чуть крупнее кегля, чтобы текст читался как раньше, а
/// строки и кнопки остались прежней высоты.
const TILDA_SCALE: f32 = 1.12;

/// Шрифт Tilda Sans (бренд Malitta, лицензия SIL OFL 1.1) вшит в программу: окно выглядит
/// одинаково на любом компьютере. Стрелки и знаки, которых в нём нет, берутся из Inter, а значки и
/// совсем редкие знаки — из шрифтов, которые идут с библиотекой интерфейса.
fn fonts() -> FontDefinitions {
    let tweak = egui::FontTweak {
        scale: TILDA_SCALE,
        ..Default::default()
    };
    let font = |bytes: &'static [u8]| Arc::new(FontData::from_static(bytes).tweak(tweak.clone()));
    let mut fonts = FontDefinitions::default();
    fonts.font_data.insert(
        "tilda".into(),
        font(include_bytes!("../assets/fonts/TildaSans-Regular.ttf")),
    );
    fonts.font_data.insert(
        "tilda-semibold".into(),
        font(include_bytes!("../assets/fonts/TildaSans-Semibold.ttf")),
    );
    fonts.font_data.insert(
        "tilda-bold".into(),
        font(include_bytes!("../assets/fonts/TildaSans-Bold.ttf")),
    );
    // стрелок, треугольников и галочек в Tilda Sans нет: их рисует Inter, прежний шрифт окон
    fonts.font_data.insert(
        "inter".into(),
        Arc::new(FontData::from_static(include_bytes!(
            "../assets/fonts/Inter-Regular.otf"
        ))),
    );
    let proportional = fonts.families.entry(FontFamily::Proportional).or_default();
    proportional.insert(0, "tilda".into());
    proportional.insert(1, "inter".into());
    let rest = proportional.clone();
    let family = |first: &str| {
        let mut family = vec![first.to_owned()];
        family.extend(rest.iter().cloned());
        family
    };
    fonts
        .families
        .insert(FontFamily::Name(STRONG.into()), family("tilda-semibold"));
    fonts
        .families
        .insert(FontFamily::Name(HEAVY.into()), family("tilda-bold"));
    fonts
}

/// Кегль обычного текста при этом стиле.
pub fn body_size(style: &egui::Style) -> f32 {
    TextStyle::Body.resolve(style).size
}

/// Сделать всё, что рисуется с этим стилем, в `k` раз крупнее: текст, отступы, кнопки, кружки
/// выбора. Так панель урока бывает крупнее остального окна. Отступы и размеры остаются целыми:
/// иначе края виджетов легли бы между точками экрана и расплылись.
pub fn enlarge(style: &mut egui::Style, k: f32) {
    for font in style.text_styles.values_mut() {
        font.size *= k;
    }
    let spacing = &mut style.spacing;
    spacing.item_spacing = (spacing.item_spacing * k).round();
    spacing.button_padding = (spacing.button_padding * k).round();
    spacing.interact_size = (spacing.interact_size * k).round();
    spacing.indent = (spacing.indent * k).round();
    spacing.icon_width = (spacing.icon_width * k).round();
    spacing.icon_width_inner = (spacing.icon_width_inner * k).round();
    spacing.icon_spacing = (spacing.icon_spacing * k).round();
}

/// Вид виджетов egui в теме `p`: кнопки — плитки, поля — белые с тонкой рамкой, выбранное —
/// подложкой акцента.
fn visuals(p: &Palette) -> Visuals {
    let mut visuals = if p.light {
        Visuals::light()
    } else {
        Visuals::dark()
    };
    let radius = CornerRadius::same(RADIUS);
    let widget = |fill: Color32, edge: Color32, text: Color32| WidgetVisuals {
        bg_fill: fill,
        weak_bg_fill: fill,
        bg_stroke: Stroke::new(1.0, edge),
        corner_radius: radius,
        fg_stroke: Stroke::new(1.0, text),
        expansion: 0.0,
    };
    let edge = if p.light { p.field_edge } else { p.border };
    let hover_edge = if p.light {
        Color32::from_rgb(0xc6, 0xd6, 0xd7)
    } else {
        Color32::from_rgb(0x55, 0x55, 0x50)
    };
    visuals.widgets = Widgets {
        noninteractive: WidgetVisuals {
            bg_stroke: Stroke::new(1.0, p.border),
            ..widget(p.panel, p.border, p.text)
        },
        inactive: widget(p.button, edge, p.text),
        hovered: widget(p.button_hover, hover_edge, p.text),
        active: widget(p.button_down, p.button_down, p.text),
        open: widget(p.button_hover, hover_edge, p.text),
    };
    visuals.selection = Selection {
        bg_fill: if p.light {
            Color32::from_rgb(0xc9, 0xdb, 0xdc)
        } else {
            Color32::from_rgb(0x3d, 0x5c, 0x5f)
        },
        stroke: Stroke::new(1.0, p.accent),
    };
    visuals.override_text_color = Some(p.text);
    visuals.hyperlink_color = if p.light {
        Color32::from_rgb(0x45, 0x60, 0x62)
    } else {
        p.accent
    };
    visuals.faint_bg_color = if p.light {
        Color32::from_rgb(0xf8, 0xf8, 0xf7)
    } else {
        Color32::from_rgb(0x2a, 0x2a, 0x27)
    };
    visuals.extreme_bg_color = if p.light { Color32::WHITE } else { p.well };
    visuals.text_edit_bg_color = Some(if p.light { Color32::WHITE } else { p.well });
    visuals.code_bg_color = p.code_fill;
    visuals.warn_fg_color = p.warning;
    visuals.error_fg_color = p.error;
    visuals.window_corner_radius = CornerRadius::same(RADIUS_CARD + 2);
    visuals.window_shadow = p.shadow_raised;
    visuals.window_fill = p.tile;
    visuals.window_stroke = Stroke::new(
        1.0,
        if p.light {
            p.border
        } else {
            Color32::from_rgb(0x3a, 0x3a, 0x36)
        },
    );
    visuals.window_highlight_topmost = false;
    visuals.menu_corner_radius = CornerRadius::same(RADIUS_CARD);
    visuals.panel_fill = p.panel;
    visuals.popup_shadow = Shadow {
        offset: [0, 6],
        blur: 20,
        ..p.shadow_raised
    };
    visuals.slider_trailing_fill = true;
    visuals.handle_shape = egui::style::HandleShape::Circle;
    visuals.striped = false;
    visuals
}

/// Настроить вид окна: шрифты и обе темы. Вызывается один раз при запуске; какая тема стоит,
/// решает [`Look`].
pub fn apply(ctx: &egui::Context) {
    ctx.set_fonts(fonts());
    for (theme, palette) in [(Theme::Dark, &DARK), (Theme::Light, &LIGHT)] {
        ctx.style_mut_of(theme, |style| {
            style.text_styles = [
                (TextStyle::Small, FontId::proportional(11.5)),
                (TextStyle::Body, FontId::proportional(13.5)),
                (TextStyle::Button, FontId::proportional(13.5)),
                (TextStyle::Heading, strong(17.0)),
                (TextStyle::Monospace, FontId::monospace(13.0)),
            ]
            .into();
            style.spacing.item_spacing = egui::vec2(6.0, 6.0);
            style.spacing.button_padding = egui::vec2(9.0, 4.0);
            style.spacing.interact_size.y = 24.0;
            style.spacing.menu_margin = Margin::same(6);
            style.visuals = visuals(palette);
        });
    }
    set_light(ctx.theme() == Theme::Light);
}

/// Какую тему выбрал человек.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Choice {
    /// Как в Windows: светлая или тёмная, что стоит в системе.
    System,
    /// Светлая — так окна MixPilot открываются, пока человек не выбрал другое.
    #[default]
    Light,
    Dark,
}

impl Choice {
    pub const ALL: [Choice; 3] = [Choice::System, Choice::Light, Choice::Dark];

    /// Слово в файле с выбором.
    pub fn word(self) -> &'static str {
        match self {
            Choice::System => "system",
            Choice::Light => "light",
            Choice::Dark => "dark",
        }
    }

    /// Выбор по слову из файла; незнакомое слово — светлая, как без выбора.
    pub fn from_word(word: &str) -> Choice {
        match word {
            "system" => Choice::System,
            "dark" => Choice::Dark,
            _ => Choice::Light,
        }
    }

    /// Как выбор называется на экране (как в настройках MChat).
    pub fn title(self) -> &'static str {
        match self {
            Choice::System => "Как в системе",
            Choice::Light => "Светлая",
            Choice::Dark => "Тёмная",
        }
    }

    fn preference(self) -> ThemePreference {
        match self {
            Choice::System => ThemePreference::System,
            Choice::Light => ThemePreference::Light,
            Choice::Dark => ThemePreference::Dark,
        }
    }
}

/// Имя файла с выбором темы.
const CHOICE_FILE: &str = "theme.json";

/// Где лежит выбор темы: один файл на все окна MixPilot этого пользователя, рядом с их папками
/// (`%LOCALAPPDATA%\MixPilot\theme.json`, на Mac `~/Library/Application Support/MixPilot`). `None` —
/// такой папки нет, и выбор не запоминается.
pub fn choice_file(env: &dyn Fn(&str) -> Option<String>) -> Option<PathBuf> {
    choice_file_for(Os::HERE, env)
}

fn choice_file_for(os: Os, env: &dyn Fn(&str) -> Option<String>) -> Option<PathBuf> {
    let folder = if os == Os::Unix { "mixpilot" } else { "MixPilot" };
    Some(os.user_data(env)?.join(folder).join(CHOICE_FILE))
}

/// Прочитать выбор темы. Нет файла или он испорчен — светлая, как без выбора.
pub fn load_choice(file: &Path) -> Choice {
    std::fs::read_to_string(file)
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .and_then(|value| value.get("theme").and_then(Value::as_str).map(Choice::from_word))
        .unwrap_or_default()
}

/// Записать выбор темы: сначала во временный файл рядом, потом на место.
pub fn save_choice(file: &Path, choice: Choice) -> std::io::Result<()> {
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let partial = file.with_extension("json.part");
    std::fs::write(&partial, format!("{:#}\n", json!({ "theme": choice.word() })))?;
    std::fs::rename(&partial, file)
}

/// Как часто окно заглядывает в файл с выбором: другое окно MixPilot могло сменить тему.
const RECHECK: Duration = Duration::from_secs(1);

/// Тема окна: что выбрал человек, где это записано, и какая тема стоит сейчас.
pub struct Look {
    file: Option<PathBuf>,
    choice: Choice,
    checked: Instant,
    stamp: Option<SystemTime>,
}

impl Look {
    /// Тема из файла `file` (или светлая, если файла нет). Ставит её окну сразу.
    pub fn new(ctx: &egui::Context, file: Option<PathBuf>) -> Look {
        let stamp = file.as_deref().and_then(modified);
        let choice = file.as_deref().map(load_choice).unwrap_or_default();
        ctx.set_theme(choice.preference());
        set_light(ctx.theme() == Theme::Light);
        Look {
            file,
            choice,
            checked: Instant::now(),
            stamp,
        }
    }

    pub fn choice(&self) -> Choice {
        self.choice
    }

    /// Человек выбрал тему: поставить и запомнить для всех окон MixPilot.
    pub fn choose(&mut self, ctx: &egui::Context, choice: Choice) {
        self.choice = choice;
        ctx.set_theme(choice.preference());
        set_light(ctx.theme() == Theme::Light);
        if let Some(file) = &self.file {
            let _ = save_choice(file, choice);
            self.stamp = modified(file);
        }
    }

    /// В начале кадра: тема из системы или из другого окна MixPilot, «земля» под панелями.
    pub fn follow(&mut self, ctx: &egui::Context) {
        if self.checked.elapsed() >= RECHECK {
            self.checked = Instant::now();
            if let Some(file) = &self.file {
                let stamp = modified(file);
                if stamp != self.stamp {
                    self.stamp = stamp;
                    let choice = load_choice(file);
                    if choice != self.choice {
                        self.choice = choice;
                        ctx.set_theme(choice.preference());
                    }
                }
            }
            // окно, которое ждёт, перерисуется, когда тема сменится в другом окне
            ctx.request_repaint_after(RECHECK);
        }
        set_light(ctx.theme() == Theme::Light);
        ctx.layer_painter(egui::LayerId::background())
            .rect_filled(ctx.content_rect(), 0.0, window());
    }
}

fn modified(file: &Path) -> Option<SystemTime> {
    std::fs::metadata(file).and_then(|meta| meta.modified()).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env<'a>(pairs: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> Option<String> + 'a {
        move |name| {
            pairs
                .iter()
                .find(|(key, _)| *key == name)
                .map(|(_, value)| value.to_string())
        }
    }

    #[test]
    fn the_choice_lives_next_to_the_windows_folders() {
        assert_eq!(
            choice_file_for(
                Os::Windows,
                &env(&[("LOCALAPPDATA", r"C:\Users\Аня\AppData\Local")])
            ),
            Some(
                PathBuf::from(r"C:\Users\Аня\AppData\Local")
                    .join("MixPilot")
                    .join("theme.json")
            )
        );
        assert_eq!(
            choice_file_for(Os::Unix, &env(&[("HOME", "/h")])),
            Some(PathBuf::from("/h/.local/state/mixpilot/theme.json"))
        );
        assert_eq!(
            choice_file_for(Os::MacOs, &env(&[("HOME", "/Users/anya")])),
            Some(PathBuf::from(
                "/Users/anya/Library/Application Support/MixPilot/theme.json"
            ))
        );
        assert_eq!(choice_file_for(Os::Windows, &env(&[("LOCALAPPDATA", " ")])), None);
    }

    #[test]
    fn the_choice_is_saved_and_read_back() {
        let dir = std::env::temp_dir().join(format!("mixpilot-ui-theme-{}", std::process::id()));
        let file = dir.join("deep").join("theme.json");
        assert_eq!(load_choice(&file), Choice::Light, "файла ещё нет — светлая");
        for choice in Choice::ALL {
            save_choice(&file, choice).unwrap();
            assert_eq!(load_choice(&file), choice);
        }
        std::fs::write(&file, "{ not json").unwrap();
        assert_eq!(load_choice(&file), Choice::Light, "испорченный файл — светлая");
        std::fs::write(&file, r#"{"theme": "sepia"}"#).unwrap();
        assert_eq!(load_choice(&file), Choice::Light, "незнакомое слово — светлая");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn words_go_both_ways() {
        for choice in Choice::ALL {
            assert_eq!(Choice::from_word(choice.word()), choice);
        }
    }

    /// Текст читается на своём фоне в обеих темах: контраст не ниже 4,5 : 1 у основного и
    /// приглушённого текста, не ниже 3 : 1 у самого бледного.
    #[test]
    fn text_reads_on_its_background_in_both_themes() {
        fn luminance(c: Color32) -> f64 {
            let f = |v: u8| {
                let v = f64::from(v) / 255.0;
                if v <= 0.040_45 {
                    v / 12.92
                } else {
                    ((v + 0.055) / 1.055).powf(2.4)
                }
            };
            0.2126 * f(c.r()) + 0.7152 * f(c.g()) + 0.0722 * f(c.b())
        }
        fn contrast(a: Color32, b: Color32) -> f64 {
            let (a, b) = (luminance(a), luminance(b));
            (a.max(b) + 0.05) / (a.min(b) + 0.05)
        }
        for p in [&DARK, &LIGHT] {
            for back in [p.window, p.panel, p.tile] {
                assert!(contrast(p.text, back) >= 7.0, "текст, светлая: {}", p.light);
                assert!(
                    contrast(p.text_dim, back) >= 4.5,
                    "приглушённый, светлая: {}",
                    p.light
                );
                assert!(
                    contrast(p.text_faint, back) >= 3.0,
                    "бледный, светлая: {}",
                    p.light
                );
            }
            assert!(
                contrast(p.on_accent, p.accent) >= 4.0,
                "текст на акценте, светлая: {}",
                p.light
            );
            assert!(
                contrast(p.ink, p.solo_on) >= 4.5,
                "текст на соло, светлая: {}",
                p.light
            );
            for color in [p.ok, p.warning, p.error] {
                assert!(
                    contrast(color, p.panel) >= 2.5,
                    "цвет состояния, светлая: {}",
                    p.light
                );
            }
            // полосы эквалайзера видны на экране графика, цифра на ручке полосы читается
            for (k, color) in p.bands.iter().enumerate() {
                assert!(
                    contrast(*color, p.screen) >= 3.0,
                    "полоса {} на экране, светлая: {}",
                    k + 1,
                    p.light
                );
                assert!(
                    contrast(p.on_band, *color) >= 3.0,
                    "цифра на полосе {}, светлая: {}",
                    k + 1,
                    p.light
                );
            }
            assert!(
                contrast(p.text_dim, p.screen) >= 4.5 && contrast(p.text_faint, p.screen) >= 3.0,
                "подписи на экране графика, светлая: {}",
                p.light
            );
        }
    }

    #[test]
    fn bands_past_the_eighth_are_grey() {
        for p in [&DARK, &LIGHT] {
            assert_eq!(p.band(0), p.bands[0]);
            assert_eq!(p.band(7), p.bands[7]);
            assert_eq!(p.band(8), p.text_dim);
            assert_eq!(p.band(15), p.text_dim);
        }
    }
}
