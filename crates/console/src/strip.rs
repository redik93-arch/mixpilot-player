//! Обработка входного канала: преамп → HPF и LPF → гейт → компрессор → 4 полосы EQ → де-эссер.
//!
//! Порядок и поведение — как у канала настоящего Ui24R (замер 22.12.2026):
//!
//! - срезы стоят до динамики, полосы EQ — после неё: подъём полосы компрессор не слышит. Обход EQ
//!   касается только полос, HPF и LPF работают всегда;
//! - формы фильтров — те, что рисует интерфейс пульта (`designHP`, `designLP`, `designPeak`);
//! - компрессор — [`crate::comp`]: пик по блокам в 4 отсчёта и кривая в линейной шкале;
//! - де-эссер — [`crate::deess`]: последний перед фейдером, слышит звук уже после полос EQ. Обход
//!   EQ его не касается, у него своя кнопка;
//! - гейт открывает каждый отсчёт выше порога; удержание и спад — у огибающей, а атака сглаживает
//!   и открытие, и закрытие. Глубина 0 — полная тишина.
//!
//! Своё, не как у пульта, — ходы ручек и кнопок без щелчков:
//!
//! - гейн, частоты, добротности и усиления полос, пороги, отношения, входное и выходное усиление
//!   компрессора идут двумя ступенями сглаживания по 5 мс на каждом отсчёте, без ступенек;
//! - кнопки включаются и выключаются за 20 мс по S-образной кривой: обход EQ, HPF и LPF, гейт,
//!   компрессор, де-эссер, переворот фазы (гейн проходит через ноль);
//! - фильтры посчитаны как SVF (Simper, «trapezoidal integrated SVF»): передаточная функция та
//!   же, что у биквада с формулами Ui24R, но коэффициенты можно менять на каждом отсчёте.
//!
//! Счёт идёт в `f64`, на выход канала уходит `f32`. Канал без обработки отдаёт вход бит в бит.
//!
//! Настройки приходят в единицах (дБ, Гц, мс): шкалы ручек Ui24R переводит приложение. Всё, что
//! можно посчитать заранее (цели коэффициентов фильтров, постоянные огибающих), считается в
//! управляющем потоке ([`StripParams::settings`]); звуковой поток только идёт к целям.

