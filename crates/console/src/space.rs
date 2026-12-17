//! Реверб по алгоритму, а не свёрткой с шумом: ранние отражения, диффузор и сеть задержек с
//! обратной связью (FDN), хвост которой гаснет со своим временем на низах, серединах и верхах.
//!
//! ```text
//! вход → предзадержка ─┬→ ранние отражения: редкие отводы, свои у левого и правого ───────┐
//!                      └→ диффузор: 16 каналов, 4 ступени (задержки, знаки, матрица Адамара) │
//!                           → сеть из 16 линий с обратной связью через матрицу Адамара;     │
//!                             на каждой линии своё затухание с полками на низах и верхах   │
//!                           → 16 каналов в два: чётные — влево, нечётные — вправо ─────────┴→ HPF → LPF → выход
//! ```
//!
//! Ручки (время на серединах, на низах и на верхах, LPF, HPF, предзадержка) меняются на ходу, без
//! перестройки: хвост, который уже звучит, начинает гаснуть по-новому. Размер помещения (длины
//! линий, разброс отражений) выбирается при постройке по времени реверберации; когда время уходит
//! далеко от того, под которое реверб построен, приложение строит новый (см.
//! [`SpaceSpec::same_size`]), а прежний доигрывает хвост.
//!
//! Уровень подобран так, что зал 2,4 с и комната 0,7 с звучат так же громко, как прежние
//! реверб-свёртки той же длины: возвраты эффектов не становятся громче или тише. Энергия хвоста
//! растёт со временем реверберации, как у настоящего помещения.

use crate::QUANTUM;
use serde::{Deserialize, Serialize};
use std::f64::consts::PI;

/// Каналов диффузора и линий сети.
const N: usize = 16;
/// Ступеней диффузора.
const STEPS: usize = 4;
/// Отводов ранних отражений на сторону.
const ER_TAPS: usize = 12;
/// Наибольшая предзадержка, секунды.
pub const MAX_PREDELAY: f64 = 1.0;
/// Переход на новую предзадержку, кадров (при 48 кГц около 21 мс).
const PRE_FADE: usize = 1024;
/// Полка низов затухания, Гц: ниже неё время — «на низах».
const LOW_SHELF_HZ: f64 = 250.0;
/// Полка верхов затухания, Гц: выше неё время — «на верхах».
const HIGH_SHELF_HZ: f64 = 3500.0;
/// Глубина качания длин линий, секунды: убирает металлический звон длинного хвоста.
const MOD_DEPTH: f64 = 0.000_17;
/// Длины линий сети при размере 1, мс (между ними — геометрическая прогрессия).
const LINE_MS: (f64, f64) = (20.0, 110.0);
/// Энергия хвоста на секунду времени реверберации в одном канале (белый шум единичной мощности
/// на входе): зал и комната вместе с ранними отражениями звучат так же громко, как прежние
/// реверб-свёртки той же длины (зал 2,4 с и комната 0,7 с).
const LATE_ENERGY_PER_SECOND: [f64; 2] = [0.09, 0.064];
/// Постоянная сглаживания частот выходных фильтров, секунды.
const FILTER_TAU: f64 = 0.01;
/// Тише этого выход — тишина.
const FLOOR: f32 = 1e-7;

/// Числа реверба в единицах.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SpaceSpec {
    /// Время реверберации на серединах (спад на 60 дБ), секунды.
    pub decay: f64,
    /// Время реверберации на низах (ниже ~250 Гц), секунды.
    pub low_decay: f64,
    /// Время реверберации на верхах (выше ~3,5 кГц), секунды.
    pub high_decay: f64,
    /// LPF на выходе, Гц; выше 0,49 частоты дискретизации фильтр прозрачен.
    pub lowpass: f64,
    /// HPF на выходе, Гц.
    pub highpass: f64,
    /// Предзадержка, секунды, до [`MAX_PREDELAY`].
    pub predelay: f64,
}

impl SpaceSpec {
    /// Числа в пределах, которые реверб умеет.
    pub fn clamped(self) -> SpaceSpec {
        let t = |v: f64, lo: f64, hi: f64, def: f64| if v.is_finite() { v.clamp(lo, hi) } else { def };
        SpaceSpec {
            decay: t(self.decay, 0.05, 20.0, 2.0),
            low_decay: t(self.low_decay, 0.05, 40.0, 2.0),
            high_decay: t(self.high_decay, 0.05, 40.0, 2.0),
            lowpass: t(self.lowpass, 20.0, 96_000.0, 22_050.0),
            highpass: t(self.highpass, 0.0, 20_000.0, 20.0),
            predelay: t(self.predelay, 0.0, MAX_PREDELAY, 0.0),
        }
    }

    /// Проверка чисел, которые прислало приложение.
    pub fn check(&self) -> Result<(), String> {
        let ok = |v: f64, lo: f64, hi: f64| v.is_finite() && (lo..=hi).contains(&v);
        if !ok(self.decay, 0.05, 20.0) || !ok(self.low_decay, 0.05, 40.0) || !ok(self.high_decay, 0.05, 40.0)
        {
            return Err("реверб: decay 0,05…20 с, lowDecay и highDecay 0,05…40 с".into());
        }
        if !ok(self.lowpass, 20.0, 96_000.0) || !ok(self.highpass, 0.0, 20_000.0) {
            return Err("реверб: lowpass 20…96 000 Гц, highpass 0…20 000 Гц".into());
        }
        if !ok(self.predelay, 0.0, MAX_PREDELAY) {
            return Err(format!("реверб: predelay 0…{MAX_PREDELAY} с"));
        }
        Ok(())
    }

    /// Размер помещения под это время: длины линий и разброс отражений.
    pub fn size(&self) -> f64 {
        size_for(self.clamped().decay)
    }

