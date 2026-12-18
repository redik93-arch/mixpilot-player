//! Обработка входного канала: преамп → HPF → 4 полосы EQ → LPF → гейт → компрессор.
//!
//! Сначала это был перенос `ChannelProcessor` из `mixpilot-dsp.js` (страница ученика, AudioWorklet)
//! один в один. Формы фильтров остались те же, что рисует интерфейс Ui24R (`designHP`, `designLP`,
//! `designPeak`), а всё, что щёлкало и сжимало не так, переделано:
//!
//! - ручки идут плавно: гейн, частоты, добротности и усиления полос, пороги, отношение, колено,
//!   входное и выходное усиление компрессора — двумя ступенями сглаживания по 5 мс на каждом
//!   отсчёте, без ступенек;
//! - кнопки включаются и выключаются за 20 мс по S-образной кривой: обход EQ, HPF и LPF, гейт,
//!   компрессор, переворот фазы (гейн проходит через ноль);
//! - фильтры посчитаны как SVF (Simper, «trapezoidal integrated SVF»): передаточная функция та
//!   же, что у биквада с формулами Ui24R, но коэффициенты можно менять на каждом отсчёте;
//! - компрессор смотрит на средний квадрат сигнала за 5 мс (синус читается по пику), а атака и
//!   восстановление сглаживают само сжатие. Поэтому на ровном сигнале он сжимает по кривой при
//!   любых атаке и восстановлении, а басы искажает меньше.
//!
//! Счёт идёт в `f64`, на выход канала уходит `f32`. Канал без обработки отдаёт вход бит в бит.
//!
//! Настройки приходят в единицах (дБ, Гц, мс): шкалы ручек Ui24R переводит приложение. Всё, что
//! можно посчитать заранее (цели коэффициентов фильтров, постоянные огибающих), считается в
//! управляющем потоке ([`StripParams::settings`]); звуковой поток только идёт к целям.

use crate::QUANTUM;
use serde::{Deserialize, Serialize};
use std::f64::consts::{FRAC_1_SQRT_2, LN_10, PI};

/// Предел преампа: +60 дБ.
fn max_gain_lin() -> f64 {
    10f64.powf(60.0 / 20.0)
}

/// Постоянная времени одной ступени сглаживания ручек, секунды. Ступеней две: ход ручки
/// получается без изломов, и шаг ручки в 1 дБ не слышен (−103 дБ выше 1 кГц).
pub const KNOB_TAU: f64 = 0.005;
/// Длина плавного включения и выключения, секунды.
pub const SWITCH_SECONDS: f64 = 0.02;
/// Окно детектора компрессора (средний квадрат), секунды.
pub const COMP_DETECTOR_SECONDS: f64 = 0.005;
/// Синус со средним квадратом p имеет пик 2p: детектор читает синус по пику, как ручка порога.
pub(crate) const SINE_PEAK_DB: f64 = 3.010_299_956_639_812;

/// Коэффициенты биквада, нормированные на a0.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Coefs {
    pub b0: f64,
    pub b1: f64,
    pub b2: f64,
    pub a1: f64,
    pub a2: f64,
}

/// Фильтр высоких частот, как `designHP` в интерфейсе Ui24R. `None` — фильтр не нужен.
pub fn biquad_hp(sr: f64, hz: f64, q: f64) -> Option<Coefs> {
    if hz < 20.1 {
        return None;
    }
    let w = 2.0 * PI * hz / sr;
    let c = w.cos();
    let a = w.sin() / (2.0 * q);
    let n = 1.0 / (1.0 + a);
    Some(Coefs {
        b0: 0.5 * (1.0 + c) * n,
        b1: -(1.0 + c) * n,
        b2: 0.5 * (1.0 + c) * n,
        a1: -2.0 * c * n,
        a2: (1.0 - a) * n,
    })
}

/// Фильтр низких частот, как `designLP`.
pub fn biquad_lp(sr: f64, hz: f64, q: f64) -> Option<Coefs> {
    if hz > 22049.9 {
        return None;
    }
    let w = 2.0 * PI * hz / sr;
    let c = w.cos();
    let a = w.sin() / (2.0 * q);
    let n = 1.0 / (1.0 + a);
    Some(Coefs {
        b0: 0.5 * (1.0 - c) * n,
        b1: (1.0 - c) * n,
        b2: 0.5 * (1.0 - c) * n,
        a1: -2.0 * c * n,
        a2: (1.0 - a) * n,
    })
}

/// Ширина полосы в `designPeak`: своя формула через q (это α у формул RBJ).
fn peak_alpha(w: f64, q: f64) -> f64 {
    w * (2.0 * PI - w) / (q * (4.0 * PI - w))
}

/// Пиковая полоса, как `designPeak`: своя формула ширины полосы через q.
pub fn biquad_peak(sr: f64, hz: f64, q: f64, gain_db: f64) -> Option<Coefs> {
    if (-0.001..=0.001).contains(&gain_db) {
        return None;
    }
    let a = 10f64.powf(gain_db / 40.0);
    let w = 2.0 * PI * hz / sr;
    let c = w.cos();
    let bw = peak_alpha(w, q);
    let n = 1.0 / (1.0 + bw / a);
    Some(Coefs {
        b0: (1.0 + bw * a) * n,
        b1: -2.0 * c * n,
        b2: (1.0 - bw * a) * n,
        a1: -2.0 * c * n,
        a2: (1.0 - bw / a) * n,
    })
}

/// Тот же фильтр в виде SVF: `g = tan(w/2)`, затухание `k`; у полосы EQ ещё `m1` — сколько
/// полосового выхода прибавить ко входу. Передаточная функция та же, что у биквада с теми же
/// числами (оба — билинейное преобразование одного и того же аналогового фильтра).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Svf {
    pub g: f64,
    pub k: f64,
    pub m1: f64,
}

/// Частота, выше которой у SVF кончается запас: чуть ниже Найквиста.
fn below_nyquist(sr: f64, hz: f64) -> f64 {
    hz.min(0.49 * sr)
}

/// HPF как [`biquad_hp`], в виде SVF.
pub fn svf_hp(sr: f64, hz: f64, q: f64) -> Option<Svf> {
    if hz < 20.1 {
        return None;
    }
    Some(Svf {
        g: (PI * below_nyquist(sr, hz) / sr).tan(),
        k: 1.0 / q,
        m1: 0.0,
    })
}

/// LPF как [`biquad_lp`], в виде SVF.
pub fn svf_lp(sr: f64, hz: f64, q: f64) -> Option<Svf> {
    if hz > 22049.9 {
        return None;
    }
    Some(Svf {
        g: (PI * below_nyquist(sr, hz) / sr).tan(),
        k: 1.0 / q,
        m1: 0.0,
    })
}

/// Полоса EQ как [`biquad_peak`], в виде SVF: аналоговый колокол
/// `(s² + s·A/Q' + 1) / (s² + s/(A·Q') + 1)` с той же α, что у `designPeak` (`α = sin w / 2Q'`).
pub fn svf_peak(sr: f64, hz: f64, q: f64, gain_db: f64) -> Option<Svf> {
    if (-0.001..=0.001).contains(&gain_db) {
        return None;
    }
    let a = 10f64.powf(gain_db / 40.0);
    let w = 2.0 * PI * below_nyquist(sr, hz) / sr;
    let alpha = peak_alpha(w, q);
    // 1/Q' = 2α / sin w; знаменатель колокола — с затуханием 1/(Q'·A)
    let k = 2.0 * alpha / (w.sin() * a);
    Some(Svf {
        g: (0.5 * w).tan(),
        k,
        m1: k * (a * a - 1.0),
    })
}

pub(crate) fn db_to_lin(db: f64) -> f64 {
    10f64.powf(db / 20.0)
}