use crate::comp::{follow, pace, squeeze_db, Law, BLOCK};
use crate::deess::{DeessSettings, Deesser};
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
/// Глубина гейта, с которой закрытый гейт — уже тишина, дБ.
const GATE_SILENCE_DB: f64 = -120.0;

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
pub(crate) fn peak_alpha(w: f64, q: f64) -> f64 {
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
pub(crate) fn below_nyquist(sr: f64, hz: f64) -> f64 {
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

/// Пропустить такт через ряд фильтров: стоят на месте — цепочкой, иначе каждый своим ходом.
pub(crate) fn run_filters<const N: usize>(filters: &mut [Filter; N], x: &mut [f64]) {
    if filters.iter().all(|f| !f.active || f.steady()) {
        cascade_steady(filters, x);
    } else {
        for f in filters.iter_mut() {
            f.run(x);
        }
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
    #[serde(skip_serializing_if = "Option::is_none")]
    pub deess_on: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub deess_hz: Option<f64>,
    /// Уровень звука в полосе де-эссера, дБFS, с которого он работает.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub deess_thresh_db: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub deess_ratio: Option<f64>,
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
    pub deess_on: bool,
    pub deess_hz: f64,
    pub deess_thresh_db: f64,
    pub deess_ratio: f64,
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
            deess_on: false,
            deess_hz: 9500.0,
            deess_thresh_db: 0.0,
            deess_ratio: 1.0,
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
        if let Some(v) = u.deess_on {
            self.deess_on = v;
        }
        take(&mut self.deess_hz, u.deess_hz);
        take(&mut self.deess_thresh_db, u.deess_thresh_db);
        take(&mut self.deess_ratio, u.deess_ratio);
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
            gate_floor: if self.gate_depth_db <= GATE_SILENCE_DB {
                0.0
            } else {
                db_to_lin(self.gate_depth_db.min(0.0))
            },
            // ручки времени показывают 90 % пути, постоянная экспоненты — в ln 10 раз короче
            gate_att: 1.0 - coef(sr, self.gate_attack_ms / LN_10),
            gate_rel: coef(sr, self.gate_release_ms / LN_10),
            gate_hold: (sr * self.gate_hold_ms / 1000.0).round().max(0.0) as u64,
            comp_on: self.comp_on,
            comp_thr_db: self.comp_thresh_db,
            comp_r: 1.0 / ratio,
            comp_att: pace(sr, self.comp_attack_ms),
            comp_rel: pace(sr, self.comp_release_ms),
            comp_out: db_to_lin(self.comp_out_gain_db),
            comp_soft: if self.comp_soft_knee { 1.0 } else { 0.0 },
            comp_in: db_to_lin(self.comp_in_gain_db),
            deess: DeessSettings::new(
                sr,
                self.deess_on,
                self.deess_hz,
                self.deess_thresh_db,
                self.deess_ratio,
            ),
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
    /// Множитель закрытого гейта.
    gate_floor: f64,
    /// Доля пути к огибающей за отсчёт.
    gate_att: f64,
    /// Во сколько раз огибающая спадает за отсчёт.
    gate_rel: f64,
    gate_hold: u64,
    comp_on: bool,
    comp_thr_db: f64,
    /// Единица, делённая на отношение.
    comp_r: f64,
    comp_att: f64,
    comp_rel: f64,
    comp_out: f64,
    comp_soft: f64,
    comp_in: f64,
    deess: DeessSettings,
}

/// Показания метров канала за последнее окно (около 50 мс), как сообщение `ChannelProcessor`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StripMeter {
    /// Пик после преампа, дБFS.
    pub pre: f64,
    /// Пик на выходе канала (до фейдера), дБFS.
    pub post: f64,
    /// Пик на входе динамики (после HPF и LPF), дБFS.
    pub din: f64,
    /// Пик на выходе динамики (до полос EQ), дБFS.
    pub dout: f64,
    /// Наибольшее сжатие компрессора за окно, дБ (≥ 0).
    pub gr: f64,
    /// 1 — гейт закрывался за окно.
    pub gate: f64,
    /// На сколько де-эссер приглушал середину своей полосы, наибольшее за окно, дБ (≥ 0).
    pub deess: f64,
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
            deess: 0.0,
        }
    }
}

/// Гейт. Кнопка включает и выключает его за 20 мс.
#[derive(Debug, Clone, Copy)]
struct Gate {
    on: Switch,
    active: bool,
    /// 1, пока звук выше порога и идёт удержание; потом спадает с ручкой Release.
    env: f64,
    /// Насколько гейт открыт, 0…1: догоняет огибающую с ручкой Attack в обе стороны.
    open: f64,
    floor: Smooth,
    hold_left: u64,
    closed: bool,
}

impl Gate {
    fn new(sr: f64) -> Gate {
        Gate {
            on: Switch::new(false, sr),
            active: false,
            env: 1.0,
            open: 1.0,
            floor: Smooth::new(1.0, sr),
            hold_left: 0,
            closed: false,
        }
    }

    /// Гейт открыт: с этого он начинает, чтобы включение не съело звук.
    fn reset(&mut self) {
        self.env = 1.0;
        self.open = 1.0;
        self.hold_left = 0;
        self.closed = false;
    }

    fn set(&mut self, s: &StripSettings, snap: bool) {
        let starting = s.gate_on && !self.active;
        if starting {
            self.reset();
            self.active = true;
        }
        if snap || starting {
            self.floor.jump(s.gate_floor);
        } else {
            self.floor.set(s.gate_floor);
        }
        if snap {
            self.on.jump(s.gate_on);
            if !s.gate_on {
                self.active = false;
                self.reset();
            }
        } else {
            self.on.set(s.gate_on);
        }
    }