    /// Реверб, построенный под `self`, годится и для `other` — менять ручки на ходу.
    pub fn same_size(&self, other: &SpaceSpec) -> bool {
        let r = other.size() / self.size();
        (0.75..=1.34).contains(&r)
    }
}

fn size_for(decay: f64) -> f64 {
    (decay / 2.4).sqrt().clamp(0.2, 1.2)
}

/// Зал или комната: у комнаты ранние отражения ближе и громче, диффузор короче.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpaceKind {
    Hall,
    Room,
}

/// Простой генератор псевдослучайных чисел: узоры отражений и задержек всегда одни и те же.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> f64 {
        // xorshift64*
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        let v = self.0.wrapping_mul(0x2545_F491_4F6C_DD1D);
        (v >> 11) as f64 / (1u64 << 53) as f64
    }

    fn sign(&mut self) -> f32 {
        if self.next() < 0.5 {
            -1.0
        } else {
            1.0
        }
    }
}

fn is_prime(n: usize) -> bool {
    if n < 2 {
        return false;
    }
    let mut d = 2;
    while d * d <= n {
        if n.is_multiple_of(d) {
            return false;
        }
        d += 1;
    }
    true
}

/// Полка первого порядка: `(b0, b1, a1)` для `y = b0·x + b1·x₁ − a1·y₁`. `low` — усиление `g` на
/// нуле и 1 на Найквисте, иначе наоборот; середина перехода (среднее геометрическое) — на `k =
/// tan(π f/fs)`.
fn shelf(k: f64, g: f64, low: bool) -> [f32; 3] {
    let s = g.sqrt();
    let (n0, n1, d0, d1) = if low {
        (1.0 + k * s, k * s - 1.0, 1.0 + k / s, k / s - 1.0)
    } else {
        (s + k, k - s, 1.0 / s + k, k - 1.0 / s)
    };
    [(n0 / d0) as f32, (n1 / d0) as f32, (d1 / d0) as f32]
}

/// Затухание на одной линии сети: усиление середин и две полки. Числа `[g, b0, b1, a1 нижней
/// полки, b0, b1, a1 верхней]`; новые ручки приходят целью, к ней числа идут плавно (иначе
/// скачок усиления на ровном звуке щёлкает).
#[derive(Clone, Copy, Default)]
struct Absorb {
    c: [f32; 7],
    target: [f32; 7],
    lo_x: f32,
    lo_y: f32,
    hi_x: f32,
    hi_y: f32,
}

impl Absorb {
    /// Такт линии `x` на месте; числа за такт проходят долю `step` пути к цели, линейно по кадрам.
    fn run(&mut self, x: &mut [f32], step: f32) {
        let n = x.len();
        let mut c = self.c;
        let mut d = [0.0f32; 7];
        let moving = c != self.target;
        if moving {
            for k in 0..7 {
                let end = if (self.target[k] - c[k]).abs() < 1e-7 {
                    self.target[k]
                } else {
                    c[k] + (self.target[k] - c[k]) * step
                };
                d[k] = (end - c[k]) / n as f32;
            }
        }
        let (mut lx, mut ly, mut hx, mut hy) = (self.lo_x, self.lo_y, self.hi_x, self.hi_y);
        for v in x.iter_mut() {
            if moving {
                for k in 0..7 {
                    c[k] += d[k];
                }
            }
            let a = c[1] * *v + c[2] * lx - c[3] * ly;
            lx = *v;
            ly = a;
            let b = c[4] * a + c[5] * hx - c[6] * hy;
            hx = a;
            hy = b;
            *v = c[0] * b;
        }
        if moving {
            // остаток пути меньше шага — сразу в цель, без вечного приближения
            for (c, &t) in c.iter_mut().zip(&self.target) {
                if (t - *c).abs() < 1e-7 {
                    *c = t;
                }
            }
        }
        self.c = c;
        (self.lo_x, self.lo_y, self.hi_x, self.hi_y) = (lx, ly, hx, hy);
    }

    fn clear(&mut self) {
        self.c = self.target;
        self.lo_x = 0.0;
        self.lo_y = 0.0;
        self.hi_x = 0.0;
        self.hi_y = 0.0;
    }
}

/// Выходной фильтр (SVF Simper, Баттерворт) с плавным ходом частоты.
#[derive(Clone, Copy)]
struct OutFilter {
    high: bool,
    g: f64,
    target: f64,
    a: f64,
    ic1: [f64; 2],
    ic2: [f64; 2],
}

impl OutFilter {
    fn new(high: bool, sr: f64, hz: f64) -> OutFilter {
        let g = Self::g_for(sr, hz);
        OutFilter {
            high,
            g,
            target: g,
            a: (-1.0 / (sr * FILTER_TAU)).exp(),
            ic1: [0.0; 2],
            ic2: [0.0; 2],
        }
    }

    fn g_for(sr: f64, hz: f64) -> f64 {
        (PI * hz.clamp(1.0, 0.49 * sr) / sr).tan()
    }

    fn set(&mut self, sr: f64, hz: f64) {
        self.target = Self::g_for(sr, hz);
    }

    fn clear(&mut self) {
        self.ic1 = [0.0; 2];
        self.ic2 = [0.0; 2];
        self.g = self.target;
    }

    fn run(&mut self, l: &mut [f32], r: &mut [f32]) {
        const K: f64 = std::f64::consts::SQRT_2;
        let steady = (self.g - self.target).abs() <= 1e-9 * self.target;
        if steady {
            self.g = self.target;
        }
        let mut g = self.g;
        for i in 0..l.len() {
            if !steady {
                g = self.target + (g - self.target) * self.a;
            }
            let a1 = 1.0 / (1.0 + g * (g + K));
            let a2 = g * a1;
            let a3 = g * a2;
            for (c, x) in [&mut l[i], &mut r[i]].into_iter().enumerate() {
                let v0 = *x as f64;
                let v3 = v0 - self.ic2[c];
                let v1 = a1 * self.ic1[c] + a2 * v3;
                let v2 = self.ic2[c] + a2 * self.ic1[c] + a3 * v3;
                self.ic1[c] = 2.0 * v1 - self.ic1[c];
                self.ic2[c] = 2.0 * v2 - self.ic2[c];
                *x = if self.high { v0 - K * v1 - v2 } else { v2 } as f32;
            }
        }
        self.g = g;
    }
}