/// Уровень в дБ, как `linToDb`: −200 — тишина.
pub fn lin_to_db(v: f64) -> f64 {
    if v <= 1e-10 {
        -200.0
    } else {
        20.0 * v.log10()
    }
}

/// Коэффициент сглаживания огибающей за `ms` миллисекунд.
pub(crate) fn coef(sr: f64, ms: f64) -> f64 {
    if ms <= 0.0 {
        0.0
    } else {
        (-1.0 / (sr * ms / 1000.0)).exp()
    }
}

/// Плавный ход ручки: две одинаковые ступени экспоненциального сглаживания на каждом отсчёте.
/// Ход без изломов, поэтому даже частые шаги ручки не дают щелчков. Дошёл до цели (разница
/// меньше миллиардной доли) — встаёт на неё ровно, дальше значение постоянное.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Smooth {
    a: f64,
    s1: f64,
    s2: f64,
    target: f64,
}

impl Smooth {
    pub(crate) fn new(value: f64, sr: f64) -> Smooth {
        Smooth {
            a: (-1.0 / (KNOB_TAU * sr)).exp(),
            s1: value,
            s2: value,
            target: value,
        }
    }

    pub(crate) fn set(&mut self, target: f64) {
        self.target = target;
    }

    /// Сразу на значение, без хода.
    pub(crate) fn jump(&mut self, value: f64) {
        self.target = value;
        self.s1 = value;
        self.s2 = value;
    }

    pub(crate) fn steady(&self) -> bool {
        self.s1 == self.target && self.s2 == self.target
    }

    pub(crate) fn value(&self) -> f64 {
        self.s2
    }

    #[inline(always)]
    pub(crate) fn next(&mut self) -> f64 {
        let t = self.target;
        self.s1 = t + self.a * (self.s1 - t);
        self.s2 = self.s1 + self.a * (self.s2 - self.s1);
        self.s2
    }

    /// После такта: если почти дошёл — встать на цель.
    pub(crate) fn settle(&mut self) {
        let eps = 1e-9 * self.target.abs().max(1e-6);
        if (self.s1 - self.target).abs() <= eps && (self.s2 - self.target).abs() <= eps {
            self.s1 = self.target;
            self.s2 = self.target;
        }
    }
}

/// Плавное включение (1) и выключение (0) за [`SWITCH_SECONDS`] по S-образной кривой
/// `p²(3 − 2p)`: у начала и конца хода нет изломов, поэтому кнопка не щёлкает.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Switch {
    p: f64,
    step: f64,
    target: f64,
}

impl Switch {
    pub(crate) fn new(on: bool, sr: f64) -> Switch {
        let v = if on { 1.0 } else { 0.0 };
        Switch {
            p: v,
            step: 1.0 / (SWITCH_SECONDS * sr).max(1.0),
            target: v,
        }
    }

    pub(crate) fn set(&mut self, on: bool) {
        self.target = if on { 1.0 } else { 0.0 };
    }

    pub(crate) fn jump(&mut self, on: bool) {
        self.set(on);
        self.p = self.target;
    }

    pub(crate) fn steady(&self) -> bool {
        self.p == self.target
    }

    /// Совсем выключен.
    pub(crate) fn off(&self) -> bool {
        self.p == 0.0 && self.target == 0.0
    }

    #[inline(always)]
    pub(crate) fn value(&self) -> f64 {
        let p = self.p;
        p * p * (3.0 - 2.0 * p)
    }

    #[inline(always)]
    pub(crate) fn next(&mut self) -> f64 {
        if self.p < self.target {
            self.p = (self.p + self.step).min(self.target);
        } else if self.p > self.target {
            self.p = (self.p - self.step).max(self.target);
        }
        self.value()
    }
}

/// Какой фильтр стоит в гнезде.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Shape {
    Hp,
    Lp,
    Bell,
}

/// Гнездо фильтра: SVF с плавным ходом коэффициентов. HPF и LPF включаются и выключаются
/// подмесом (`mix`), полоса EQ — своим усилением: полоса в 0 дБ — это провод.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Filter {
    shape: Shape,
    /// Цель; `None` — фильтра нет.
    target: Option<Svf>,
    /// Фильтр считает: у него живое состояние.
    pub(crate) active: bool,
    g: Smooth,
    k: Smooth,
    m1: Smooth,
    mix: Switch,
    ic1: f64,
    ic2: f64,
}

impl Filter {
    pub(crate) fn new(shape: Shape, sr: f64) -> Filter {
        Filter {
            shape,
            target: None,
            active: false,
            g: Smooth::new(0.0, sr),
            k: Smooth::new(0.0, sr),
            m1: Smooth::new(0.0, sr),
            mix: Switch::new(false, sr),
            ic1: 0.0,
            ic2: 0.0,
        }
    }

    pub(crate) fn stop(&mut self) {
        self.active = false;
        self.ic1 = 0.0;
        self.ic2 = 0.0;
        self.mix.jump(false);
        self.m1.jump(0.0);
    }

    /// Новая цель. `snap` — звука нет: встать на цель сразу.
    pub(crate) fn set(&mut self, target: Option<Svf>, snap: bool) {
        self.target = target;
        match target {
            Some(t) if !self.active || snap => {
                if !self.active {
                    self.ic1 = 0.0;
                    self.ic2 = 0.0;
                }
                self.g.jump(t.g);
                self.k.jump(t.k);
                if self.shape == Shape::Bell {
                    // полоса появляется из нуля дБ: её усиление растёт плавно
                    self.mix.jump(true);
                    if snap {
                        self.m1.jump(t.m1);
                    } else {
                        if !self.active {
                            self.m1.jump(0.0);
                        }
                        self.m1.set(t.m1);
                    }
                } else {
                    self.m1.jump(0.0);
                    if snap {
                        self.mix.jump(true);
                    } else {
                        if !self.active {
                            self.mix.jump(false);
                        }
                        self.mix.set(true);
                    }
                }
                self.active = true;
            }
            Some(t) => {
                self.g.set(t.g);
                self.k.set(t.k);
                if self.shape == Shape::Bell {
                    self.m1.set(t.m1);
                } else {
                    self.mix.set(true);
                }
            }
            None if snap => self.stop(),
            None => {
                if self.shape == Shape::Bell {
                    self.m1.set(0.0);
                } else {
                    self.mix.set(false);
                }
            }
        }
    }

    pub(crate) fn steady(&self) -> bool {
        self.g.steady() && self.k.steady() && self.m1.steady() && self.mix.steady()
    }

    /// Пропустить такт через фильтр на месте.
    pub(crate) fn run(&mut self, x: &mut [f64]) {
        if !self.active {
            return;
        }
        let (mut ic1, mut ic2) = (self.ic1, self.ic2);
        let shape = self.shape;
        if self.steady() {
            let (g, k, m1, mix) = (self.g.value(), self.k.value(), self.m1.value(), self.mix.value());
            let a1 = 1.0 / (1.0 + g * (g + k));
            let a2 = g * a1;
            let a3 = g * a2;
            for v in x.iter_mut() {
                let v0 = *v;
                let v3 = v0 - ic2;
                let v1 = a1 * ic1 + a2 * v3;
                let v2 = ic2 + a2 * ic1 + a3 * v3;
                ic1 = 2.0 * v1 - ic1;
                ic2 = 2.0 * v2 - ic2;
                let y = match shape {
                    Shape::Hp => v0 - k * v1 - v2,
                    Shape::Lp => v2,
                    Shape::Bell => v0 + m1 * v1,
                };
                *v = if mix == 1.0 { y } else { v0 + mix * (y - v0) };
            }
        } else {
            for v in x.iter_mut() {
                let g = self.g.next();
                let k = self.k.next();
                let m1 = self.m1.next();
                let mix = self.mix.next();
                let a1 = 1.0 / (1.0 + g * (g + k));
                let a2 = g * a1;
                let a3 = g * a2;
                let v0 = *v;
                let v3 = v0 - ic2;
                let v1 = a1 * ic1 + a2 * v3;
                let v2 = ic2 + a2 * ic1 + a3 * v3;
                ic1 = 2.0 * v1 - ic1;
                ic2 = 2.0 * v2 - ic2;
                let y = match shape {
                    Shape::Hp => v0 - k * v1 - v2,
                    Shape::Lp => v2,
                    Shape::Bell => v0 + m1 * v1,
                };
                *v = v0 + mix * (y - v0);
            }
            self.g.settle();
            self.k.settle();
            self.m1.settle();
        }
        self.finish(ic1, ic2);
    }