    fn run(&mut self, s: &StripSettings, x: &mut [f64]) {
        if !self.active {
            return;
        }
        let steady = self.on.steady() && self.floor.steady();
        let (mut m, mut floor) = (self.on.value(), self.floor.value());
        for v in x.iter_mut() {
            if v.abs() > s.gate_thr {
                self.env = 1.0;
                self.hold_left = s.gate_hold;
            } else if self.hold_left > 0 {
                self.hold_left -= 1;
            } else {
                self.env *= s.gate_rel;
            }
            self.open += (self.env - self.open) * s.gate_att;
            if !steady {
                m = self.on.next();
                floor = self.floor.next();
            }
            *v *= 1.0 - m * (1.0 - floor) * (1.0 - self.open);
        }
        self.closed = self.env < 1.0;
        self.floor.settle();
        // дошёл до конца хода — встал: дальше ни денормализованных чисел, ни множителя 0,999…
        if !self.closed && self.open > 1.0 - 1e-12 {
            self.open = 1.0;
        } else if self.env < 1e-12 {
            self.env = 0.0;
            if self.open < 1e-12 {
                self.open = 0.0;
            }
        }
        if self.on.off() {
            self.active = false;
            self.reset();
        }
    }
}

/// Компрессор канала ([`crate::comp`]). Порог, отношение, колено, входное и выходное усиление
/// идут плавно; кнопка включает и выключает его за 20 мс.
#[derive(Debug, Clone, Copy)]
struct Comp {
    on: Switch,
    active: bool,
    /// Множитель сжатия в конце прошлого блока: 1 — не сжимает.
    gain: f64,
    input: Smooth,
    output: Smooth,
    thr: Smooth,
    r: Smooth,
    soft: Smooth,
}

impl Comp {
    fn new(sr: f64) -> Comp {
        Comp {
            on: Switch::new(false, sr),
            active: false,
            gain: 1.0,
            input: Smooth::new(1.0, sr),
            output: Smooth::new(1.0, sr),
            thr: Smooth::new(0.0, sr),
            r: Smooth::new(1.0, sr),
            soft: Smooth::new(0.0, sr),
        }
    }