/// Ступень диффузора: у каждого канала своя задержка и свой знак, потом матрица Адамара.
struct Step {
    /// Кольца каналов подряд, по `len` отсчётов.
    rings: Vec<f32>,
    len: usize,
    delay: [usize; N],
    flip: [f32; N],
}

/// Реверб.
pub struct Space {
    rate: f64,
    kind: SpaceKind,
    spec: SpaceSpec,
    /// Кольцо входа: из него читают предзадержка и ранние отражения.
    ring: Vec<f32>,
    /// Позиция записи следующего отсчёта во все кольца (кольца — степени двойки).
    w: usize,
    pre: usize,
    /// Новая предзадержка и сколько кадров перехода к ней прошло.
    pre_next: Option<(usize, usize)>,
    /// Последняя цель предзадержки (если пришла во время перехода).
    pre_target: usize,
    er: [[(usize, f32); ER_TAPS]; 2],
    /// Громкость ранних отражений сейчас и цель (при коротком времени отражения тише: иначе
    /// редкие отводы забивают короткий хвост).
    er_gain: f32,
    er_target: f32,
    steps: Vec<Step>,
    /// Сеть: линии подряд по `line_len` отсчётов.
    lines: Vec<f32>,
    line_len: usize,
    delay: [usize; N],
    absorb: [Absorb; N],
    /// Какую долю пути к новым числам затухания проходит один такт (≈ 10 мс на всё).
    coef_step: f32,
    /// Качание длин: фаза, шаг фазы за кадр, глубина в отсчётах.
    lfo_phase: [f64; N],
    lfo_step: [f64; N],
    lfo_depth: f64,
    out_sign: [f32; N],
    late_gain: f32,
    /// Сколько выхода диффузора идёт на выход мимо сети: начало хвоста без всплеска.
    direct: f32,
    lp: OutFilter,
    hp: OutFilter,
    /// Сколько кадров подряд на входе точный ноль.
    quiet: usize,
    /// Состояние обнулено, считать нечего, пока не придёт звук.
    asleep: bool,
}

impl Space {
    pub fn new(kind: SpaceKind, spec: SpaceSpec, rate: f64) -> Space {
        let spec = spec.clamped();
        let size = size_for(spec.decay);
        let mut rng = Rng(match kind {
            SpaceKind::Hall => 0x5EED_0001,
            SpaceKind::Room => 0x5EED_0002,
        });

        // ранние отражения: у комнаты ближе и громче
        let (er_from, er_to) = match kind {
            SpaceKind::Hall => (0.006, 0.075),
            SpaceKind::Room => (0.002, 0.035),
        };
        let mut er = [[(0usize, 0.0f32); ER_TAPS]; 2];
        let mut er_max = 0;
        for side in &mut er {
            let mut energy = 0.0f32;
            for (k, tap) in side.iter_mut().enumerate() {
                let u = (k as f64 + 0.15 + 0.7 * rng.next()) / ER_TAPS as f64;
                let t = (er_from + (er_to - er_from) * u.powf(1.6)) * size.max(0.35);
                let at = (t * rate).round().max(1.0) as usize;
                let g = rng.sign() * 0.85f32.powi(k as i32) * (0.8 + 0.4 * rng.next() as f32);
                energy += g * g;
                *tap = (at, g);
                er_max = er_max.max(at);
            }
            let norm = 1.0 / energy.sqrt();
            for tap in side.iter_mut() {
                tap.1 *= norm;
            }
        }
        let pre_max = (MAX_PREDELAY * rate).ceil() as usize;
        let ring = vec![0.0; (pre_max + er_max + QUANTUM + 4).next_power_of_two()];

        // диффузор: разброс задержек ступеней растёт вдвое от ступени к ступени
        let diffusion = match kind {
            SpaceKind::Hall => 0.05,
            SpaceKind::Room => 0.03,
        } * size;
        let mut steps = Vec::with_capacity(STEPS);
        for s in 0..STEPS {
            let range = diffusion * (1 << s) as f64 / ((1 << STEPS) - 1) as f64;
            let mut delay = [0usize; N];
            let mut flip = [1.0f32; N];
            for c in 0..N {
                delay[c] = ((c as f64 + rng.next()) / N as f64 * range * rate).round() as usize;
                flip[c] = rng.sign();
            }
            // каналы — в случайном порядке задержек, иначе первый канал всегда самый быстрый
            for c in (1..N).rev() {
                let j = (rng.next() * (c + 1) as f64) as usize;
                delay.swap(c, j.min(c));
            }
            let longest = delay.iter().copied().max().unwrap_or(0);
            let len = (longest + QUANTUM + 1).next_power_of_two();
            steps.push(Step {
                rings: vec![0.0; len * N],
                len,
                delay,
                flip,
            });
        }

        // сеть: длины — простые числа отсчётов по геометрической прогрессии; каждая линия длиннее
        // такта с качанием и точками интерполяции (такт читает из линий только записанное до него)
        let lfo_depth = MOD_DEPTH * rate;
        let shortest = QUANTUM + lfo_depth.ceil() as usize + 3;
        let mut delay = [0usize; N];
        let ratio = (LINE_MS.1 / LINE_MS.0).powf(1.0 / (N - 1) as f64);
        for c in 0..N {
            let ms = LINE_MS.0 * ratio.powi(c as i32) * size;
            let mut d = ((ms / 1000.0 * rate).round() as usize).max(shortest);
            while !is_prime(d) || delay[..c].contains(&d) {
                d += 1;
            }
            delay[c] = d;
        }
        // перемешать: соседние каналы диффузора не должны попадать в соседние по длине линии
        for c in (1..N).rev() {
            let j = (rng.next() * (c + 1) as f64) as usize;
            delay.swap(c, j.min(c));
        }
        let longest = delay.iter().copied().max().unwrap_or(0);
        let line_len = (longest + lfo_depth.ceil() as usize + 4).next_power_of_two();
        let mean = delay.iter().sum::<usize>() as f64 / N as f64 / rate;
        // энергия хвоста при единичном шуме: вход делится на 16 каналов без потерь, за проход по
        // линии средней длины теряется доля 13,8·d/T; в каждом выходе половина каналов
        let late = LATE_ENERGY_PER_SECOND[(kind == SpaceKind::Room) as usize];
        let late_gain = (2.0 * late * 13.8 * mean).sqrt() as f32;
        let mut lfo_phase = [0.0f64; N];
        let mut lfo_step = [0.0f64; N];
        for c in 0..N {
            lfo_phase[c] = 2.0 * PI * rng.next();
            let hz = 0.15 + 0.8 * (c as f64 + rng.next()) / N as f64;
            lfo_step[c] = 2.0 * PI * hz / rate;
        }
        let mut out_sign = [1.0f32; N];
        for s in out_sign.iter_mut() {
            *s = rng.sign();
        }

        let mut space = Space {
            rate,
            kind,
            spec,
            ring,
            w: 0,
            pre: (spec.predelay * rate).round() as usize,
            pre_next: None,
            pre_target: (spec.predelay * rate).round() as usize,
            er,
            er_gain: 0.0,
            er_target: 0.0,
            steps,
            lines: vec![0.0; line_len * N],
            line_len,
            delay,
            absorb: [Absorb::default(); N],
            coef_step: (1.0 - (-(QUANTUM as f64) / (rate * FILTER_TAU)).exp()) as f32,
            lfo_phase,
            lfo_step,
            lfo_depth,
            out_sign,
            late_gain,
            direct: match kind {
                SpaceKind::Hall => 0.5,
                SpaceKind::Room => 0.8,
            },
            lp: OutFilter::new(false, rate, spec.lowpass),
            hp: OutFilter::new(true, rate, spec.highpass),
            quiet: usize::MAX / 2,
            asleep: false,
        };
        space.set_decay();
        for a in &mut space.absorb {
            a.c = a.target;
        }
        space.er_gain = space.er_target;
        space
    }

