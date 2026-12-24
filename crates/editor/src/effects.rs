//! Окно эффектов дорожки или мастера (FX): слева цепочка эффектов, справа настройки выбранного.
//!
//! У каждого эффекта сверху экран, как на цифровом пульте: у эквалайзера кривая с цветными
//! полосами и ручками на ней, у гейта, компрессора и лимитера график «вход и выход» с точкой
//! уровня, у де-эссера полоса, которую он убавляет, у шумоподавления отпечаток шума, у
//! ревербератора затухание отзвука. Под экраном ручки-крутилки, под каждой — поле с её числом.
//!
//! Числа в окне крутят, тянут или набирают, как громкость дорожки: пока жест идёт, изменение
//! видно и слышно, а в историю оно ложится одним шагом, когда жест кончился. Escape бросает его.

mod screens;

use crate::editor::{capitalize, db_text, seconds_text, Editor};
use crate::theme;
use crate::timeline::{parse_db, HEADER_WIDTH};
use egui::{
    pos2, vec2, Align, Align2, Button, DragValue, Grid, Id, Key, Layout, Pos2, Rect, Response, RichText,
    Role, ScrollArea, Sense, Shape, Stroke, Ui, Vec2, WidgetInfo,
};
use mixpilot_editor_audio::{
    deesser_listen_hz, deesser_response_db, equalizer_response, reverb_top_decay, Coefficients,
};
use mixpilot_editor_core::effect::{
    hertz_text, percent_text, ratio_text, seconds_text as secs_text, BANDS_MAX, BAND_GAIN_MAX_DB,
    COMP_KNEE_MAX_DB, COMP_MAKEUP_MAX_DB, COMP_MAKEUP_MIN_DB, COMP_RATIO_MAX, COMP_THRESHOLD_MIN_DB,
    DEESSER_FREQ_MAX, DEESSER_FREQ_MIN, DEESSER_RANGE_MAX_DB, DEESSER_THRESHOLD_MIN_DB, FREQ_MAX, FREQ_MIN,
    GATE_RANGE_MAX_DB, GATE_THRESHOLD_MIN_DB, LIMITER_CEILING_MIN_DB, LIMITER_GAIN_MAX_DB,
    NOISE_THRESHOLD_MAX_DB, REDUCTION_MAX_DB, REVERB_DAMPING_MIN, REVERB_DECAY_MAX, REVERB_DECAY_MIN,
    REVERB_LOW_CUT_MAX, REVERB_PREDELAY_MAX_MS, WIDTH_MAX, WIDTH_MIN,
};
use mixpilot_editor_core::{
    format_clock, Action, Band, BandKind, ChainOf, Compressor, DeEsser, Denoise, Effect, EffectKind,
    EffectType, Equalizer, Gate, Limiter, Project, Reverb, ReverbKind,
};
use mixpilot_ui::graph::{self, FreqPlot};
use mixpilot_ui::knob::{self, Knob};
use screens::{BandView, Esses, Listen, Live, Print, Span, Squeeze, Tail, Transfer};
use std::ops::RangeInclusive;

/// Ширина цепочки эффектов слева.
const CHAIN_WIDTH: f32 = 290.0;
/// Сколько точек ширины окна эффектов, кроме цепочки и настроек: отступы, черта между ними, рамка
/// и поле до края экрана. Где цепочка с настройками рядом не помещаются, цепочка встаёт над
/// настройками.
const WINDOW_EXTRA_WIDTH: f32 = 64.0;
/// Сколько эффектов в строке цепочки, когда она над настройками.
const STRIP_COLUMNS: usize = 3;
/// Ширина настроек эффекта справа.
const SETTINGS_WIDTH: f32 = 600.0;
/// Экран эквалайзера.
const EQ_SCREEN: Vec2 = vec2(SETTINGS_WIDTH, 220.0);
/// Шкала экрана эквалайзера по громкости: от −24 до +24 дБ.
const GRAPH_DB: f32 = 24.0;
/// Сколько полос таблица эквалайзера показывает сразу: остальные прокручиваются.
const BAND_ROWS: usize = 6;
/// Высота строки таблицы полос вместе с промежутком.
const BAND_ROW: f32 = 26.0;
/// Экран шумоподавления.
const PRINT_SCREEN: Vec2 = vec2(SETTINGS_WIDTH, 170.0);
/// Сторона графика «вход и выход» гейта, компрессора и лимитера.
const LEVEL_SIDE: f32 = 250.0;
/// Экран де-эссера: рядом с ним два метра.
const ESSES_SCREEN: Vec2 = vec2(SETTINGS_WIDTH - 2.0 * (screens::METER_W + 8.0), 190.0);
/// Экраны ревербератора: затухание отзвука и его полоса.
const TAIL_SCREEN: Vec2 = vec2(SETTINGS_WIDTH, 170.0);
const SPAN_SCREEN: Vec2 = vec2(SETTINGS_WIDTH, 62.0);
/// Диаметр ручки настройки и ширина её места.
const DIAL: f32 = 48.0;
const DIAL_CELL: f32 = 92.0;
/// Низ шкалы метров сжатия, дБ.
const SQUEEZE_MOST_DB: f32 = 20.0;

/// Окно эффектов. Чья цепочка в нём открыта и какой эффект выбран, помнит редактор: окно только
/// показывает их и переводит щелчки в его команды.
#[derive(Default)]
pub struct EffectsWindow {
    /// Изменение, которое сейчас тянут или набирают, и поле, в котором это делают.
    pending: Option<(Id, Action)>,
    /// Поле с изменением нарисовано в этом кадре: если нет, его жест брошен.
    pending_seen: bool,
    /// Ручка, которую тянут на экране: номер полосы эквалайзера (у де-эссера ручка одна).
    handle: Option<usize>,
    /// Полоса эквалайзера, над ручкой которой стоит указатель: её строка в таблице подсвечена.
    hot_handle: Option<usize>,
    /// Полоса, над строкой которой стоит указатель: её ручка на экране подсвечена.
    hot_row: Option<usize>,
}

/// Как показывать и читать число в поле.
struct Field {
    range: RangeInclusive<f32>,
    speed: f64,
    text: fn(f64) -> String,
    parse: fn(&str) -> Option<f64>,
}

fn decibels(value: f64) -> String {
    format!("{} дБ", db_text(value as f32))
}

/// Глубина: без знака, она всегда вниз.
fn depth(value: f64) -> String {
    format!("{} дБ", db_text(value as f32).trim_start_matches('+'))
}

fn millis(value: f64) -> String {
    if value < 10.0 {
        format!("{value:.1} мс").replace('.', ",")
    } else {
        format!("{} мс", value.round())
    }
}

fn octaves(value: f64) -> String {
    format!("{value:.2} окт").replace('.', ",")
}

/// Частота в поле: точнее, чем в подписях, чтобы было видно, как она меняется под мышью.
fn hertz_field(value: f64) -> String {
    if value < 1000.0 {
        format!("{} Гц", value.round())
    } else if value < 10_000.0 {
        format!("{:.2} кГц", value / 1000.0).replace('.', ",")
    } else {
        format!("{:.1} кГц", value / 1000.0).replace('.', ",")
    }
}

/// Прочитать набранную частоту: «100», «100 Гц», «2,87 кГц», «2.87k», «3к».
pub fn parse_hertz(text: &str) -> Option<f64> {
    let text = text.trim().to_lowercase().replace(',', ".").replace(' ', "");
    let (number, scale) = if let Some(rest) = text
        .strip_suffix("кгц")
        .or_else(|| text.strip_suffix("khz"))
        .or_else(|| text.strip_suffix('к'))
        .or_else(|| text.strip_suffix('k'))
    {
        (rest, 1000.0)
    } else {
        let rest = text
            .strip_suffix("гц")
            .or_else(|| text.strip_suffix("hz"))
            .unwrap_or(&text);
        (rest, 1.0)
    };
    let value: f64 = number.parse().ok()?;
    value.is_finite().then_some(value * scale)
}

fn ratio_field(value: f64) -> String {
    ratio_text(value as f32)
}

/// Прочитать набранное отношение: «3», «3:1», «2,5 : 1».
pub fn parse_ratio(text: &str) -> Option<f64> {
    let text = text.trim().replace(',', ".").replace(' ', "");
    let value: f64 = text.split(':').next()?.parse().ok()?;
    value.is_finite().then_some(value)
}

fn seconds_field(value: f64) -> String {
    secs_text(value as f32)
}

/// Прочитать набранное время: «2,2», «2.2 с», «800 мс».
pub fn parse_seconds(text: &str) -> Option<f64> {
    let text = text.trim().to_lowercase().replace(',', ".").replace(' ', "");
    let (number, scale) = if let Some(rest) = text.strip_suffix("мс").or_else(|| text.strip_suffix("ms")) {
        (rest, 0.001)
    } else {
        let rest = text
            .strip_suffix("сек")
            .or_else(|| text.strip_suffix('с'))
            .or_else(|| text.strip_suffix('s'))
            .unwrap_or(&text);
        (rest, 1.0)
    };
    let value: f64 = number.parse().ok()?;
    value.is_finite().then_some(value * scale)
}

fn percent_field(value: f64) -> String {
    percent_text(value as f32)
}

/// Прочитать набранную долю: «20», «20 %», «12,5%». В проекте она хранится числом от 0 до 1.
pub fn parse_percent(text: &str) -> Option<f64> {
    let text = text.trim().replace(',', ".").replace(' ', "");
    let value: f64 = text.strip_suffix('%').unwrap_or(&text).parse().ok()?;
    value.is_finite().then_some(value / 100.0)
}

const FREQ: Field = Field {
    range: FREQ_MIN..=FREQ_MAX,
    speed: 1.0,
    text: hertz_field,
    parse: parse_hertz,
};

const BAND_GAIN: Field = Field {
    range: -BAND_GAIN_MAX_DB..=BAND_GAIN_MAX_DB,
    speed: 0.1,
    text: decibels,
    parse: parse_db,
};

const WIDTH: Field = Field {
    range: WIDTH_MIN..=WIDTH_MAX,
    speed: 0.01,
    text: octaves,
    parse: parse_db,
};

// ---------------------------------------------------------------- ручки

/// Как положение ручки переходит в число.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Taper {
    /// Ровно: на середине хода — середина между краями. Для децибел и долей.
    Even,
    /// По октавам: на середине хода — среднее геометрическое краёв. Для частот и времён.
    Octaves,
    /// С разгоном от нижнего края: у него шаг мелкий, к верхнему — крупный. Для времён, которые
    /// начинаются с нуля.
    Square,
}