    fn set(&mut self, s: &StripSettings, snap: bool) {
        let starting = s.comp_on && !self.active;
        if starting {
            self.gain = 1.0;
            self.active = true;
        }
        for (knob, to) in [
            (&mut self.input, s.comp_in),
            (&mut self.output, s.comp_out),
            (&mut self.thr, s.comp_thr_db),
            (&mut self.r, s.comp_r),
            (&mut self.soft, s.comp_soft),
        ] {
            if snap || starting {
                knob.jump(to);
            } else {
                knob.set(to);
            }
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

    fn law(&self) -> Law {
        Law::new(self.thr.value(), self.r.value(), self.soft.value())
    }

    /// Возвращает наибольшее сжатие за такт, дБ (≥ 0).
    fn run(&mut self, s: &StripSettings, x: &mut [f64]) -> f64 {
        if !self.active {
            return 0.0;
        }
        let steady = [&self.input, &self.output, &self.thr, &self.r, &self.soft]
            .iter()
            .all(|k| k.steady());
        let least = if steady && self.on.steady() {
            self.run_steady(s, x)
        } else {
            self.run_moving(s, x)
        };
        if self.on.off() {
            self.active = false;
        }
        squeeze_db(least)
    }

    /// Ручки стоят. Возвращает наименьший множитель сжатия за такт.
    fn run_steady(&mut self, s: &StripSettings, x: &mut [f64]) -> f64 {
        let gi = self.input.value();
        let g0 = gi * self.output.value();
        let m = self.on.value();
        let law = self.law();
        let start = law.start();
        let mut least = 1.0f64;
        for block in x.chunks_mut(BLOCK) {
            let peak = gi * block.iter().fold(0.0f64, |p, v| p.max(v.abs()));
            let want = if peak <= start { 1.0 } else { law.gain(peak) };
            let mut g = self.gain;
            self.gain = follow(g, want, s.comp_att, s.comp_rel);
            least = least.min(self.gain);
            let step = (self.gain - g) / BLOCK as f64;
            for v in block {
                g += step;
                *v *= 1.0 + m * (g0 * g - 1.0);
            }
        }
        least
    }

    /// Ручки или кнопка в ходу: усиления и подмес — свои на каждом отсчёте, кривая — на блоке.
    fn run_moving(&mut self, s: &StripSettings, x: &mut [f64]) -> f64 {
        let mut least = 1.0f64;
        for block in x.chunks_mut(BLOCK) {
            let mut peak = 0.0f64;
            let mut g0 = [1.0; BLOCK];
            for (v, g0) in block.iter().zip(&mut g0) {
                let gi = self.input.next();
                *g0 = gi * self.output.next();
                peak = peak.max((v * gi).abs());
                self.thr.next();
                self.r.next();
                self.soft.next();
            }
            let want = self.law().gain(peak);
            let mut g = self.gain;
            self.gain = follow(g, want, s.comp_att, s.comp_rel);
            least = least.min(self.gain);
            let step = (self.gain - g) / BLOCK as f64;
            for (v, g0) in block.iter_mut().zip(g0) {
                g += step;
                *v *= 1.0 + self.on.next() * (g0 * g - 1.0);
            }
        }
        for knob in [
            &mut self.input,
            &mut self.output,
            &mut self.thr,
            &mut self.r,
            &mut self.soft,
        ] {
            knob.settle();
        }
        least
    }

    fn snap(&mut self, s: &StripSettings) {
        if self.active || s.comp_on {
            self.set(s, true);
        }
    }
}

/// Наибольший модуль такта и того, что было до него.
fn peak_of(x: &[f64], before: f64) -> f64 {
    x.iter().fold(before, |p, v| p.max(v.abs()))
}

/// Канал пульта в звуковом потоке.
#[derive(Debug, Clone)]
pub struct Strip {
    s: StripSettings,
    /// Звука ещё не было (или не было с прошлой тишины): новые настройки ставятся сразу.
    fresh: bool,
    gain: Smooth,
    /// HPF, HPF, LPF, LPF: до динамики, работают и при обходе EQ.
    cuts: [Filter; 4],
    /// Полосы EQ: после динамики.
    bells: [Filter; 4],
    eq_on: Switch,
    gate: Gate,
    comp: Comp,
    /// Де-эссер: после полос EQ.
    deess: Deesser,
    meter_every: i64,
    meter_left: i64,
    pk_pre: f64,
    pk_post: f64,
    pk_din: f64,
    pk_dout: f64,
    gr_max: f64,
    gate_was_closed: bool,
    deess_max: f64,
    meter: StripMeter,
}

impl Strip {
    pub fn new(sr: f64) -> Strip {
        let meter_every = ((sr / 20.0).round() as i64).max(128);
        let s = StripParams::default().settings(sr);
        let mut strip = Strip {
            s,
            fresh: true,
            gain: Smooth::new(s.gain, sr),
            cuts: [Shape::Hp, Shape::Hp, Shape::Lp, Shape::Lp].map(|shape| Filter::new(shape, sr)),
            bells: [Shape::Bell; 4].map(|shape| Filter::new(shape, sr)),
            eq_on: Switch::new(s.eq_on, sr),
            gate: Gate::new(sr),
            comp: Comp::new(sr),
            deess: Deesser::new(sr),
            meter_every,
            meter_left: meter_every,
            pk_pre: 0.0,
            pk_post: 0.0,
            pk_din: 0.0,
            pk_dout: 0.0,
            gr_max: 0.0,
            gate_was_closed: false,
            deess_max: 0.0,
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
        for (f, t) in self.cuts.iter_mut().zip([s.hp[0], s.hp[1], s.lp[0], s.lp[1]]) {
            f.set(t, snap);
        }
        for (f, t) in self.bells.iter_mut().zip(s.eq) {
            f.set(t, snap);
        }
        self.gate.set(s, snap);
        self.comp.set(s, snap);
        self.deess.set(&s.deess, snap);
    }

    /// Звука нет: всё сразу на свои места, ходить плавно некому.
    fn snap(&mut self) {
        self.gain.jump(self.s.gain);
        self.eq_on.jump(self.s.eq_on);
        for f in self.cuts.iter_mut().chain(&mut self.bells) {
            f.snap();
        }
        let s = self.s;
        self.gate.set(&s, true);
        self.comp.snap(&s);
        self.deess.set(&s.deess, true);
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
        self.pk_pre = peak_of(x, self.pk_pre);
        run_filters(&mut self.cuts, x);
        self.pk_din = peak_of(x, self.pk_din);
        self.gate.run(&s, x);
        let gr = self.comp.run(&s, x);
        if s.comp_on && gr > self.gr_max {
            self.gr_max = gr;
        }
        self.pk_dout = peak_of(x, self.pk_dout);
        // полосы EQ; обход — подмесом, полосы при этом считают (и не остывают)
        if self.bells.iter().all(|f| !f.active) {
            // полос нет: обход ничего не меняет
            self.eq_on.jump(s.eq_on);
        } else if self.eq_on.steady() && self.eq_on.value() == 1.0 {
            run_filters(&mut self.bells, x);
        } else {
            let mut dry = [0.0f64; QUANTUM];
            let dry = &mut dry[..n];
            dry.copy_from_slice(x);
            run_filters(&mut self.bells, x);
            if self.eq_on.off() {
                x.copy_from_slice(dry);
            } else {
                for (v, &d) in x.iter_mut().zip(dry.iter()) {
                    let m = self.eq_on.next();
                    *v = d + m * (*v - d);
                }
            }
        }
        let deess = self.deess.run(x);
        if s.deess.on && deess > self.deess_max {
            self.deess_max = deess;
        }
        self.pk_post = peak_of(x, self.pk_post);
        let mut any = false;
        for (y, &v) in out.iter_mut().zip(x.iter()) {
            *y = v as f32;
            any |= *y != 0.0;
        }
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
            deess: self.deess_max,
        };
        self.pk_pre = 0.0;
        self.pk_post = 0.0;
        self.pk_din = 0.0;
        self.pk_dout = 0.0;
        self.gr_max = 0.0;
        self.gate_was_closed = false;
        self.deess_max = 0.0;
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
            assert!(a.cuts.iter().chain(&a.bells).all(|f| !f.active || f.steady()));
            cascade_steady(&mut a.cuts, ca);
            cascade_steady(&mut a.bells, ca);
            for f in b.cuts.iter_mut().chain(&mut b.bells) {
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

    #[test]
    fn closed_gate_at_full_depth_is_silence() {
        // ручка глубины в нуле приходит как −200 дБ
        let (_, mut strip) = with(StripUpdate {
            gate_on: Some(true),
            gate_thresh_db: Some(-30.0),
            gate_depth_db: Some(-200.0),
            gate_hold_ms: Some(0.0),
            gate_release_ms: Some(5.0),
            ..Default::default()
        });
        let out = run(&mut strip, &sine(1000.0, 0.01, 48_000));
        assert!(out[24_000..].iter().all(|&v| v == 0.0));
    }

    #[test]
    fn gate_holds_then_closes_by_its_release() {
        let (_, mut strip) = with(StripUpdate {
            gate_on: Some(true),
            gate_thresh_db: Some(-30.0),
            gate_depth_db: Some(-200.0),
            gate_attack_ms: Some(0.0),
            gate_hold_ms: Some(50.0),
            gate_release_ms: Some(100.0),
            ..Default::default()
        });
        run(&mut strip, &[0.5; 9600]);
        let out = run(&mut strip, &[0.01; 9600]);
        let gain = |ms: usize| out[ms * 48] as f64 / 0.01;
        assert!((gain(49) - 1.0).abs() < 1e-6, "удержание: {}", gain(49));
        // ручка Release показывает время до 90 % пути
        assert!((gain(150) - 0.1).abs() < 0.001, "спад: {}", gain(150));
    }

    #[test]
    fn gate_attack_smooths_both_ways() {
        let (_, mut strip) = with(StripUpdate {
            gate_on: Some(true),
            gate_thresh_db: Some(-30.0),
            gate_depth_db: Some(-200.0),
            gate_attack_ms: Some(20.0),
            gate_hold_ms: Some(0.0),
            gate_release_ms: Some(1.0),
            ..Default::default()
        });
        run(&mut strip, &[0.01; 19_200]);
        // открытие: за 20 мс — 90 % пути
        let open = run(&mut strip, &[0.5; 9600]);
        assert!((open[960] as f64 / 0.5 - 0.9).abs() < 0.001, "{}", open[960]);
        // закрытие не быстрее атаки, хотя спад короткий
        let shut = run(&mut strip, &[0.01; 9600]);
        let left = shut[960] as f64 / 0.01;
        assert!((0.1..0.12).contains(&left), "через 20 мс осталось {left}");
    }

    /// Меандр: модуль звука всё время один.
    fn square(amp: f64, n: usize) -> Vec<f32> {
        (0..n)
            .map(|i| if i / 240 % 2 == 0 { amp } else { -amp } as f32)
            .collect()
    }

    fn comp(attack: f64, release: f64) -> StripUpdate {
        StripUpdate {
            comp_on: Some(true),
            comp_thresh_db: Some(-20.0),
            comp_ratio: Some(4.0),
            comp_attack_ms: Some(attack),
            comp_release_ms: Some(release),
            ..Default::default()
        }
    }

    /// Сжатие уровня −4 дБFS при пороге −20 и 4:1: множитель 1/4 + 3/4 · порог/уровень.
    const SQUEEZE: f64 = 8.66;

    #[test]
    fn compressor_squeezes_by_its_curve_whatever_attack_and_release() {
        for (att, rel) in [(1.0, 50.0), (20.0, 200.0), (100.0, 100.0), (400.0, 10.0)] {
            let (_, mut strip) = with(comp(att, rel));
            let out = run(&mut strip, &square(10f64.powf(-4.0 / 20.0), 192_000));
            let gr = -4.0 - 20.0 * peak(&out[144_000..]).log10();
            assert!(
                (gr - SQUEEZE).abs() < 0.01,
                "атака {att}, восстановление {rel}: сжатие {gr}"
            );
        }
    }

    #[test]
    fn compressor_meter_shows_its_reduction() {
        let (_, mut strip) = with(comp(1.0, 50.0));
        run(&mut strip, &square(10f64.powf(-4.0 / 20.0), 48_000));
        assert!((strip.meter().gr - SQUEEZE).abs() < 0.01, "{}", strip.meter().gr);
        // вход и выход динамики — вокруг компрессора
        let m = strip.meter();
        assert!(
            (m.din + 4.0).abs() < 0.01 && (m.dout + 4.0 + SQUEEZE).abs() < 0.01,
            "{m:?}"
        );
    }

    #[test]
    fn dynamics_hear_the_cuts_but_not_the_bands() {
        let lift = |hz: f64| {
            Some(vec![Some(Band {
                hz,
                q: 1.0,
                gain_db: 12.0,
            })])
        };
        // тон на 6 дБ ниже порога; полоса поднимает его уже после компрессора
        let (_, mut strip) = with(StripUpdate {
            bands: lift(1000.0),
            ..comp(1.0, 50.0)
        });
        let amp = 10f64.powf(-26.0 / 20.0);
        let out = run(&mut strip, &sine(1000.0, amp, 48_000));
        assert_eq!(strip.meter().gr, 0.0);
        assert!((20.0 * peak(&out[24_000..]).log10() + 14.0).abs() < 0.05);
        // а громкий низ, который срезал HPF, компрессор не слышит
        let (_, mut strip) = with(StripUpdate {
            hpf_hz: Some(400.0),
            hpf_stages: Some(2),
            ..comp(1.0, 50.0)
        });
        run(&mut strip, &sine(50.0, 0.7, 48_000));
        assert_eq!(strip.meter().gr, 0.0);
    }

    #[test]
    fn deesser_works_after_the_bands_and_has_its_own_button() {
        // запись настоящего Ui24R: тон 6 кГц −30 дБFS, полоса поднимает его на 12 дБ, де-эссер
        // (∞:1, порог −45 на пульте) убирает из них 6,6
        let u = StripUpdate {
            bands: Some(vec![Some(Band {
                hz: 6000.0,
                q: 1.0,
                gain_db: 12.0,
            })]),
            deess_on: Some(true),
            deess_hz: Some(9500.0),
            deess_thresh_db: Some(-26.94),
            deess_ratio: Some(1e6),
            ..Default::default()
        };
        let amp = 10f64.powf(-30.0 / 20.0);
        let tone = sine(6000.0, amp, 24_000);
        let rms = |x: &[f32]| {
            10.0 * x[12_000..]
                .iter()
                .map(|&v| v as f64 * v as f64)
                .sum::<f64>()
                .log10()
        };
        let (mut p, mut strip) = with(u);
        let up = rms(&run(&mut strip, &tone)) - rms(&tone);
        assert!((up - 5.43).abs() < 0.2, "{up}");
        assert!((5.0..12.0).contains(&strip.meter().deess), "{:?}", strip.meter());
        assert_eq!(strip.meter().gr, 0.0, "компрессор тут ни при чём");
        // обход EQ: тон снова тише порога, и де-эссер его не трогает
        p.eq_bypass = true;
        let mut strip = Strip::new(SR);
        strip.configure(&p.settings(SR));
        assert_eq!(run(&mut strip, &tone), tone);
        assert_eq!(strip.meter().deess, 0.0);
        // а громкий тон приглушает и при обходе EQ
        let loud = sine(6000.0, 0.5, 24_000);
        let down = rms(&run(&mut strip, &loud)) - rms(&loud);
        assert!(down < -10.0, "{down}");
        // без звука его кнопка действует сразу
        p.deess_on = false;
        strip.process(None, &mut [0.0; 128]);
        strip.configure(&p.settings(SR));
        assert_eq!(run(&mut strip, &loud), loud);
    }

    #[test]
    fn eq_bypass_leaves_the_cuts_working() {
        let (_, mut strip) = with(StripUpdate {
            hpf_hz: Some(200.0),
            hpf_stages: Some(2),
            bands: Some(vec![Some(Band {
                hz: 1000.0,
                q: 1.0,
                gain_db: 12.0,
            })]),
            eq_bypass: Some(true),
            ..Default::default()
        });
        let low = run(&mut strip, &sine(40.0, 0.5, 48_000));
        assert!(peak(&low[24_000..]) < 0.005, "HPF работает и при обходе EQ");
        let mid = run(&mut strip, &sine(1000.0, 0.25, 48_000));
        assert!((peak(&mid[24_000..]) - 0.25).abs() < 0.002, "а полоса — нет");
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
        // де-эссер с самым низким порогом слышит и бас: кнопка и ручки на нём
        let deess = |on: bool, hz: f64, ratio: f64| StripUpdate {
            deess_on: Some(on),
            deess_hz: Some(hz),
            deess_thresh_db: Some(-72.0),
            deess_ratio: Some(ratio),
            ..Default::default()
        };
        let from = || deess(true, 2000.0, 1e6);
        for (what, first, then) in [
            ("включили", deess(false, 2000.0, 1e6), from()),
            ("выключили", from(), deess(false, 2000.0, 1e6)),
            ("частота", from(), deess(true, 4000.0, 1e6)),
            ("отношение", from(), deess(true, 2000.0, 1.5)),
        ] {
            let v = click(100.0, first, then);
            assert!(v < -80.0, "де-эссер, {what}: {v} дБ");
        }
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
        assert!(strip.cuts[0].active && strip.cuts[0].ic1 != 0.0);
        p.hpf_hz = 120.0;
        strip.configure(&p.settings(SR));
        assert!(strip.cuts[0].ic1 != 0.0, "смена частоты состояние не трогает");
        p.hpf_hz = 0.0;
        strip.configure(&p.settings(SR));
        run(&mut strip, &sine(50.0, 1.0, 480));
        assert!(strip.cuts[0].active, "уходит плавно, 20 мс");
        run(&mut strip, &sine(50.0, 1.0, 1280));
        assert!(!strip.cuts[0].active);
        assert_eq!((strip.cuts[0].ic1, strip.cuts[0].ic2), (0.0, 0.0));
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