    pub fn kind(&self) -> SpaceKind {
        self.kind
    }

    pub fn spec(&self) -> SpaceSpec {
        self.spec
    }

    /// Сколько кадров подряд выход может молчать, пока внутри ещё есть звук: предзадержка,
    /// диффузор и самая длинная линия.
    pub fn tail_hold(&self) -> usize {
        let pre = self
            .pre
            .max(self.pre_target)
            .max(self.pre_next.map_or(0, |n| n.0));
        let diff: usize = self
            .steps
            .iter()
            .map(|s| s.delay.iter().copied().max().unwrap_or(0))
            .sum();
        let er = self.er.iter().flatten().map(|t| t.0).max().unwrap_or(0);
        pre + diff.max(er) + self.delay.iter().copied().max().unwrap_or(0) + 2 * QUANTUM
    }

    /// Новые ручки на ходу: хвост, который звучит, гаснет по-новому.
    pub fn tweak(&mut self, spec: SpaceSpec) {
        let spec = spec.clamped();
        let old = self.spec;
        self.spec = spec;
        if spec.decay != old.decay || spec.low_decay != old.low_decay || spec.high_decay != old.high_decay {
            self.set_decay();
        }
        self.lp.set(self.rate, spec.lowpass);
        self.hp.set(self.rate, spec.highpass);
        let pre = (spec.predelay * self.rate).round() as usize;
        self.pre_target = pre;
        if self.asleep {
            // звука нет: встать на новую предзадержку сразу
            self.pre = pre;
            self.pre_next = None;
        } else if self.pre_next.is_none() && pre != self.pre {
            self.pre_next = Some((pre, 0));
        }
    }

    /// Усиления и полки линий под времена реверберации. В усиление линии входит и нормировка
    /// Адамара 1/4: сеть считает преобразование без неё.
    fn set_decay(&mut self) {
        let s = self.spec;
        let (er, full) = match self.kind {
            SpaceKind::Hall => (0.15, 1.0),
            SpaceKind::Room => (0.178, 0.5),
        };
        self.er_target = (er * (s.decay / full).sqrt().min(1.0)) as f32;
        let k_lo = (PI * LOW_SHELF_HZ / self.rate).tan();
        let k_hi = (PI * HIGH_SHELF_HZ.min(0.45 * self.rate) / self.rate).tan();
        for c in 0..N {
            let d = self.delay[c] as f64 / self.rate;
            // за проход по линии длины d при времени T звук теряет 60·d/T дБ
            let gain = |t: f64| 10f64.powf(-3.0 * d / t);
            let mid = gain(s.decay);
            let lo = shelf(k_lo, gain(s.low_decay) / mid, true);
            let hi = shelf(k_hi, gain(s.high_decay) / mid, false);
            self.absorb[c].target = [(0.25 * mid) as f32, lo[0], lo[1], lo[2], hi[0], hi[1], hi[2]];
        }
    }

    fn clear(&mut self) {
        self.ring.fill(0.0);
        for s in &mut self.steps {
            s.rings.fill(0.0);
        }
        self.lines.fill(0.0);
        for a in &mut self.absorb {
            a.clear();
        }
        self.lp.clear();
        self.hp.clear();
        self.er_gain = self.er_target;
        if let Some((p, _)) = self.pre_next.take() {
            self.pre = p;
        }
        self.pre = self.pre_target;
    }