    /// Конец такта: сохранить состояние, а ушедший совсем фильтр остановить.
    pub(crate) fn finish(&mut self, ic1: f64, ic2: f64) {
        // хвост ниже 1e-200 — уже ноль: иначе тишина уводит состояние в денормализованные числа
        self.ic1 = if ic1.abs() < 1e-200 { 0.0 } else { ic1 };
        self.ic2 = if ic2.abs() < 1e-200 { 0.0 } else { ic2 };
        // ушёл совсем: фильтр больше не считает
        if self.target.is_none() {
            let gone = match self.shape {
                Shape::Bell => self.m1.steady() && self.m1.value() == 0.0,
                _ => self.mix.off(),
            };
            if gone {
                self.stop();
            }
        }
    }

    /// Состояние фильтра — нули: он не звенит.
    pub(crate) fn at_rest(&self) -> bool {
        self.ic1 == 0.0 && self.ic2 == 0.0
    }

    /// Звука нет: встать на цели сразу.
    pub(crate) fn snap(&mut self) {
        let target = self.target;
        if self.active {
            self.set(target, true);
        }
    }
}

/// Стоящий на месте фильтр в цепочке. Формулы SVF раскрыты в линейную форму состояния:
/// выход `d0·x + d1·ic1 + d2·ic2`, новое состояние `M·(ic1, ic2) + b·x`. Состояние то же, что у
/// [`Filter`], поэтому между этой цепочкой и ходом ручек переход бесшовный.
#[derive(Debug, Clone, Copy, Default)]
struct Stage {
    d: [f64; 3],
    m: [f64; 4],
    b: [f64; 2],
    ic1: f64,
    ic2: f64,
}

/// Все работающие фильтры стоят на месте: цепочкой на каждом отсчёте. От входа до выхода у
/// каждого фильтра одно умножение со сложением (остальное считается заранее из прошлого
/// состояния), поэтому процессор считает соседние фильтры одновременно.
pub(crate) fn cascade_steady<const N: usize>(filters: &mut [Filter; N], x: &mut [f64]) {
    let mut stages = [Stage::default(); N];
    let mut n = 0;
    for f in filters.iter().filter(|f| f.active) {
        let (g, k, m1, mix) = (f.g.value(), f.k.value(), f.m1.value(), f.mix.value());
        let a1 = 1.0 / (1.0 + g * (g + k));
        let a2 = g * a1;
        let a3 = g * a2;
        // выход фильтра c0·v0 + c1·v1 + c2·v2, подмес v0 + mix·(y − v0) уже внутри
        let (c0, c1, c2) = match f.shape {
            Shape::Hp => (1.0, -mix * k, -mix),
            Shape::Lp => (1.0 - mix, 0.0, mix),
            Shape::Bell => (1.0, mix * m1, 0.0),
        };
        // v3 = x − ic2, v1 = a1·ic1 + a2·v3, v2 = ic2 + a2·ic1 + a3·v3, ic ← 2v − ic
        stages[n] = Stage {
            d: [
                c0 + c1 * a2 + c2 * a3,
                c1 * a1 + c2 * a2,
                c2 * (1.0 - a3) - c1 * a2,
            ],
            m: [2.0 * a1 - 1.0, -2.0 * a2, 2.0 * a2, 1.0 - 2.0 * a3],
            b: [2.0 * a2, 2.0 * a3],
            ic1: f.ic1,
            ic2: f.ic2,
        };
        n += 1;
    }
    let stages = &mut stages[..n];
    for v in x.iter_mut() {
        let mut y = *v;
        for st in stages.iter_mut() {
            let (i1, i2) = (st.ic1, st.ic2);
            let out = st.d[0] * y + (st.d[1] * i1 + st.d[2] * i2);
            st.ic1 = st.m[0] * i1 + st.m[1] * i2 + st.b[0] * y;
            st.ic2 = st.m[2] * i1 + st.m[3] * i2 + st.b[1] * y;
            y = out;
        }
        *v = y;
    }
    for (f, st) in filters.iter_mut().filter(|f| f.active).zip(stages.iter()) {
        f.finish(st.ic1, st.ic2);
    }
}

/// Полоса EQ в единицах.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Band {
    pub hz: f64,
    pub q: f64,
    pub gain_db: f64,
}

/// Изменение настроек канала: те же ключи, что в сообщении `{set: {...}}` для `mixpilot-dsp.js`.
/// Чего нет — не меняется.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct StripUpdate {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub preamp_db: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub invert: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hpf_hz: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hpf_stages: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lpf_hz: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lpf_stages: Option<u32>,
    /// До четырёх полос; `null` на месте полосы — эта полоса не меняется.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bands: Option<Vec<Option<Band>>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub eq_bypass: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gate_on: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gate_thresh_db: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gate_depth_db: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gate_attack_ms: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gate_release_ms: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gate_hold_ms: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub comp_on: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub comp_thresh_db: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub comp_ratio: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub comp_attack_ms: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub comp_release_ms: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub comp_out_gain_db: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub comp_in_gain_db: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub comp_soft_knee: Option<bool>,
}

/// Все настройки канала в единицах. По умолчанию — как у только что созданного
/// `ChannelProcessor`: всё выключено, звук проходит без изменений.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StripParams {
    pub preamp_db: f64,
    pub invert: bool,
    /// 0 — выключен.
    pub hpf_hz: f64,
    pub hpf_stages: u32,
    /// 0 — выключен.
    pub lpf_hz: f64,
    pub lpf_stages: u32,
    /// `None` — полосу ещё ни разу не задавали (фильтра нет).
    pub bands: [Option<Band>; 4],
    pub eq_bypass: bool,
    pub gate_on: bool,
    pub gate_thresh_db: f64,
    pub gate_depth_db: f64,
    pub gate_attack_ms: f64,
    pub gate_release_ms: f64,
    pub gate_hold_ms: f64,
    pub comp_on: bool,
    pub comp_thresh_db: f64,
    pub comp_ratio: f64,
    pub comp_attack_ms: f64,
    pub comp_release_ms: f64,
    pub comp_out_gain_db: f64,
    pub comp_in_gain_db: f64,
    pub comp_soft_knee: bool,
}

impl Default for StripParams {
    fn default() -> Self {
        StripParams {
            preamp_db: 0.0,
            invert: false,
            hpf_hz: 0.0,
            hpf_stages: 1,
            lpf_hz: 0.0,
            lpf_stages: 1,
            bands: [None; 4],
            eq_bypass: false,
            gate_on: false,
            gate_thresh_db: -90.0,
            gate_depth_db: 0.0,
            gate_attack_ms: 1.0,
            gate_release_ms: 100.0,
            gate_hold_ms: 50.0,
            comp_on: false,
            comp_thresh_db: 0.0,
            comp_ratio: 1.0,
            comp_attack_ms: 20.0,
            comp_release_ms: 200.0,
            comp_out_gain_db: 0.0,
            comp_in_gain_db: 0.0,
            comp_soft_knee: false,
        }
    }
}

