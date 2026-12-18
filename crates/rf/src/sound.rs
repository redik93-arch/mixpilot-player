//! Звук тренажёра: голоса певцов проходят через модель радиосистемы.
//!
//! Передатчик: чувствительность задаёт, насколько пики голоса доходят до 100 % девиации, дальше мягкий
//! ограничитель (PEAK). Эфир: squelch и pilot (гейт базы), шипение, щелчки и срывы у порога ЧМ, чужой
//! голос и свист интермодуляции. База: эквалайзер (Low Cut, High Boost) и AF Out. Пульт: гейн входа,
//! фейдер, MUTE и SOLO, музыка фоном, мастер с ограничителем.
//!
//! Здесь только счёт. `Engine` по кадрам считает стерео из готовых дорожек (`Song`); откуда дорожки и
//! куда идёт звук — дело окна. Параметры приходят из модели (`params`) через `Shared`: экран кладёт их
//! после каждого расчёта площадки, звуковой поток забирает их, не дожидаясь замка, и плавно подводит
//! к ним громкости, как `setTargetAtTime` у страницы тренажёра.

use crate::catalog::rx_model;
use crate::model::{
    tx_audio_muted, AudioState, Eq, InterfKind, MuteMode, Scene, SimResult, CONSOLE_DBU_AT_0DBFS,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::f32::consts::TAU;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

/// Больше баз и передатчиков звук не ведёт (площадка проверяется на это же число).
pub const MAX: usize = 8;
/// Шум ЧМ-детектора при «0 дБ» (несущей нет): действующее значение −12 dBFS — громче голоса на слух.
pub const NOISE_RMS: f64 = 0.25;
/// Фон: самый громкий пик музыки — около −16 dBFS.
const MUSIC_PEAK_DB: f64 = -16.0;
/// Ограничитель мастера: порог, степень, атака и спад, как у страницы.
const LIMIT_DB: f32 = -3.0;
const LIMIT_RATIO: f32 = 20.0;
const LIMIT_ATTACK: f32 = 0.002;
const LIMIT_RELEASE: f32 = 0.1;
/// Подъём после ограничителя: так же, как у компрессора браузера ((1 / усиление при 0 dBFS)^0,6).
const LIMIT_MAKEUP_DB: f32 = -(LIMIT_DB - LIMIT_DB / LIMIT_RATIO) * 0.6;

/// дБ → разы; −120 дБ и тише — тишина.
pub fn lin(db: f64) -> f64 {
    if db <= -120.0 {
        0.0
    } else {
        10f64.powf(db / 20.0)
    }
}

/// Разы → дБ; совсем тихое — −∞.
pub fn to_db(v: f64) -> f64 {
    if v <= 1e-7 {
        f64::NEG_INFINITY
    } else {
        20.0 * v.log10()
    }
}

/// Генератор Mulberry32, как у страницы: одно и то же зерно — те же числа.
#[derive(Clone, Debug)]
pub struct Mulberry32(u32);

impl Mulberry32 {
    pub fn new(seed: u32) -> Mulberry32 {
        Mulberry32(seed)
    }

    /// Число от 0 до 1 (без 1).
    pub fn uniform(&mut self) -> f64 {
        self.0 = self.0.wrapping_add(0x6d2b_79f5);
        let mut t = self.0;
        t = (t ^ (t >> 15)).wrapping_mul(t | 1);
        t ^= t.wrapping_add((t ^ (t >> 7)).wrapping_mul(t | 61));
        (t ^ (t >> 14)) as f64 / 4_294_967_296.0
    }
}

/// Пульт: фейдеры входов 5–8, MUTE, SOLO, музыка и мастер. Хранится вместе с площадкой.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Desk {
    #[serde(default)]
    pub fader_db: BTreeMap<String, f64>,
    #[serde(default)]
    pub mute: BTreeMap<String, bool>,
    #[serde(default)]
    pub solo: BTreeMap<String, bool>,
    #[serde(default)]
    pub music_db: f64,
    #[serde(default)]
    pub music_mute: bool,
    #[serde(default = "Desk::master_default")]
    pub master_db: f64,
}

impl Desk {
    fn master_default() -> f64 {
        -6.0
    }

    /// Пульт после «начать заново»: фейдеры на 0, мастер −6.
    pub fn fresh(scene: &Scene) -> Desk {
        Desk {
            fader_db: scene.receivers.iter().map(|r| (r.id.clone(), 0.0)).collect(),
            mute: BTreeMap::new(),
            solo: BTreeMap::new(),
            music_db: 0.0,
            music_mute: false,
            master_db: Desk::master_default(),
        }
    }

    pub fn any_solo(&self) -> bool {
        self.solo.values().any(|&s| s)
    }

    /// Вход базы `id` слышен в мастере: не заглушён и не перекрыт чужим SOLO.
    pub fn audible(&self, id: &str) -> bool {
        !self.mute.get(id).copied().unwrap_or(false)
            && (!self.any_solo() || self.solo.get(id).copied().unwrap_or(false))
    }

    pub fn fader(&self, id: &str) -> f64 {
        self.fader_db.get(id).copied().unwrap_or(0.0)
    }
}

/// Что делает одна база со звуком сейчас (цели, к которым звук плавно подходит).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RxParams {
    /// Сколько голоса каждого передатчика в выходе базы: свой — 1 (0,3 сквозь шипение), чужие — по захвату ЧМ.
    pub mix: [f32; MAX],
    /// Шум детектора, разы от 100 % девиации.
    pub noise: f32,
    /// Свист интермодуляции: громкость и высота.
    pub whistle: f32,
    pub whistle_hz: f32,
    /// Squelch и pilot: 1 — звук идёт, 0 — база молчит.
    pub gate: f32,
    /// Щелчков и срывов в секунду у порога ЧМ и насколько глубок срыв.
    pub clicks: f32,
    pub drops: f32,
    pub drop_depth: f32,
    /// Эквалайзер базы: срез низа (10 Гц — выключен) и подъём верха, дБ.
    pub low_hz: f32,
    pub high_db: f32,
    /// AF Out и гейн пульта: 0 dBFS на входе пульта при 100 % девиации — во столько раз.
    pub out: f32,
    /// Фейдер с MUTE и SOLO.
    pub fader: f32,
}