    /// Один такт: моно-вход, стерео-выход. Считается блоками по каналам: линии сети длиннее
    /// такта, поэтому всё, что такт читает из линий, записано до него.
    pub fn process(&mut self, input: &[f32], out_l: &mut [f32], out_r: &mut [f32]) {
        let n = input.len();
        debug_assert!(n <= QUANTUM);
        if input.iter().all(|&v| v == 0.0) {
            self.quiet = self.quiet.saturating_add(n);
        } else {
            self.quiet = 0;
            self.asleep = false;
        }
        if self.asleep {
            out_l.fill(0.0);
            out_r.fill(0.0);
            return;
        }

        // вход — в кольцо; предзадержанный сигнал и ранние отражения — из кольца
        let rmask = self.ring.len() - 1;
        for (i, &x) in input.iter().enumerate() {
            self.ring[(self.w + i) & rmask] = x;
        }
        let mut pre = [0.0f32; QUANTUM];
        let mut er_l = [0.0f32; QUANTUM];
        let mut er_r = [0.0f32; QUANTUM];
        self.read_pre(n, &mut pre[..n], &mut er_l[..n], &mut er_r[..n]);

        // диффузор: каждый канал получает вход, дальше ступени (задержка и знак канала, Адамар);
        // нормировка Адамара 1/4 на ступень — в знаке канала
        let mut v = [[0.0f32; QUANTUM]; N];
        for ch in v.iter_mut() {
            for (y, &x) in ch[..n].iter_mut().zip(&pre[..n]) {
                *y = 0.25 * x;
            }
        }
        for step in &mut self.steps {
            let mask = step.len - 1;
            for (c, ch) in v.iter_mut().enumerate() {
                let ring = &mut step.rings[c * step.len..(c + 1) * step.len];
                for (i, &x) in ch[..n].iter().enumerate() {
                    ring[(self.w + i) & mask] = x;
                }
                let back = self.w.wrapping_sub(step.delay[c]);
                let k = 0.25 * step.flip[c];
                for (i, y) in ch[..n].iter_mut().enumerate() {
                    *y = ring[back.wrapping_add(i) & mask] * k;
                }
            }
            hadamard_block(&mut v, n);
        }

        // сеть: читаем линии (с качанием длины), затухание, Адамар, плюс вход, пишем обратно
        let lmask = self.line_len - 1;
        let mut y = [[0.0f32; QUANTUM]; N];
        for (c, yc) in y.iter_mut().enumerate() {
            let m0 = self.lfo_depth * self.lfo_phase[c].sin();
            self.lfo_phase[c] = (self.lfo_phase[c] + self.lfo_step[c] * n as f64) % (2.0 * PI);
            let dm = (self.lfo_depth * self.lfo_phase[c].sin() - m0) / n as f64;
            let line = &self.lines[c * self.line_len..(c + 1) * self.line_len];
            // задержка — целая часть линии плюс качание: дробь считается от малого числа
            let (m0, dm) = (m0 as f32, dm as f32);
            let back = (self.w).wrapping_sub(self.delay[c]);
            for (i, out) in yc[..n].iter_mut().enumerate() {
                let m = m0 + dm * i as f32;
                let whole = m.floor();
                let t = m - whole;
                // отсчёты возраста a−1, a, a+1, a+2: кубическая интерполяция Эрмита
                let at = back.wrapping_add(i).wrapping_sub(whole as isize as usize);
                let p = |k: usize| line[at.wrapping_sub(k).wrapping_add(1) & lmask];
                let (xm1, x0, x1, x2) = (p(0), p(1), p(2), p(3));
                let c1 = 0.5 * (x1 - xm1);
                let c2 = xm1 - 2.5 * x0 + 2.0 * x1 - 0.5 * x2;
                let c3 = 0.5 * (x2 - xm1) + 1.5 * (x0 - x1);
                *out = ((c3 * t + c2) * t + c1) * t + x0;
            }
            self.absorb[c].run(&mut yc[..n], self.coef_step);
        }
        hadamard_block(&mut y, n);
        out_l.fill(0.0);
        out_r.fill(0.0);
        for c in 0..N {
            let line = &mut self.lines[c * self.line_len..(c + 1) * self.line_len];
            let (yc, vc) = (&y[c][..n], &v[c][..n]);
            for i in 0..n {
                line[(self.w + i) & lmask] = yc[i] + vc[i];
            }
            let sign = self.out_sign[c] * self.late_gain;
            let dsign = sign * self.direct;
            let out = if c % 2 == 0 { &mut *out_l } else { &mut *out_r };
            for i in 0..n {
                out[i] += sign * yc[i] + dsign * vc[i];
            }
        }
        let er0 = self.er_gain;
        let der = (self.er_target - er0) / n as f32;
        for i in 0..n {
            let er = er0 + der * i as f32;
            out_l[i] += er * er_l[i];
            out_r[i] += er * er_r[i];
        }
        self.er_gain = self.er_target;
        self.w = self.w.wrapping_add(n);

        self.hp.run(out_l, out_r);
        self.lp.run(out_l, out_r);

        let loud = out_l.iter().chain(out_r.iter()).any(|v| v.abs() > FLOOR);
        if !loud && self.quiet > self.tail_hold() {
            // хвост кончился: обнулить всё и спать до нового звука
            self.clear();
            self.asleep = true;
        }
    }