/// Заменить в `slot` значение, если оно пришло и это обычное число.
fn take(slot: &mut f64, value: Option<f64>) {
    if let Some(v) = value.filter(|v| v.is_finite()) {
        *slot = v;
    }
}

impl StripParams {
    /// Применить изменение. Возвращает `false`, если в нём нечего менять.
    pub fn update(&mut self, u: &StripUpdate) -> bool {
        let before = *self;
        take(&mut self.preamp_db, u.preamp_db);
        if let Some(v) = u.invert {
            self.invert = v;
        }
        take(&mut self.hpf_hz, u.hpf_hz);
        if let Some(v) = u.hpf_stages {
            self.hpf_stages = v;
        }
        take(&mut self.lpf_hz, u.lpf_hz);
        if let Some(v) = u.lpf_stages {
            self.lpf_stages = v;
        }
        if let Some(bands) = &u.bands {
            for (slot, band) in self.bands.iter_mut().zip(bands) {
                if let Some(b) = band.filter(|b| b.hz.is_finite() && b.q.is_finite() && b.gain_db.is_finite())
                {
                    *slot = Some(b);
                }
            }
        }
        if let Some(v) = u.eq_bypass {
            self.eq_bypass = v;
        }
        if let Some(v) = u.gate_on {
            self.gate_on = v;
        }
        take(&mut self.gate_thresh_db, u.gate_thresh_db);
        take(&mut self.gate_depth_db, u.gate_depth_db);
        take(&mut self.gate_attack_ms, u.gate_attack_ms);
        take(&mut self.gate_release_ms, u.gate_release_ms);
        take(&mut self.gate_hold_ms, u.gate_hold_ms);
        if let Some(v) = u.comp_on {
            self.comp_on = v;
        }
        take(&mut self.comp_thresh_db, u.comp_thresh_db);
        take(&mut self.comp_ratio, u.comp_ratio);
        take(&mut self.comp_attack_ms, u.comp_attack_ms);
        take(&mut self.comp_release_ms, u.comp_release_ms);
        take(&mut self.comp_out_gain_db, u.comp_out_gain_db);
        take(&mut self.comp_in_gain_db, u.comp_in_gain_db);
        if let Some(v) = u.comp_soft_knee {
            self.comp_soft_knee = v;
        }
        *self != before
    }

    /// Готовые к работе числа для частоты `sr`: цели, к которым канал придёт плавно. Применять
    /// их можно сколько угодно раз: та же цель ничего не меняет.
    pub fn settings(&self, sr: f64) -> StripSettings {
        let hp = if self.hpf_hz > 0.0 {
            svf_hp(sr, self.hpf_hz.clamp(20.0, 1000.0), FRAC_1_SQRT_2)
        } else {
            None
        };
        let lp = if self.lpf_hz > 0.0 {
            svf_lp(sr, self.lpf_hz.clamp(1000.0, 22050.0), FRAC_1_SQRT_2)
        } else {
            None
        };
        let eq = self
            .bands
            .map(|b| b.and_then(|b| svf_peak(sr, b.hz.max(20.0), b.q.max(0.05), b.gain_db)));
        // отношение меньше 1 (или не число) — компрессор не сжимает; бесконечность — лимитер
        let ratio = if self.comp_ratio >= 1.0 {
            self.comp_ratio
        } else {
            1.0
        };
        StripSettings {
            gain: max_gain_lin().min(db_to_lin(self.preamp_db)) * if self.invert { -1.0 } else { 1.0 },
            hp: [hp, if self.hpf_stages > 1 { hp } else { None }],
            eq,
            lp: [lp, if self.lpf_stages > 1 { lp } else { None }],
            eq_on: !self.eq_bypass,
            gate_on: self.gate_on,
            gate_thr: db_to_lin(self.gate_thresh_db),
            gate_depth: db_to_lin(self.gate_depth_db.min(0.0)),
            gate_att: coef(sr, self.gate_attack_ms),
            gate_rel: coef(sr, self.gate_release_ms),
            gate_hold: (sr * self.gate_hold_ms / 1000.0).round().max(0.0) as u64,
            comp_on: self.comp_on,
            comp_thr_db: self.comp_thresh_db,
            comp_slope: 1.0 / ratio - 1.0,
            comp_att: coef(sr, self.comp_attack_ms),
            comp_rel: coef(sr, self.comp_release_ms),
            comp_out: db_to_lin(self.comp_out_gain_db),
            comp_knee: if self.comp_soft_knee { 12.0 } else { 0.0 },
            comp_in: db_to_lin(self.comp_in_gain_db),
        }
    }
}

/// Посчитанные настройки канала: цели, к которым звуковой поток идёт плавно.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StripSettings {
    /// Преамп со знаком фазы.
    gain: f64,
    hp: [Option<Svf>; 2],
    eq: [Option<Svf>; 4],
    lp: [Option<Svf>; 2],
    eq_on: bool,
    gate_on: bool,
    gate_thr: f64,
    gate_depth: f64,
    gate_att: f64,
    gate_rel: f64,
    gate_hold: u64,
    comp_on: bool,
    comp_thr_db: f64,
    /// `1/ratio − 1`: сколько дБ убавить на каждый дБ выше порога (≤ 0).
    comp_slope: f64,
    comp_att: f64,
    comp_rel: f64,
    comp_out: f64,
    comp_knee: f64,
    comp_in: f64,
}

/// Показания метров канала за последнее окно (около 50 мс), как сообщение `ChannelProcessor`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StripMeter {
    /// Пик после преампа, дБFS.
    pub pre: f64,
    /// Пик на выходе канала (до фейдера), дБFS.
    pub post: f64,
    /// Пик на входе динамики (после EQ), дБFS.
    pub din: f64,
    /// Пик на выходе динамики, дБFS.
    pub dout: f64,
    /// Наибольшее сжатие компрессора за окно, дБ (≥ 0).
    pub gr: f64,
    /// 1 — гейт закрывался за окно.
    pub gate: f64,
}

impl Default for StripMeter {
    fn default() -> Self {
        StripMeter {
            pre: -200.0,
            post: -200.0,
            din: -200.0,
            dout: -200.0,
            gr: 0.0,
            gate: 0.0,
        }
    }
}

/// Гейт: детектор огибающей → порог с удержанием → плавное открытие и закрытие. Кнопка включает
/// и выключает его за 20 мс.
#[derive(Debug, Clone, Copy)]
struct Gate {
    on: Switch,
    active: bool,
    env: f64,
    env_att: f64,
    env_rel: f64,
    gain: f64,
    hold_left: u64,
    closed: bool,
}

impl Gate {
    fn new(sr: f64) -> Gate {
        Gate {
            on: Switch::new(false, sr),
            active: false,
            env: 0.0,
            env_att: coef(sr, 0.2),
            env_rel: coef(sr, 30.0),
            gain: 1.0,
            hold_left: 0,
            closed: false,
        }
    }

    fn reset(&mut self) {
        self.env = 0.0;
        self.gain = 1.0;
        self.hold_left = 0;
        self.closed = false;
    }

    fn set(&mut self, on: bool, snap: bool) {
        if on && !self.active {
            self.reset();
            self.active = true;
        }
        if snap {
            self.on.jump(on);
            if !on {
                self.active = false;
                self.reset();
            }
        } else {
            self.on.set(on);
        }
    }

