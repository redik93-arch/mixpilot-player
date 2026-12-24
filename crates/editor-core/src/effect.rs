//! Эффекты дорожек и мастера: эквалайзер, шумоподавление, гейт, компрессор, де-эссер, лимитер и
//! ревербератор.
//!
//! Здесь только настройки эффектов и их названия. Звук через эффекты пропускает сведение
//! (`mixpilot-editor-audio`). Цепочка дорожки стоит до её огибающей, громкости и панорамы, цепочка
//! мастера — после суммы дорожек, до громкости мастера; звук проходит цепочку сверху вниз.
//! Выключенный эффект звук не трогает: это обход.

use crate::model::EffectId;
use crate::time::Time;
use serde::{Deserialize, Serialize};

/// Пределы частоты полосы эквалайзера, Гц.
pub const FREQ_MIN: f32 = 20.0;
pub const FREQ_MAX: f32 = 20_000.0;
/// Пределы усиления полосы, дБ: от −24 до +24.
pub const BAND_GAIN_MAX_DB: f32 = 24.0;
/// Пределы ширины полосы, октавы.
pub const WIDTH_MIN: f32 = 0.02;
pub const WIDTH_MAX: f32 = 4.0;
/// Сколько полос бывает в одном эквалайзере.
pub const BANDS_MAX: usize = 16;

/// Число для показа: один знак после запятой, минус настоящий, плюс у положительных.
fn signed(value: f32) -> String {
    let rounded = (value * 10.0).round() / 10.0;
    let text = format!("{:.1}", rounded.abs()).replace('.', ",");
    if rounded < 0.0 {
        format!("−{text}")
    } else if rounded > 0.0 {
        format!("+{text}")
    } else {
        text
    }
}

/// Частота для показа: «100 Гц», «2,5 кГц».
pub fn hertz_text(hz: f32) -> String {
    if hz >= 10_000.0 {
        format!("{} кГц", (hz / 1000.0).round())
    } else if hz >= 1000.0 {
        let khz = format!("{:.2}", hz / 1000.0);
        let khz = khz.trim_end_matches('0').trim_end_matches('.');
        format!("{} кГц", khz.replace('.', ","))
    } else {
        format!("{} Гц", hz.round())
    }
}

fn number(value: f32, digits: usize) -> String {
    format!("{value:.digits$}").replace('.', ",").replace('-', "−")
}

/// Время в миллисекундах для показа: «1,0 мс», «200 мс».
pub fn millis_text(ms: f32) -> String {
    if ms < 10.0 {
        format!("{} мс", number(ms, 1))
    } else {
        format!("{} мс", ms.round())
    }
}

/// Время в секундах для показа: «0,7 с», «2,25 с», «10 с».
pub fn seconds_text(secs: f32) -> String {
    let text = format!("{secs:.2}");
    let text = text.trim_end_matches('0').trim_end_matches('.');
    format!("{} с", text.replace('.', ","))
}

/// Отношение компрессора для показа: «3:1», «2,5:1».
pub fn ratio_text(ratio: f32) -> String {
    let text = format!("{ratio:.1}");
    let text = text.trim_end_matches('0').trim_end_matches('.');
    format!("{}:1", text.replace('.', ","))
}

/// Доля от 0 до 1 для показа процентами: «20 %».
pub fn percent_text(share: f32) -> String {
    format!("{} %", (share * 100.0).round())
}

/// Вид полосы эквалайзера. Слова видов те же, что в уроках MixPilot: `hpf`, `lowshelf`, `peak`,
/// `notch`, `highshelf`, `lpf`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum BandKind {
    /// Фильтр высоких частот: всё ниже частоты уходит, 12 дБ на октаву.
    #[serde(rename = "hpf")]
    HighPass,
    /// Полка снизу: всё ниже частоты громче или тише на усиление.
    #[serde(rename = "lowshelf")]
    LowShelf,
    /// Полоса: подъём или срез вокруг частоты шириной в октавах.
    #[serde(rename = "peak")]
    Peak,
    /// Вырез: узкая полоса вокруг частоты уходит до дна.
    #[serde(rename = "notch")]
    Notch,
    /// Полка сверху.
    #[serde(rename = "highshelf")]
    HighShelf,
    /// Фильтр низких частот: всё выше частоты уходит.
    #[serde(rename = "lpf")]
    LowPass,
}

impl BandKind {
    pub const ALL: [BandKind; 6] = [
        BandKind::HighPass,
        BandKind::LowShelf,
        BandKind::Peak,
        BandKind::Notch,
        BandKind::HighShelf,
        BandKind::LowPass,
    ];