impl RxParams {
    const SILENT: RxParams = RxParams {
        mix: [0.0; MAX],
        noise: 0.0,
        whistle: 0.0,
        whistle_hz: 1500.0,
        gate: 0.0,
        clicks: 0.0,
        drops: 0.0,
        drop_depth: 1.0,
        low_hz: 10.0,
        high_db: 0.0,
        out: 0.0,
        fader: 0.0,
    };
}

/// Всё, что звук берёт из модели и пульта. Обновляется после каждого расчёта площадки.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Params {
    /// Сколько передатчиков (и баз) звучит.
    pub n: usize,
    /// Передатчик: множитель голоса, у которого пик — 0 dBFS (0 — молчит).
    pub tx: [f32; MAX],
    pub rx: [RxParams; MAX],
    pub music: f32,
    pub master: f32,
}

impl Params {
    /// Тишина: всё закрыто, громкости на нуле.
    pub fn silent(n: usize) -> Params {
        Params {
            n: n.min(MAX),
            tx: [0.0; MAX],
            rx: [RxParams::SILENT; MAX],
            music: 0.0,
            master: 0.0,
        }
    }
}

/// Длина строки в символах JavaScript (UTF-16): от неё у страницы зависит высота свиста.
fn js_len(s: &str) -> usize {
    s.encode_utf16().count()
}

/// Параметры звука из площадки, расчёта модели и пульта (как `RfAudio.update` у страницы).
pub fn params(scene: &Scene, sim: &SimResult, desk: &Desk) -> Params {
    let n = scene.txs.len().min(scene.receivers.len()).min(MAX);
    let mut p = Params::silent(n);
    // передатчики: чувствительность задаёт, насколько пики голоса доходят до 100 % девиации
    for (i, tx) in scene.txs.iter().take(n).enumerate() {
        let loudness = scene
            .performers
            .iter()
            .find(|p| p.id == tx.performer)
            .map_or(30.0, |p| p.loudness_db);
        let live = tx.on && tx.battery > 0.0 && !tx_audio_muted(tx);
        p.tx[i] = if live {
            lin(loudness + tx.sensitivity_db) as f32
        } else {
            0.0
        };
    }
    let idx = |id: &str| scene.txs.iter().position(|t| t.id == id).filter(|&k| k < n);
    let any_solo = desk.any_solo();
    for (r, rx) in scene.receivers.iter().take(n).enumerate() {
        let Some(res) = sim.receivers.get(r) else {
            continue;
        };
        let c = &mut p.rx[r];
        let own = res.tx.as_deref().and_then(idx);
        // примеси: чужой голос по захвату ЧМ (слабее нашего на SIR — тише на SIR + 10 дБ)
        let mut whistle_db = -120.0;
        let mut whistle_hz = 1500.0;
        if let Some(o) = own {
            c.mix[o] = if res.audio == AudioState::Hiss { 0.3 } else { 1.0 };
        }
        let heard = res.rf_dbm.is_finite();
        let reference = if heard { res.rf_dbm } else { res.noise_dbm };
        for it in &res.interferers {
            let out = if heard {
                (-(reference - it.dbm) - 10.0).min(0.0)
            } else if it.dbm > res.noise_dbm + 3.0 {
                0.0
            } else {
                it.dbm - res.noise_dbm - 3.0
            };
            let mut ids: Vec<&str> = Vec::new();
            for id in &it.from {
                if !ids.contains(&id.as_str()) {
                    ids.push(id);
                }
            }
            let less = if ids.len() > 1 {
                6.0
            } else if it.kind == InterfKind::Adjacent {
                8.0
            } else {
                0.0
            };
            for id in &ids {
                if let Some(k) = idx(id) {
                    if Some(k) != own {
                        c.mix[k] = (c.mix[k] + lin(out - less) as f32).min(1.0);
                    }
                }
            }
            let w = match it.kind {
                InterfKind::Cochannel => out - 12.0,
                InterfKind::Adjacent => out - 10.0,
                _ => out - 4.0,
            };
            if w > whistle_db {
                whistle_db = w;
                let len: usize = ids.iter().map(|s| js_len(s)).sum();
                whistle_hz = if it.kind == InterfKind::Cochannel {
                    180.0 + 90.0 * (len % 5) as f64
                } else {
                    900.0 + 170.0 * (len % 9) as f64
                };
            }
        }
        let muted = res.audio == AudioState::Muted;
        c.noise = lin(res.noise_out_db) as f32;
        c.whistle = if muted {
            0.0
        } else {
            (lin(whistle_db) * 0.5) as f32
        };
        c.whistle_hz = whistle_hz as f32;
        c.gate = if muted { 0.0 } else { 1.0 };
        c.clicks = if muted { 0.0 } else { res.clicks_per_sec as f32 };
        c.drops = match res.audio {
            AudioState::Hiss => 6.0,
            AudioState::Breaking => 3.0,
            AudioState::Noisy => 0.4,
            _ => 0.0,
        };
        c.drop_depth = if res.audio == AudioState::Noisy { 0.5 } else { 1.0 };
        // эквалайзер базы
        c.low_hz = if matches!(rx.eq, Eq::LowCut | Eq::LowCutHighBoost) {
            180.0
        } else {
            10.0
        };
        c.high_db = if matches!(rx.eq, Eq::HighBoost | Eq::LowCutHighBoost) {
            6.0
        } else {
            0.0
        };
        // AF Out → вход пульта: 0 dBFS при гейне 0 — это +20 dBu
        let gain = scene.mixer.gain_db.get(&rx.id).copied().unwrap_or(0.0);
        c.out = lin(rx.af_out_db + rx_model(&rx.model).xlr_at_peak_dbu + gain - CONSOLE_DBU_AT_0DBFS) as f32;
        c.fader = if desk.audible(&rx.id) {
            lin(desk.fader(&rx.id)) as f32
        } else {
            0.0
        };
    }
    p.music = if !desk.music_mute && !any_solo {
        lin(desk.music_db) as f32
    } else {
        0.0
    };
    p.master = lin(desk.master_db) as f32;
    p
}