    /// Предзадержанный сигнал и ранние отражения; во время перехода к новой предзадержке —
    /// смесь старой и новой по плавной ступеньке.
    fn read_pre(&mut self, n: usize, pre: &mut [f32], er_l: &mut [f32], er_r: &mut [f32]) {
        match self.pre_next {
            None => self.tap(self.pre, None, pre, er_l, er_r),
            Some((next, done)) => {
                let mut ramp = [0.0f32; QUANTUM];
                for (i, r) in ramp[..n].iter_mut().enumerate() {
                    let p = ((done + i) as f32 / PRE_FADE as f32).min(1.0);
                    *r = p * p * (3.0 - 2.0 * p);
                }
                let mut keep = [0.0f32; QUANTUM];
                for (k, r) in keep[..n].iter_mut().zip(&ramp[..n]) {
                    *k = 1.0 - r;
                }
                self.tap(self.pre, Some(&keep[..n]), pre, er_l, er_r);
                self.tap(next, Some(&ramp[..n]), pre, er_l, er_r);
                let done = done + n;
                if done >= PRE_FADE {
                    self.pre = next;
                    self.pre_next = (self.pre_target != next).then_some((self.pre_target, 0));
                } else {
                    self.pre_next = Some((next, done));
                }
            }
        }
    }

    /// Прибавить вход с задержкой `delay` и ранние отражения от него, с весом по кадрам.
    fn tap(&self, delay: usize, weight: Option<&[f32]>, pre: &mut [f32], l: &mut [f32], r: &mut [f32]) {
        let rmask = self.ring.len() - 1;
        let back = self.w.wrapping_sub(delay);
        let mut x = [0.0f32; QUANTUM];
        let x = &mut x[..pre.len()];
        for (i, v) in x.iter_mut().enumerate() {
            *v = self.ring[back.wrapping_add(i) & rmask];
        }
        if let Some(w) = weight {
            for (v, k) in x.iter_mut().zip(w) {
                *v *= k;
            }
        }
        for (p, v) in pre.iter_mut().zip(x.iter()) {
            *p += v;
        }
        for (side, out) in [(0, l), (1, r)] {
            for &(d, g) in &self.er[side] {
                let from = back.wrapping_sub(d);
                match weight {
                    None => {
                        for (i, o) in out.iter_mut().enumerate() {
                            *o += g * self.ring[from.wrapping_add(i) & rmask];
                        }
                    }
                    Some(w) => {
                        for (i, o) in out.iter_mut().enumerate() {
                            *o += g * w[i] * self.ring[from.wrapping_add(i) & rmask];
                        }
                    }
                }
            }
        }
    }
}