    /// Слово вида: так он записан в уроке и в файле проекта.
    pub fn code(self) -> &'static str {
        match self {
            BandKind::HighPass => "hpf",
            BandKind::LowShelf => "lowshelf",
            BandKind::Peak => "peak",
            BandKind::Notch => "notch",
            BandKind::HighShelf => "highshelf",
            BandKind::LowPass => "lpf",
        }
    }

    /// Вид по слову из урока; регистр не важен.
    pub fn from_code(word: &str) -> Option<BandKind> {
        let word = word.trim();
        BandKind::ALL
            .into_iter()
            .find(|kind| kind.code().eq_ignore_ascii_case(word))
    }

    /// Название в окне эквалайзера.
    pub fn title(self) -> &'static str {
        match self {
            BandKind::HighPass => "ФВЧ",
            BandKind::LowShelf => "Низкая полка",
            BandKind::Peak => "Полоса",
            BandKind::Notch => "Вырез",
            BandKind::HighShelf => "Высокая полка",
            BandKind::LowPass => "ФНЧ",
        }
    }

    /// Название по-английски: для подсказки, как этот вид зовут в других программах.
    pub fn english(self) -> &'static str {
        match self {
            BandKind::HighPass => "High-pass",
            BandKind::LowShelf => "Low shelf",
            BandKind::Peak => "Band (peak)",
            BandKind::Notch => "Notch",
            BandKind::HighShelf => "High shelf",
            BandKind::LowPass => "Low-pass",
        }
    }

    /// Что эта полоса делает, одной строкой.
    pub fn hint(self) -> &'static str {
        match self {
            BandKind::HighPass => "срезает всё ниже частоты: гул, грохот, удары по стойке",
            BandKind::LowShelf => "поднимает или опускает всё ниже частоты",
            BandKind::Peak => "поднимает или опускает звук вокруг частоты",
            BandKind::Notch => "вырезает до дна узкую полосу вокруг частоты: свист, звон",
            BandKind::HighShelf => "поднимает или опускает всё выше частоты",
            BandKind::LowPass => "срезает всё выше частоты: шипение, свист",
        }
    }

    /// У полосы есть усиление: у фильтров и выреза его нет.
    pub fn has_gain(self) -> bool {
        matches!(self, BandKind::LowShelf | BandKind::Peak | BandKind::HighShelf)
    }

    /// У полосы есть ширина.
    pub fn has_width(self) -> bool {
        matches!(self, BandKind::Peak | BandKind::Notch)
    }
}

fn on() -> bool {
    true
}

fn is_on(value: &bool) -> bool {
    *value
}

fn default_width() -> f32 {
    1.0
}

/// Полоса эквалайзера.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Band {
    #[serde(rename = "type")]
    pub kind: BandKind,
    /// Выключенная полоса звук не меняет.
    #[serde(default = "on", skip_serializing_if = "is_on")]
    pub enabled: bool,
    /// Частота, Гц: середина полосы, край полки или срез фильтра.
    pub freq: f32,
    /// Усиление, дБ: у полосы и полок.
    #[serde(default)]
    pub gain_db: f32,
    /// Ширина, октавы: у полосы и выреза.
    #[serde(default = "default_width")]
    pub width: f32,
}

impl Band {
    /// Новая включённая полоса на частоте `freq`: ровная (0 дБ), шириной в октаву, а вырез —
    /// в десятую часть октавы.
    pub fn new(kind: BandKind, freq: f32) -> Band {
        Band {
            kind,
            enabled: true,
            freq: freq.clamp(FREQ_MIN, FREQ_MAX),
            gain_db: 0.0,
            width: if kind == BandKind::Notch { 0.1 } else { 1.0 },
        }
    }

    /// Частота, на которой ставится новая полоса этого вида, если места не назвали.
    pub fn default_freq(kind: BandKind) -> f32 {
        match kind {
            BandKind::HighPass => 100.0,
            BandKind::LowShelf => 200.0,
            BandKind::Peak | BandKind::Notch => 1000.0,
            BandKind::HighShelf => 5000.0,
            BandKind::LowPass => 10_000.0,
        }
    }

    /// Полоса в своих пределах. Нечисло — ошибка.
    pub fn clamped(mut self) -> Result<Band, String> {
        if [self.freq, self.gain_db, self.width].iter().any(|v| v.is_nan()) {
            return Err("у полосы эквалайзера частота, усиление и ширина — числа".into());
        }
        self.freq = self.freq.clamp(FREQ_MIN, FREQ_MAX);
        self.gain_db = self.gain_db.clamp(-BAND_GAIN_MAX_DB, BAND_GAIN_MAX_DB);
        self.width = self.width.clamp(WIDTH_MIN, WIDTH_MAX);
        Ok(self)
    }

    /// Одной строкой: «ФВЧ 100 Гц», «Вырез 2,87 кГц, 0,10 окт», «Полоса 1 кГц −6,0 дБ, 1,00 окт».
    pub fn describe(&self) -> String {
        let mut text = format!("{} {}", self.kind.title(), hertz_text(self.freq));
        if self.kind.has_gain() {
            text += &format!(" {} дБ", signed(self.gain_db));
        }
        if self.kind.has_width() {
            text += &format!(", {} окт", number(self.width, 2));
        }
        if !self.enabled {
            text += " (выкл)";
        }
        text
    }
}

/// Эквалайзер: полосы, которые работают одна за другой.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Equalizer {
    #[serde(default)]
    pub bands: Vec<Band>,
}

/// Отпечаток шума: средняя мощность каждой полосы спектра там, где играл только фон.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NoiseProfile {
    /// Частота дискретизации, на которой отпечаток снят.
    pub rate: u32,
    /// Мощность полос спектра от нуля до половины частоты дискретизации, дБ. Полос на одну
    /// больше половины длины окна, по которому снят отпечаток.
    pub bins: Vec<f32>,
    /// Откуда снят: начало первого отрезка на ленте.
    pub from: Time,
    /// Сколько звука в него вошло.
    pub len: Time,
}