impl Taper {
    /// Доля хода ручки, на которой стоит число `value`.
    fn share(self, value: f32, range: &RangeInclusive<f32>) -> f32 {
        let (min, max) = (*range.start(), *range.end());
        let value = value.clamp(min, max);
        match self {
            Taper::Even => (value - min) / (max - min),
            Taper::Octaves => (value / min).ln() / (max / min).ln(),
            Taper::Square => ((value - min) / (max - min)).sqrt(),
        }
    }

    /// Число на доле хода ручки.
    fn value(self, share: f32, range: &RangeInclusive<f32>) -> f32 {
        let (min, max) = (*range.start(), *range.end());
        let share = share.clamp(0.0, 1.0);
        match self {
            Taper::Even => min + share * (max - min),
            Taper::Octaves => min * (max / min).powf(share),
            Taper::Square => min + share * share * (max - min),
        }
    }
}

/// Шаги, до которых округляется число с ручки: `fine` — ручку ведут с Shift.
fn db_step(value: f32, fine: bool) -> f32 {
    let steps = if fine { 10.0 } else { 2.0 };
    (value * steps).round() / steps
}

fn ms_step(value: f32, fine: bool) -> f32 {
    if value < 10.0 {
        (value * 10.0).round() / 10.0
    } else if value < 100.0 || fine {
        value.round()
    } else {
        (value / 5.0).round() * 5.0
    }
}

/// Частота: три значащие цифры, с Shift — до герца.
fn hz_step(value: f32, fine: bool) -> f32 {
    if fine || value < 100.0 {
        return value.round();
    }
    let unit = 10f32.powf(value.log10().floor() - 2.0);
    (value / unit).round() * unit
}

fn ratio_step(value: f32, fine: bool) -> f32 {
    let steps = if fine || value < 4.0 { 10.0 } else { 2.0 };
    (value * steps).round() / steps
}

fn seconds_step(value: f32, fine: bool) -> f32 {
    let steps = if fine {
        100.0
    } else if value < 2.0 {
        20.0
    } else {
        10.0
    };
    (value * steps).round() / steps
}

fn percent_step(value: f32, _fine: bool) -> f32 {
    (value * 100.0).round() / 100.0
}

/// Ручка настройки эффекта и поле под ней.
struct Dial {
    /// Подпись над ручкой: «Порог».
    name: &'static str,
    /// Имя поля для экранного диктора и тестов: «Порог гейта». Ручку зовут так же, с добавкой
    /// «, ручка».
    label: &'static str,
    /// Как настройку зовут в других программах: для подсказки.
    english: &'static str,
    hint: &'static str,
    field: Field,
    taper: Taper,
    step: fn(f32, bool) -> f32,
    /// Куда ручку ставит двойной щелчок.
    reset: f32,
    /// Кольцо ручки растёт от этого числа в обе стороны: у усиления — от нуля.
    origin: Option<f32>,
}

fn level_field(range: RangeInclusive<f32>) -> Field {
    Field {
        range,
        speed: 0.2,
        text: decibels,
        parse: parse_db,
    }
}

fn depth_field(range: RangeInclusive<f32>) -> Field {
    Field {
        range,
        speed: 0.2,
        text: depth,
        parse: parse_db,
    }
}

fn time_field(range: RangeInclusive<f32>, speed: f64) -> Field {
    Field {
        range,
        speed,
        text: millis,
        parse: parse_db,
    }
}

fn hertz_dial_field(range: RangeInclusive<f32>) -> Field {
    Field {
        range,
        speed: 1.0,
        text: hertz_field,
        parse: parse_hertz,
    }
}

/// Ручки шумоподавления: глубина и порог.
fn denoise_dials() -> [Dial; 2] {
    let usual = Denoise::default();
    [
        Dial {
            name: "Глубина",
            label: "Глубина шумоподавления",
            english: "Reduction",
            hint: "Насколько тише станет шум. Глубже — тише фон, но голос может «булькать»",
            field: Field {
                range: 0.0..=REDUCTION_MAX_DB,
                speed: 0.1,
                text: depth,
                parse: parse_db,
            },
            taper: Taper::Even,
            step: db_step,
            reset: usual.reduction_db,
            origin: None,
        },
        Dial {
            name: "Порог",
            label: "Порог шумоподавления",
            english: "Threshold",
            hint: "На сколько выше отпечатка звук ещё считается шумом. Выше — уходит больше, вместе с \
                   тихими звуками речи; ниже — фон остаётся «пузырями»",
            field: Field {
                range: -NOISE_THRESHOLD_MAX_DB..=NOISE_THRESHOLD_MAX_DB,
                speed: 0.1,
                text: decibels,
                parse: parse_db,
            },
            taper: Taper::Even,
            step: db_step,
            reset: usual.threshold_db,
            origin: Some(0.0),
        },
    ]
}

/// Ручки гейта: порог и глубина, потом времена.
fn gate_dials() -> [Dial; 5] {
    let usual = Gate::default();
    [
        Dial {
            name: "Порог",
            label: "Порог гейта",
            english: "Threshold",
            hint: "Звук тише порога — пауза: гейт её закрывает",
            field: level_field(GATE_THRESHOLD_MIN_DB..=0.0),
            taper: Taper::Even,
            step: db_step,
            reset: usual.threshold_db,
            origin: None,
        },
        Dial {
            name: "Глубина",
            label: "Глубина гейта",
            english: "Range",
            hint: "Насколько тише звук, когда гейт закрыт",
            field: depth_field(0.0..=GATE_RANGE_MAX_DB),
            taper: Taper::Even,
            step: db_step,
            reset: usual.range_db,
            origin: None,
        },
        Dial {
            name: "Атака",
            label: "Атака гейта",
            english: "Attack",
            hint: "Как быстро гейт открывается, когда звук стал громче порога",
            field: time_field(0.1..=100.0, 0.1),
            taper: Taper::Octaves,
            step: ms_step,
            reset: usual.attack_ms,
            origin: None,
        },
        Dial {
            name: "Удержание",
            label: "Удержание гейта",
            english: "Hold",
            hint: "Сколько гейт ждёт открытым после того, как звук стал тише порога: концы слов не \
                   обрезаются",
            field: time_field(0.0..=1000.0, 1.0),
            taper: Taper::Square,
            step: ms_step,
            reset: usual.hold_ms,
            origin: None,
        },
        Dial {
            name: "Восстановление",
            label: "Восстановление гейта",
            english: "Release",
            hint: "Как плавно гейт закрывается: короче — резче, длиннее — мягче",
            field: time_field(5.0..=3000.0, 2.0),
            taper: Taper::Octaves,
            step: ms_step,
            reset: usual.release_ms,
            origin: None,
        },
    ]
}

/// Ручки компрессора: порог, отношение и колено, потом времена и усиление.
fn compressor_dials() -> [Dial; 6] {
    let usual = Compressor::default();
    [
        Dial {
            name: "Порог",
            label: "Порог компрессора",
            english: "Threshold",
            hint: "Громче порога компрессор убавляет звук. Ниже порог — сжимается больше звука",
            field: level_field(COMP_THRESHOLD_MIN_DB..=0.0),
            taper: Taper::Even,
            step: db_step,
            reset: usual.threshold_db,
            origin: None,
        },
        Dial {
            name: "Отношение",
            label: "Отношение компрессора",
            english: "Ratio",
            hint: "Во сколько раз меньше становится превышение над порогом: 2:1 — мягко, 4:1 — \
                   заметно, 10:1 и больше — почти лимитер",
            field: Field {
                range: 1.0..=COMP_RATIO_MAX,
                speed: 0.05,
                text: ratio_field,
                parse: parse_ratio,
            },
            taper: Taper::Octaves,
            step: ratio_step,
            reset: usual.ratio,
            origin: None,
        },
        Dial {
            name: "Колено",
            label: "Колено компрессора",
            english: "Knee",
            hint: "Ширина плавного перехода вокруг порога: 0 — излом ровно на пороге, шире — сжатие \
                   начинается мягче",
            field: depth_field(0.0..=COMP_KNEE_MAX_DB),
            taper: Taper::Even,
            step: db_step,
            reset: usual.knee_db,
            origin: None,
        },
        Dial {
            name: "Атака",
            label: "Атака компрессора",
            english: "Attack",
            hint: "Как быстро компрессор убавляет звук, когда тот стал громче порога. Длиннее — начало \
                   звука проходит как есть, удар остаётся",
            field: time_field(0.1..=200.0, 0.1),
            taper: Taper::Octaves,
            step: ms_step,
            reset: usual.attack_ms,
            origin: None,
        },
        Dial {
            name: "Восстановление",
            label: "Восстановление компрессора",
            english: "Release",
            hint: "Как быстро компрессор отпускает звук обратно. Слишком коротко — звук «дышит»",
            field: time_field(10.0..=2000.0, 2.0),
            taper: Taper::Octaves,
            step: ms_step,
            reset: usual.release_ms,
            origin: None,
        },
        Dial {
            name: "Усиление",
            label: "Усиление компрессора",
            english: "Makeup gain",
            hint: "Усиление после сжатия: возвращает громкость, которую компрессор убавил",
            field: level_field(COMP_MAKEUP_MIN_DB..=COMP_MAKEUP_MAX_DB),
            taper: Taper::Even,
            step: db_step,
            reset: usual.makeup_db,
            origin: Some(0.0),
        },
    ]
}

/// Ручки де-эссера.
fn deesser_dials() -> [Dial; 3] {
    let usual = DeEsser::default();
    [
        Dial {
            name: "Частота",
            label: "Частота де-эссера",
            english: "Frequency",
            hint: "Середина полосы свистящих, которую де-эссер убавляет: у низкого голоса около 5 кГц, \
                   у высокого — 6–8 кГц",
            field: hertz_dial_field(DEESSER_FREQ_MIN..=DEESSER_FREQ_MAX),
            taper: Taper::Octaves,
            step: hz_step,
            reset: usual.freq,
            origin: None,
        },
        Dial {
            name: "Порог",
            label: "Порог де-эссера",
            english: "Threshold",
            hint: "Свистящие громче порога убавляются. Порог ставят так, чтобы де-эссер срабатывал \
                   только на «с» и «ш»",
            field: level_field(DEESSER_THRESHOLD_MIN_DB..=0.0),
            taper: Taper::Even,
            step: db_step,
            reset: usual.threshold_db,
            origin: None,
        },
        Dial {
            name: "Глубина",
            label: "Глубина де-эссера",
            english: "Range",
            hint: "Сильнее этого полоса свистящих не убавляется",
            field: depth_field(0.0..=DEESSER_RANGE_MAX_DB),
            taper: Taper::Even,
            step: db_step,
            reset: usual.range_db,
            origin: None,
        },
    ]
}