    fn run(&mut self, s: &StripSettings, x: &mut [f64]) {
        if !self.active {
            return;
        }
        let steady = self.on.steady();
        let m_steady = self.on.value();
        for v in x.iter_mut() {
            let a = v.abs();
            self.env = if a > self.env {
                a + self.env_att * (self.env - a)
            } else {
                a + self.env_rel * (self.env - a)
            };
            let target = if self.env >= s.gate_thr {
                self.hold_left = s.gate_hold;
                1.0
            } else if self.hold_left > 0 {
                self.hold_left -= 1;
                1.0
            } else {
                s.gate_depth
            };
            let c = if target > self.gain {
                s.gate_att
            } else {
                s.gate_rel
            };
            self.gain = target + c * (self.gain - target);
            self.closed = target < 1.0;
            let m = if steady { m_steady } else { self.on.next() };
            *v *= 1.0 + m * (self.gain - 1.0);
        }
        if self.env < 1e-200 {
            self.env = 0.0;
        }
        if self.on.off() {
            self.active = false;
            self.reset();
        }
    }
}

/// Компрессор: детектор — средний квадрат за 5 мс (синус читается по пику), статическая кривая с
/// коленом, атака и восстановление — на самом сжатии в дБ. Порог, отношение, колено, входное и
/// выходное усиление идут плавно; кнопка включает и выключает его за 20 мс.
#[derive(Debug, Clone, Copy)]
struct Comp {
    on: Switch,
    active: bool,
    /// Средний квадрат сигнала.
    ms: f64,
    /// Коэффициент детектора.
    k_ms: f64,
    /// Сжатие сейчас, дБ (≤ 0).
    gr: f64,
    input: Smooth,
    output: Smooth,
    thr: Smooth,
    slope: Smooth,
    knee: Smooth,
}

/// Статическая кривая: сколько дБ убавить при уровне `x_db` (≤ 0).
#[inline(always)]
pub(crate) fn comp_curve(x_db: f64, thr: f64, slope: f64, knee: f64) -> f64 {
    let over = x_db - thr;
    if knee > 0.0 && over > -knee / 2.0 && over < knee / 2.0 {
        let d = over + knee / 2.0;
        return slope * d * d / (2.0 * knee);
    }
    if over <= 0.0 {
        return 0.0;
    }
    slope * over
}

impl Comp {
    fn new(sr: f64) -> Comp {
        Comp {
            on: Switch::new(false, sr),
            active: false,
            ms: 0.0,
            k_ms: (-1.0 / (COMP_DETECTOR_SECONDS * sr)).exp(),
            gr: 0.0,
            input: Smooth::new(1.0, sr),
            output: Smooth::new(1.0, sr),
            thr: Smooth::new(0.0, sr),
            slope: Smooth::new(0.0, sr),
            knee: Smooth::new(0.0, sr),
        }
    }

    fn set(&mut self, s: &StripSettings, snap: bool) {
        let starting = s.comp_on && !self.active;
        if starting {
            self.ms = 0.0;
            self.gr = 0.0;
            self.active = true;
        }
        if snap || starting {
            self.input.jump(s.comp_in);
            self.output.jump(s.comp_out);
            self.thr.jump(s.comp_thr_db);
            self.slope.jump(s.comp_slope);
            self.knee.jump(s.comp_knee);
        } else {
            self.input.set(s.comp_in);
            self.output.set(s.comp_out);
            self.thr.set(s.comp_thr_db);
            self.slope.set(s.comp_slope);
            self.knee.set(s.comp_knee);
        }
        if snap {
            self.on.jump(s.comp_on);
            if !s.comp_on {
                self.active = false;
            }
        } else {
            self.on.set(s.comp_on);
        }
    }

    /// Возвращает наибольшее сжатие за такт, дБ (≥ 0).
    fn run(&mut self, s: &StripSettings, x: &mut [f64]) -> f64 {
        if !self.active {
            return 0.0;
        }
        let gr_max = if self.input.steady()
            && self.output.steady()
            && self.thr.steady()
            && self.slope.steady()
            && self.knee.steady()
            && self.on.steady()
        {
            self.run_steady(s, x)
        } else {
            self.run_moving(s, x)
        };
        if self.ms < 1e-30 {
            self.ms = 0.0;
        }
        // меньше миллионной доли дБ — уже не сжатие (шаг к нулю тише −139 дБ)
        if self.gr.abs() < 1e-6 {
            self.gr = 0.0;
        }
        if self.on.off() {
            self.active = false;
        }
        gr_max
    }

    /// Ручки стоят: те же формулы с постоянными. Пока средний квадрат ниже начала кривой, сжатия
    /// не будет, и логарифм не нужен.
    fn run_steady(&mut self, s: &StripSettings, x: &mut [f64]) -> f64 {
        let (gi, thr, slope, knee) = (
            self.input.value(),
            self.thr.value(),
            self.slope.value(),
            self.knee.value(),
        );
        let g0 = gi * self.output.value();
        let m = self.on.value();
        let start = if knee > 0.0 { thr - knee / 2.0 } else { thr };
        let ms_quiet = 10f64.powf((start - SINE_PEAK_DB) / 10.0);
        let mut gr_max = 0.0f64;
        let (k_ms, att, rel) = (self.k_ms, s.comp_att, s.comp_rel);
        for v in x.iter_mut() {
            let xi = *v * gi;
            let sq = xi * xi;
            self.ms = sq + k_ms * (self.ms - sq);
            let want = if self.ms <= ms_quiet {
                0.0
            } else {
                comp_curve(10.0 / LN_10 * self.ms.ln() + SINE_PEAK_DB, thr, slope, knee)
            };
            let c = if want < self.gr { att } else { rel };
            self.gr = want + c * (self.gr - want);
            if -self.gr > gr_max {
                gr_max = -self.gr;
            }
            let g = if self.gr == 0.0 {
                g0
            } else {
                g0 * (self.gr * (LN_10 / 20.0)).exp()
            };
            *v *= 1.0 + m * (g - 1.0);
        }
        gr_max
    }

    /// Ручки или кнопка в ходу: всё своё на каждом отсчёте.
    fn run_moving(&mut self, s: &StripSettings, x: &mut [f64]) -> f64 {
        let mut gr_max = 0.0f64;
        let (k_ms, att, rel) = (self.k_ms, s.comp_att, s.comp_rel);
        for v in x.iter_mut() {
            let gi = self.input.next();
            let go = self.output.next();
            let thr = self.thr.next();
            let slope = self.slope.next();
            let knee = self.knee.next();
            let xi = *v * gi;
            let sq = xi * xi;
            self.ms = sq + k_ms * (self.ms - sq);
            let level = if self.ms > 1e-30 {
                10.0 / LN_10 * self.ms.ln() + SINE_PEAK_DB
            } else {
                -300.0
            };
            let want = comp_curve(level, thr, slope, knee);
            let c = if want < self.gr { att } else { rel };
            self.gr = want + c * (self.gr - want);
            if -self.gr > gr_max {
                gr_max = -self.gr;
            }
            let g = if self.gr == 0.0 {
                gi * go
            } else {
                gi * go * (self.gr * (LN_10 / 20.0)).exp()
            };
            let m = self.on.next();
            *v *= 1.0 + m * (g - 1.0);
        }
        for p in [
            &mut self.input,
            &mut self.output,
            &mut self.thr,
            &mut self.slope,
            &mut self.knee,
        ] {
            p.settle();
        }
        gr_max
    }

    fn snap(&mut self, s: &StripSettings) {
        if self.active || s.comp_on {
            self.set(s, true);
        }
    }
}

/// Канал пульта в звуковом потоке.
#[derive(Debug, Clone)]
pub struct Strip {
    s: StripSettings,
    /// Звука ещё не было (или не было с прошлой тишины): новые настройки ставятся сразу.
    fresh: bool,
    gain: Smooth,
    /// HPF, HPF, 4 полосы, LPF, LPF.
    filters: [Filter; 8],
    eq_on: Switch,
    gate: Gate,
    comp: Comp,
    meter_every: i64,
    meter_left: i64,
    pk_pre: f64,
    pk_post: f64,
    pk_din: f64,
    pk_dout: f64,
    gr_max: f64,
    gate_was_closed: bool,
    meter: StripMeter,
}

