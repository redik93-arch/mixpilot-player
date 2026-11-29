//! Эффекты дорожки: эквалайзер, шумоподавление и гейт.
//!
//! Здесь только настройки эффектов и их названия. Звук через эффекты пропускает сведение
//! (`mixpilot-editor-audio`): цепочка стоит на дорожке до её огибающей, громкости и панорамы, и
//! звук проходит её сверху вниз. Выключенный эффект звук не трогает: это обход.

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
}

impl EffectType {
    pub const ALL: [EffectType; 3] = [EffectType::Equalizer, EffectType::Denoise, EffectType::Gate];

    pub fn title(self) -> &'static str {
        match self {
            EffectType::Equalizer => "Эквалайзер",
            EffectType::Denoise => "Шумоподавление",
            EffectType::Gate => "Гейт",
        }
    }

    pub fn english(self) -> &'static str {
        match self {
            EffectType::Equalizer => "Equalizer (EQ)",
            EffectType::Denoise => "Noise reduction",
            EffectType::Gate => "Noise gate",
        }
    }

    /// Что эффект делает, одной строкой: для меню.
    pub fn hint(self) -> &'static str {
        match self {
            EffectType::Equalizer => "фильтры и полосы: убрать гул, вырезать звон, поправить тембр",
            EffectType::Denoise => "вычитает ровный шум по отпечатку, снятому в паузе",
            EffectType::Gate => "закрывает паузы, где остался только фон",
        }
    }

    /// Новый эффект этого вида с обычными настройками.
    pub fn fresh(self) -> EffectKind {
        match self {
            EffectType::Equalizer => EffectKind::Equalizer(Equalizer::default()),
            EffectType::Denoise => EffectKind::Denoise(Denoise::default()),
            EffectType::Gate => EffectKind::Gate(Gate::default()),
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
}

impl EffectKind {
    pub fn kind(&self) -> EffectType {
        match self {
            EffectKind::Equalizer(_) => EffectType::Equalizer,
            EffectKind::Denoise(_) => EffectType::Denoise,
            EffectKind::Gate(_) => EffectType::Gate,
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
            text: if value < 10.0 {
                format!("{} мс", number(value, 1))
            } else {
                format!("{} мс", value.round())
            },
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
        }
    }
}

/// Эффект в цепочке дорожки.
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