/// Пики за последние доли секунды, дБ: передатчики (до ограничителя, 0 — 100 % девиации), базы (AF),
/// входы пульта (dBFS), мастер.
#[derive(Clone, Debug, PartialEq)]
pub struct Levels {
    pub tx: Vec<f64>,
    pub rx: Vec<f64>,
    pub desk: Vec<f64>,
    pub master: f64,
}

/// Уровни без звука (звук не включали): огибающая слогов из модели, чтобы индикаторы всё равно жили.
pub fn virtual_levels(scene: &Scene, sim: Option<&SimResult>, t: f64, rng: &mut Mulberry32) -> Levels {
    let env = |k: f64| {
        let a = 0.5 + 0.5 * (t * (4.7 + k * 0.63) + k * 1.3).sin();
        let b = 0.5 + 0.5 * (t * (1.1 + k * 0.27) + k * 2.1).sin();
        (a * b).powf(0.6)
    };
    let tx: Vec<f64> = scene
        .txs
        .iter()
        .enumerate()
        .map(|(i, x)| {
            let loudness = scene
                .performers
                .iter()
                .find(|p| p.id == x.performer)
                .map_or(30.0, |p| p.loudness_db);
            if !x.on || x.battery <= 0.0 || (x.mute_switch && x.mute_mode == MuteMode::Af) {
                f64::NEG_INFINITY
            } else {
                loudness + x.sensitivity_db - (1.0 - env(i as f64)) * 26.0
            }
        })
        .collect();
    let rx: Vec<f64> = scene
        .receivers
        .iter()
        .enumerate()
        .map(|(i, _)| {
            let Some(res) = sim.and_then(|s| s.receivers.get(i)) else {
                return f64::NEG_INFINITY;
            };
            if res.audio == AudioState::Muted {
                return f64::NEG_INFINITY;
            }
            let own = res
                .tx
                .as_deref()
                .and_then(|id| scene.txs.iter().position(|t| t.id == id));
            let voice = own.map_or(f64::NEG_INFINITY, |o| tx[o].min(0.0));
            let noise = if res.noise_out_db > -60.0 {
                res.noise_out_db + 9.0 - rng.uniform() * 4.0
            } else {
                f64::NEG_INFINITY
            };
            voice.max(noise.min(0.0))
        })
        .collect();
    let desk: Vec<f64> = scene
        .receivers
        .iter()
        .enumerate()
        .map(|(i, r)| {
            rx[i] + r.af_out_db - 6.0 + scene.mixer.gain_db.get(&r.id).copied().unwrap_or(0.0) - 20.0
        })
        .collect();
    let master = desk.iter().copied().fold(f64::NEG_INFINITY, f64::max) - 6.0;
    Levels { tx, rx, desk, master }
}

/// Показ индикаторов: быстрый подъём, спад 20 дБ/с, пик входа пульта держится 1,5 с, PEAK горит 0,8 с.
#[derive(Clone, Debug, Default)]
pub struct Shown {
    pub tx: Vec<f64>,
    pub rx: Vec<f64>,
    pub desk: Vec<f64>,
    pub desk_hold: Vec<f64>,
    desk_hold_at: Vec<f64>,
    pub master: f64,
    pub master_hold: f64,
    master_hold_at: f64,
    peak_at: Vec<f64>,
    last: Option<f64>,
}

/// Сколько держится пик входа пульта, мс.
const HOLD_MS: f64 = 1500.0;
/// Сколько горит PEAK, мс.
const PEAK_MS: f64 = 800.0;

fn fall(cur: f64, new: f64, dt: f64) -> f64 {
    if !cur.is_finite() || new >= cur {
        new
    } else {
        new.max(cur - 20.0 * dt)
    }
}

impl Shown {
    pub fn new() -> Shown {
        Shown {
            master: f64::NEG_INFINITY,
            master_hold: f64::NEG_INFINITY,
            ..Shown::default()
        }
    }

    /// Новые пики `levels` в момент `now_ms`.
    pub fn update(&mut self, levels: &Levels, now_ms: f64) {
        let dt = self
            .last
            .map_or(0.0, |last| ((now_ms - last) / 1000.0).clamp(0.0, 0.2));
        self.last = Some(now_ms);
        let grow = |v: &mut Vec<f64>, n: usize, fill: f64| {
            if v.len() < n {
                v.resize(n, fill);
            }
        };
        grow(&mut self.tx, levels.tx.len(), f64::NEG_INFINITY);
        grow(&mut self.peak_at, levels.tx.len(), -1e9);
        for (i, &v) in levels.tx.iter().enumerate() {
            self.tx[i] = fall(self.tx[i], v, dt);
            if v >= -0.3 {
                self.peak_at[i] = now_ms;
            }
        }
        grow(&mut self.rx, levels.rx.len(), f64::NEG_INFINITY);
        for (i, &v) in levels.rx.iter().enumerate() {
            self.rx[i] = fall(self.rx[i], v, dt);
        }
        grow(&mut self.desk, levels.desk.len(), f64::NEG_INFINITY);
        grow(&mut self.desk_hold, levels.desk.len(), f64::NEG_INFINITY);
        grow(&mut self.desk_hold_at, levels.desk.len(), 0.0);
        for (i, &v) in levels.desk.iter().enumerate() {
            self.desk[i] = fall(self.desk[i], v, dt);
            let stale = now_ms - self.desk_hold_at[i] > HOLD_MS;
            if (!self.desk_hold[i].is_finite() || v >= self.desk_hold[i] || stale) && (v.is_finite() || stale)
            {
                self.desk_hold[i] = v;
                self.desk_hold_at[i] = now_ms;
            }
        }
        self.master = fall(self.master, levels.master, dt);
        if !self.master_hold.is_finite()
            || levels.master >= self.master_hold
            || now_ms - self.master_hold_at > HOLD_MS
        {
            self.master_hold = levels.master;
            self.master_hold_at = now_ms;
        }
    }