/// Ручки лимитера.
fn limiter_dials() -> [Dial; 3] {
    let usual = Limiter::default();
    [
        Dial {
            name: "Усиление",
            label: "Усиление лимитера",
            english: "Gain",
            hint: "Усиление на входе: подводит звук к потолку. Чем оно больше, тем громче и плотнее \
                   звук",
            field: level_field(0.0..=LIMITER_GAIN_MAX_DB),
            taper: Taper::Even,
            step: db_step,
            reset: usual.gain_db,
            origin: None,
        },
        Dial {
            name: "Потолок",
            label: "Потолок лимитера",
            english: "Ceiling",
            hint: "Выше потолка звук не выходит. Обычно −1 дБ: остаётся запас на MP3 и пересчёт \
                   частоты",
            field: level_field(LIMITER_CEILING_MIN_DB..=0.0),
            taper: Taper::Even,
            step: db_step,
            reset: usual.ceiling_db,
            origin: None,
        },
        Dial {
            name: "Восстановление",
            label: "Восстановление лимитера",
            english: "Release",
            hint: "Как быстро лимитер возвращает громкость после пика",
            field: time_field(10.0..=1000.0, 2.0),
            taper: Taper::Octaves,
            step: ms_step,
            reset: usual.release_ms,
            origin: None,
        },
    ]
}

/// Ручки ревербератора. Двойной щелчок ставит ручку в обычное для вида `kind` положение.
fn reverb_dials(kind: ReverbKind) -> [Dial; 5] {
    let usual = kind.usual();
    [
        Dial {
            name: "Время",
            label: "Время ревербератора",
            english: "Decay time",
            hint: "За сколько отзвук затихает на 60 дБ. Речи хватает 0,5–1 с, пению — 1,5–2,5 с",
            field: Field {
                range: REVERB_DECAY_MIN..=REVERB_DECAY_MAX,
                speed: 0.01,
                text: seconds_field,
                parse: parse_seconds,
            },
            taper: Taper::Octaves,
            step: seconds_step,
            reset: usual.decay_sec,
            origin: None,
        },
        Dial {
            name: "Предзадержка",
            label: "Предзадержка ревербератора",
            english: "Pre-delay",
            hint: "Пауза между прямым звуком и отзвуком: с ней голос не тонет в отзвуке",
            field: time_field(0.0..=REVERB_PREDELAY_MAX_MS, 0.5),
            taper: Taper::Square,
            step: ms_step,
            reset: usual.predelay_ms,
            origin: None,
        },
        Dial {
            name: "Срез низа",
            label: "Срез низа ревербератора",
            english: "Low cut",
            hint: "Ниже этой частоты звук в ревербератор не идёт, и отзвук не гудит",
            field: hertz_dial_field(FREQ_MIN..=REVERB_LOW_CUT_MAX),
            taper: Taper::Octaves,
            step: hz_step,
            reset: usual.low_cut_hz,
            origin: None,
        },
        Dial {
            name: "Затухание верхов",
            label: "Затухание верхов ревербератора",
            english: "High damping",
            hint: "Выше этой частоты отзвук гаснет быстрее, как в настоящем помещении. Чем она ниже, \
                   тем отзвук глуше и мягче",
            field: hertz_dial_field(REVERB_DAMPING_MIN..=FREQ_MAX),
            taper: Taper::Octaves,
            step: hz_step,
            reset: usual.damping_hz,
            origin: None,
        },
        Dial {
            name: "Доля",
            label: "Доля ревербератора",
            english: "Mix",
            hint: "Сколько в звуке отзвука: 0 % — только прямой звук, 100 % — только отзвук. Речи \
                   хватает 10–20 %",
            field: Field {
                range: 0.0..=1.0,
                speed: 0.005,
                text: percent_field,
                parse: parse_percent,
            },
            taper: Taper::Even,
            step: percent_step,
            reset: usual.mix,
            origin: None,
        },
    ]
}

// ---------------------------------------------------------------- экран эквалайзера

/// Поле экрана эквалайзера: от 20 Гц до 20 кГц, от −24 до +24 дБ.
pub fn eq_plot(screen: Rect) -> FreqPlot {
    FreqPlot::inside(
        screen,
        f64::from(FREQ_MIN),
        f64::from(FREQ_MAX),
        f64::from(GRAPH_DB),
    )
}

/// Поле экрана де-эссера: от 20 Гц до 20 кГц, сверху нуль, вниз — ослабление до самой большой
/// глубины.
pub fn deesser_plot(screen: Rect) -> FreqPlot {
    screens::esses_plot(
        screen,
        f64::from(FREQ_MIN),
        f64::from(FREQ_MAX),
        f64::from(DEESSER_RANGE_MAX_DB),
    )
}

/// Где на экране стоит ручка полосы: у полос с усилением — на их усилении, у фильтров — на
/// кривой (`curve_db`), у выреза — на краю его провала; всё на частоте полосы.
fn handle_pos(plot: &FreqPlot, band: &Band, curve_db: f32) -> Pos2 {
    let db = if band.kind.has_gain() {
        band.gain_db
    } else {
        curve_db
    };
    pos2(plot.x(f64::from(band.freq)), plot.y(f64::from(db)))
}

/// Кружок полосы в таблице: того же цвета и с той же цифрой, что её ручка на экране. Щелчок
/// включает и выключает полосу. `lit` — указатель стоит над её ручкой на экране.
fn band_chip(ui: &mut Ui, index: usize, enabled: bool, lit: bool) -> Response {
    let (rect, response) = ui.allocate_exact_size(vec2(26.0, 22.0), Sense::click());
    response.widget_info(|| {
        WidgetInfo::selected(
            Role::CheckBox,
            true,
            enabled,
            format!("Полоса {} включена", index + 1),
        )
    });
    if ui.is_rect_visible(rect) {
        let painter = ui.painter();
        let color = screens::band_color(index);
        let center = rect.center();
        let radius = if response.hovered() { 10.0 } else { 9.0 };
        let ink = if enabled {
            painter.circle_filled(center, radius, color);
            theme::on_band()
        } else {
            painter.circle_stroke(center, radius - 0.75, Stroke::new(1.5, color.gamma_multiply(0.8)));
            color
        };
        if lit {
            painter.circle_stroke(center, radius + 2.0, Stroke::new(1.5, theme::text()));
        }
        painter.text(
            center + vec2(0.0, -0.5),
            Align2::CENTER_CENTER,
            screens::digit(index),
            theme::strong(11.5),
            ink,
        );
    }
    response.on_hover_text("Включена ли полоса: выключенная звук не меняет. Щёлкните, чтобы переключить")
}

/// Пояснение под ручками.
fn note(ui: &mut Ui, text: &str) {
    ui.add_space(2.0);
    ui.label(RichText::new(text).color(theme::text_faint()).size(12.5));
}

// ---------------------------------------------------------------- цепочка

/// Галочка эффекта на месте `place` цепочки: включён он или в обходе.
fn enabled_box(ui: &mut Ui, editor: &mut Editor, chain: ChainOf, effect: &Effect, place: usize) {
    let mut enabled = effect.enabled;
    let hint = if effect.enabled {
        "Эффект включён. Снимите галочку, чтобы поставить его в обход (bypass): звук пойдёт мимо, \
         настройки останутся"
    } else {
        "Эффект в обходе (bypass): звук идёт мимо него. Поставьте галочку, чтобы включить"
    };
    let check = ui.checkbox(&mut enabled, "").on_hover_text(hint);
    check.widget_info(|| {
        WidgetInfo::selected(
            Role::CheckBox,
            true,
            effect.enabled,
            format!("Эффект {} включён", place + 1),
        )
    });
    if check.changed() {
        editor.set_effect_enabled(chain, effect.id, enabled);
    }
}

/// Имя эффекта в цепочке: щелчок выбирает его. Длинное имя обрезается многоточием, целиком оно в
/// подсказке.
fn effect_name(ui: &mut Ui, editor: &mut Editor, effect: &Effect, place: usize) {
    let chosen = editor.chosen_effect() == Some(effect.id);
    let mut name = RichText::new(format!("{}. {}", place + 1, effect.title()));
    if !effect.enabled {
        name = name.color(theme::text_faint()).strikethrough();
    }
    let hint = format!(
        "{} ({}): {}",
        effect.title(),
        effect.kind.kind().english(),
        effect.kind.describe()
    );
    let response = ui
        .add(Button::selectable(chosen, name).truncate())
        .on_hover_text(hint);
    if response.clicked() {
        editor.choose_effect(effect.id);
    }
}

fn remove_button(ui: &mut Ui, editor: &mut Editor, chain: ChainOf, effect: &Effect, place: usize) {
    let remove = ui
        .add(Button::new("×").small())
        .on_hover_text("Убрать эффект из цепочки");
    remove.widget_info(|| WidgetInfo::labeled(Role::Button, true, format!("Убрать эффект {}", place + 1)));
    if remove.clicked() {
        editor.remove_effect(chain, effect.id);
    }
}

fn down_button(
    ui: &mut Ui,
    editor: &mut Editor,
    chain: ChainOf,
    effect: &Effect,
    place: usize,
    count: usize,
) {
    let can = place + 1 < count;
    let down = ui
        .add_enabled(can, Button::new("↓").small())
        .on_hover_text("Ниже: звук придёт в этот эффект позже");
    down.widget_info(|| WidgetInfo::labeled(Role::Button, can, format!("Ниже эффект {}", place + 1)));
    if down.clicked() {
        editor.move_effect(chain, effect.id, place + 1);
    }
}

fn up_button(ui: &mut Ui, editor: &mut Editor, chain: ChainOf, effect: &Effect, place: usize) {
    let up = ui
        .add_enabled(place > 0, Button::new("↑").small())
        .on_hover_text("Выше: звук придёт в этот эффект раньше");
    up.widget_info(|| WidgetInfo::labeled(Role::Button, place > 0, format!("Выше эффект {}", place + 1)));
    if up.clicked() {
        editor.move_effect(chain, effect.id, place - 1);
    }
}

/// Меню «Добавить эффект»: новый эффект встаёт в конец цепочки.
fn add_menu(ui: &mut Ui, editor: &mut Editor, chain: ChainOf) {
    ui.menu_button("Добавить эффект", |ui| {
        for kind in EffectType::ALL {
            let response = ui.button(kind.title()).on_hover_text(format!(
                "{} ({})",
                capitalize(kind.hint()),
                kind.english()
            ));
            if response.clicked() {
                editor.add_effect(chain, kind);
                ui.close();
            }
        }
    });
}

/// Цепочка, которую показывает окно: чья она и какие в ней эффекты.
#[derive(Clone, Copy)]
struct Shown<'a> {
    of: ChainOf,
    fx: &'a [Effect],
}