impl NoiseProfile {
    /// Длина окна спектра, по которому снят отпечаток.
    pub fn window(&self) -> usize {
        2 * self.bins.len().saturating_sub(1)
    }

    pub fn validate(&self) -> Result<(), String> {
        let window = self.window();
        if !(8_000..=384_000).contains(&self.rate)
            || window < 64
            || !window.is_power_of_two()
            || self.bins.iter().any(|v| !v.is_finite())
            || self.len < Time::ZERO
        {
            return Err("отпечаток шума испорчен".into());
        }
        Ok(())
    }
}

/// Пределы шумоподавления, дБ.
pub const REDUCTION_MAX_DB: f32 = 40.0;
pub const NOISE_THRESHOLD_MAX_DB: f32 = 12.0;

/// Шумоподавление: вычитает из звука шум по отпечатку, снятому в паузе.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Denoise {
    /// Глубина: насколько тише становится шум, дБ. Глубже — тише фон, но речь может «булькать».
    pub reduction_db: f32,
    /// Порог: на сколько линия шума выше отпечатка, дБ. Отпечаток — средняя мощность шума, а сам
    /// шум то и дело выскакивает выше средней; на обычных +6 дБ уходят и эти всплески. Выше —
    /// убирается больше, вместе с тихими звуками речи; ниже — фон остаётся «пузырями».
    pub threshold_db: f32,
    /// Отпечаток шума. Пока его нет, звук идёт как есть.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<NoiseProfile>,
}

impl Default for Denoise {
    fn default() -> Self {
        Denoise {
            reduction_db: 18.0,
            threshold_db: 6.0,
            profile: None,
        }
    }
}

/// Пределы гейта.
pub const GATE_THRESHOLD_MIN_DB: f32 = -80.0;
pub const GATE_RANGE_MAX_DB: f32 = 80.0;

/// Гейт: закрывает звук, когда он тише порога (паузы), и открывает, когда громче (речь).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Gate {
    /// Порог, дБFS: тише — гейт закрыт.
    pub threshold_db: f32,
    /// Атака, мс: как быстро гейт открывается.
    pub attack_ms: f32,
    /// Удержание, мс: сколько гейт ждёт открытым после того, как звук стал тише порога.
    pub hold_ms: f32,
    /// Восстановление, мс: как плавно гейт закрывается.
    pub release_ms: f32,
    /// Глубина, дБ: насколько тише звук, когда гейт закрыт.
    pub range_db: f32,
}

impl Default for Gate {
    fn default() -> Self {
        Gate {
            threshold_db: -45.0,
            attack_ms: 1.0,
            hold_ms: 50.0,
            release_ms: 200.0,
            range_db: 40.0,
        }
    }
}

impl Gate {
    /// Гейт в своих пределах. Нечисло — ошибка.
    pub fn clamped(mut self) -> Result<Gate, String> {
        let values = [
            self.threshold_db,
            self.attack_ms,
            self.hold_ms,
            self.release_ms,
            self.range_db,
        ];
        if values.iter().any(|v| v.is_nan()) {
            return Err("настройки гейта — числа".into());
        }
        self.threshold_db = self.threshold_db.clamp(GATE_THRESHOLD_MIN_DB, 0.0);
        self.attack_ms = self.attack_ms.clamp(0.1, 100.0);
        self.hold_ms = self.hold_ms.clamp(0.0, 1000.0);
        self.release_ms = self.release_ms.clamp(5.0, 3000.0);
        self.range_db = self.range_db.clamp(0.0, GATE_RANGE_MAX_DB);
        Ok(self)
    }
}

/// Пределы компрессора.
pub const COMP_THRESHOLD_MIN_DB: f32 = -60.0;
pub const COMP_RATIO_MAX: f32 = 20.0;
pub const COMP_KNEE_MAX_DB: f32 = 24.0;
pub const COMP_MAKEUP_MIN_DB: f32 = -12.0;
pub const COMP_MAKEUP_MAX_DB: f32 = 24.0;

/// Компрессор: убавляет звук, который громче порога, и разница между тихим и громким
/// становится меньше. Уровень он меряет как среднюю мощность за несколько миллисекунд, по обоим
/// каналам сразу, и считает так, что ровный тон с пиками на 0 дБFS — это 0 дБ.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Compressor {
    /// Порог, дБFS: звук громче порога компрессор убавляет.
    pub threshold_db: f32,
    /// Отношение: во сколько раз меньше становится превышение над порогом. 4 — это «4:1».
    pub ratio: f32,
    /// Атака, мс: как быстро компрессор убавляет звук, когда тот стал громче порога.
    pub attack_ms: f32,
    /// Восстановление, мс: как быстро он отпускает звук обратно.
    pub release_ms: f32,
    /// Колено, дБ: ширина плавного перехода вокруг порога. Ноль — излом ровно на пороге.
    #[serde(default)]
    pub knee_db: f32,
    /// Усиление после сжатия, дБ: возвращает громкость, которую компрессор убавил.
    #[serde(default)]
    pub makeup_db: f32,
}