impl Strip {
    pub fn new(sr: f64) -> Strip {
        let meter_every = ((sr / 20.0).round() as i64).max(128);
        let s = StripParams::default().settings(sr);
        let filters = [
            Shape::Hp,
            Shape::Hp,
            Shape::Bell,
            Shape::Bell,
            Shape::Bell,
            Shape::Bell,
            Shape::Lp,
            Shape::Lp,
        ]
        .map(|shape| Filter::new(shape, sr));
        let mut strip = Strip {
            s,
            fresh: true,
            gain: Smooth::new(s.gain, sr),
            filters,
            eq_on: Switch::new(s.eq_on, sr),
            gate: Gate::new(sr),
            comp: Comp::new(sr),
            meter_every,
            meter_left: meter_every,
            pk_pre: 0.0,
            pk_post: 0.0,
            pk_din: 0.0,
            pk_dout: 0.0,
            gr_max: 0.0,
            gate_was_closed: false,
            meter: StripMeter::default(),
        };
        strip.configure(&s);
        strip
    }

    /// Поставить новые настройки. Пока звука не было, они встают сразу; на звуке ручки и
    /// кнопки доходят до них плавно, а состояние фильтров не сбрасывается.
    pub fn configure(&mut self, s: &StripSettings) {
        let snap = self.fresh;
        self.s = *s;
        if snap {
            self.gain.jump(s.gain);
            self.eq_on.jump(s.eq_on);
        } else {
            self.gain.set(s.gain);
            self.eq_on.set(s.eq_on);
        }
        let targets = [
            s.hp[0], s.hp[1], s.eq[0], s.eq[1], s.eq[2], s.eq[3], s.lp[0], s.lp[1],
        ];
        for (f, t) in self.filters.iter_mut().zip(targets) {
            f.set(t, snap);
        }
        self.gate.set(s.gate_on, snap);
        self.comp.set(s, snap);
    }

    /// Звука нет: всё сразу на свои места, ходить плавно некому.
    fn snap(&mut self) {
        self.gain.jump(self.s.gain);
        self.eq_on.jump(self.s.eq_on);
        for f in &mut self.filters {
            f.snap();
        }
        self.gate.set(self.s.gate_on, true);
        let s = self.s;
        self.comp.snap(&s);
        self.fresh = true;
    }

    /// Последние показания метров.
    pub fn meter(&self) -> StripMeter {
        self.meter
    }

    /// Один такт. `input: None` — к каналу ничего не подключено (транспорт стоит или у канала нет
    /// стема): выход — тишина, фильтры и огибающие замирают, а ручки встают на места сразу.
    /// Возвращает, есть ли на выходе хоть один ненулевой сэмпл.
    pub fn process(&mut self, input: Option<&[f32]>, out: &mut [f32]) -> bool {
        let n = out.len().min(QUANTUM);
        let Some(inp) = input else {
            out.fill(0.0);
            if !self.fresh {
                self.snap();
            }
            self.meter_tick(out.len());
            return false;
        };
        self.fresh = false;
        let s = self.s;
        let mut buf = [0.0f64; QUANTUM];
        let x = &mut buf[..n];
        // преамп и фаза
        if self.gain.steady() {
            let g = self.gain.value();
            if g == 1.0 {
                for (v, &i) in x.iter_mut().zip(inp) {
                    *v = i as f64;
                }
            } else {
                for (v, &i) in x.iter_mut().zip(inp) {
                    *v = i as f64 * g;
                }
            }
        } else {
            for (v, &i) in x.iter_mut().zip(inp) {
                *v = i as f64 * self.gain.next();
            }
            self.gain.settle();
        }
        let mut pk_pre = self.pk_pre;
        for v in x.iter() {
            pk_pre = pk_pre.max(v.abs());
        }
        self.pk_pre = pk_pre;
        // HPF → полосы → LPF; обход EQ — подмесом, фильтры при этом считают (и не остывают)
        if self.filters.iter().any(|f| f.active) {
            let bypass_moves = !(self.eq_on.steady() && self.eq_on.value() == 1.0);
            let all_steady = self.filters.iter().all(|f| !f.active || f.steady());
            let run = |filters: &mut [Filter; 8], x: &mut [f64]| {
                if all_steady {
                    cascade_steady(filters, x);
                } else {
                    for f in filters.iter_mut() {
                        f.run(x);
                    }
                }
            };
            if !bypass_moves {
                run(&mut self.filters, x);
            } else {
                let mut dry = [0.0f64; QUANTUM];
                let dry = &mut dry[..n];
                dry.copy_from_slice(x);
                run(&mut self.filters, x);
                if self.eq_on.off() {
                    x.copy_from_slice(dry);
                } else {
                    for (v, &d) in x.iter_mut().zip(dry.iter()) {
                        let m = self.eq_on.next();
                        *v = d + m * (*v - d);
                    }
                }
            }
        } else {
            // фильтров нет: обход ничего не меняет
            self.eq_on.jump(s.eq_on);
        }
        let mut pk_din = self.pk_din;
        for v in x.iter() {
            pk_din = pk_din.max(v.abs());
        }
        self.pk_din = pk_din;
        self.gate.run(&s, x);
        let gr = self.comp.run(&s, x);
        if s.comp_on && gr > self.gr_max {
            self.gr_max = gr;
        }
        let mut pk_out = 0.0f64;
        let mut any = false;
        for (y, &v) in out.iter_mut().zip(x.iter()) {
            pk_out = pk_out.max(v.abs());
            *y = v as f32;
            any |= *y != 0.0;
        }
        self.pk_post = self.pk_post.max(pk_out);
        self.pk_dout = self.pk_dout.max(pk_out);
        if s.gate_on && self.gate.active && self.gate.closed {
            self.gate_was_closed = true;
        }
        self.meter_tick(out.len());
        any
    }