impl Shown<'_> {
    /// Какой звук приходит в цепочку.
    fn sound(&self) -> &'static str {
        match self.of {
            ChainOf::Master => "Общий звук",
            ChainOf::Track(_) => "Звук",
        }
    }

    /// Через что звук идёт после цепочки.
    fn next(&self) -> &'static str {
        match self.of {
            ChainOf::Master => "громкость мастера",
            ChainOf::Track(_) => "громкость и панораму дорожки",
        }
    }

    /// Что сказать, когда эффектов в цепочке нет.
    fn empty_text(&self) -> &'static str {
        match self.of {
            ChainOf::Master => {
                "Эффектов на мастере нет. Всё, что стоит здесь, обрабатывает сразу весь звук проекта, и в \
                 готовом файле это тоже слышно. Нажмите «Добавить эффект»: эквалайзер поправит общий \
                 тембр, компрессор сделает звук ровнее и плотнее, лимитер не пустит пики выше потолка \
                 и поможет сделать готовый файл громче."
            }
            ChainOf::Track(_) => {
                "Эффектов на дорожке нет. Нажмите «Добавить эффект»: эквалайзер уберёт гул и звон, \
                 шумоподавление вычтет ровный шум, гейт закроет паузы, компрессор выровняет \
                 громкость, де-эссер смягчит свистящие, лимитер не пустит пики выше потолка, \
                 ревербератор добавит отзвук."
            }
        }
    }
}

/// Заголовок окна: чьи в нём эффекты.
fn title(project: &Project, of: ChainOf) -> String {
    match of {
        ChainOf::Master => "Эффекты мастера".into(),
        ChainOf::Track(id) => {
            let number = project.track_index(id).map_or(0, |index| index + 1);
            let name = project.track(id).map_or("", |track| track.name.as_str());
            format!("Эффекты дорожки {number} · {name}")
        }
    }
}

impl EffectsWindow {
    /// Нарисовать окно, если оно открыто. Вызывается на каждый кадр.
    pub fn show(&mut self, ctx: &egui::Context, editor: &mut Editor) {
        let Some(of) = editor.effects_of() else {
            self.drop_pending(editor);
            return;
        };
        // то, что видно и слышно: во время жеста в нём уже новое число
        let project = editor.shown_snapshot();
        let Some(fx) = project.chain(of) else {
            return;
        };
        let shown = Shown { of, fx };
        let rate = project.sample_rate;
        self.pending_seen = false;
        let mut open = true;
        let room = ctx.content_rect();
        let corner = room.left_top() + vec2(HEADER_WIDTH + 24.0, 96.0);
        // на маленьком экране (окно Studio 853×533 точки при масштабе 150 %) цепочка встаёт над
        // настройками, а то, что не влезло по высоте, прокручивается
        let side_by_side = room.width() >= CHAIN_WIDTH + SETTINGS_WIDTH + WINDOW_EXTRA_WIDTH;
        egui::Window::new(title(&project, of))
            .id(Id::unique("effects-window"))
            .open(&mut open)
            .collapsible(false)
            .auto_sized()
            .vscroll(true)
            .max_height(room.height() - 16.0)
            .constrain_to(room)
            .default_pos(corner)
            .show(ctx, |ui| {
                if !side_by_side {
                    ui.vertical(|ui| {
                        ui.set_width(SETTINGS_WIDTH);
                        self.chain_strip(ui, editor, shown);
                        ui.add_space(2.0);
                        ui.separator();
                        self.chosen(ui, editor, shown, rate);
                    });
                    return;
                }
                let row = ui.horizontal_top(|ui| {
                    let chain = ui.vertical(|ui| {
                        ui.set_width(CHAIN_WIDTH);
                        self.chain(ui, editor, shown);
                    });
                    ui.add_space(14.0);
                    ui.vertical(|ui| {
                        ui.set_width(SETTINGS_WIDTH);
                        self.chosen(ui, editor, shown, rate);
                    });
                    chain.response.rect.right() + 7.0 + ui.spacing().item_spacing.x / 2.0
                });
                // черта между цепочкой и настройками: высотой с то, что нарисовано, а не с окно
                ui.painter().vline(
                    row.inner,
                    row.response.rect.y_range(),
                    Stroke::new(1.0, theme::panel_edge()),
                );
            });
        if self.pending.is_some() && !self.pending_seen {
            // поле с незаконченным жестом пропало: выбрали другой эффект или его не стало
            self.drop_pending(editor);
        }
        if !open {
            self.drop_pending(editor);
            editor.close_effects();
        }
    }

    /// Настройки выбранного эффекта, а если эффектов нет — что их можно добавить.
    fn chosen(&mut self, ui: &mut Ui, editor: &mut Editor, shown: Shown, rate: u32) {
        let chosen = shown
            .fx
            .iter()
            .find(|effect| Some(effect.id) == editor.chosen_effect());
        match chosen {
            Some(effect) => self.settings(ui, editor, shown.of, effect, rate),
            None => {
                ui.label(shown.empty_text());
            }
        }
    }

    /// Бросить незаконченный жест: на экране и в звуке снова то, что записано.
    fn drop_pending(&mut self, editor: &mut Editor) {
        if self.pending.take().is_some() {
            editor.end_preview();
        }
        self.handle = None;
    }

    /// Жест над полем `response`. `changed` — действие, которое поле дало в этом кадре.
    fn follow(&mut self, ui: &Ui, editor: &mut Editor, response: &Response, changed: Option<Action>) {
        if let Some(action) = changed {
            editor.preview(&action);
            self.pending = Some((response.id, action));
        }
        if !self.pending.as_ref().is_some_and(|(id, _)| *id == response.id) {
            return;
        }
        self.pending_seen = true;
        let finished =
            response.drag_stopped() || response.lost_focus() || !(response.dragged() || response.has_focus());
        if !finished {
            return;
        }
        let Some((_, action)) = self.pending.take() else {
            return;
        };
        // Escape бросает набранное число, как у громкости дорожки, и протяжку: её egui прерывает сам
        let dropped =
            (response.lost_focus() || response.drag_stopped()) && ui.input(|i| i.key_pressed(Key::Escape));
        if !dropped && editor.previewing() {
            // звук уже идёт с новым числом: возвращать прежнее перед записью незачем
            editor.apply(action);
        } else {
            editor.end_preview();
        }
    }

    /// Поле с числом: его тянут в сторону или щёлкают и набирают.
    #[allow(clippy::too_many_arguments)]
    fn number(
        &mut self,
        ui: &mut Ui,
        editor: &mut Editor,
        value: f32,
        field: &Field,
        speed: Option<f64>,
        label: String,
        hint: &str,
        action: impl FnOnce(f32) -> Action,
    ) {
        let mut edited = value;
        let (text, parse) = (field.text, field.parse);
        let response = ui
            .add(
                DragValue::new(&mut edited)
                    .range(field.range.clone())
                    .speed(speed.unwrap_or(field.speed))
                    .custom_formatter(move |v, _| text(v))
                    .custom_parser(parse),
            )
            .on_hover_text(hint);
        response.widget_info(|| {
            let mut info = WidgetInfo::drag_value(true, f64::from(edited));
            info.label = Some(label.clone());
            info
        });
        let changed = (edited != value).then(|| action(edited));
        self.follow(ui, editor, &response, changed);
    }