impl Default for Compressor {
    fn default() -> Self {
        Compressor {
            threshold_db: -18.0,
            ratio: 3.0,
            attack_ms: 10.0,
            release_ms: 120.0,
            knee_db: 6.0,
            makeup_db: 0.0,
        }
    }
}

impl Compressor {
    /// Компрессор в своих пределах. Нечисло — ошибка.
    pub fn clamped(mut self) -> Result<Compressor, String> {
        let values = [
            self.threshold_db,
            self.ratio,
            self.attack_ms,
            self.release_ms,
            self.knee_db,
            self.makeup_db,
        ];
        if values.iter().any(|v| v.is_nan()) {
            return Err("настройки компрессора — числа".into());
        }
        self.threshold_db = self.threshold_db.clamp(COMP_THRESHOLD_MIN_DB, 0.0);
        self.ratio = self.ratio.clamp(1.0, COMP_RATIO_MAX);
        self.attack_ms = self.attack_ms.clamp(0.1, 200.0);
        self.release_ms = self.release_ms.clamp(10.0, 2000.0);
        self.knee_db = self.knee_db.clamp(0.0, COMP_KNEE_MAX_DB);
        self.makeup_db = self.makeup_db.clamp(COMP_MAKEUP_MIN_DB, COMP_MAKEUP_MAX_DB);
        Ok(self)
    }

    /// Кривая компрессора: на сколько децибел он убавляет звук уровня `level_db` (дБFS), когда
    /// уровень держится. Ноль или меньше нуля; усиление после сжатия сюда не входит.
    pub fn reduction_db(&self, level_db: f32) -> f32 {
        let slope = 1.0 - 1.0 / self.ratio.max(1.0);
        let over = level_db - self.threshold_db;
        let knee = self.knee_db.max(0.0);
        if 2.0 * over <= -knee {
            0.0
        } else if 2.0 * over < knee {
            // в колене наклон растёт от нуля до полного
            -slope * (over + knee / 2.0).powi(2) / (2.0 * knee)
        } else {
            -slope * over
        }
    }

    /// Уровень на выходе при уровне `level_db` на входе, дБFS: кривая вместе с усилением.
    pub fn output_db(&self, level_db: f32) -> f32 {
        level_db + self.reduction_db(level_db) + self.makeup_db
    }
}

/// Пределы лимитера.
pub const LIMITER_GAIN_MAX_DB: f32 = 24.0;
pub const LIMITER_CEILING_MIN_DB: f32 = -24.0;

/// Лимитер: не пускает сэмплы выше потолка. Он видит звук на несколько миллисекунд вперёд и
/// убавляет громкость заранее, поэтому пик проходит без искажений, а звук выходит с этой же
/// задержкой (сведение её возвращает). Усилением на входе звук подводят к потолку: чем оно
/// больше, тем громче и плотнее результат.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Limiter {
    /// Усиление на входе, дБ.
    #[serde(default)]
    pub gain_db: f32,
    /// Потолок, дБFS: выше него сэмплы не выходят.
    pub ceiling_db: f32,
    /// Восстановление, мс: как быстро лимитер возвращает громкость после пика.
    pub release_ms: f32,
}

impl Default for Limiter {
    fn default() -> Self {
        Limiter {
            gain_db: 0.0,
            ceiling_db: -1.0,
            release_ms: 100.0,
        }
    }
}

impl Limiter {
    /// Лимитер в своих пределах. Нечисло — ошибка.
    pub fn clamped(mut self) -> Result<Limiter, String> {
        if [self.gain_db, self.ceiling_db, self.release_ms]
            .iter()
            .any(|v| v.is_nan())
        {
            return Err("настройки лимитера — числа".into());
        }
        self.gain_db = self.gain_db.clamp(0.0, LIMITER_GAIN_MAX_DB);
        self.ceiling_db = self.ceiling_db.clamp(LIMITER_CEILING_MIN_DB, 0.0);
        self.release_ms = self.release_ms.clamp(10.0, 1000.0);
        Ok(self)
    }
}

/// Пределы де-эссера.
pub const DEESSER_FREQ_MIN: f32 = 2000.0;
pub const DEESSER_FREQ_MAX: f32 = 12_000.0;
pub const DEESSER_THRESHOLD_MIN_DB: f32 = -60.0;
pub const DEESSER_RANGE_MAX_DB: f32 = 24.0;

/// Де-эссер: убавляет свистящие, только пока они звучат: резкие «с», «ш», «ц». Он слушает верх
/// звука и, когда тот громче порога, убавляет широкую полосу вокруг своей частоты; остальное
/// время звук идёт как есть.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeEsser {
    /// Частота, Гц: середина полосы, в которой живут свистящие и которую де-эссер убавляет.
    pub freq: f32,
    /// Порог, дБFS: свистящие громче порога убавляются.
    pub threshold_db: f32,
    /// Глубина, дБ: сильнее этого полоса не убавляется.
    pub range_db: f32,
}

impl Default for DeEsser {
    fn default() -> Self {
        DeEsser {
            freq: 6000.0,
            threshold_db: -30.0,
            range_db: 10.0,
        }
    }
}