    /// Горит ли PEAK передатчика `i`.
    pub fn peak(&self, i: usize, now_ms: f64) -> bool {
        self.peak_at.get(i).is_some_and(|&at| now_ms - at < PEAK_MS)
    }
}

/// Дорожки, готовые к звуку: на частоте карты, длиной в петлю.
#[derive(Clone, Debug, Default)]
pub struct Song {
    pub rate: u32,
    /// Певцы по порядку передатчиков площадки, для которых собраны голоса.
    pub order: Vec<String>,
    /// Голоса (моно), по одному на передатчик.
    pub voices: Vec<Vec<f32>>,
    /// Музыка фоном (без певцов).
    pub music: Vec<Music>,
}

/// Дорожка фона: звук (моно) и где он на панораме (−1 слева, 1 справа).
#[derive(Clone, Debug, Default)]
pub struct Music {
    pub data: Vec<f32>,
    pub pan: f32,
}

impl Song {
    /// Длина петли в кадрах.
    pub fn len(&self) -> usize {
        self.voices
            .iter()
            .chain(self.music.iter().map(|m| &m.data))
            .map(Vec::len)
            .max()
            .unwrap_or(0)
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// Пик дорожки.
pub fn peak(data: &[f32]) -> f32 {
    data.iter().fold(0.0f32, |m, v| m.max(v.abs()))
}

/// Короткие фейды по краям против щелчка: `sec` секунд с каждой стороны.
pub fn fade_edges(data: &mut [f32], rate: u32, sec: f64) {
    let n = ((rate as f64 * sec).floor() as usize).min(data.len() / 2);
    let len = data.len();
    for i in 0..n {
        let k = (i as f64 / n as f64) as f32;
        data[i] *= k;
        data[len - 1 - i] *= k;
    }
}

/// Звенья фильтров по формулам Web Audio (биквад, транспонированная прямая форма II).
#[derive(Clone, Copy, Debug, Default)]
pub struct Biquad {
    b0: f32,
    b1: f32,
    b2: f32,
    a1: f32,
    a2: f32,
    z1: f32,
    z2: f32,
}

impl Biquad {
    fn with(c: [f64; 6]) -> Biquad {
        let mut b = Biquad::default();
        b.set(c);
        b
    }

    /// Новые коэффициенты [b0, b1, b2, a0, a1, a2]; состояние сохраняется.
    fn set(&mut self, c: [f64; 6]) {
        let a0 = c[3];
        self.b0 = (c[0] / a0) as f32;
        self.b1 = (c[1] / a0) as f32;
        self.b2 = (c[2] / a0) as f32;
        self.a1 = (c[4] / a0) as f32;
        self.a2 = (c[5] / a0) as f32;
    }

    #[inline]
    pub fn run(&mut self, x: f32) -> f32 {
        let y = self.b0 * x + self.z1;
        self.z1 = self.b1 * x - self.a1 * y + self.z2;
        self.z2 = self.b2 * x - self.a2 * y;
        y
    }

    /// Срез низа: `q_db` — добротность в децибелах, как у Web Audio.
    pub fn highpass(f: f64, q_db: f64, rate: f64) -> Biquad {
        Biquad::with(highpass(f, q_db, rate))
    }

    /// Срез верха: `q_db` — добротность в децибелах, как у Web Audio.
    pub fn lowpass(f: f64, q_db: f64, rate: f64) -> Biquad {
        Biquad::with(lowpass(f, q_db, rate))
    }

    /// Полоса вокруг `f` с добротностью `q` (в разах).
    pub fn bandpass(f: f64, q: f64, rate: f64) -> Biquad {
        Biquad::with(bandpass(f, q, rate))
    }

    /// Полка верха от `f` на `gain_db` (наклон 1).
    pub fn highshelf(f: f64, gain_db: f64, rate: f64) -> Biquad {
        Biquad::with(highshelf(f, gain_db, rate))
    }

    /// Усиление на частоте `f`, дБ: для проверок.
    pub fn response_db(&self, f: f64, rate: f64) -> f64 {
        let w = std::f64::consts::TAU * f / rate;
        let (c1, s1) = (w.cos(), -w.sin());
        let (c2, s2) = ((2.0 * w).cos(), -(2.0 * w).sin());
        let num = (
            self.b0 as f64 + self.b1 as f64 * c1 + self.b2 as f64 * c2,
            self.b1 as f64 * s1 + self.b2 as f64 * s2,
        );
        let den = (
            1.0 + self.a1 as f64 * c1 + self.a2 as f64 * c2,
            self.a1 as f64 * s1 + self.a2 as f64 * s2,
        );
        10.0 * ((num.0 * num.0 + num.1 * num.1) / (den.0 * den.0 + den.1 * den.1)).log10()
    }
}

fn omega(f: f64, rate: f64) -> (f64, f64) {
    let w = std::f64::consts::TAU * f.clamp(1.0, rate / 2.0 - 1.0) / rate;
    (w.cos(), w.sin())
}

fn highpass(f: f64, q_db: f64, rate: f64) -> [f64; 6] {
    let (cos, sin) = omega(f, rate);
    let alpha = sin / (2.0 * 10f64.powf(q_db / 20.0));
    [
        (1.0 + cos) / 2.0,
        -(1.0 + cos),
        (1.0 + cos) / 2.0,
        1.0 + alpha,
        -2.0 * cos,
        1.0 - alpha,
    ]
}

fn lowpass(f: f64, q_db: f64, rate: f64) -> [f64; 6] {
    let (cos, sin) = omega(f, rate);
    let alpha = sin / (2.0 * 10f64.powf(q_db / 20.0));
    [
        (1.0 - cos) / 2.0,
        1.0 - cos,
        (1.0 - cos) / 2.0,
        1.0 + alpha,
        -2.0 * cos,
        1.0 - alpha,
    ]
}

fn bandpass(f: f64, q: f64, rate: f64) -> [f64; 6] {
    let (cos, sin) = omega(f, rate);
    let alpha = sin / (2.0 * q.max(1e-4));
    [alpha, 0.0, -alpha, 1.0 + alpha, -2.0 * cos, 1.0 - alpha]
}

fn highshelf(f: f64, gain_db: f64, rate: f64) -> [f64; 6] {
    let (cos, sin) = omega(f, rate);
    let a = 10f64.powf(gain_db / 40.0);
    let alpha = sin / 2.0 * 2f64.sqrt();
    let k = 2.0 * a.sqrt() * alpha;
    [
        a * ((a + 1.0) + (a - 1.0) * cos + k),
        -2.0 * a * ((a - 1.0) + (a + 1.0) * cos),
        a * ((a + 1.0) + (a - 1.0) * cos - k),
        (a + 1.0) - (a - 1.0) * cos + k,
        2.0 * ((a - 1.0) - (a + 1.0) * cos),
        (a + 1.0) - (a - 1.0) * cos - k,
    ]
}

/// Мягкий ограничитель передатчика: до −3 dBFS прямо, дальше плавно упирается в 0 dBFS (100 % девиации).
/// Кривая покрывает перегруз до +6 дБ, дальше — её край, как у WaveShaper страницы.
#[inline]
pub fn soft_clip(x: f32) -> f32 {
    const KNEE: f32 = 0.7;
    let x = x.clamp(-2.0, 2.0);
    let a = x.abs();
    if a <= KNEE {
        x
    } else {
        (KNEE + (1.0 - KNEE) * ((a - KNEE) / (1.0 - KNEE)).tanh()).copysign(x)
    }
}

/// Шум ЧМ-детектора: 3 секунды белого шума с действующим значением `NOISE_RMS`, по кругу.
pub fn noise_buffer(rate: u32, seed: u32) -> Vec<f32> {
    let len = rate as usize * 3;
    let mut r = Mulberry32::new(seed);
    let mut d: Vec<f32> = (0..len).map(|_| (r.uniform() * 2.0 - 1.0) as f32).collect();
    let power = d.iter().map(|&v| v as f64 * v as f64).sum::<f64>() / len.max(1) as f64;
    let k = (NOISE_RMS / power.sqrt().max(1e-9)) as f32;
    for v in &mut d {
        *v *= k;
    }
    d
}

/// Синтезированный голос на `seconds` секунд: пила через две форманты, слоги со своей высотой и
/// гласной. Поёт, если записей урока нет.
pub fn synth_voice(rate: u32, idx: usize, seconds: f64) -> Vec<f32> {
    const SCALE: [f64; 7] = [0.0, 2.0, 4.0, 5.0, 7.0, 9.0, 12.0];
    const VOWELS: [(f64, f64); 5] = [
        (730.0, 1090.0),
        (270.0, 2290.0),
        (300.0, 870.0),
        (530.0, 1840.0),
        (570.0, 840.0),
    ];
    struct Syllable {
        t: f64,
        dur: f64,
        freq: f64,
        f1: f64,
        f2: f64,
        pk: f64,
    }
    let fs = rate as f64;
    let len = (seconds * fs).round().max(0.0) as usize;
    let base = [110.0, 147.0, 196.0, 262.0][idx % 4];
    let vib_hz = 5.0 + idx as f64 * 0.4;
    let vib_depth = base * 0.012;
    let mut rnd = Mulberry32::new((idx as u32).wrapping_mul(977).wrapping_add(13));
    let mut syllables = Vec::new();
    let mut t = 0.15;
    while t < seconds - 0.6 {
        let dur = 0.3 + rnd.uniform() * 0.7;
        let note = SCALE[((rnd.uniform() * SCALE.len() as f64) as usize).min(SCALE.len() - 1)];
        let (f1, f2) = VOWELS[((rnd.uniform() * VOWELS.len() as f64) as usize).min(VOWELS.len() - 1)];
        let pk = 0.35 + rnd.uniform() * 0.65;
        syllables.push(Syllable {
            t,
            dur,
            freq: base * 2f64.powf(note / 12.0),
            f1,
            f2,
            pk,
        });
        t += dur
            + if rnd.uniform() < 0.2 {
                0.3 + rnd.uniform() * 0.6
            } else {
                0.04
            };
    }
    let mut out = vec![0.0f32; len];
    let mut phase = 0.0f64;
    let mut freq = base;
    let mut b1 = Biquad::bandpass(350.0, 5.0, fs);
    let mut b2 = Biquad::bandpass(350.0, 7.0, fs);
    let mut next = 0;
    let mut current: Option<usize> = None;
    for (i, sample) in out.iter_mut().enumerate() {
        let now = i as f64 / fs;
        while next < syllables.len() && syllables[next].t <= now {
            let s = &syllables[next];
            freq = s.freq;
            b1.set(bandpass(s.f1, 5.0, fs));
            b2.set(bandpass(s.f2, 7.0, fs));
            current = Some(next);
            next += 1;
        }
        // огибающая слога: подъём за 40 мс, держится, за 70 мс до конца — 0,8 и спад к нулю
        let env = current.map_or(0.0, |k| {
            let s = &syllables[k];
            let x = now - s.t;
            if x < 0.04 {
                s.pk * x / 0.04
            } else if x < s.dur - 0.07 {
                s.pk
            } else if x < s.dur {
                s.pk * 0.8 * (s.dur - x) / 0.07
            } else {
                0.0
            }
        });
        let f = freq + vib_depth * (std::f64::consts::TAU * vib_hz * now).sin();
        let dt = (f / fs).clamp(0.0, 0.5);
        phase = (phase + dt).fract();
        // пила без наложения спектра (PolyBLEP)
        let mut saw = 2.0 * phase - 1.0;
        if phase < dt {
            let x = phase / dt;
            saw -= x + x - x * x - 1.0;
        } else if phase > 1.0 - dt {
            let x = (phase - 1.0) / dt;
            saw -= x * x + x + x + 1.0;
        }
        let saw = saw as f32;
        *sample = (b1.run(saw) + b2.run(saw)) * env as f32;
    }
    fade_edges(&mut out, rate, 0.03);
    out
}

/// Сколько индикаторов звук отдаёт экрану: передатчики, базы, входы пульта и мастер.
const METERS: usize = 3 * MAX + 1;

/// Общее у экрана и звукового потока: параметры от экрана, пики от звука.
pub struct Shared {
    params: Mutex<Params>,
    rev: AtomicU64,
    /// Пики с прошлого раза: биты f32 (у неотрицательных чисел порядок битов тот же, что у чисел).
    meters: [AtomicU32; METERS],
    /// Кадров отдано карте с начала.
    frames: AtomicU64,
}

impl Shared {
    pub fn new(n: usize) -> Arc<Shared> {
        Arc::new(Shared {
            params: Mutex::new(Params::silent(n)),
            rev: AtomicU64::new(1),
            meters: std::array::from_fn(|_| AtomicU32::new(0)),
            frames: AtomicU64::new(0),
        })
    }

    /// Новые параметры от экрана.
    pub fn set(&self, params: Params) {
        if let Ok(mut slot) = self.params.lock() {
            *slot = params;
        }
        self.rev.fetch_add(1, Ordering::Release);
    }

    pub fn params(&self) -> Params {
        self.params
            .lock()
            .map(|p| *p)
            .unwrap_or_else(|_| Params::silent(0))
    }

    /// Пики с прошлого вызова для `n` передатчиков и баз, дБ.
    pub fn levels(&self, n: usize) -> Levels {
        let take = |i: usize| to_db(f32::from_bits(self.meters[i].swap(0, Ordering::Relaxed)) as f64);
        let n = n.min(MAX);
        Levels {
            tx: (0..n).map(take).collect(),
            rx: (0..n).map(|i| take(MAX + i)).collect(),
            desk: (0..n).map(|i| take(2 * MAX + i)).collect(),
            master: take(3 * MAX),
        }
    }

    /// Кадров отдано карте с начала.
    pub fn frames(&self) -> u64 {
        self.frames.load(Ordering::Relaxed)
    }
}

/// Плавные изменения: доля пути к цели за один кадр при постоянной времени `tc` секунд.
fn smooth(tc: f32, rate: f32) -> f32 {
    1.0 - (-1.0 / (tc * rate)).exp()
}

/// Что сейчас делает база (значения в пути к целям из `RxParams`).
#[derive(Clone, Debug)]
struct RxRun {
    mix: [f32; MAX],
    noise: f32,
    whistle: f32,
    whistle_hz: f32,
    phase: f32,
    gate: f32,
    low_hz: f32,
    high_db: f32,
    out: f32,
    fader: f32,
    /// Срыв у порога: провал голоса и всплеск шума.
    drop: f32,
    burst: f32,
    drop_to: f32,
    burst_to: f32,
    drop_k: f32,
    drop_end: Option<u64>,
    /// Щелчок: громкость и сколько кадров ещё звучит.
    click: f32,
    click_left: u32,
    /// Следующий щелчок или срыв (кадр) и при каком их числе в секунду он вытянут.
    next: Option<u64>,
    drawn: f32,
    low: Biquad,
    high: Biquad,
    low_set: f32,
    high_set: f32,
}

/// Ограничитель мастера.
#[derive(Clone, Debug)]
struct Limiter {
    gain_db: f32,
    attack: f32,
    release: f32,
    makeup: f32,
}

impl Limiter {
    fn new(rate: f32) -> Limiter {
        Limiter {
            gain_db: 0.0,
            attack: smooth(LIMIT_ATTACK, rate),
            release: smooth(LIMIT_RELEASE, rate),
            makeup: 10f32.powf(LIMIT_MAKEUP_DB / 20.0),
        }
    }

    #[inline]
    fn run(&mut self, l: f32, r: f32) -> (f32, f32) {
        let peak = l.abs().max(r.abs());
        let level = if peak > 1e-6 { 20.0 * peak.log10() } else { -120.0 };
        let want = if level > LIMIT_DB {
            -(level - LIMIT_DB) * (1.0 - 1.0 / LIMIT_RATIO)
        } else {
            0.0
        };
        let k = if want < self.gain_db {
            self.attack
        } else {
            self.release
        };
        self.gain_db += (want - self.gain_db) * k;
        let g = 10f32.powf(self.gain_db / 20.0) * self.makeup;
        (l * g, r * g)
    }
}

/// Счёт звука тренажёра: из дорожек `Song` и параметров `Shared` — стерео для карты.
pub struct Engine {
    song: Arc<Song>,
    shared: Arc<Shared>,
    rate: f32,
    len: usize,
    pos: usize,
    /// Шум детектора каждой базы: уже через фильтры 250 Гц – 9 кГц.
    noise: Vec<Vec<f32>>,
    noise_pos: usize,
    /// Голос с пиком 0 dBFS: во сколько раз поднять запись.
    voice_norm: [f32; MAX],
    music_norm: f32,
    music_pan: Vec<(f32, f32)>,
    target: Params,
    rev: u64,
    tx: [f32; MAX],
    rx: Vec<RxRun>,
    music: f32,
    master: f32,
    limiter: Limiter,
    clock: u64,
    rng: Mulberry32,
    k4: f32,
    k10: f32,
    k20: f32,
    k50: f32,
    peaks: [f32; METERS],
}

impl Engine {
    pub fn new(song: Arc<Song>, shared: Arc<Shared>) -> Engine {
        let rate = song.rate.max(1) as f32;
        let fs = rate as f64;
        let n = song.voices.len().min(MAX);
        let noise = (0..n)
            .map(|i| {
                let raw = noise_buffer(song.rate.max(1), 101 + i as u32);
                let mut hp = Biquad::highpass(250.0, 1.0, fs);
                let mut lp = Biquad::lowpass(9000.0, 1.0, fs);
                // два прохода: второй начинается с состояния конца буфера, и круг сходится без щелчка
                for &v in &raw {
                    lp.run(hp.run(v));
                }
                raw.iter().map(|&v| lp.run(hp.run(v))).collect()
            })
            .collect();
        let mut voice_norm = [0.0; MAX];
        for (i, v) in song.voices.iter().take(MAX).enumerate() {
            let p = peak(v);
            voice_norm[i] = if p > 1e-7 { 1.0 / p } else { 0.0 };
        }
        let music_peak = song.music.iter().map(|m| peak(&m.data)).fold(1e-4f32, f32::max);
        let music_norm = lin(MUSIC_PEAK_DB) as f32 / music_peak;
        let music_pan = song
            .music
            .iter()
            .map(|m| {
                let x = (m.pan.clamp(-1.0, 1.0) + 1.0) / 2.0 * std::f32::consts::FRAC_PI_2;
                (x.cos(), x.sin())
            })
            .collect();
        let run = RxRun {
            mix: [0.0; MAX],
            noise: 0.0,
            whistle: 0.0,
            whistle_hz: 1500.0,
            phase: 0.0,
            gate: 0.0,
            low_hz: 10.0,
            high_db: 0.0,
            out: 0.0,
            fader: 0.0,
            drop: 1.0,
            burst: 0.0,
            drop_to: 1.0,
            burst_to: 0.0,
            drop_k: smooth(0.01, rate),
            drop_end: None,
            click: 0.0,
            click_left: 0,
            next: None,
            drawn: 0.0,
            low: Biquad::highpass(10.0, 0.7, fs),
            high: Biquad::highshelf(8000.0, 0.0, fs),
            low_set: 10.0,
            high_set: 0.0,
        };
        Engine {
            len: song.len(),
            song,
            shared,
            rate,
            pos: 0,
            noise,
            noise_pos: 0,
            voice_norm,
            music_norm,
            music_pan,
            target: Params::silent(n),
            rev: 0,
            tx: [0.0; MAX],
            rx: vec![run; n],
            music: 0.0,
            master: 0.0,
            limiter: Limiter::new(rate),
            clock: 0,
            rng: Mulberry32::new(0x5eed),
            k4: smooth(0.004, rate),
            k10: smooth(0.01, rate),
            k20: smooth(0.02, rate),
            k50: smooth(0.05, rate),
            peaks: [0.0; METERS],
        }
    }

    pub fn rate(&self) -> u32 {
        self.song.rate
    }

    /// Новые параметры, если экран их прислал и замок свободен (звуковой поток не ждёт).
    fn take_params(&mut self) {
        let rev = self.shared.rev.load(Ordering::Acquire);
        if rev == self.rev {
            return;
        }
        if let Ok(params) = self.shared.params.try_lock() {
            self.target = *params;
            self.rev = rev;
        }
    }

    /// Интервал до следующего щелчка или срыва при `rate` событий в секунду, кадров.
    fn interval(rng: &mut Mulberry32, rate: f32, fs: f32) -> u64 {
        let u = rng.uniform();
        ((-(1.0 - u).ln() / rate as f64) * fs as f64).max(1.0) as u64
    }

    /// Заполнить блок карты: кадры подряд по `channels` сэмплов. Стерео — в первые два канала,
    /// остальные молчат; в моно идёт полусумма.
    pub fn render(&mut self, out: &mut [f32], channels: usize) {
        let channels = channels.max(1);
        self.take_params();
        let n = self.rx.len().min(self.target.n);
        let frames = out.len() / channels;
        let fs = self.rate as f64;
        let (k4, k10, k20, k50) = (self.k4, self.k10, self.k20, self.k50);
        let mut tx_out = [0.0f32; MAX];
        for f in 0..frames {
            let (mut l, mut r) = (0.0f32, 0.0f32);
            if self.len > 0 {
                let pos = self.pos;
                for (i, (cur, out)) in self.tx.iter_mut().zip(tx_out.iter_mut()).enumerate().take(n) {
                    *cur += (self.target.tx[i] * self.voice_norm[i] - *cur) * k20;
                    let s = self.song.voices[i].get(pos).copied().unwrap_or(0.0) * *cur;
                    self.peaks[i] = self.peaks[i].max(s.abs());
                    *out = soft_clip(s);
                }
                let noise_pos = self.noise_pos;
                for (ri, c) in self.rx.iter_mut().enumerate().take(n) {
                    let t = &self.target.rx[ri];
                    for (m, want) in c.mix[..n].iter_mut().zip(&t.mix[..n]) {
                        *m += (want - *m) * k20;
                    }
                    c.noise += (t.noise - c.noise) * k20;
                    c.whistle += (t.whistle - c.whistle) * k20;
                    c.whistle_hz += (t.whistle_hz - c.whistle_hz) * k50;
                    c.gate += (t.gate - c.gate) * k4;
                    c.out += (t.out - c.out) * k20;
                    c.fader += (t.fader - c.fader) * k10;
                    c.low_hz += (t.low_hz - c.low_hz) * k50;
                    c.high_db += (t.high_db - c.high_db) * k50;
                    // щелчки и срывы у порога ЧМ: случайные моменты с заданным числом в секунду
                    if let Some(end) = c.drop_end {
                        if self.clock >= end {
                            c.drop_to = 1.0;
                            c.burst_to = 0.0;
                            c.drop_k = k10;
                            c.drop_end = None;
                        }
                    }
                    let total = t.clicks + t.drops;
                    if total <= 0.0 {
                        c.next = None;
                    } else {
                        if c.next.is_none() || (c.drawn - total).abs() > 1e-3 && c.drop_end.is_none() {
                            c.next = Some(self.clock + Engine::interval(&mut self.rng, total, self.rate));
                            c.drawn = total;
                        }
                        if c.next.is_some_and(|at| self.clock >= at) && c.drop_end.is_none() {
                            if self.rng.uniform() < (t.clicks / total) as f64 {
                                c.click = 0.5 + self.rng.uniform() as f32 * 0.5;
                                c.click_left = ((0.0008 + self.rng.uniform() * 0.0015) * fs) as u32;
                                c.next = Some(self.clock + Engine::interval(&mut self.rng, total, self.rate));
                            } else {
                                let depth = t.drop_depth;
                                let d = 0.03 + self.rng.uniform() * if depth >= 1.0 { 0.15 } else { 0.04 };
                                c.drop_to = 1.0 - depth;
                                c.burst_to = 0.3 * depth;
                                c.drop_k = k4;
                                let end = self.clock + (d * fs) as u64;
                                c.drop_end = Some(end);
                                c.next = Some(end + Engine::interval(&mut self.rng, total, self.rate));
                            }
                        }
                    }
                    c.drop += (c.drop_to - c.drop) * c.drop_k;
                    c.burst += (c.burst_to - c.burst) * c.drop_k;
                    let click = if c.click_left > 0 {
                        c.click_left -= 1;
                        c.click
                    } else {
                        0.0
                    };
                    let voice: f32 = c.mix[..n].iter().zip(&tx_out[..n]).map(|(m, x)| m * x).sum();
                    let hiss = self.noise[ri].get(noise_pos).copied().unwrap_or(0.0);
                    c.phase = (c.phase + c.whistle_hz / self.rate).fract();
                    let whistle = if c.whistle > 1e-7 {
                        (TAU * c.phase).sin() * c.whistle
                    } else {
                        0.0
                    };
                    let sum = voice * c.drop + hiss * (c.noise + c.burst + click) + whistle;
                    let af = sum * c.gate;
                    self.peaks[MAX + ri] = self.peaks[MAX + ri].max(af.abs());
                    // эквалайзер базы подстраивается раз в 32 кадра, пока ручка в пути
                    if f % 32 == 0 {
                        if (c.low_hz - c.low_set).abs() > 0.1 {
                            c.low.set(highpass(c.low_hz as f64, 0.7, fs));
                            c.low_set = c.low_hz;
                        }
                        if (c.high_db - c.high_set).abs() > 0.005 {
                            c.high.set(highshelf(8000.0, c.high_db as f64, fs));
                            c.high_set = c.high_db;
                        }
                    }
                    let y = c.high.run(c.low.run(af)) * c.out;
                    self.peaks[2 * MAX + ri] = self.peaks[2 * MAX + ri].max(y.abs());
                    l += y * c.fader;
                }
                r = l;
                self.music += (self.target.music - self.music) * k20;
                if self.music > 1e-6 {
                    let (mut ml, mut mr) = (0.0f32, 0.0f32);
                    for (m, &(gl, gr)) in self.song.music.iter().zip(&self.music_pan) {
                        let v = m.data.get(pos).copied().unwrap_or(0.0);
                        ml += v * gl;
                        mr += v * gr;
                    }
                    let g = self.music * self.music_norm;
                    l += ml * g;
                    r += mr * g;
                }
                self.pos = (pos + 1) % self.len;
                if let Some(first) = self.noise.first() {
                    self.noise_pos = (noise_pos + 1) % first.len().max(1);
                }
                self.clock += 1;
            }
            self.master += (self.target.master - self.master) * k20;
            let (ll, rr) = self.limiter.run(l * self.master, r * self.master);
            let (ll, rr) = (ll.clamp(-1.0, 1.0), rr.clamp(-1.0, 1.0));
            self.peaks[3 * MAX] = self.peaks[3 * MAX].max(((ll + rr) * 0.5).abs());
            let frame = &mut out[f * channels..(f + 1) * channels];
            if channels == 1 {
                frame[0] = (ll + rr) * 0.5;
            } else {
                frame[0] = ll;
                frame[1] = rr;
                for v in &mut frame[2..] {
                    *v = 0.0;
                }
            }
        }
        for (slot, value) in self.shared.meters.iter().zip(self.peaks.iter_mut()) {
            if *value > 0.0 {
                slot.fetch_max(value.to_bits(), Ordering::Relaxed);
            }
            *value = 0.0;
        }
        self.shared.frames.fetch_add(frames as u64, Ordering::Relaxed);
    }
}