    /// Ручка настройки и поле с её числом под ней. Ручку тянут вверх или вправо, с Shift — мелким
    /// шагом; двойной щелчок ставит её в обычное положение. В поле число тянут или набирают.
    /// `on` — эффект включён: у эффекта в обходе кольца ручек серые.
    fn dial(
        &mut self,
        ui: &mut Ui,
        editor: &mut Editor,
        dial: &Dial,
        value: f32,
        on: bool,
        action: &dyn Fn(f32) -> Action,
    ) {
        let hint = format!("{} ({})", dial.hint, dial.english);
        let size = vec2(
            DIAL_CELL,
            knob::bare_height(DIAL) + ui.spacing().interact_size.y + 2.0,
        );
        ui.allocate_ui_with_layout(size, Layout::top_down(Align::Center), |ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            let range = &dial.field.range;
            let label = format!("{}, ручка", dial.label);
            let text = (dial.field.text)(f64::from(value));
            let turn_hint = format!(
                "{hint}. Потяните вверх или вправо; с Shift — точнее; двойной щелчок — обычное значение"
            );
            let mut knob = Knob::new(
                ui.scope_id().with(("dial", dial.label)),
                &label,
                f64::from(dial.taper.share(value, range)),
            )
            .caption(dial.name)
            .text(&text)
            .reset(Some(f64::from(dial.taper.share(dial.reset, range))))
            .size(DIAL, DIAL_CELL)
            .hint(&turn_hint)
            .bare();
            if let Some(origin) = dial.origin {
                knob = knob.origin(f64::from(dial.taper.share(origin, range)));
            }
            if !on {
                knob = knob.color(theme::text_faint());
            }
            let (response, turn) = knob.show(ui);
            let fine = ui.input(|i| i.modifiers.shift);
            let changed = turn.and_then(|turn| {
                let turned = dial.taper.value(turn.value as f32, range);
                let next = (dial.step)(turned, fine).clamp(*range.start(), *range.end());
                (next != value).then(|| action(next))
            });
            self.follow(ui, editor, &response, changed);
            self.number(
                ui,
                editor,
                value,
                &dial.field,
                None,
                dial.label.to_string(),
                &hint,
                action,
            );
        });
    }

    /// Ряд ручек: `dials[i]` стоит в положении `values[i]`, а `action` делает из номера ручки и её
    /// нового числа действие.
    #[allow(clippy::too_many_arguments)]
    fn dial_row(
        &mut self,
        ui: &mut Ui,
        editor: &mut Editor,
        dials: &[Dial],
        values: &[f32],
        first: usize,
        on: bool,
        gap: f32,
        action: &dyn Fn(usize, f32) -> Action,
    ) {
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            for (k, (dial, value)) in dials.iter().zip(values).enumerate() {
                self.dial(ui, editor, dial, *value, on, &|next| action(first + k, next));
            }
        });
    }

    // ---------------------------------------------------------------- цепочка

    fn chain(&mut self, ui: &mut Ui, editor: &mut Editor, shown: Shown) {
        let Shown { of, fx } = shown;
        ui.label(
            RichText::new(format!("{} идёт по цепочке сверху вниз", shown.sound())).color(theme::text_dim()),
        );
        ui.add_space(2.0);
        let count = fx.len();
        for (place, effect) in fx.iter().enumerate() {
            ui.horizontal(|ui| {
                enabled_box(ui, editor, of, effect, place);
                // кнопки справа, а имя занимает то, что осталось, и обрезается многоточием. Высота
                // строки задана: иначе раскладка справа налево заняла бы всю высоту окна
                let row = vec2(ui.available_width(), ui.spacing().interact_size.y);
                ui.allocate_ui_with_layout(row, Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 2.0;
                    remove_button(ui, editor, of, effect, place);
                    down_button(ui, editor, of, effect, place, count);
                    up_button(ui, editor, of, effect, place);
                    ui.add_space(4.0);
                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                        effect_name(ui, editor, effect, place);
                    });
                });
            });
        }
        ui.add_space(4.0);
        add_menu(ui, editor, of);
        ui.add_space(4.0);
        ui.label(RichText::new(format!("Потом звук идёт через {}", shown.next())).color(theme::text_faint()));
    }

    /// Цепочка над настройками, для маленького экрана: эффекты по три в строке, слева направо, а
    /// кнопки «выше», «ниже» и «убрать» — у выбранного, в последней строке.
    fn chain_strip(&mut self, ui: &mut Ui, editor: &mut Editor, shown: Shown) {
        let Shown { of, fx } = shown;
        ui.label(
            RichText::new(format!(
                "{} идёт по цепочке слева направо, потом через {}",
                shown.sound(),
                shown.next()
            ))
            .color(theme::text_dim()),
        );
        ui.add_space(2.0);
        let count = fx.len();
        let spacing = ui.spacing().item_spacing.x;
        let cell = vec2(
            (SETTINGS_WIDTH - spacing * (STRIP_COLUMNS - 1) as f32) / STRIP_COLUMNS as f32,
            ui.spacing().interact_size.y,
        );
        for first in (0..count).step_by(STRIP_COLUMNS) {
            ui.horizontal(|ui| {
                for (place, effect) in fx.iter().enumerate().skip(first).take(STRIP_COLUMNS) {
                    ui.allocate_ui_with_layout(cell, Layout::left_to_right(Align::Center), |ui| {
                        ui.set_width(cell.x);
                        enabled_box(ui, editor, of, effect, place);
                        effect_name(ui, editor, effect, place);
                    });
                }
            });
        }
        ui.horizontal(|ui| {
            add_menu(ui, editor, of);
            let chosen = fx
                .iter()
                .enumerate()
                .find(|(_, effect)| editor.chosen_effect() == Some(effect.id));
            if let Some((place, effect)) = chosen {
                ui.add_space(12.0);
                ui.label(RichText::new(format!("{}:", effect.title())).color(theme::text_dim()));
                ui.spacing_mut().item_spacing.x = 2.0;
                up_button(ui, editor, of, effect, place);
                down_button(ui, editor, of, effect, place, count);
                remove_button(ui, editor, of, effect, place);
            }
        });
    }

    // ---------------------------------------------------------------- настройки

    fn settings(&mut self, ui: &mut Ui, editor: &mut Editor, chain: ChainOf, effect: &Effect, rate: u32) {
        ui.horizontal(|ui| {
            ui.heading(effect.title())
                .on_hover_text(effect.kind.kind().english());
            if !effect.enabled {
                ui.label(RichText::new("в обходе").color(theme::warning()));
            }
        });
        ui.label(RichText::new(capitalize(effect.kind.kind().hint())).color(theme::text_dim()));
        ui.add_space(4.0);
        // у полей каждого эффекта свои имена: жест над полем одного эффекта не переходит на такое же
        // поле другого, когда в окне выбрали другой
        ui.push_id(effect.id, |ui| match &effect.kind {
            EffectKind::Equalizer(eq) => self.equalizer(ui, editor, chain, effect, eq, rate),
            EffectKind::Denoise(denoise) => self.denoise(ui, editor, chain, effect, denoise),
            EffectKind::Gate(gate) => self.gate(ui, editor, chain, effect, *gate),
            EffectKind::Compressor(compressor) => self.compressor(ui, editor, chain, effect, *compressor),
            EffectKind::DeEsser(deesser) => self.deesser(ui, editor, chain, effect, *deesser, rate),
            EffectKind::Limiter(limiter) => self.limiter(ui, editor, chain, effect, *limiter),
            EffectKind::Reverb(reverb) => self.reverb(ui, editor, chain, effect, *reverb),
        });
    }

    // ---------------------------------------------------------------- эквалайзер

    fn equalizer(
        &mut self,
        ui: &mut Ui,
        editor: &mut Editor,
        chain: ChainOf,
        effect: &Effect,
        eq: &Equalizer,
        rate: u32,
    ) {
        let id = effect.id;
        let set = |bands: Vec<Band>| Action::SetEqualizer {
            chain,
            effect: id,
            bands,
        };
        self.graph(ui, editor, eq, rate, effect.enabled, set);
        ui.add_space(6.0);
        if eq.bands.is_empty() {
            self.hot_row = None;
            ui.label("Полос нет: эквалайзер звук не меняет. Добавьте полосу: ФВЧ уберёт гул, вырез — звон.");
        } else {
            self.bands(ui, editor, eq, set);
        }
        ui.add_space(4.0);
        let full = eq.bands.len() >= BANDS_MAX;
        ui.add_enabled_ui(!full, |ui| {
            ui.menu_button("Добавить полосу", |ui| {
                for kind in BandKind::ALL {
                    let response = ui.button(kind.title()).on_hover_text(format!(
                        "{} ({})",
                        capitalize(kind.hint()),
                        kind.english()
                    ));
                    if response.clicked() {
                        let mut bands = eq.bands.clone();
                        bands.push(Band::new(kind, Band::default_freq(kind)));
                        editor.apply(set(bands));
                        ui.close();
                    }
                }
            });
        });
    }

    /// Экран эквалайзера: что он делает с каждой частотой. У каждой полосы свой цвет: её
    /// «колокол», её ручка на кривой и её кружок в таблице. Ручки полос тянут мышью, двойной
    /// щелчок мимо ручек ставит новую полосу.
    fn graph(
        &mut self,
        ui: &mut Ui,
        editor: &mut Editor,
        eq: &Equalizer,
        rate: u32,
        on: bool,
        set: impl Fn(Vec<Band>) -> Action,
    ) {
        ui.label(
            RichText::new(
                "Ручки полос тянут мышью: в сторону — частота, вверх и вниз — усиление. Двойной щелчок \
                 мимо ручек ставит новую полосу.",
            )
            .color(theme::text_faint()),
        );
        let (screen, response) = ui.allocate_exact_size(EQ_SCREEN, Sense::click_and_drag());
        response.widget_info(|| WidgetInfo::labeled(Role::Image, true, "График эквалайзера"));
        let plot = eq_plot(screen);
        let freqs = plot.freqs();
        let total = equalizer_response(eq, rate, &freqs);
        let handles: Vec<Pos2> = eq
            .bands
            .iter()
            .enumerate()
            .map(|(i, band)| {
                // кривая на частоте выреза уходит в пропасть: его ручка стоит на краю провала,
                // там, где шла бы кривая без него
                let curve = if band.kind == BandKind::Notch && band.enabled {
                    let mut without = eq.clone();
                    without.bands[i].enabled = false;
                    equalizer_response(&without, rate, &[f64::from(band.freq)])[0]
                } else {
                    equalizer_response(eq, rate, &[f64::from(band.freq)])[0]
                };
                handle_pos(&plot, band, curve as f32)
            })
            .collect();
        let nearest = |pos: Pos2| {
            handles
                .iter()
                .enumerate()
                .map(|(i, at)| (i, at.distance(pos)))
                .filter(|(_, distance)| *distance <= graph::HANDLE_GRAB)
                .min_by(|a, b| a.1.total_cmp(&b.1))
                .map(|(band, _)| band)
        };

        // протяжка ручки
        let pointer = response.interact_pointer_pos();
        if response.drag_started() {
            // ручку ищут там, где кнопку нажали: протяжка начинается, когда мышь уже ушла
            let origin = ui.input(|i| i.pointer.press_origin()).or(pointer);
            self.handle = origin.and_then(nearest);
        }
        let mut changed = None;
        if let Some(handle) = self.handle {
            if ui.input(|i| i.key_pressed(Key::Escape)) {
                // Escape бросает протяжку (egui сам её прерывает): полоса возвращается на место
                self.pending = None;
                self.handle = None;
                editor.end_preview();
            } else if let (true, Some(pos), Some(band)) = (response.dragged(), pointer, eq.bands.get(handle))
            {
                let mut moved = *band;
                moved.freq = (plot.hz(pos.x) as f32).round();
                if band.kind.has_gain() {
                    moved.gain_db = (plot.db(pos.y) as f32 * 10.0).round() / 10.0;
                }
                if moved != *band {
                    let mut bands = eq.bands.clone();
                    bands[handle] = moved;
                    changed = Some(set(bands));
                }
            }
        }
        if response.drag_stopped() {
            self.handle = None;
        }
        self.follow(ui, editor, &response, changed);
        if response.double_clicked() {
            if let Some(pos) = response.interact_pointer_pos() {
                if nearest(pos).is_none() && eq.bands.len() < BANDS_MAX {
                    let mut band = Band::new(BandKind::Peak, (plot.hz(pos.x) as f32).round());
                    band.gain_db = (plot.db(pos.y) as f32 * 2.0).round() / 2.0;
                    let mut bands = eq.bands.clone();
                    bands.push(band);
                    editor.apply(set(bands));
                }
            }
        }
        // ручка под указателем; её строка в таблице подсветится
        let hovered = response.hover_pos().and_then(nearest);
        self.hot_handle = self.handle.or(hovered);
        if !ui.is_rect_visible(screen) {
            return;
        }

        let painter = ui.painter_at(screen);
        graph::screen(&painter, screen);
        plot.grid(&painter, screen);
        let rate_hz = f64::from(rate.max(1));
        let views: Vec<BandView> = eq
            .bands
            .iter()
            .zip(&handles)
            .map(|(band, handle)| {
                let levels = if band.enabled {
                    let filter = Coefficients::band(band, rate_hz);
                    freqs.iter().map(|hz| filter.response_db(*hz, rate_hz)).collect()
                } else {
                    Vec::new()
                };
                BandView {
                    levels,
                    handle: *handle,
                    enabled: band.enabled,
                }
            })
            .collect();
        screens::eq_curves(&painter, screen, &plot, &freqs, &total, &views, on);
        let hot = self.hot_handle.or(self.hot_row);
        screens::eq_handles(&painter, &views, hot, self.handle, on);
        if let Some((band, at)) = self
            .hot_handle
            .and_then(|i| Some((eq.bands.get(i)?, *handles.get(i)?)))
        {
            // подпись у ручки под указателем или в руке: что это за полоса
            graph::bubble(&painter, at, &band.describe(), screen);
        } else if let Some(pos) = response.hover_pos() {
            // что под указателем: частота и что с ней делает эквалайзер
            let hz = plot.hz(pos.x);
            let db = equalizer_response(eq, rate, &[hz])[0];
            let text = format!("{}: {}", hertz_text(hz as f32), decibels(db));
            painter.vline(pos.x, screen.y_range(), Stroke::new(1.0, theme::text_faint()));
            painter.text(
                screen.right_top() + vec2(-8.0, 6.0),
                Align2::RIGHT_TOP,
                text,
                egui::FontId::proportional(12.0),
                theme::text_dim(),
            );
        }
    }

    /// Таблица полос: вид, частота, усиление и ширина каждой. Кружок в начале строки — того же
    /// цвета и с той же цифрой, что ручка полосы на экране.
    fn bands(&mut self, ui: &mut Ui, editor: &mut Editor, eq: &Equalizer, set: impl Fn(Vec<Band>) -> Action) {
        let mut hot_row = None;
        let tall = eq.bands.len() > BAND_ROWS;
        let height = (BAND_ROWS as f32 + 1.0) * BAND_ROW;
        ScrollArea::vertical()
            .id_salt("eq-bands-scroll")
            .max_height(height)
            .auto_shrink([false, true])
            .show(ui, |ui| {
                if tall {
                    // место под полосу прокрутки: кнопки строк под неё не уходят
                    ui.set_width(ui.available_width() - 10.0);
                }
                hot_row = self.band_rows(ui, editor, eq, &set);
            });
        self.hot_row = hot_row;
    }

    /// Строки таблицы полос. Возвращает полосу, над строкой которой стоит указатель.
    fn band_rows(
        &mut self,
        ui: &mut Ui,
        editor: &mut Editor,
        eq: &Equalizer,
        set: &impl Fn(Vec<Band>) -> Action,
    ) -> Option<usize> {
        let with = |i: usize, change: &dyn Fn(&mut Band)| {
            let mut bands = eq.bands.clone();
            change(&mut bands[i]);
            set(bands)
        };
        let mut hot_row = None;
        let (left, right) = (ui.max_rect().left(), ui.max_rect().right());
        Grid::new("eq-bands")
            .num_columns(6)
            .spacing(vec2(8.0, 4.0))
            .show(ui, |ui| {
                for text in ["", "Вид", "Частота", "Усиление", "Ширина", ""] {
                    ui.label(RichText::new(text).color(theme::text_faint()));
                }
                ui.end_row();
                for (i, band) in eq.bands.iter().enumerate() {
                    let number = i + 1;
                    let top = ui.cursor().top();
                    // подложка строки рисуется под её полями, когда строка уже разложена
                    let backdrop = ui.painter().add(Shape::Noop);
                    let lit = self.hot_handle == Some(i);
                    if band_chip(ui, i, band.enabled, lit).clicked() {
                        let enabled = !band.enabled;
                        editor.apply(with(i, &|b| b.enabled = enabled));
                    }
                    let mut kind = band.kind;
                    egui::ComboBox::from_id_salt(("band-kind", i))
                        .selected_text(kind.title())
                        .width(112.0)
                        .show_ui(ui, |ui| {
                            for other in BandKind::ALL {
                                ui.selectable_value(&mut kind, other, other.title())
                                    .on_hover_text(format!(
                                        "{} ({})",
                                        capitalize(other.hint()),
                                        other.english()
                                    ));
                            }
                        })
                        .response
                        .widget_info(|| {
                            let mut info =
                                WidgetInfo::labeled(Role::ComboBox, true, format!("Вид полосы {number}"));
                            info.current_text_value = Some(band.kind.title().to_string());
                            info
                        });
                    if kind != band.kind {
                        // новый вид — с его обычной шириной: вырез узкий, полоса в октаву
                        let mut fresh = Band::new(kind, band.freq);
                        fresh.enabled = band.enabled;
                        if kind.has_gain() {
                            fresh.gain_db = band.gain_db;
                        }
                        editor.apply(with(i, &|b| *b = fresh));
                    }
                    self.number(
                        ui,
                        editor,
                        band.freq,
                        &FREQ,
                        Some(f64::from(band.freq) * 0.004),
                        format!("Частота полосы {number}"),
                        "Частота: середина полосы, край полки или срез фильтра. Потяните в сторону или \
                         щёлкните и наберите («100», «2,87 кГц»)",
                        |freq| with(i, &|b| b.freq = freq),
                    );
                    if band.kind.has_gain() {
                        self.number(
                            ui,
                            editor,
                            band.gain_db,
                            &BAND_GAIN,
                            None,
                            format!("Усиление полосы {number}"),
                            "Усиление: на сколько громче или тише станет звук в полосе",
                            |gain| with(i, &|b| b.gain_db = gain),
                        );
                    } else {
                        ui.label(RichText::new("—").color(theme::text_faint()));
                    }
                    if band.kind.has_width() {
                        self.number(
                            ui,
                            editor,
                            band.width,
                            &WIDTH,
                            None,
                            format!("Ширина полосы {number}"),
                            "Ширина в октавах: меньше — уже полоса. Звон вырезают узко, на десятую октавы",
                            |width| with(i, &|b| b.width = width),
                        );
                    } else {
                        ui.label(RichText::new("—").color(theme::text_faint()));
                    }
                    let remove = ui.add(Button::new("×").small()).on_hover_text("Убрать полосу");
                    remove.widget_info(|| {
                        WidgetInfo::labeled(Role::Button, true, format!("Убрать полосу {number}"))
                    });
                    if remove.clicked() {
                        let mut bands = eq.bands.clone();
                        bands.remove(i);
                        editor.apply(set(bands));
                    }
                    ui.end_row();
                    let row = Rect::from_min_max(pos2(left, top - 2.0), pos2(right, ui.cursor().top() - 2.0));
                    if ui.rect_contains_pointer(row) {
                        hot_row = Some(i);
                    }
                    if lit || hot_row == Some(i) {
                        let tint = screens::band_color(i).gamma_multiply(0.14);
                        ui.painter().set(backdrop, Shape::rect_filled(row, 6.0, tint));
                    }
                }
            });
        hot_row
    }

    // ---------------------------------------------------------------- шумоподавление

    fn denoise(
        &mut self,
        ui: &mut Ui,
        editor: &mut Editor,
        chain: ChainOf,
        effect: &Effect,
        denoise: &Denoise,
    ) {
        let id = effect.id;
        match &denoise.profile {
            Some(profile) => {
                ui.label(format!(
                    "Отпечаток шума снят: {} с звука от {}. Красная линия — сам шум, зелёная — что от \
                     него останется.",
                    seconds_text(profile.len),
                    format_clock(profile.from)
                ));
                screens::print(
                    ui,
                    PRINT_SCREEN,
                    &Print {
                        bins: &profile.bins,
                        rate: profile.rate,
                        threshold_db: denoise.threshold_db,
                        reduction_db: denoise.reduction_db,
                        on: effect.enabled,
                    },
                );
            }
            None => {
                ui.label(
                    RichText::new("Отпечатка шума нет: пока звук идёт как есть.").color(theme::warning()),
                );
            }
        }
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            let take = ui.button("Снять с выделения").on_hover_text(
                "Снять отпечаток шума с выделенного времени: выделите на линейке паузу, где слышен только \
                 шум (Capture noise print)",
            );
            if take.clicked() {
                editor.learn_noise_from_selection(chain, id);
            }
            let learning = editor.noise_learning();
            let mut on = learning.is_some_and(|(of, e, _)| of == chain && e == id);
            let check = ui.checkbox(&mut on, "Запоминать шум").on_hover_text(
                "Пока галочка стоит, всё, что звучит, идёт в отпечаток шума (build noise profile). \
                 Поставьте курсор в паузу, включите, пустите звук на секунду-две, остановите и снимите \
                 галочку",
            );
            if check.changed() {
                editor.set_noise_learning(chain, id, on);
            }
            if let Some((_, _, heard)) = learning.filter(|(of, e, _)| *of == chain && *e == id) {
                ui.label(RichText::new(format!("{} с", seconds_text(heard))).color(theme::error()));
            }
            let reset = ui
                .add_enabled(denoise.profile.is_some(), Button::new("Сбросить"))
                .on_hover_text("Забыть отпечаток шума (Reset): звук снова пойдёт как есть");
            if reset.clicked() {
                editor.reset_noise_profile(chain, id);
            }
        });
        if denoise.profile.is_none() {
            ui.label(
                RichText::new(
                    "Выделите на линейке паузу, где слышен только шум, и нажмите «Снять с выделения». Или \
                     поставьте курсор в такую паузу, включите «Запоминать шум», пустите звук на секунду-две, \
                     остановите и снимите галочку.",
                )
                .color(theme::text_dim()),
            );
        }
        ui.add_space(6.0);
        let dials = denoise_dials();
        let values = [denoise.reduction_db, denoise.threshold_db];
        let set = |row: usize, value: f32| {
            let (mut reduction_db, mut threshold_db) = (denoise.reduction_db, denoise.threshold_db);
            match row {
                0 => reduction_db = value,
                _ => threshold_db = value,
            }
            Action::SetDenoise {
                chain,
                effect: id,
                reduction_db,
                threshold_db,
            }
        };
        ui.horizontal_top(|ui| {
            self.dial_row(ui, editor, &dials, &values, 0, effect.enabled, 10.0, &set);
            ui.add_space(10.0);
            ui.vertical(|ui| {
                ui.add_space(14.0);
                note(
                    ui,
                    "Глубина — насколько тише станет шум. Порог — на сколько выше отпечатка звук ещё \
                     считается шумом: шум то и дело выскакивает выше своей средней громкости.",
                );
            });
        });
    }

    // ---------------------------------------------------------------- гейт

    fn gate(&mut self, ui: &mut Ui, editor: &mut Editor, chain: ChainOf, effect: &Effect, gate: Gate) {
        let id = effect.id;
        let on = effect.enabled;
        let set = |row: usize, value: f32| {
            let mut next = gate;
            match row {
                0 => next.threshold_db = value,
                1 => next.range_db = value,
                2 => next.attack_ms = value,
                3 => next.hold_ms = value,
                _ => next.release_ms = value,
            }
            Action::SetGate {
                chain,
                effect: id,
                gate: next,
            }
        };
        // гейт открывается сразу: его показания — как есть, без плавного отпускания
        let meter = editor.meters().effect_now(id).filter(|_| on);
        let live = meter.map(|meter| Live {
            input: f64::from(meter.level_db),
            straight: f64::from(meter.level_db),
            squeeze: f64::from(meter.reduction_db),
        });
        let law = |input: f64| {
            if input >= f64::from(gate.threshold_db) {
                input
            } else {
                input - f64::from(gate.range_db)
            }
        };
        let dials = gate_dials();
        let values = [
            gate.threshold_db,
            gate.range_db,
            gate.attack_ms,
            gate.hold_ms,
            gate.release_ms,
        ];
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            screens::transfer(
                ui,
                LEVEL_SIDE,
                &Transfer {
                    label: "График гейта",
                    hint: "Левее порога гейт закрыт: звук тише на глубину. Точка — уровень звука на входе \
                           гейта сейчас.",
                    on,
                    low: screens::GATE_LOW_DB,
                    law: &law,
                    threshold: Some(f64::from(gate.threshold_db)),
                    ceiling: None,
                    live,
                },
            );
            ui.add_space(6.0);
            ui.vertical(|ui| {
                match meter {
                    _ if !on => screens::lamp(ui, false, theme::ok(), "гейт в обходе"),
                    None => screens::lamp(ui, false, theme::ok(), "звук не идёт"),
                    Some(meter) if meter.reduction_db < 1.0 => {
                        screens::lamp(ui, true, theme::ok(), "открыт: звук идёт как есть");
                    }
                    Some(meter) => screens::lamp(
                        ui,
                        true,
                        theme::warning(),
                        &format!("закрыт: тише на {:.0} дБ", meter.reduction_db),
                    ),
                }
                ui.add_space(4.0);
                self.dial_row(ui, editor, &dials[..2], &values[..2], 0, on, 2.0, &set);
                ui.add_space(4.0);
                self.dial_row(ui, editor, &dials[2..], &values[2..], 2, on, 2.0, &set);
                note(
                    ui,
                    "Порог ставят между фоном в паузах и самыми тихими словами. Пустите звук: точка на \
                     графике покажет его уровень.",
                );
            });
        });
    }

    // ---------------------------------------------------------------- компрессор

    fn compressor(
        &mut self,
        ui: &mut Ui,
        editor: &mut Editor,
        chain: ChainOf,
        effect: &Effect,
        compressor: Compressor,
    ) {
        let id = effect.id;
        let on = effect.enabled;
        let set = |row: usize, value: f32| {
            let mut next = compressor;
            match row {
                0 => next.threshold_db = value,
                1 => next.ratio = value,
                2 => next.knee_db = value,
                3 => next.attack_ms = value,
                4 => next.release_ms = value,
                _ => next.makeup_db = value,
            }
            Action::SetCompressor {
                chain,
                effect: id,
                compressor: next,
            }
        };
        let meter = editor.meters().effect(id).filter(|_| on);
        let live = meter.map(|meter| Live {
            input: f64::from(meter.level_db),
            straight: f64::from(meter.level_db + compressor.makeup_db),
            squeeze: f64::from(meter.reduction_db),
        });
        let law = |input: f64| f64::from(compressor.output_db(input as f32));
        let dials = compressor_dials();
        let values = [
            compressor.threshold_db,
            compressor.ratio,
            compressor.knee_db,
            compressor.attack_ms,
            compressor.release_ms,
            compressor.makeup_db,
        ];
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            screens::transfer(
                ui,
                LEVEL_SIDE,
                &Transfer {
                    label: "График компрессора",
                    hint: "Правее порога кривая идёт положе: громкое становится тише. Точка — уровень \
                           звука сейчас, жёлтый столбик над ней — сжатие.",
                    on,
                    low: screens::LEVEL_LOW_DB,
                    law: &law,
                    threshold: Some(f64::from(compressor.threshold_db)),
                    ceiling: None,
                    live,
                },
            );
            screens::squeeze(
                ui,
                LEVEL_SIDE,
                &Squeeze {
                    label: "Компрессор: сжатие",
                    title: "сжатие",
                    hint: "Сжатие: на сколько децибел компрессор сейчас делает звук тише",
                    db: meter.map_or(0.0, |meter| meter.reduction_db),
                    most: SQUEEZE_MOST_DB,
                },
            );
            ui.vertical(|ui| {
                self.dial_row(ui, editor, &dials[..3], &values[..3], 0, on, 2.0, &set);
                ui.add_space(4.0);
                self.dial_row(ui, editor, &dials[3..], &values[3..], 3, on, 2.0, &set);
                note(
                    ui,
                    "Порог опускают, пока на громких местах сжатие не дойдёт до 3–6 дБ, потом усилением \
                     возвращают громкость.",
                );
            });
        });
    }

    // ---------------------------------------------------------------- де-эссер

    fn deesser(
        &mut self,
        ui: &mut Ui,
        editor: &mut Editor,
        chain: ChainOf,
        effect: &Effect,
        deesser: DeEsser,
        rate: u32,
    ) {
        let id = effect.id;
        let on = effect.enabled;
        let set = |row: usize, value: f32| {
            let mut next = deesser;
            match row {
                0 => next.freq = value,
                1 => next.threshold_db = value,
                _ => next.range_db = value,
            }
            Action::SetDeEsser {
                chain,
                effect: id,
                deesser: next,
            }
        };
        let meter = editor.meters().effect(id).filter(|_| on);
        let rate_hz = f64::from(rate.max(1));
        let response_db = |cut: f64, hz: f64| deesser_response_db(&deesser, -(cut as f32), hz, rate_hz);
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            // экран: ручку на нём тянут в сторону — частота, вверх и вниз — глубина
            let (screen, response) = ui.allocate_exact_size(ESSES_SCREEN, Sense::click_and_drag());
            response.widget_info(|| WidgetInfo::labeled(Role::Image, true, "График де-эссера"));
            let plot = deesser_plot(screen);
            let handle = screens::esses_handle(&plot, f64::from(deesser.freq), f64::from(deesser.range_db));
            let pointer = response.interact_pointer_pos();
            if response.drag_started() {
                let origin = ui.input(|i| i.pointer.press_origin()).or(pointer);
                let taken = origin.is_some_and(|pos| pos.distance(handle) <= graph::HANDLE_GRAB);
                self.handle = taken.then_some(0);
            }
            let mut changed = None;
            if self.handle.is_some() {
                if ui.input(|i| i.key_pressed(Key::Escape)) {
                    self.pending = None;
                    self.handle = None;
                    editor.end_preview();
                } else if let (true, Some(pos)) = (response.dragged(), pointer) {
                    let mut moved = deesser;
                    moved.freq =
                        hz_step(plot.hz(pos.x) as f32, false).clamp(DEESSER_FREQ_MIN, DEESSER_FREQ_MAX);
                    moved.range_db =
                        ((-plot.db(pos.y) as f32 * 2.0).round() / 2.0).clamp(0.0, DEESSER_RANGE_MAX_DB);
                    if moved != deesser {
                        changed = Some(Action::SetDeEsser {
                            chain,
                            effect: id,
                            deesser: moved,
                        });
                    }
                }
            }
            if response.drag_stopped() {
                self.handle = None;
            }
            self.follow(ui, editor, &response, changed);
            screens::esses(
                ui,
                screen,
                &response,
                &plot,
                &Esses {
                    on,
                    freq: f64::from(deesser.freq),
                    listen_hz: f64::from(deesser_listen_hz(&deesser)),
                    range_db: f64::from(deesser.range_db),
                    span_db: f64::from(DEESSER_RANGE_MAX_DB),
                    response: &response_db,
                    now_db: meter.map_or(0.0, |meter| f64::from(meter.reduction_db)),
                    held: self.handle.is_some(),
                },
            );
            if self.handle.is_none() {
                response.on_hover_text(
                    "Пунктир — самое большое ослабление, жёлтый провал — что де-эссер убавляет сейчас. \
                     Ручку тянут мышью: в сторону — частота, вверх и вниз — глубина.",
                );
            }
            screens::listen(
                ui,
                ESSES_SCREEN.y,
                &Listen {
                    label: "Де-эссер: уровень верха",
                    title: "верх",
                    hint: "Уровень верха, который слушает де-эссер. Риска — порог: что выше неё, \
                           де-эссер убавляет",
                    level: meter.map(|meter| meter.level_db),
                    threshold: deesser.threshold_db,
                },
            );
            screens::squeeze(
                ui,
                ESSES_SCREEN.y,
                &Squeeze {
                    label: "Де-эссер: ослабление",
                    title: "тише на",
                    hint: "На сколько децибел де-эссер сейчас убавляет свою полосу",
                    db: meter.map_or(0.0, |meter| meter.reduction_db),
                    most: SQUEEZE_MOST_DB.max((deesser.range_db / 5.0).ceil() * 5.0),
                },
            );
        });
        ui.add_space(6.0);
        let dials = deesser_dials();
        let values = [deesser.freq, deesser.threshold_db, deesser.range_db];
        ui.horizontal_top(|ui| {
            self.dial_row(ui, editor, &dials, &values, 0, on, 10.0, &set);
            ui.add_space(10.0);
            ui.vertical(|ui| {
                ui.add_space(14.0);
                note(
                    ui,
                    "Пустите звук и опускайте порог, пока столбик «верх» не станет жёлтым только на «с» \
                     и «ш». Остальное время звук идёт как есть.",
                );
            });
        });
    }

    // ---------------------------------------------------------------- лимитер

    fn limiter(
        &mut self,
        ui: &mut Ui,
        editor: &mut Editor,
        chain: ChainOf,
        effect: &Effect,
        limiter: Limiter,
    ) {
        let id = effect.id;
        let on = effect.enabled;
        let set = |row: usize, value: f32| {
            let mut next = limiter;
            match row {
                0 => next.gain_db = value,
                1 => next.ceiling_db = value,
                _ => next.release_ms = value,
            }
            Action::SetLimiter {
                chain,
                effect: id,
                limiter: next,
            }
        };
        let meter = editor.meters().effect(id).filter(|_| on);
        // индикатор лимитера меряет пик после усиления на входе
        let live = meter.map(|meter| Live {
            input: f64::from(meter.level_db - limiter.gain_db),
            straight: f64::from(meter.level_db),
            squeeze: f64::from(meter.reduction_db),
        });
        let law = |input: f64| (input + f64::from(limiter.gain_db)).min(f64::from(limiter.ceiling_db));
        let dials = limiter_dials();
        let values = [limiter.gain_db, limiter.ceiling_db, limiter.release_ms];
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            screens::transfer(
                ui,
                LEVEL_SIDE,
                &Transfer {
                    label: "График лимитера",
                    hint: "Кривая упирается в потолок: выше него звук не выходит. Точка — пик звука \
                           сейчас, жёлтый столбик над ней — на сколько лимитер его прижал.",
                    on,
                    low: screens::LEVEL_LOW_DB,
                    law: &law,
                    threshold: None,
                    ceiling: Some(f64::from(limiter.ceiling_db)),
                    live,
                },
            );
            screens::squeeze(
                ui,
                LEVEL_SIDE,
                &Squeeze {
                    label: "Лимитер: сжатие",
                    title: "сжатие",
                    hint: "Сжатие: на сколько децибел лимитер сейчас прижимает пики",
                    db: meter.map_or(0.0, |meter| meter.reduction_db),
                    most: SQUEEZE_MOST_DB,
                },
            );
            ui.vertical(|ui| {
                self.dial_row(ui, editor, &dials, &values, 0, on, 2.0, &set);
                // громкость мастера стоит после его эффектов: прибавка поднимает и прижатые пики
                let after = editor.shown().master.gain_db;
                if chain == ChainOf::Master && on && after > 0.0 {
                    ui.add_space(2.0);
                    ui.label(
                        RichText::new(format!(
                            "Громкость мастера стоит после лимитера, и сейчас она {}: пики в готовом файле \
                             могут выйти за потолок. Чтобы потолок держался, верните её на 0 дБ.",
                            decibels(f64::from(after))
                        ))
                        .color(theme::warning())
                        .size(12.5),
                    );
                }
                note(
                    ui,
                    "Лимитер ставят последним в цепочке. Усилением звук подводят к потолку: сжатие до \
                     3–4 дБ почти не слышно, больше — звук становится плоским.",
                );
                note(
                    ui,
                    "Он видит звук на 5 мс вперёд, поэтому пики проходят без искажений; на ленте звук \
                     остаётся на своём месте.",
                );
            });
        });
    }

    // ---------------------------------------------------------------- ревербератор

    fn reverb(&mut self, ui: &mut Ui, editor: &mut Editor, chain: ChainOf, effect: &Effect, reverb: Reverb) {
        let id = effect.id;
        let on = effect.enabled;
        let set = |row: usize, value: f32| {
            let mut next = reverb;
            match row {
                0 => next.decay_sec = value,
                1 => next.predelay_ms = value,
                2 => next.low_cut_hz = value,
                3 => next.damping_hz = value,
                _ => next.mix = value,
            }
            Action::SetReverb {
                chain,
                effect: id,
                reverb: next,
            }
        };
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            ui.label(RichText::new("Вид").color(theme::text_dim()));
            ui.add_space(4.0);
            for kind in ReverbKind::ALL {
                let chosen = reverb.kind == kind;
                let response = ui
                    .add_sized(vec2(112.0, 28.0), Button::selectable(chosen, kind.title()))
                    .on_hover_text(format!("{} ({})", capitalize(kind.hint()), kind.english()));
                if response.clicked() && !chosen {
                    // у вида свои обычные настройки; доля отзвука остаётся
                    editor.apply(Action::SetReverb {
                        chain,
                        effect: id,
                        reverb: reverb.of_kind(kind),
                    });
                }
            }
        });
        // чем этот вид отличается от других: строкой под кнопками, в ширину колонки
        ui.label(
            RichText::new(capitalize(reverb.kind.hint()))
                .color(theme::text_faint())
                .size(12.5),
        );
        ui.add_space(2.0);
        let top_decay = reverb_top_decay(&reverb);
        screens::tail(
            ui,
            TAIL_SCREEN,
            &Tail {
                label: "График ревербератора",
                hint: "Слева прямой звук, за ним отзвук: линия показывает, как он затихает. Пунктир — \
                       верх отзвука: он гаснет быстрее.",
                on,
                decay: reverb.decay_sec,
                top_decay,
                predelay_ms: reverb.predelay_ms,
                mix: reverb.mix,
            },
        );
        ui.add_space(2.0);
        screens::span(
            ui,
            SPAN_SCREEN,
            &Span {
                label: "Полоса отзвука",
                hint: "Какие частоты звучат в отзвуке: ниже среза низа их нет, выше частоты затухания \
                       верхов они гаснут быстрее.",
                on,
                low_cut: reverb.low_cut_hz,
                damping: reverb.damping_hz,
                top_share: top_decay / reverb.decay_sec.max(0.01),
            },
        );
        ui.add_space(6.0);
        let dials = reverb_dials(reverb.kind);
        let values = [
            reverb.decay_sec,
            reverb.predelay_ms,
            reverb.low_cut_hz,
            reverb.damping_hz,
            reverb.mix,
        ];
        self.dial_row(ui, editor, &dials, &values, 0, on, 10.0, &set);
        note(
            ui,
            "Отзвук звучит и после конца записи: воспроизведение и готовый файл доигрывают его до конца.",
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frequencies_are_read_as_people_type_them() {
        assert_eq!(parse_hertz("100"), Some(100.0));
        assert_eq!(parse_hertz("100 Гц"), Some(100.0));
        assert_eq!(parse_hertz("2,87 кГц"), Some(2870.0));
        assert_eq!(parse_hertz("2.87k"), Some(2870.0));
        assert_eq!(parse_hertz("3к"), Some(3000.0));
        assert_eq!(parse_hertz("12 kHz"), Some(12_000.0));
        assert_eq!(parse_hertz("гул"), None);
        assert_eq!(hertz_field(100.0), "100 Гц");
        assert_eq!(hertz_field(2870.0), "2,87 кГц");
        assert_eq!(hertz_field(12_400.0), "12,4 кГц");
        assert_eq!(millis(1.0), "1,0 мс");
        assert_eq!(millis(200.0), "200 мс");
        assert_eq!(depth(18.0), "18,0 дБ");
    }

    #[test]
    fn ratios_times_and_shares_are_read_as_people_type_them() {
        assert_eq!(parse_ratio("3"), Some(3.0));
        assert_eq!(parse_ratio("3:1"), Some(3.0));
        assert_eq!(parse_ratio("2,5 : 1"), Some(2.5));
        assert_eq!(parse_ratio("сильно"), None);
        assert_eq!(ratio_field(4.0), "4:1");
        assert_eq!(parse_seconds("2,2"), Some(2.2));
        assert_eq!(parse_seconds("2.2 с"), Some(2.2));
        assert_eq!(parse_seconds("1 сек"), Some(1.0));
        assert_eq!(parse_seconds("800 мс"), Some(0.8));
        assert_eq!(parse_seconds("долго"), None);
        assert_eq!(seconds_field(2.2f32 as f64), "2,2 с");
        assert_eq!(parse_percent("20"), Some(0.2));
        assert_eq!(parse_percent("20 %"), Some(0.2));
        assert_eq!(parse_percent("12,5%"), Some(0.125));
        assert_eq!(parse_percent("много"), None);
        assert_eq!(percent_field(0.2f32 as f64), "20 %");
    }

    #[test]
    fn the_graph_scale_goes_both_ways() {
        let plot = eq_plot(Rect::from_min_size(Pos2::ZERO, EQ_SCREEN));
        for hz in [20.0, 100.0, 2870.0, 20_000.0] {
            assert!((plot.hz(plot.x(hz)) - hz).abs() < hz * 1e-4);
        }
        for db in [-24.0, -6.0, 0.0, 12.0] {
            assert!((plot.db(plot.y(db)) - db).abs() < 1e-3);
        }
        assert!(plot.x(1000.0) > plot.x(100.0));
        assert!(plot.y(6.0) < plot.y(0.0));
        // ручка полосы с усилением стоит на своём усилении, ручка фильтра — на кривой
        let mut peak = Band::new(BandKind::Peak, 1000.0);
        peak.gain_db = 6.0;
        assert_eq!(handle_pos(&plot, &peak, -3.0).y, plot.y(6.0));
        let filter = Band::new(BandKind::HighPass, 100.0);
        assert_eq!(handle_pos(&plot, &filter, -3.0).y, plot.y(-3.0));
    }

    #[test]
    fn a_knob_runs_evenly_by_octaves_or_from_zero() {
        let levels = -60.0..=0.0f32;
        assert_eq!(Taper::Even.share(-30.0, &levels), 0.5);
        assert_eq!(Taper::Even.value(0.25, &levels), -45.0);
        let times = 10.0..=1000.0f32;
        assert!((Taper::Octaves.share(100.0, &times) - 0.5).abs() < 1e-6);
        assert!((Taper::Octaves.value(0.5, &times) - 100.0).abs() < 1e-3);
        let holds = 0.0..=1000.0f32;
        assert_eq!(Taper::Square.value(0.5, &holds), 250.0);
        assert_eq!(Taper::Square.share(250.0, &holds), 0.5);
        // туда и обратно — то же число, и за края хода ручка не выходит
        for taper in [Taper::Even, Taper::Octaves, Taper::Square] {
            for value in [10.0f32, 37.0, 480.0, 1000.0] {
                let back = taper.value(taper.share(value, &times), &times);
                assert!((back - value).abs() < value * 1e-4, "{taper:?} {value} {back}");
            }
            assert_eq!(taper.share(5000.0, &times), 1.0);
            assert_eq!(taper.value(-1.0, &times), 10.0);
        }
    }

    #[test]
    fn numbers_from_a_knob_are_round() {
        assert_eq!(db_step(-17.76, false), -18.0);
        assert_eq!(db_step(-17.76, true), -17.8);
        assert_eq!(ms_step(2.54, false), 2.5);
        assert_eq!(ms_step(47.4, false), 47.0);
        assert_eq!(ms_step(123.0, false), 125.0);
        assert_eq!(ms_step(123.0, true), 123.0);
        assert_eq!(hz_step(87.4, false), 87.0);
        assert_eq!(hz_step(123.4, false), 123.0);
        assert_eq!(hz_step(6234.0, false), 6230.0);
        assert_eq!(hz_step(12_345.0, false), 12_300.0);
        assert_eq!(hz_step(6234.4, true), 6234.0);
        assert_eq!(ratio_step(2.96, false), 3.0);
        assert_eq!(ratio_step(7.8, false), 8.0);
        assert_eq!(ratio_step(7.8, true), 7.8);
        assert_eq!(seconds_step(0.72, false), 0.7);
        assert_eq!(seconds_step(2.26, false), 2.3);
        assert_eq!(seconds_step(2.26, true), 2.26);
        assert_eq!(percent_step(0.204, false), 0.2);
    }

    #[test]
    fn every_setting_has_a_knob_that_starts_inside_its_range() {
        let sets: Vec<Vec<Dial>> = vec![
            denoise_dials().into(),
            gate_dials().into(),
            compressor_dials().into(),
            deesser_dials().into(),
            limiter_dials().into(),
            reverb_dials(ReverbKind::Room).into(),
            reverb_dials(ReverbKind::Hall).into(),
            reverb_dials(ReverbKind::Plate).into(),
        ];
        let mut labels = std::collections::HashSet::new();
        for (set, dial) in sets
            .iter()
            .enumerate()
            .flat_map(|(n, set)| set.iter().map(move |d| (n, d)))
        {
            assert!(dial.field.range.contains(&dial.reset), "{}", dial.label);
            if let Some(origin) = dial.origin {
                assert!(dial.field.range.contains(&origin), "{}", dial.label);
            }
            // обычное значение проходит через ручку и шаг без изменений
            let share = dial.taper.share(dial.reset, &dial.field.range);
            let back = (dial.step)(dial.taper.value(share, &dial.field.range), true);
            assert!(
                (back - dial.reset).abs() <= dial.reset.abs() * 1e-3 + 1e-3,
                "{}: {} → {back}",
                dial.label,
                dial.reset
            );
            // имя у каждого поля своё (у трёх видов ревербератора ручки одни и те же)
            assert!(labels.insert(dial.label) || set >= 6, "{}", dial.label);
            assert!(dial.label.starts_with(dial.name), "{}", dial.label);
        }
    }
}