impl DeEsser {
    /// Де-эссер в своих пределах. Нечисло — ошибка.
    pub fn clamped(mut self) -> Result<DeEsser, String> {
        if [self.freq, self.threshold_db, self.range_db]
            .iter()
            .any(|v| v.is_nan())
        {
            return Err("настройки де-эссера — числа".into());
        }
        self.freq = self.freq.clamp(DEESSER_FREQ_MIN, DEESSER_FREQ_MAX);
        self.threshold_db = self.threshold_db.clamp(DEESSER_THRESHOLD_MIN_DB, 0.0);
        self.range_db = self.range_db.clamp(0.0, DEESSER_RANGE_MAX_DB);
        Ok(self)
    }
}

/// Пределы ревербератора.
pub const REVERB_DECAY_MIN: f32 = 0.2;
pub const REVERB_DECAY_MAX: f32 = 10.0;
pub const REVERB_PREDELAY_MAX_MS: f32 = 200.0;
pub const REVERB_LOW_CUT_MAX: f32 = 1000.0;
pub const REVERB_DAMPING_MIN: f32 = 1000.0;

/// Вид ревербератора: какое помещение он изображает.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ReverbKind {
    /// Комната: близкие стены, короткий плотный отзвук.
    Room,
    /// Зал: большой объём, отзвук нарастает не сразу и затухает долго.
    Hall,
    /// Пластина: студийный ревербератор на стальном листе, яркий и плотный с первого мгновения.
    Plate,
}

impl ReverbKind {
    pub const ALL: [ReverbKind; 3] = [ReverbKind::Room, ReverbKind::Hall, ReverbKind::Plate];

    /// Слово вида: так он записан в файле проекта.
    pub fn code(self) -> &'static str {
        match self {
            ReverbKind::Room => "room",
            ReverbKind::Hall => "hall",
            ReverbKind::Plate => "plate",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            ReverbKind::Room => "Комната",
            ReverbKind::Hall => "Зал",
            ReverbKind::Plate => "Пластина",
        }
    }

    pub fn english(self) -> &'static str {
        match self {
            ReverbKind::Room => "Room",
            ReverbKind::Hall => "Hall",
            ReverbKind::Plate => "Plate",
        }
    }

    /// Чем вид звучит, одной строкой.
    pub fn hint(self) -> &'static str {
        match self {
            ReverbKind::Room => "небольшое помещение: короткий плотный отзвук, голос остаётся близко",
            ReverbKind::Hall => "большой зал: отзвук нарастает не сразу и затухает долго",
            ReverbKind::Plate => "студийная пластина: яркий и плотный отзвук с первого мгновения",
        }
    }

    /// Обычные настройки этого вида.
    pub fn usual(self) -> Reverb {
        match self {
            ReverbKind::Room => Reverb {
                kind: self,
                decay_sec: 0.7,
                predelay_ms: 5.0,
                low_cut_hz: 150.0,
                damping_hz: 7000.0,
                mix: 0.15,
            },
            ReverbKind::Hall => Reverb {
                kind: self,
                decay_sec: 2.2,
                predelay_ms: 25.0,
                low_cut_hz: 120.0,
                damping_hz: 5000.0,
                mix: 0.2,
            },
            ReverbKind::Plate => Reverb {
                kind: self,
                decay_sec: 1.5,
                predelay_ms: 0.0,
                low_cut_hz: 200.0,
                damping_hz: 9000.0,
                mix: 0.2,
            },
        }
    }
}

/// Ревербератор: добавляет к звуку отзвук помещения. Стоит на дорожке в разрыв, поэтому у него
/// есть доля: сколько в звуке отзвука и сколько прямого звука.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Reverb {
    /// Вид: комната, зал или пластина.
    #[serde(rename = "space")]
    pub kind: ReverbKind,
    /// Время, с: за сколько отзвук затихает на 60 дБ.
    pub decay_sec: f32,
    /// Предзадержка, мс: пауза между прямым звуком и отзвуком. С ней голос не тонет в отзвуке.
    #[serde(default)]
    pub predelay_ms: f32,
    /// Срез низа, Гц: ниже этой частоты звук в ревербератор не идёт, и отзвук не гудит.
    pub low_cut_hz: f32,
    /// Затухание верхов, Гц: выше этой частоты отзвук гаснет быстрее, как в настоящем помещении.
    pub damping_hz: f32,
    /// Доля отзвука, от 0 до 1: 0 — только прямой звук, 1 — только отзвук.
    pub mix: f32,
}

impl Default for Reverb {
    fn default() -> Self {
        ReverbKind::Hall.usual()
    }
}

impl Reverb {
    /// Ревербератор в своих пределах. Нечисло — ошибка.
    pub fn clamped(mut self) -> Result<Reverb, String> {
        let values = [
            self.decay_sec,
            self.predelay_ms,
            self.low_cut_hz,
            self.damping_hz,
            self.mix,
        ];
        if values.iter().any(|v| v.is_nan()) {
            return Err("настройки ревербератора — числа".into());
        }
        self.decay_sec = self.decay_sec.clamp(REVERB_DECAY_MIN, REVERB_DECAY_MAX);
        self.predelay_ms = self.predelay_ms.clamp(0.0, REVERB_PREDELAY_MAX_MS);
        self.low_cut_hz = self.low_cut_hz.clamp(FREQ_MIN, REVERB_LOW_CUT_MAX);
        self.damping_hz = self.damping_hz.clamp(REVERB_DAMPING_MIN, FREQ_MAX);
        self.mix = self.mix.clamp(0.0, 1.0);
        Ok(self)
    }