    fn meter_tick(&mut self, n: usize) {
        self.meter_left -= n as i64;
        if self.meter_left > 0 {
            return;
        }
        self.meter_left = self.meter_every;
        self.meter = StripMeter {
            pre: lin_to_db(self.pk_pre),
            post: lin_to_db(self.pk_post),
            din: lin_to_db(self.pk_din),
            dout: lin_to_db(self.pk_dout),
            gr: self.gr_max,
            gate: if self.s.gate_on && self.gate_was_closed {
                1.0
            } else {
                0.0
            },
        };
        self.pk_pre = 0.0;
        self.pk_post = 0.0;
        self.pk_din = 0.0;
        self.pk_dout = 0.0;
        self.gr_max = 0.0;
        self.gate_was_closed = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SR: f64 = 48_000.0;

    fn sine(hz: f64, amp: f64, n: usize) -> Vec<f32> {
        (0..n)
            .map(|i| (amp * (2.0 * PI * hz * i as f64 / SR).sin()) as f32)
            .collect()
    }

    fn run(strip: &mut Strip, input: &[f32]) -> Vec<f32> {
        let mut out = vec![0.0; input.len()];
        for (i, o) in input.chunks(128).zip(out.chunks_mut(128)) {
            strip.process(Some(i), o);
        }
        out
    }

    fn peak(x: &[f32]) -> f64 {
        x.iter().fold(0.0f64, |m, v| m.max(v.abs() as f64))
    }

    fn with(u: StripUpdate) -> (StripParams, Strip) {
        let mut p = StripParams::default();
        p.update(&u);
        let mut strip = Strip::new(SR);
        strip.configure(&p.settings(SR));
        (p, strip)
    }

    /// Самый резкий скачок: пик четвёртой разности (подъём верха на 24 дБ/окт, тон 60–100 Гц
    /// она почти убирает, а любой излом сигнала выдаёт).
    fn jolt(y: &[f32]) -> f64 {
        y.windows(5)
            .map(|w| {
                let w: Vec<f64> = w.iter().map(|&v| v as f64).collect();
                (w[4] - 4.0 * w[3] + 6.0 * w[2] - 4.0 * w[1] + w[0]).abs()
            })
            .fold(0.0, f64::max)
    }

    #[test]
    fn untouched_channel_passes_samples_bit_exact() {
        let input = sine(997.0, 0.7, 4800);
        let mut strip = Strip::new(SR);
        assert_eq!(run(&mut strip, &input), input);
    }

    #[test]
    fn preamp_invert_and_limit() {
        let (mut p, mut strip) = with(StripUpdate {
            preamp_db: Some(-6.0),
            invert: Some(true),
            ..Default::default()
        });
        let out = run(&mut strip, &[0.5; 128]);
        let want = -(0.5 * 10f64.powf(-6.0 / 20.0)) as f32;
        assert!(out.iter().all(|&v| v == want), "до звука настройки встают сразу");
        p.preamp_db = 90.0;
        assert_eq!(p.settings(SR).gain, -1000.0);
    }

    #[test]
    fn steady_chain_matches_filter_by_filter() {
        let sr = 48_000.0;
        let p = StripParams {
            hpf_hz: 80.0,
            hpf_stages: 2,
            lpf_hz: 12_000.0,
            bands: [
                Some(Band {
                    hz: 120.0,
                    q: 1.0,
                    gain_db: -3.0,
                }),
                Some(Band {
                    hz: 400.0,
                    q: 2.0,
                    gain_db: -4.0,
                }),
                Some(Band {
                    hz: 3000.0,
                    q: 1.5,
                    gain_db: 3.0,
                }),
                Some(Band {
                    hz: 9000.0,
                    q: 0.8,
                    gain_db: 2.0,
                }),
            ],
            ..Default::default()
        };
        let s = p.settings(sr);
        let mut a = Strip::new(sr);
        a.configure(&s);
        let mut b = a.clone();
        let x: Vec<f64> = (0..QUANTUM * 20)
            .map(|i| ((i * 7919 + 13) % 1000) as f64 / 1000.0 - 0.5)
            .collect();
        let mut ya = x.clone();
        let mut yb = x.clone();
        for (ca, cb) in ya.chunks_mut(QUANTUM).zip(yb.chunks_mut(QUANTUM)) {
            assert!(a.filters.iter().all(|f| !f.active || f.steady()));
            cascade_steady(&mut a.filters, ca);
            for f in &mut b.filters {
                f.run(cb);
            }
        }
        let worst = ya.iter().zip(&yb).fold(0.0f64, |m, (p, q)| m.max((p - q).abs()));
        assert!(worst < 1e-12, "{worst}");
        assert!(
            ya.iter().zip(&x).any(|(y, x)| (y - x).abs() > 0.01),
            "фильтры что-то делают"
        );
    }

    #[test]
    fn svf_matches_the_ui24r_biquads() {
        // импульсная характеристика SVF и биквада с формулами Ui24R совпадают
        fn biquad(c: Coefs, x: &[f64]) -> Vec<f64> {
            let (mut z1, mut z2) = (0.0, 0.0);
            x.iter()
                .map(|&v| {
                    let y = c.b0 * v + z1;
                    z1 = c.b1 * v - c.a1 * y + z2;
                    z2 = c.b2 * v - c.a2 * y;
                    y
                })
                .collect()
        }
        let mut imp = vec![0.0f64; 4096];
        imp[0] = 1.0;
        let cases: Vec<(Shape, Coefs, Svf)> = vec![
            (
                Shape::Hp,
                biquad_hp(SR, 80.0, FRAC_1_SQRT_2).unwrap(),
                svf_hp(SR, 80.0, FRAC_1_SQRT_2).unwrap(),
            ),
            (
                Shape::Hp,
                biquad_hp(SR, 900.0, FRAC_1_SQRT_2).unwrap(),
                svf_hp(SR, 900.0, FRAC_1_SQRT_2).unwrap(),
            ),
            (
                Shape::Lp,
                biquad_lp(SR, 1200.0, FRAC_1_SQRT_2).unwrap(),
                svf_lp(SR, 1200.0, FRAC_1_SQRT_2).unwrap(),
            ),
            (
                Shape::Lp,
                biquad_lp(SR, 18000.0, FRAC_1_SQRT_2).unwrap(),
                svf_lp(SR, 18000.0, FRAC_1_SQRT_2).unwrap(),
            ),
            (
                Shape::Bell,
                biquad_peak(SR, 100.0, 1.5, 12.0).unwrap(),
                svf_peak(SR, 100.0, 1.5, 12.0).unwrap(),
            ),
            (
                Shape::Bell,
                biquad_peak(SR, 3000.0, 0.4, -9.0).unwrap(),
                svf_peak(SR, 3000.0, 0.4, -9.0).unwrap(),
            ),
            (
                Shape::Bell,
                biquad_peak(SR, 12000.0, 2.0, 15.0).unwrap(),
                svf_peak(SR, 12000.0, 2.0, 15.0).unwrap(),
            ),
            (
                Shape::Bell,
                biquad_peak(SR, 20000.0, 8.0, -15.0).unwrap(),
                svf_peak(SR, 20000.0, 8.0, -15.0).unwrap(),
            ),
        ];
        for (shape, c, svf) in cases {
            let want = biquad(c, &imp);
            let mut f = Filter::new(shape, SR);
            f.set(Some(svf), true);
            let mut got = imp.clone();
            for chunk in got.chunks_mut(QUANTUM) {
                f.run(chunk);
            }
            let err = want
                .iter()
                .zip(&got)
                .map(|(a, b)| (a - b).abs())
                .fold(0.0, f64::max);
            assert!(err < 1e-12, "{shape:?} {c:?}: расхождение {err}");
        }
    }

    #[test]
    fn high_pass_cuts_lows_and_keeps_highs() {
        let u = StripUpdate {
            hpf_hz: Some(200.0),
            hpf_stages: Some(2),
            ..Default::default()
        };
        let (_, mut strip) = with(u.clone());
        let low = run(&mut strip, &sine(40.0, 1.0, 48_000));
        let (_, mut strip) = with(u);
        let high = run(&mut strip, &sine(4000.0, 1.0, 48_000));
        assert!(peak(&low[24_000..]) < 0.01, "40 Гц через HPF 200 Гц 24 дБ/окт");
        assert!((peak(&high[24_000..]) - 1.0).abs() < 0.01);
    }

    #[test]
    fn peak_band_boosts_its_frequency() {
        let (mut p, mut strip) = with(StripUpdate {
            bands: Some(vec![
                Some(Band {
                    hz: 1000.0,
                    q: 2.0,
                    gain_db: 6.0,
                }),
                None,
                None,
                None,
            ]),
            ..Default::default()
        });
        let out = run(&mut strip, &sine(1000.0, 0.25, 48_000));
        let db = 20.0 * (peak(&out[24_000..]) / 0.25).log10();
        assert!((db - 6.0).abs() < 0.1, "{db}");
        // полоса с усилением 0 дБ — фильтра нет, звук не меняется
        p.update(&StripUpdate {
            bands: Some(vec![Some(Band {
                hz: 1000.0,
                q: 2.0,
                gain_db: 0.0,
            })]),
            ..Default::default()
        });
        assert_eq!(p.settings(SR).eq[0], None);
    }

    #[test]
    fn gate_closes_to_depth_on_quiet_signal() {
        let (_, mut strip) = with(StripUpdate {
            gate_on: Some(true),
            gate_thresh_db: Some(-30.0),
            gate_depth_db: Some(-40.0),
            gate_hold_ms: Some(10.0),
            gate_release_ms: Some(20.0),
            ..Default::default()
        });
        let quiet = sine(1000.0, 0.01, 48_000); // −40 дБ: ниже порога
        let out = run(&mut strip, &quiet);
        let db = 20.0 * (peak(&out[24_000..]) / 0.01).log10();
        assert!((db + 40.0).abs() < 0.5, "{db}");
        // за окно метра гейт закрывался
        assert_eq!(strip.meter().gate, 1.0);
        let loud = sine(1000.0, 0.5, 48_000);
        let out = run(&mut strip, &loud);
        assert!((peak(&out[24_000..]) - 0.5).abs() < 0.01);
    }

    fn comp_gr(attack: f64, release: f64) -> f64 {
        let (_, mut strip) = with(StripUpdate {
            comp_on: Some(true),
            comp_thresh_db: Some(-20.0),
            comp_ratio: Some(4.0),
            comp_attack_ms: Some(attack),
            comp_release_ms: Some(release),
            ..Default::default()
        });
        // синус с пиком −4 дБ: на 16 дБ выше порога, по кривой сжатие 16·(1 − 1/4) = 12 дБ
        let amp = 10f64.powf(-4.0 / 20.0);
        let out = run(&mut strip, &sine(1000.0, amp, 192_000));
        -4.0 - 20.0 * peak(&out[144_000..]).log10()
    }

    #[test]
    fn compressor_squeezes_by_its_curve_whatever_attack_and_release() {
        for (att, rel) in [(1.0, 50.0), (20.0, 200.0), (100.0, 100.0), (400.0, 10.0)] {
            let gr = comp_gr(att, rel);
            assert!(
                (gr - 12.0).abs() < 0.1,
                "атака {att}, восстановление {rel}: сжатие {gr}"
            );
        }
    }

    #[test]
    fn compressor_meter_shows_its_reduction() {
        let (_, mut strip) = with(StripUpdate {
            comp_on: Some(true),
            comp_thresh_db: Some(-20.0),
            comp_ratio: Some(4.0),
            comp_attack_ms: Some(1.0),
            comp_release_ms: Some(50.0),
            ..Default::default()
        });
        run(&mut strip, &sine(1000.0, 10f64.powf(-4.0 / 20.0), 48_000));
        assert!((strip.meter().gr - 12.0).abs() < 0.2, "{}", strip.meter().gr);
    }

    #[test]
    fn meters_tick_every_19_quanta_and_report_peaks() {
        let mut strip = Strip::new(SR);
        let mut out = [0.0; 128];
        let input = [0.5f32; 128];
        for _ in 0..18 {
            strip.process(Some(&input), &mut out);
        }
        assert_eq!(strip.meter(), StripMeter::default(), "окно ещё не кончилось");
        strip.process(Some(&input), &mut out);
        let m = strip.meter();
        assert!((m.pre - 20.0 * 0.5f64.log10()).abs() < 1e-12);
        assert_eq!(m.pre, m.post);
        // без входа канал молчит, а метр всё равно идёт и показывает тишину
        for _ in 0..19 {
            assert!(!strip.process(None, &mut out));
        }
        assert_eq!(strip.meter().pre, -200.0);
    }

    /// Прогнать тон 0,25 и поменять настройку на ходу: самый резкий скачок после смены, дБ к тону.
    fn click(tone_hz: f64, first: StripUpdate, change: StripUpdate) -> f64 {
        let (mut p, mut strip) = with(first);
        let x = sine(tone_hz, 0.25, 48_000);
        let mut out = vec![0.0; x.len()];
        for (q, (i, o)) in x.chunks(128).zip(out.chunks_mut(128)).enumerate() {
            if q == 150 {
                p.update(&change);
                strip.configure(&p.settings(SR));
            }
            strip.process(Some(i), o);
        }
        20.0 * (jolt(&out[150 * 128 - 4..]) / 0.25).log10()
    }

    #[test]
    fn buttons_and_knobs_do_not_click() {
        let bass = || StripUpdate {
            bands: Some(vec![Some(Band {
                hz: 100.0,
                q: 1.5,
                gain_db: 12.0,
            })]),
            ..Default::default()
        };
        // нажатие обхода EQ при +12 дБ на 100 Гц на тоне 60 Гц (раньше скачок был почти с сам тон)
        let eq_bypass = click(
            60.0,
            bass(),
            StripUpdate {
                eq_bypass: Some(true),
                ..Default::default()
            },
        );
        assert!(eq_bypass < -80.0, "обход EQ: {eq_bypass} дБ");
        let comp = click(
            100.0,
            StripUpdate {
                comp_thresh_db: Some(-30.0),
                comp_ratio: Some(4.0),
                ..Default::default()
            },
            StripUpdate {
                comp_on: Some(true),
                comp_out_gain_db: Some(6.0),
                ..Default::default()
            },
        );
        assert!(comp < -80.0, "компрессор: {comp} дБ");
        let invert = click(
            100.0,
            StripUpdate::default(),
            StripUpdate {
                invert: Some(true),
                ..Default::default()
            },
        );
        assert!(invert < -80.0, "фаза: {invert} дБ");
        let hpf = click(
            60.0,
            StripUpdate::default(),
            StripUpdate {
                hpf_hz: Some(120.0),
                hpf_stages: Some(2),
                ..Default::default()
            },
        );
        assert!(hpf < -80.0, "HPF: {hpf} дБ");
    }

    #[test]
    fn knob_moves_glide_to_the_target() {
        let (mut p, mut strip) = with(StripUpdate::default());
        run(&mut strip, &[0.5; 1280]);
        p.update(&StripUpdate {
            preamp_db: Some(6.0),
            ..Default::default()
        });
        strip.configure(&p.settings(SR));
        let out = run(&mut strip, &[0.5; 9600]);
        assert!(
            out[0] < 0.51,
            "первый отсчёт после шага ещё у старого значения: {}",
            out[0]
        );
        let want = (0.5 * 10f64.powf(6.0 / 20.0)) as f32;
        assert!(out.windows(2).all(|w| w[1] >= w[0]), "ход без провалов");
        assert_eq!(out[9599], want, "за 200 мс встал ровно на цель");
    }

    #[test]
    fn removed_filter_fades_out_then_stops_and_forgets_its_state() {
        let (mut p, mut strip) = with(StripUpdate {
            hpf_hz: Some(100.0),
            ..Default::default()
        });
        run(&mut strip, &sine(50.0, 1.0, 4800));
        assert!(strip.filters[0].active && strip.filters[0].ic1 != 0.0);
        p.hpf_hz = 120.0;
        strip.configure(&p.settings(SR));
        assert!(strip.filters[0].ic1 != 0.0, "смена частоты состояние не трогает");
        p.hpf_hz = 0.0;
        strip.configure(&p.settings(SR));
        run(&mut strip, &sine(50.0, 1.0, 480));
        assert!(strip.filters[0].active, "уходит плавно, 20 мс");
        run(&mut strip, &sine(50.0, 1.0, 1280));
        assert!(!strip.filters[0].active);
        assert_eq!((strip.filters[0].ic1, strip.filters[0].ic2), (0.0, 0.0));
    }

    #[test]
    fn without_sound_settings_apply_at_once() {
        let (mut p, mut strip) = with(StripUpdate::default());
        run(&mut strip, &[0.5; 1280]);
        let mut out = [0.0; 128];
        strip.process(None, &mut out);
        p.preamp_db = -6.0;
        strip.configure(&p.settings(SR));
        let out = run(&mut strip, &[0.5; 128]);
        let want = (0.5 * 10f64.powf(-6.0 / 20.0)) as f32;
        assert!(out.iter().all(|&v| v == want));
    }
}