/// Адамар на 16 каналах блока, без нормировки (её несут усиления до него).
#[inline]
fn hadamard_block(v: &mut [[f32; QUANTUM]; N], n: usize) {
    let mut h = 1;
    while h < N {
        let mut i = 0;
        while i < N {
            for j in i..i + h {
                let (lo, hi) = v.split_at_mut(j + h);
                let (a, b) = (&mut lo[j][..n], &mut hi[0][..n]);
                for (x, y) in a.iter_mut().zip(b.iter_mut()) {
                    let (p, q) = (*x, *y);
                    *x = p + q;
                    *y = p - q;
                }
            }
            i += 2 * h;
        }
        h *= 2;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec(decay: f64) -> SpaceSpec {
        SpaceSpec {
            decay,
            low_decay: decay,
            high_decay: decay,
            lowpass: 22_050.0,
            highpass: 20.0,
            predelay: 0.0,
        }
    }

    #[test]
    fn hadamard_keeps_energy_up_to_its_scale() {
        // без нормировки: энергия ×16 (нормировку 1/4 несут усиления до преобразования)
        let mut v = [[0.0f32; QUANTUM]; N];
        for (c, ch) in v.iter_mut().enumerate() {
            for (i, x) in ch.iter_mut().enumerate() {
                *x = ((c * 7 + i) as f32 * 0.37).sin();
            }
        }
        let energy = |v: &[[f32; QUANTUM]; N], i: usize| v.iter().map(|ch| ch[i] * ch[i]).sum::<f32>();
        let before: Vec<f32> = (0..QUANTUM).map(|i| energy(&v, i)).collect();
        hadamard_block(&mut v, QUANTUM);
        for (i, b) in before.iter().enumerate() {
            assert!((energy(&v, i) - 16.0 * b).abs() < 1e-4 * b, "кадр {i}");
        }
    }

    #[test]
    fn shelves_hit_their_gains() {
        let k = (PI * 300.0 / 48_000.0).tan();
        let resp = |c: [f32; 3], z: f64| {
            // z = ±1: нуль и Найквист
            (c[0] as f64 + c[1] as f64 * z) / (1.0 + c[2] as f64 * z)
        };
        let lo = shelf(k, 0.5, true);
        assert!((resp(lo, 1.0) - 0.5).abs() < 1e-6 && (resp(lo, -1.0) - 1.0).abs() < 1e-6);
        let hi = shelf(k, 0.25, false);
        assert!((resp(hi, 1.0) - 1.0).abs() < 1e-6 && (resp(hi, -1.0) - 0.25).abs() < 1e-6);
    }

    #[test]
    fn lines_are_distinct_primes_and_long_enough() {
        for decay in [0.1, 0.3, 1.0, 2.4, 8.0] {
            let s = Space::new(SpaceKind::Hall, spec(decay), 48_000.0);
            for (c, &d) in s.delay.iter().enumerate() {
                assert!(is_prime(d));
                assert!(!s.delay[..c].contains(&d));
                // линия длиннее такта и качания: блок читает только то, что записано раньше
                assert!(d as f64 - s.lfo_depth - 2.0 > QUANTUM as f64, "{decay}: {d}");
            }
        }
    }

    #[test]
    fn same_size_allows_small_moves_only() {
        let a = spec(2.4);
        assert!(a.same_size(&spec(3.0)));
        assert!(a.same_size(&spec(1.6)));
        assert!(!a.same_size(&spec(0.5)));
        // размер дальше 1,2 не растёт: длинные залы строятся одним размером
        assert!(a.same_size(&spec(8.0)));
        assert!(spec(8.0).same_size(&spec(20.0)));
    }

    const SR: f64 = 48_000.0;

    /// Выход реверба на сигнал `x` (дополняется тишиной до `seconds`).
    fn render(kind: SpaceKind, spec: SpaceSpec, x: &[f32], seconds: f64) -> (Vec<f32>, Vec<f32>) {
        let mut s = Space::new(kind, spec, SR);
        let frames = (seconds * SR) as usize;
        let (mut l, mut r) = (Vec::with_capacity(frames), Vec::with_capacity(frames));
        let (mut a, mut b) = ([0.0f32; QUANTUM], [0.0f32; QUANTUM]);
        let mut block = [0.0f32; QUANTUM];
        while l.len() < frames {
            let at = l.len();
            for (i, v) in block.iter_mut().enumerate() {
                *v = x.get(at + i).copied().unwrap_or(0.0);
            }
            s.process(&block, &mut a, &mut b);
            l.extend_from_slice(&a);
            r.extend_from_slice(&b);
        }
        (l, r)
    }

    fn impulse(kind: SpaceKind, spec: SpaceSpec, seconds: f64) -> (Vec<f32>, Vec<f32>) {
        render(kind, spec, &[1.0], seconds)
    }

    /// Полоса в октаву вокруг `hz`: полосовой биквад (RBJ, Q 1,41).
    fn band(y: &[f32], hz: f64) -> Vec<f32> {
        let w = 2.0 * PI * hz / SR;
        let alpha = w.sin() / (2.0 * 1.41);
        let (b0, a0, a1, a2) = (alpha, 1.0 + alpha, -2.0 * w.cos(), 1.0 - alpha);
        let (mut x1, mut x2, mut y1, mut y2) = (0.0f64, 0.0f64, 0.0f64, 0.0f64);
        y.iter()
            .map(|&x| {
                let x = x as f64;
                let o = (b0 * x - b0 * x2 - a1 * y1 - a2 * y2) / a0;
                (x2, x1, y2, y1) = (x1, x, y1, o);
                o as f32
            })
            .collect()
    }

    /// Время спада на 60 дБ по кривой Шрёдера: прямая по участку −5…−25 дБ, секунды.
    fn t20(y: &[f32]) -> f64 {
        let mut edc = vec![0.0f64; y.len() + 1];
        for i in (0..y.len()).rev() {
            edc[i] = edc[i + 1] + (y[i] as f64).powi(2);
        }
        let at = |db: f64| {
            let level = edc[0] * 10f64.powf(db / 10.0);
            (0..y.len()).find(|&i| edc[i] <= level).expect("спад есть") as f64 / SR
        };
        3.0 * (at(-25.0) - at(-5.0))
    }

    fn power(y: &[f32]) -> f64 {
        y.iter().map(|&v| (v as f64).powi(2)).sum::<f64>() / y.len() as f64
    }

    /// Равномерный шум мощности 1/3 с постоянным зерном.
    fn noise(frames: usize) -> Vec<f32> {
        let mut rng = Rng(77);
        (0..frames).map(|_| (rng.next() * 2.0 - 1.0) as f32).collect()
    }

    #[test]
    fn decay_follows_the_knob() {
        for (kind, decay) in [
            (SpaceKind::Hall, 0.8),
            (SpaceKind::Hall, 2.0),
            (SpaceKind::Room, 0.5),
        ] {
            let (l, r) = impulse(kind, spec(decay), decay + 0.4);
            for y in [l, r] {
                let t = t20(&band(&y, 1000.0));
                assert!(
                    (t / decay - 1.0).abs() < 0.06,
                    "{kind:?} {decay} с: на 1 кГц {t:.3} с"
                );
            }
        }
    }

    #[test]
    fn bass_and_treble_ring_their_own_time() {
        // полки первого порядка: на 125 Гц и 8 кГц время доходит до ручки не целиком
        let s = SpaceSpec {
            low_decay: 2.4,
            high_decay: 0.6,
            ..spec(1.2)
        };
        let (l, _) = impulse(SpaceKind::Hall, s, 2.8);
        let (lo, mid, hi) = (
            t20(&band(&l, 125.0)),
            t20(&band(&l, 1000.0)),
            t20(&band(&l, 8000.0)),
        );
        assert!((1.75..=2.5).contains(&lo), "125 Гц: {lo:.3} с при ручке 2,4");
        assert!((mid / 1.2 - 1.0).abs() < 0.08, "1 кГц: {mid:.3} с при ручке 1,2");
        assert!((0.5..=0.7).contains(&hi), "8 кГц: {hi:.3} с при ручке 0,6");
    }

    #[test]
    fn as_loud_as_the_old_hall_and_room() {
        use crate::fx::{EffectSpec, FxProcessor};
        let x = noise(3 * SR as usize);
        // громкость в октаве 1 кГц, где у прежних почти нет потерь на верхах
        let steady = |l: &[f32], r: &[f32]| {
            let from = 2 * SR as usize;
            let (l, r) = (band(l, 1000.0), band(r, 1000.0));
            10.0 * ((power(&l[from..]) + power(&r[from..])) / 2.0).log10()
        };
        for (kind, decay, old) in [
            (SpaceKind::Hall, 2.4, EffectSpec::DEFAULT),
            (
                SpaceKind::Room,
                0.7,
                EffectSpec::Reverb {
                    seconds: 0.7,
                    damp: 0.9,
                    predelay: 0.012,
                    dense: false,
                },
            ),
        ] {
            let (l, r) = render(kind, spec(decay), &x, 3.0);
            let mut fx = FxProcessor::new(old, SR);
            let (mut ol, mut or) = (vec![0.0f32; x.len()], vec![0.0f32; x.len()]);
            for ((xb, lb), rb) in x
                .chunks(QUANTUM)
                .zip(ol.chunks_mut(QUANTUM))
                .zip(or.chunks_mut(QUANTUM))
            {
                fx.process(xb, lb, rb);
            }
            let (new, was) = (steady(&l, &r), steady(&ol, &or));
            assert!(
                (new - was).abs() < 1.0,
                "{kind:?}: {new:.2} дБ против прежних {was:.2}"
            );
        }
    }

    #[test]
    fn left_and_right_tails_differ() {
        let (l, r) = impulse(SpaceKind::Hall, spec(1.5), 1.1);
        let (a, b) = (&l[2400..], &r[2400..]);
        let dot: f64 = a.iter().zip(b).map(|(&x, &y)| x as f64 * y as f64).sum();
        let corr = dot / (power(a) * power(b)).sqrt() / a.len() as f64;
        assert!(corr.abs() < 0.1, "корреляция левого и правого {corr:.3}");
    }

    #[test]
    fn predelay_holds_the_start() {
        let s = SpaceSpec {
            predelay: 0.05,
            ..spec(1.0)
        };
        let (l, r) = impulse(SpaceKind::Hall, s, 0.2);
        let start = (0.05 * SR) as usize;
        assert!(
            l[..start].iter().chain(&r[..start]).all(|&v| v == 0.0),
            "до предзадержки тишина"
        );
        assert!(
            power(&l[start..start + 480]) > 1e-9,
            "через 10 мс после предзадержки звук есть"
        );
    }

    #[test]
    fn knobs_turn_without_clicks() {
        // ровный тон 220 Гц; на секунде 1 крутим время, верха, LPF и предзадержку. Щелчок — это
        // скачок второй разности выхода (у чистого тона она мала: (2π·220/48000)² от размаха)
        let mut s = Space::new(SpaceKind::Hall, spec(1.5), SR);
        let tone: Vec<f32> = (0..(1.4 * SR) as usize)
            .map(|i| 0.5 * (2.0 * PI * 220.0 * i as f64 / SR).sin() as f32)
            .collect();
        let (mut l, mut r) = (Vec::new(), Vec::new());
        let (mut a, mut b) = ([0.0f32; QUANTUM], [0.0f32; QUANTUM]);
        for (q, x) in tone.chunks(QUANTUM).enumerate() {
            if q * QUANTUM == 375 * QUANTUM {
                s.tweak(SpaceSpec {
                    decay: 2.2,
                    low_decay: 2.2,
                    high_decay: 0.8,
                    lowpass: 6000.0,
                    highpass: 120.0,
                    predelay: 0.04,
                });
            }
            let n = x.len();
            s.process(x, &mut a[..n], &mut b[..n]);
            l.extend_from_slice(&a[..n]);
            r.extend_from_slice(&b[..n]);
        }
        // вторая разность к размаху в окнах по 50 мс: у тона 220 Гц около (2π·220/48000)² ≈ 8e-4;
        // щелчок дал бы скачок отношения
        let jerk = |y: &[f32], from: usize| {
            let w = &y[from - 2..from + 2400];
            let d2 = w
                .windows(3)
                .map(|t| (t[2] - 2.0 * t[1] + t[0]).abs())
                .fold(0.0f32, f32::max);
            d2 / w.iter().fold(0.0f32, |m, v| m.max(v.abs()))
        };
        let turn = 375 * QUANTUM;
        for y in [&l, &r] {
            let before = (1..=10).map(|k| jerk(y, turn - k * 2400)).fold(0.0f32, f32::max);
            for k in 0..6 {
                let after = jerk(y, turn + k * 2400);
                assert!(
                    after < 1.5 * before,
                    "окно {k} после поворота: {after:e}, до {before:e}"
                );
            }
        }
    }

    #[test]
    fn extreme_knobs_stay_stable() {
        // самые долгие и самые разные времена: хвост гаснет, чисел не теряем
        for (decay, low, high) in [
            (20.0, 40.0, 40.0),
            (0.05, 40.0, 40.0),
            (20.0, 0.05, 0.05),
            (0.05, 0.05, 0.05),
        ] {
            let s = SpaceSpec {
                low_decay: low,
                high_decay: high,
                ..spec(decay)
            };
            let x = noise(SR as usize / 2);
            let (l, _) = render(SpaceKind::Hall, s, &x, 3.0);
            assert!(
                l.iter().all(|v| v.is_finite() && v.abs() < 8.0),
                "{decay} {low} {high}"
            );
            let early = power(&l[SR as usize..(1.5 * SR) as usize]);
            let late = power(&l[(2.5 * SR) as usize..]);
            assert!(late <= early, "{decay} {low} {high}: хвост не растёт");
        }
    }

    #[test]
    fn falls_asleep_after_the_tail_and_wakes_up() {
        let mut s = Space::new(SpaceKind::Room, spec(0.3), 48_000.0);
        let mut x = [0.0f32; QUANTUM];
        x[0] = 1.0;
        let (mut l, mut r) = ([0.0f32; QUANTUM], [0.0f32; QUANTUM]);
        s.process(&x, &mut l, &mut r);
        let silence = [0.0f32; QUANTUM];
        let mut blocks = 0;
        while !s.asleep {
            s.process(&silence, &mut l, &mut r);
            blocks += 1;
            assert!(blocks < 48_000 * 3 / QUANTUM, "хвост 0,3 с не кончился за 3 с");
        }
        // уснул на такте тише −140 дБ; дальше — точный ноль
        assert!(l.iter().chain(r.iter()).all(|&v| v.abs() <= FLOOR));
        s.process(&silence, &mut l, &mut r);
        assert!(l.iter().chain(r.iter()).all(|&v| v == 0.0));
        s.process(&x, &mut l, &mut r);
        assert!(!s.asleep);
    }
}