    /// Тот же ревербератор другого вида: настройки становятся обычными для этого вида, а доля
    /// отзвука остаётся.
    pub fn of_kind(&self, kind: ReverbKind) -> Reverb {
        Reverb {
            mix: self.mix,
            ..kind.usual()
        }
    }

    /// Хвост: сколько отзвук звучит после того, как звук кончился. Предзадержка, время
    /// затухания на 60 дБ и десятая доля секунды на то, чтобы отзвук собрался; с точностью до
    /// миллисекунды.
    pub fn tail(&self) -> Time {
        let millis = f64::from(self.decay_sec) * 1000.0 + f64::from(self.predelay_ms) + 100.0;
        Time::from_millis(millis.round() as i64)
    }
}

/// Параметр эффекта, как его показывает окно эффекта и видит проверка урока.
#[derive(Clone, Debug, PartialEq)]
pub struct Param {
    /// Название в окне.
    pub name: &'static str,
    /// Название по-английски: по нему параметр ищут уроки, написанные для других программ.
    pub english: &'static str,
    /// Число; у параметра словами — `NaN`.
    pub value: f64,
    /// Как значение написано в окне.
    pub text: String,
}

/// Вид эффекта без настроек: для меню «Добавить эффект».
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum EffectType {
    Equalizer,
    Denoise,
    Gate,
    Compressor,
    DeEsser,
    Limiter,
    Reverb,
}

impl EffectType {
    /// Все виды, в том порядке, в каком они стоят в меню «Добавить эффект».
    pub const ALL: [EffectType; 7] = [
        EffectType::Equalizer,
        EffectType::Denoise,
        EffectType::Gate,
        EffectType::Compressor,
        EffectType::DeEsser,
        EffectType::Limiter,
        EffectType::Reverb,
    ];

    pub fn title(self) -> &'static str {
        match self {
            EffectType::Equalizer => "Эквалайзер",
            EffectType::Denoise => "Шумоподавление",
            EffectType::Gate => "Гейт",
            EffectType::Compressor => "Компрессор",
            EffectType::DeEsser => "Де-эссер",
            EffectType::Limiter => "Лимитер",
            EffectType::Reverb => "Ревербератор",
        }
    }

    pub fn english(self) -> &'static str {
        match self {
            EffectType::Equalizer => "Equalizer (EQ)",
            EffectType::Denoise => "Noise reduction",
            EffectType::Gate => "Noise gate",
            EffectType::Compressor => "Compressor",
            EffectType::DeEsser => "De-esser",
            EffectType::Limiter => "Limiter",
            EffectType::Reverb => "Reverb",
        }
    }

    /// Что эффект делает, одной строкой: для меню.
    pub fn hint(self) -> &'static str {
        match self {
            EffectType::Equalizer => "фильтры и полосы: убрать гул, вырезать звон, поправить тембр",
            EffectType::Denoise => "вычитает ровный шум по отпечатку, снятому в паузе",
            EffectType::Gate => "закрывает паузы, где остался только фон",
            EffectType::Compressor => "убавляет громкое: голос звучит ровнее и плотнее",
            EffectType::DeEsser => "смягчает резкие «с» и «ш», остальное не трогает",
            EffectType::Limiter => "не пускает пики выше потолка и подводит громкость к нему",
            EffectType::Reverb => "добавляет отзвук помещения: комната, зал или пластина",
        }
    }

    /// Новый эффект этого вида с обычными настройками.
    pub fn fresh(self) -> EffectKind {
        match self {
            EffectType::Equalizer => EffectKind::Equalizer(Equalizer::default()),
            EffectType::Denoise => EffectKind::Denoise(Denoise::default()),
            EffectType::Gate => EffectKind::Gate(Gate::default()),
            EffectType::Compressor => EffectKind::Compressor(Compressor::default()),
            EffectType::DeEsser => EffectKind::DeEsser(DeEsser::default()),
            EffectType::Limiter => EffectKind::Limiter(Limiter::default()),
            EffectType::Reverb => EffectKind::Reverb(Reverb::default()),
        }
    }
}

/// Эффект с его настройками.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "kebab-case")]
pub enum EffectKind {
    #[serde(rename = "eq")]
    Equalizer(Equalizer),
    Denoise(Denoise),
    Gate(Gate),
    Compressor(Compressor),
    DeEsser(DeEsser),
    Limiter(Limiter),
    Reverb(Reverb),
}

impl EffectKind {
    pub fn kind(&self) -> EffectType {
        match self {
            EffectKind::Equalizer(_) => EffectType::Equalizer,
            EffectKind::Denoise(_) => EffectType::Denoise,
            EffectKind::Gate(_) => EffectType::Gate,
            EffectKind::Compressor(_) => EffectType::Compressor,
            EffectKind::DeEsser(_) => EffectType::DeEsser,
            EffectKind::Limiter(_) => EffectType::Limiter,
            EffectKind::Reverb(_) => EffectType::Reverb,
        }
    }

    /// Хвост эффекта: сколько он звучит после того, как звук на входе кончился. Хвост есть
    /// только у ревербератора.
    pub fn tail(&self) -> Time {
        match self {
            EffectKind::Reverb(reverb) => reverb.tail(),
            _ => Time::ZERO,
        }
    }

    pub fn title(&self) -> &'static str {
        self.kind().title()
    }

    /// Параметры по порядку, как в окне эффекта. У эквалайзера параметров нет: у него полосы.
    pub fn params(&self) -> Vec<Param> {
        let db = |name, english, value: f32| Param {
            name,
            english,
            value: f64::from(value),
            text: format!("{} дБ", signed(value)),
        };
        let ms = |name, english, value: f32| Param {
            name,
            english,
            value: f64::from(value),
            text: millis_text(value),
        };
        let hz = |name, english, value: f32| Param {
            name,
            english,
            value: f64::from(value),
            text: hertz_text(value),
        };
        match self {
            EffectKind::Equalizer(_) => Vec::new(),
            EffectKind::Denoise(denoise) => vec![
                Param {
                    name: "Режим",
                    english: "Mode",
                    value: f64::NAN,
                    text: if denoise.profile.is_some() {
                        "вычитание шума по отпечатку".into()
                    } else {
                        "нет отпечатка: шум не убирается".into()
                    },
                },
                db("Глубина", "Reduction", denoise.reduction_db),
                db("Порог", "Threshold", denoise.threshold_db),
            ],
            EffectKind::Gate(gate) => vec![
                db("Порог", "Threshold", gate.threshold_db),
                ms("Атака", "Attack", gate.attack_ms),
                ms("Удержание", "Hold", gate.hold_ms),
                ms("Восстановление", "Release", gate.release_ms),
                db("Глубина", "Range", gate.range_db),
            ],
            EffectKind::Compressor(comp) => vec![
                db("Порог", "Threshold", comp.threshold_db),
                Param {
                    name: "Отношение",
                    english: "Ratio",
                    value: f64::from(comp.ratio),
                    text: ratio_text(comp.ratio),
                },
                ms("Атака", "Attack", comp.attack_ms),
                ms("Восстановление", "Release", comp.release_ms),
                db("Колено", "Knee", comp.knee_db),
                db("Усиление", "Makeup gain", comp.makeup_db),
            ],
            EffectKind::DeEsser(deesser) => vec![
                hz("Частота", "Frequency", deesser.freq),
                db("Порог", "Threshold", deesser.threshold_db),
                db("Глубина", "Range", deesser.range_db),
            ],
            EffectKind::Limiter(limiter) => vec![
                db("Усиление", "Gain", limiter.gain_db),
                db("Потолок", "Ceiling", limiter.ceiling_db),
                ms("Восстановление", "Release", limiter.release_ms),
            ],
            EffectKind::Reverb(reverb) => vec![
                Param {
                    name: "Вид",
                    english: "Type",
                    value: f64::NAN,
                    text: reverb.kind.title().into(),
                },
                Param {
                    name: "Время",
                    english: "Decay time",
                    value: f64::from(reverb.decay_sec),
                    text: seconds_text(reverb.decay_sec),
                },
                ms("Предзадержка", "Pre-delay", reverb.predelay_ms),
                hz("Срез низа", "Low cut", reverb.low_cut_hz),
                hz("Затухание верхов", "High damping", reverb.damping_hz),
                Param {
                    name: "Доля",
                    english: "Mix",
                    value: f64::from(reverb.mix) * 100.0,
                    text: percent_text(reverb.mix),
                },
            ],
        }
    }

    /// Настройки в своих пределах. Нечисло или испорченный отпечаток — ошибка.
    pub fn clamped(self) -> Result<EffectKind, String> {
        Ok(match self {
            EffectKind::Equalizer(eq) => {
                if eq.bands.len() > BANDS_MAX {
                    return Err(format!("в эквалайзере не больше {BANDS_MAX} полос"));
                }
                let bands = eq
                    .bands
                    .into_iter()
                    .map(Band::clamped)
                    .collect::<Result<_, _>>()?;
                EffectKind::Equalizer(Equalizer { bands })
            }
            EffectKind::Denoise(mut denoise) => {
                if denoise.reduction_db.is_nan() || denoise.threshold_db.is_nan() {
                    return Err("настройки шумоподавления — числа".into());
                }
                if let Some(profile) = &denoise.profile {
                    profile.validate()?;
                }
                denoise.reduction_db = denoise.reduction_db.clamp(0.0, REDUCTION_MAX_DB);
                denoise.threshold_db = denoise
                    .threshold_db
                    .clamp(-NOISE_THRESHOLD_MAX_DB, NOISE_THRESHOLD_MAX_DB);
                EffectKind::Denoise(denoise)
            }
            EffectKind::Gate(gate) => EffectKind::Gate(gate.clamped()?),
            EffectKind::Compressor(comp) => EffectKind::Compressor(comp.clamped()?),
            EffectKind::DeEsser(deesser) => EffectKind::DeEsser(deesser.clamped()?),
            EffectKind::Limiter(limiter) => EffectKind::Limiter(limiter.clamped()?),
            EffectKind::Reverb(reverb) => EffectKind::Reverb(reverb.clamped()?),
        })
    }

    /// Одной строкой, для решения преподавателя словами: «ФВЧ 100 Гц; Вырез 2,87 кГц, 0,10 окт».
    pub fn describe(&self) -> String {
        match self {
            EffectKind::Equalizer(eq) if eq.bands.is_empty() => "без полос".into(),
            EffectKind::Equalizer(eq) => eq.bands.iter().map(Band::describe).collect::<Vec<_>>().join("; "),
            EffectKind::Denoise(denoise) => {
                let profile = match &denoise.profile {
                    Some(profile) => format!(
                        "отпечаток снят ({} с)",
                        number(profile.len.as_secs_f64() as f32, 1)
                    ),
                    None => "без отпечатка".into(),
                };
                format!(
                    "{profile}, глубина {} дБ, порог {} дБ",
                    signed(denoise.reduction_db).trim_start_matches('+'),
                    signed(denoise.threshold_db)
                )
            }
            EffectKind::Gate(gate) => format!(
                "порог {} дБ, восстановление {} мс",
                signed(gate.threshold_db),
                gate.release_ms.round()
            ),
            EffectKind::Compressor(comp) => {
                let mut text = format!(
                    "порог {} дБ, отношение {}, атака {}, восстановление {}",
                    signed(comp.threshold_db),
                    ratio_text(comp.ratio),
                    millis_text(comp.attack_ms),
                    millis_text(comp.release_ms)
                );
                if comp.makeup_db != 0.0 {
                    text += &format!(", усиление {} дБ", signed(comp.makeup_db));
                }
                text
            }
            EffectKind::DeEsser(deesser) => format!(
                "вокруг {}, порог {} дБ, глубина {} дБ",
                hertz_text(deesser.freq),
                signed(deesser.threshold_db),
                signed(deesser.range_db).trim_start_matches('+')
            ),
            EffectKind::Limiter(limiter) => {
                let mut text = format!("потолок {} дБ", signed(limiter.ceiling_db));
                if limiter.gain_db != 0.0 {
                    text += &format!(", усиление {} дБ", signed(limiter.gain_db));
                }
                text
            }
            EffectKind::Reverb(reverb) => format!(
                "{}, время {}, доля {}",
                reverb.kind.title().to_lowercase(),
                seconds_text(reverb.decay_sec),
                percent_text(reverb.mix)
            ),
        }
    }
}

/// Эффект в цепочке дорожки или мастера.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Effect {
    pub id: EffectId,
    /// Выключенный эффект звук не трогает (обход).
    #[serde(default = "on", skip_serializing_if = "is_on")]
    pub enabled: bool,
    #[serde(flatten)]
    pub kind: EffectKind,
}

impl Effect {
    pub fn title(&self) -> &'static str {
        self.kind.title()
    }

    /// Проверка эффекта, прочитанного с диска: все настройки в своих пределах.
    pub(crate) fn validate(&self) -> Result<(), String> {
        if self.kind.clone().clamped()? == self.kind {
            Ok(())
        } else {
            Err(format!("у эффекта «{}» настройки вне пределов", self.title()))
        }
    }
}

/// Хоть один эффект цепочки включён: звук идёт через неё.
pub(crate) fn any_enabled(chain: &[Effect]) -> bool {
    chain.iter().any(|effect| effect.enabled)
}

/// Хвост цепочки: сколько её включённые эффекты звучат после того, как звук на входе кончился.
/// Хвост даёт ревербератор; у двух ревербераторов подряд хвосты складываются.
pub(crate) fn tail(chain: &[Effect]) -> Time {
    chain
        .iter()
        .filter(|effect| effect.enabled)
        .fold(Time::ZERO, |sum, effect| sum + effect.kind.tail())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_are_written_the_russian_way() {
        assert_eq!(hertz_text(100.0), "100 Гц");
        assert_eq!(hertz_text(2870.0), "2,87 кГц");
        assert_eq!(hertz_text(2500.0), "2,5 кГц");
        assert_eq!(hertz_text(1000.0), "1 кГц");
        assert_eq!(hertz_text(12_400.0), "12 кГц");
        assert_eq!(signed(-45.0), "−45,0");
        assert_eq!(signed(2.04), "+2,0");
        assert_eq!(signed(-0.04), "0,0");
    }

    #[test]
    fn a_band_tells_what_it_does_in_one_line() {
        assert_eq!(Band::new(BandKind::HighPass, 100.0).describe(), "ФВЧ 100 Гц");
        assert_eq!(
            Band::new(BandKind::Notch, 2870.0).describe(),
            "Вырез 2,87 кГц, 0,10 окт"
        );
        let mut peak = Band::new(BandKind::Peak, 1000.0);
        peak.gain_db = -6.0;
        peak.enabled = false;
        assert_eq!(peak.describe(), "Полоса 1 кГц −6,0 дБ, 1,00 окт (выкл)");
    }
}
