//! Реверб: сеть из 16 линий задержки с обратной связью (FDN), зал и комната.
//!
//! ```text
//! вход → предзадержка → путь до первых отражений → диффузор: 16 каналов, 2 ступени
//!      → 16 линий, замкнутых через матрицу Адамара; проход по линии стоит громкости и верхов
//!      → отводы внутри линий, свои у левого и правого → BASS → HPF → LPF → выход
//! ```
//!
//! Сеть без потерь хранит энергию: всё, что вошло, остаётся в линиях и ходит по кругу. Отводы
//! разбросаны по памяти линий ровно, поэтому без потерь выход звучал бы одинаково громко с первых
//! миллисекунд и навсегда. Весь спад — это плата за путь: каждая секунда стоит `60/decay` дБ на
//! всех частотах, а верхам — ещё столько, чтобы 8 кГц гасли за `highDecay`.
//!
//! Сеть своя, а слышно её, как процессор настоящего Ui24R (замер 22.12.2026): та же громкость
//! против прямого звука при любом времени, тот же спад на всех частотах, то же начало. У
//! настоящего так же нет качания (ровный тон остаётся ровным), вход моно, а стороны звучат
//! по-разному.
//!
//! Ручки меняются на ходу, без перестройки: хвост, который уже звучит, начинает гаснуть по-новому.

use crate::tone::Tone;
use crate::{Stereo, QUANTUM};
use serde::{Deserialize, Serialize};
use std::f64::consts::{LN_10, PI};

/// Каналов диффузора и линий сети.
const N: usize = 16;
/// Ступеней диффузора.
const STEPS: usize = 2;
/// Звеньев НЧ, через которые звук проходит в конце линии: на них гаснут верха.
const STAGES: usize = 4;
/// Отводов на сторону.
const TAPS: usize = 40;
/// Путь по линии, за который у отводов прибавляется ещё одно звено НЧ, секунды.
const WALL: f64 = 0.02;
/// Звеньев НЧ у отводов: столько [`WALL`] в самой длинной линии.
const WALLS: usize = 7;
/// Частота, на которой считается время верхов, Гц.
const HIGH_HZ: f64 = 8000.0;
/// Наибольшая предзадержка, секунды.
pub const MAX_PREDELAY: f64 = 1.0;
/// Переход на новую предзадержку, кадров (при 48 кГц около 21 мс).
const PRE_FADE: usize = 1024;
/// Середина BASS, Гц, и его добротность.
const BASS: (f64, f64) = (150.0, 0.33);
/// Добротность LPF и HPF: срез пологий, начинается за две октавы.
const CUT_Q: f64 = 0.2;
/// Постоянная сглаживания времени, секунды.
const TAU: f64 = 0.02;
/// Тише этого выход — тишина.
const FLOOR: f32 = 1e-7;

/// Числа реверба в единицах.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SpaceSpec {
    /// Время реверберации (спад на 60 дБ) на низах и серединах, секунды.
    pub decay: f64,
    /// Время реверберации на 8 кГц, секунды. Дольше `decay` верха не живут.
    pub high_decay: f64,
    /// LPF на выходе, Гц; от 22 050 выключен.
    pub lowpass: f64,
    /// HPF на выходе, Гц; до 20 выключен.
    pub highpass: f64,
    /// Предзадержка, секунды, до [`MAX_PREDELAY`].
    pub predelay: f64,
    /// Подъём низов (полоса на 150 Гц), дБ.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bass: Option<f64>,
    /// Прежнее приложение вместо `bass` шлёт время на низах, секунды: вдвое дольше — это на 3 дБ
    /// громче.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub low_decay: Option<f64>,
}

impl SpaceSpec {
    /// Проверка чисел, которые прислало приложение.
    pub fn check(&self) -> Result<(), String> {
        let ok = |v: f64, lo: f64, hi: f64| v.is_finite() && (lo..=hi).contains(&v);
        if !ok(self.decay, 0.05, 20.0)
            || !ok(self.high_decay, 0.05, 40.0)
            || self.low_decay.is_some_and(|v| !ok(v, 0.05, 40.0))
        {
            return Err("реверб: decay 0,05…20 с, lowDecay и highDecay 0,05…40 с".into());
        }
        if !ok(self.lowpass, 20.0, 96_000.0) || !ok(self.highpass, 0.0, 20_000.0) {
            return Err("реверб: lowpass 20…96 000 Гц, highpass 0…20 000 Гц".into());
        }
        if !ok(self.predelay, 0.0, MAX_PREDELAY) {
            return Err(format!("реверб: predelay 0…{MAX_PREDELAY} с"));
        }
        if self.bass.is_some_and(|v| !ok(v, -24.0, 24.0)) {
            return Err("реверб: bass −24…24 дБ".into());
        }
        Ok(())
    }

    fn bass_db(&self) -> f64 {
        match (self.bass, self.low_decay) {
            (Some(db), _) => db,
            (None, Some(low)) => (10.0 * (low / self.decay).log10()).clamp(-24.0, 24.0),
            (None, None) => 0.0,
        }
    }

    /// Во что обходится секунда пути, дБ: всем частотам и сверх того 8 кГц.
    fn loss(&self) -> [f64; 2] {
        let all = 60.0 / self.decay;
        [all, (60.0 / self.high_decay - all).max(0.0)]
    }
}

/// Зал или комната.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpaceKind {
    Hall,
    Room,
}

/// Чем зал отличается от комнаты.
struct Shape {
    /// Зерно узоров: длин линий, задержек диффузора, мест отводов и знаков.
    seed: u64,
    /// Самая короткая и самая длинная линия, секунды.
    lines: (f64, f64),
    /// Размах задержек диффузора, секунды.
    spread: f64,
    /// Первый отвод не ближе, секунды.
    first: f64,
    /// Громкость реверба против прямого звука, дБ, пока время долгое.
    level: f64,
    /// Путь до первых отражений, секунды: за него платят громкость и верха.
    before: [f64; 2],
    /// Сколько соседней стороны слышно в каждой: у комнаты стороны похожи.
    blend: f32,
}

impl Shape {
    const fn of(kind: SpaceKind) -> Shape {
        match kind {
            SpaceKind::Hall => Shape {
                seed: 670,
                lines: (0.035, 0.125),
                spread: 0.008,
                first: 0.0,
                level: 0.7,
                before: [0.0068, 0.026],
                blend: 0.0,
            },
            SpaceKind::Room => Shape {
                seed: 1313,
                lines: (0.02, 0.075),
                spread: 0.007,
                first: 0.0014,
                level: 1.0,
                before: [0.013, 0.02],
                blend: 0.1,
            },
        }
    }
}

/// Простой генератор псевдослучайных чисел (xorshift64*): узоры всегда одни и те же.
struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Rng {
        let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
        // первые числа у близких зёрен похожи
        for _ in 0..8 {
            rng.next();
        }
        rng
    }

    /// Число от 0 до 1.
    fn next(&mut self) -> f64 {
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

    fn shuffle<T>(&mut self, items: &mut [T]) {
        for i in (1..items.len()).rev() {
            let j = (self.next() * (i + 1) as f64) as usize;
            items.swap(i, j.min(i));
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

fn db_to_gain(db: f64) -> f32 {
    10f64.powf(db / 20.0) as f32
}

/// Полюс звена НЧ `y = x + p·(y₁ − x)`, которое на 8 кГц убирает `db` децибел.
fn pole(db: f64, rate: f64) -> f32 {
    // |H|² = 1 / (1 + 2q·(1 − cos ω)), где q = p / (1 − p)²
    let turn = 1.0 - (2.0 * PI * HIGH_HZ.min(0.45 * rate) / rate).cos();
    let q = (10f64.powf(db / 10.0) - 1.0) / (2.0 * turn);
    if q < 1e-9 {
        0.0
    } else {
        ((2.0 * q + 1.0 - (4.0 * q + 1.0).sqrt()) / (2.0 * q)) as f32
    }
}

/// Кольцо задержки: пишется и читается тактами. Начало повторено за концом, поэтому такт с любого
/// места лежит одним куском.
struct Ring {
    buf: Vec<f32>,
    len: usize,
}

impl Ring {
    /// Кольцо, из которого можно прочитать такт с задержкой до `longest` кадров.
    fn new(longest: usize) -> Ring {
        let len = (longest + QUANTUM).next_power_of_two();
        Ring {
            buf: vec![0.0; len + QUANTUM],
            len,
        }
    }

    /// Такт `x` на место `w` (кратно такту).
    #[inline]
    fn write(&mut self, w: usize, x: &[f32; QUANTUM]) {
        let at = w & (self.len - 1);
        self.buf[at..at + QUANTUM].copy_from_slice(x);
        if at == 0 {
            self.buf[self.len..].copy_from_slice(x);
        }
    }

    /// Такт, который начался на `delay` кадров раньше места `w`.
    #[inline]
    fn read(&self, w: usize, delay: usize) -> &[f32; QUANTUM] {
        let at = w.wrapping_sub(delay) & (self.len - 1);
        self.buf[at..at + QUANTUM].try_into().expect("такт")
    }
}

/// Прибавить `x` с усилением, которое за такт проходит от `from` до `to`.
#[inline]
fn add(out: &mut [f32; QUANTUM], x: &[f32; QUANTUM], from: f32, to: f32) {
    if from == to {
        for (y, x) in out.iter_mut().zip(x) {
            *y += to * x;
        }
    } else {
        let step = (to - from) / QUANTUM as f32;
        for (i, (y, x)) in out.iter_mut().zip(x).enumerate() {
            *y += (from + step * i as f32) * x;
        }
    }
}

/// Такт через звено НЧ, полюс которого за такт проходит от `from` до `to`.
#[inline]
fn dull(x: &mut [f32; QUANTUM], last: &mut f32, from: f32, to: f32) {
    if from == 0.0 && to == 0.0 {
        *last = x[QUANTUM - 1];
        return;
    }
    let step = (to - from) / QUANTUM as f32;
    let (mut p, mut y) = (from, *last);
    for v in x.iter_mut() {
        y = *v + p * (y - *v);
        *v = y;
        p += step;
    }
    *last = y;
}

/// Ступень диффузора: у каждого канала своя задержка и свой знак, потом матрица Адамара.
struct Step {
    rings: [Ring; N],
    delay: [usize; N],
    /// Знак вместе с нормировкой Адамара 1/4.
    flip: [f32; N],
}

/// Отвод: место в линии, с которого звук идёт на выход.
#[derive(Clone, Copy, Default)]
struct Tap {
    line: usize,
    /// Сколько кадров звук уже прошёл по линии.
    age: usize,
    sign: f32,
    /// Сколько звеньев НЧ у него на пути.
    walls: usize,
}

/// Плата за путь: числа сети под время реверберации.
#[derive(Clone, Copy, PartialEq)]
struct Toll {
    /// Громкость на входе и полюс верхов: путь до первых отражений.
    level: f32,
    dull: f32,
    /// Проход по линии: усиление вместе с нормировкой Адамара 1/4 и полюс каждого звена.
    pass: [f32; N],
    pole: [f32; N],
    /// Усиление отводов: звук платит и за путь внутри линии.
    taps: [[f32; TAPS]; 2],
    /// Полюс звена у отводов.
    wall: f32,
}

/// Реверб.
pub struct Space {
    rate: f64,
    kind: SpaceKind,
    shape: Shape,
    spec: SpaceSpec,
    /// Место записи следующего такта во все кольца.
    w: usize,
    input: Ring,
    pre: usize,
    /// Новая предзадержка и сколько кадров перехода к ней прошло.
    pre_next: Option<(usize, usize)>,
    /// Последняя цель предзадержки (если пришла во время перехода).
    pre_target: usize,
    steps: [Step; STEPS],
    lines: [Ring; N],
    delay: [usize; N],
    /// Отводы сторон, от самых далёких к ближним.
    taps: [[Tap; TAPS]; 2],
    /// Потери на секунду пути сейчас и цель (см. [`SpaceSpec::loss`]).
    loss: [f64; 2],
    loss_target: [f64; 2],
    toll: Toll,
    /// Какая доля пути к новым потерям остаётся после такта.
    a: f64,
    /// Состояние звеньев НЧ: на входе, в конце линий и у отводов.
    before: f32,
    stages: [[f32; N]; STAGES],
    walls: [[f32; WALLS]; 2],
    bass: Tone,
    hp: Tone,
    lp: Tone,
    /// Сколько кадров подряд на входе точный ноль.
    quiet: usize,
    /// Состояние обнулено, считать нечего, пока не придёт звук.
    asleep: bool,
}

impl Space {
    pub fn new(kind: SpaceKind, spec: SpaceSpec, rate: f64) -> Space {
        Space::build(kind, Shape::of(kind), spec, rate)
    }

    fn build(kind: SpaceKind, shape: Shape, spec: SpaceSpec, rate: f64) -> Space {
        let mut rng = Rng::new(shape.seed);

        // линии: разные простые числа отсчётов, поровну коротких и длинных
        let mut delay = [0usize; N];
        for c in 0..N {
            let u = (c as f64 + 0.2 + 0.6 * rng.next()) / N as f64;
            let (from, to) = shape.lines;
            let even = from + (to - from) * u;
            let geometric = from * (to / from).powf(u);
            let mut d = (0.5 * (even + geometric) * rate) as usize;
            // такт читает из линий только то, что записано до него
            d = d.max(QUANTUM);
            while !is_prime(d) || delay[..c].contains(&d) {
                d += 1;
            }
            delay[c] = d;
        }
        // соседние каналы диффузора не должны попадать в соседние по длине линии
        rng.shuffle(&mut delay);

        // диффузор: вторая ступень вдвое шире первой
        let steps = std::array::from_fn(|s| {
            let range = shape.spread * (1 << s) as f64 / ((1 << STEPS) - 1) as f64 * rate;
            let mut delay = [0usize; N];
            let mut flip = [0.25f32; N];
            for c in 0..N {
                delay[c] = ((c as f64 + rng.next()) / N as f64 * range) as usize;
                flip[c] *= rng.sign();
            }
            // иначе первый канал всегда самый быстрый
            rng.shuffle(&mut delay);
            Step {
                rings: std::array::from_fn(|c| Ring::new(delay[c])),
                delay,
                flip,
            }
        });

        // отводы: ровно по всей памяти линий, по одному на каждую сороковую часть
        let memory: usize = delay.iter().sum();
        let first = (shape.first * rate).ceil() as usize;
        let taps = std::array::from_fn(|_| {
            let mut order: [usize; N] = std::array::from_fn(|c| c);
            rng.shuffle(&mut order);
            let mut taps: [Tap; TAPS] = std::array::from_fn(|k| {
                let mut age = ((k as f64 + rng.next()) / TAPS as f64 * memory as f64) as usize;
                let mut line = order[0];
                for &c in &order {
                    line = c;
                    if age < delay[c] {
                        break;
                    }
                    age -= delay[c];
                }
                let age = age.max(first).min(delay[line] - 1);
                Tap {
                    line,
                    age,
                    sign: rng.sign(),
                    walls: ((age as f64 / rate / WALL) as usize).min(WALLS - 1),
                }
            });
            taps.sort_by_key(|t| std::cmp::Reverse(t.walls));
            taps
        });

        let pre = (spec.predelay * rate).round() as usize;
        let mut space = Space {
            rate,
            kind,
            shape,
            spec,
            w: 0,
            input: Ring::new((MAX_PREDELAY * rate).ceil() as usize),
            pre,
            pre_next: None,
            pre_target: pre,
            steps,
            lines: std::array::from_fn(|c| Ring::new(delay[c])),
            delay,
            taps,
            loss: spec.loss(),
            loss_target: spec.loss(),
            toll: Toll {
                level: 0.0,
                dull: 0.0,
                pass: [0.0; N],
                pole: [0.0; N],
                taps: [[0.0; TAPS]; 2],
                wall: 0.0,
            },
            a: (-(QUANTUM as f64) / (rate * TAU)).exp(),
            before: 0.0,
            stages: [[0.0; N]; STAGES],
            walls: [[0.0; WALLS]; 2],
            bass: Tone::bell(BASS.1, rate, BASS.0, spec.bass_db()),
            hp: Tone::high(CUT_Q, rate, spec.highpass),
            lp: Tone::low(CUT_Q, rate, spec.lowpass),
            quiet: usize::MAX / 2,
            asleep: true,
        };
        space.toll = space.charge();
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
        let longest = |d: &[usize; N]| d.iter().copied().max().unwrap_or(0);
        let spread: usize = self.steps.iter().map(|s| longest(&s.delay)).sum();
        pre + spread + longest(&self.delay) + 2 * QUANTUM
    }

    /// Новые ручки на ходу: хвост, который звучит, гаснет по-новому.
    pub fn tweak(&mut self, spec: SpaceSpec) {
        self.spec = spec;
        self.loss_target = spec.loss();
        self.bass.set(spec.bass_db());
        self.hp.set(spec.highpass);
        self.lp.set(spec.lowpass);
        let pre = (spec.predelay * self.rate).round() as usize;
        self.pre_target = pre;
        if self.asleep {
            self.settle();
        } else if self.pre_next.is_none() && pre != self.pre {
            self.pre_next = Some((pre, 0));
        }
    }

    /// Звука нет: встать на новые ручки сразу.
    fn settle(&mut self) {
        self.pre = self.pre_target;
        self.pre_next = None;
        self.loss = self.loss_target;
        self.toll = self.charge();
        self.bass.reset();
        self.hp.reset();
        self.lp.reset();
    }

    /// Числа сети при нынешних потерях.
    fn charge(&self) -> Toll {
        let [all, high] = self.loss;
        let seconds = |frames: usize| frames as f64 / self.rate;
        let memory: usize = self.delay.iter().sum();
        // энергия хвоста при единичной на входе: в линиях её столько, сколько вошло, за секунду она
        // теряет `all` дБ, а каждый отвод слышит свою долю памяти
        let energy = all * LN_10 / 10.0 * seconds(memory) / TAPS as f64;
        let [before, before_high] = self.shape.before;
        Toll {
            level: (energy.sqrt() as f32) * db_to_gain(self.shape.level - all * before),
            dull: pole(high * before_high, self.rate),
            pass: self.delay.map(|d| 0.25 * db_to_gain(-all * seconds(d))),
            pole: self
                .delay
                .map(|d| pole(high * seconds(d) / STAGES as f64, self.rate)),
            taps: std::array::from_fn(|side| {
                self.taps[side].map(|t| t.sign * db_to_gain(-all * seconds(t.age)))
            }),
            wall: pole(high * WALL, self.rate),
        }
    }

    fn clear(&mut self) {
        let steps = self.steps.iter_mut().flat_map(|s| &mut s.rings);
        for ring in steps.chain(&mut self.lines).chain([&mut self.input]) {
            ring.buf.fill(0.0);
        }
        self.before = 0.0;
        self.stages = [[0.0; N]; STAGES];
        self.walls = [[0.0; WALLS]; 2];
        self.settle();
    }

    /// Один такт: моно-вход, стерео-выход.
    pub fn process(&mut self, input: &[f32; QUANTUM], out: &mut Stereo) {
        if input.iter().all(|&v| v == 0.0) {
            self.quiet = self.quiet.saturating_add(QUANTUM);
        } else {
            self.quiet = 0;
            self.asleep = false;
        }
        *out = [[0.0; QUANTUM]; 2];
        if self.asleep {
            return;
        }
        let from = self.toll;
        if self.loss != self.loss_target {
            for (v, t) in self.loss.iter_mut().zip(self.loss_target) {
                *v = t + (*v - t) * self.a;
                if (*v - t).abs() < 1e-6 * t.max(1.0) {
                    *v = t;
                }
            }
            self.toll = self.charge();
        }
        let to = self.toll;

        // путь до первых отражений
        self.input.write(self.w, input);
        let mut x = [0.0f32; QUANTUM];
        self.read_input(&mut x, from.level, to.level);
        dull(&mut x, &mut self.before, from.dull, to.dull);

        // диффузор: вход делится на 16 каналов поровну
        let mut v = [x.map(|x| 0.25 * x); N];
        for step in &mut self.steps {
            for (c, ch) in v.iter_mut().enumerate() {
                let ring = &mut step.rings[c];
                ring.write(self.w, ch);
                *ch = ring.read(self.w, step.delay[c]).map(|x| step.flip[c] * x);
            }
            hadamard(&mut v);
        }

        // линии: прочитать концы, взять плату за проход, смешать и записать вместе со входом
        let mut y = [[0.0f32; N]; QUANTUM];
        for (c, line) in self.lines.iter().enumerate() {
            for (frame, x) in y.iter_mut().zip(line.read(self.w, self.delay[c])) {
                frame[c] = *x;
            }
        }
        let share = 1.0 / QUANTUM as f32;
        let (mut p, mut g) = (from.pole, from.pass);
        let dp: [f32; N] = std::array::from_fn(|c| (to.pole[c] - from.pole[c]) * share);
        let dg: [f32; N] = std::array::from_fn(|c| (to.pass[c] - from.pass[c]) * share);
        for frame in y.iter_mut() {
            for last in &mut self.stages {
                for c in 0..N {
                    last[c] = frame[c] + p[c] * (last[c] - frame[c]);
                }
                *frame = *last;
            }
            for c in 0..N {
                frame[c] *= g[c];
                p[c] += dp[c];
                g[c] += dg[c];
            }
        }
        let mut back = [[0.0f32; QUANTUM]; N];
        for (c, ch) in back.iter_mut().enumerate() {
            for (x, frame) in ch.iter_mut().zip(&y) {
                *x = frame[c];
            }
        }
        hadamard(&mut back);
        for ((line, ch), v) in self.lines.iter_mut().zip(&mut back).zip(&v) {
            for (y, x) in ch.iter_mut().zip(v) {
                *y += x;
            }
            line.write(self.w, ch);
        }

        // отводы: чем дальше отвод, тем больше звеньев НЧ у него на пути
        for (side, out) in out.iter_mut().enumerate() {
            let mut depth = WALLS - 1;
            for (k, tap) in self.taps[side].iter().enumerate() {
                while depth > tap.walls {
                    dull(out, &mut self.walls[side][depth], from.wall, to.wall);
                    depth -= 1;
                }
                let sound = self.lines[tap.line].read(self.w, tap.age);
                add(out, sound, from.taps[side][k], to.taps[side][k]);
            }
            while depth > 0 {
                dull(out, &mut self.walls[side][depth], from.wall, to.wall);
                depth -= 1;
            }
        }
        self.w = self.w.wrapping_add(QUANTUM);

        let near = self.shape.blend;
        if near > 0.0 {
            let own = (1.0 - near * near).sqrt();
            let [l, r] = out;
            for (l, r) in l.iter_mut().zip(r) {
                (*l, *r) = (own * *l + near * *r, own * *r + near * *l);
            }
        }
        self.bass.run(out);
        self.hp.run(out);
        self.lp.run(out);

        let loud = out.iter().flatten().any(|v| v.abs() > FLOOR);
        if !loud && self.quiet > self.tail_hold() {
            // хвост кончился: обнулить всё и спать до нового звука
            self.clear();
            self.asleep = true;
        }
    }

    /// Вход с предзадержкой и усилением, которое за такт проходит от `from` до `to`. Во время
    /// перехода к новой предзадержке — смесь прежней и новой по плавной ступеньке.
    fn read_input(&mut self, x: &mut [f32; QUANTUM], from: f32, to: f32) {
        let old = self.input.read(self.w, self.pre);
        let Some((next, done)) = self.pre_next else {
            add(x, old, from, to);
            return;
        };
        let new = self.input.read(self.w, next);
        let mixed: [f32; QUANTUM] = std::array::from_fn(|i| {
            let p = ((done + i) as f32 / PRE_FADE as f32).min(1.0);
            old[i] + p * p * (3.0 - 2.0 * p) * (new[i] - old[i])
        });
        add(x, &mixed, from, to);
        let done = done + QUANTUM;
        if done >= PRE_FADE {
            self.pre = next;
            self.pre_next = (self.pre_target != next).then_some((self.pre_target, 0));
        } else {
            self.pre_next = Some((next, done));
        }
    }
}

/// Адамар на 16 каналах такта, без нормировки: её несут усиления до него.
#[inline]
fn hadamard(v: &mut [[f32; QUANTUM]; N]) {
    let mut h = 1;
    while h < N {
        for i in (0..N).step_by(2 * h) {
            for j in i..i + h {
                let (lo, hi) = v.split_at_mut(j + h);
                for (x, y) in lo[j].iter_mut().zip(&mut hi[0]) {
                    (*x, *y) = (*x + *y, *x - *y);
                }
            }
        }
        h *= 2;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SR: f64 = 48_000.0;

    fn spec(decay: f64) -> SpaceSpec {
        SpaceSpec {
            decay,
            high_decay: decay,
            lowpass: 22_050.0,
            highpass: 0.0,
            predelay: 0.0,
            bass: None,
            low_decay: None,
        }
    }

    /// Выход реверба на сигнал `x` (дальше тишина) длиной `seconds`.
    fn render(kind: SpaceKind, spec: SpaceSpec, x: &[f32], seconds: f64) -> [Vec<f32>; 2] {
        let mut s = Space::new(kind, spec, SR);
        let mut y = [Vec::new(), Vec::new()];
        let mut out = [[0.0; QUANTUM]; 2];
        while y[0].len() < (seconds * SR) as usize {
            let at = y[0].len();
            let block = std::array::from_fn(|i| x.get(at + i).copied().unwrap_or(0.0));
            s.process(&block, &mut out);
            for (y, out) in y.iter_mut().zip(&out) {
                y.extend(out);
            }
        }
        y
    }

    /// Полоса в октаву вокруг `hz`: два полосовых биквада (RBJ) подряд.
    fn band(y: &[f32], hz: f64) -> Vec<f32> {
        let w = 2.0 * PI * hz / SR;
        let alpha = w.sin() / (2.0 * 1.2);
        let (b0, a0, a1, a2) = (alpha, 1.0 + alpha, -2.0 * w.cos(), 1.0 - alpha);
        let mut y = y.to_vec();
        for _ in 0..2 {
            let (mut x1, mut x2, mut y1, mut y2) = (0.0f64, 0.0f64, 0.0f64, 0.0f64);
            for v in &mut y {
                let x = *v as f64;
                let o = (b0 * x - b0 * x2 - a1 * y1 - a2 * y2) / a0;
                (x2, x1, y2, y1) = (x1, x, y1, o);
                *v = o as f32;
            }
        }
        y
    }

    fn energy(y: &[f32]) -> f64 {
        y.iter().map(|&v| (v as f64).powi(2)).sum()
    }

    /// Громкость отклика против самого импульса в октаве `hz`, дБ, по обеим сторонам.
    fn level(y: &[Vec<f32>; 2], hz: f64) -> f64 {
        let mut dry = vec![0.0; 48_000];
        dry[0] = 1.0;
        let both = energy(&band(&y[0], hz)) + energy(&band(&y[1], hz));
        10.0 * (both / 2.0 / energy(&band(&dry, hz))).log10()
    }

    /// Время спада на 60 дБ по кривой Шрёдера: прямая по участку −5…−25 дБ, секунды.
    fn t20(y: &[f32]) -> f64 {
        let mut left = vec![0.0f64; y.len() + 1];
        for i in (0..y.len()).rev() {
            left[i] = left[i + 1] + (y[i] as f64).powi(2);
        }
        let at = |db: f64| {
            let level = left[0] * 10f64.powf(db / 10.0);
            (0..y.len()).find(|&i| left[i] <= level).expect("спад есть") as f64 / SR
        };
        3.0 * (at(-25.0) - at(-5.0))
    }

    fn noise(frames: usize) -> Vec<f32> {
        let mut rng = Rng::new(77);
        (0..frames).map(|_| (rng.next() * 2.0 - 1.0) as f32).collect()
    }

    /// Время на 8 кГц, когда секунда пути стоит им `extra` дБ сверх общего спада.
    fn dulled(decay: f64, extra: f64) -> SpaceSpec {
        SpaceSpec {
            high_decay: 60.0 / (60.0 / decay + extra),
            ..spec(decay)
        }
    }

    #[test]
    fn sounds_like_the_real_mixer() {
        // настоящий Ui24R: громкость реверба против прямого звука по октавам 500 Гц … 8 кГц, дБ.
        // Зал при TIME 0, 0,5 и 1 и при HF 0, 0,4 и 1; комната при TIME 0,5 и HF 0,4 и 1
        type Row = (SpaceKind, f64, f64, [f64; 5]);
        let rows: [Row; 7] = [
            (SpaceKind::Hall, 0.3, 72.0, [0.5, -0.7, -0.9, -1.5, -3.1]),
            (SpaceKind::Hall, 1.55, 0.0, [1.0, 0.8, 0.7, 0.8, 0.8]),
            (SpaceKind::Hall, 1.55, 72.0, [0.9, 0.4, -0.4, -2.1, -5.2]),
            (SpaceKind::Hall, 1.55, 220.0, [0.2, -1.4, -3.9, -7.7, -12.4]),
            (SpaceKind::Hall, 8.0, 72.0, [0.8, -0.1, -2.3, -5.9, -10.5]),
            (SpaceKind::Room, 0.506, 0.0, [-0.4, 0.0, 0.1, 0.1, 0.0]),
            (SpaceKind::Room, 0.506, 124.0, [-0.4, -0.2, -0.6, -2.1, -5.0]),
        ];
        for (kind, decay, extra, want) in rows {
            let y = render(kind, dulled(decay, extra), &[1.0], (1.1 * decay).min(4.0));
            for (hz, want) in [500.0, 1000.0, 2000.0, 4000.0, 8000.0].into_iter().zip(want) {
                let got = level(&y, hz);
                assert!(
                    (got - want).abs() < 1.7,
                    "{kind:?} {decay} с +{extra} дБ/с, {hz} Гц: {got:.1} дБ вместо {want}"
                );
            }
        }
    }

    #[test]
    fn decay_follows_the_knob() {
        for (kind, decay) in [
            (SpaceKind::Hall, 0.8),
            (SpaceKind::Hall, 2.0),
            (SpaceKind::Room, 0.5),
        ] {
            for y in render(kind, spec(decay), &[1.0], decay + 0.4) {
                // внизу в октаве мало резонансов, и спад там неровный
                for (hz, near) in [(125.0, 0.15), (1000.0, 0.1), (8000.0, 0.1)] {
                    let t = t20(&band(&y, hz));
                    assert!(
                        (t / decay - 1.0).abs() < near,
                        "{kind:?} {decay} с: на {hz} Гц {t:.3} с"
                    );
                }
            }
        }
    }

    #[test]
    fn treble_dies_by_its_own_time() {
        let s = SpaceSpec {
            high_decay: 0.6,
            ..spec(1.5)
        };
        let [l, _] = render(SpaceKind::Hall, s, &[1.0], 2.0);
        let (mid, high) = (t20(&band(&l, 500.0)), t20(&band(&l, 8000.0)));
        assert!((mid / 1.5 - 1.0).abs() < 0.08, "500 Гц: {mid:.3} с");
        // в октаву вокруг 8 кГц попадают и 5,7 кГц, которые живут дольше
        assert!((0.95..1.25).contains(&(high / 0.6)), "8 кГц: {high:.3} с");
        // дольше середин верха не живут
        let long = SpaceSpec {
            high_decay: 9.0,
            ..spec(1.5)
        };
        assert_eq!(
            render(SpaceKind::Hall, long, &[1.0], 0.5),
            render(SpaceKind::Hall, spec(1.5), &[1.0], 0.5)
        );
    }

    #[test]
    fn steady_tone_stays_steady() {
        // качания нет: ровный тон в хвосте ровный
        let x: Vec<f32> = (0..3 * SR as usize)
            .map(|i| (0.3 * (2.0 * PI * 750.0 * i as f64 / SR).sin()) as f32)
            .collect();
        let [l, _] = render(SpaceKind::Hall, spec(0.5), &x, 3.0);
        let parts: Vec<f64> = l[2 * SR as usize..].chunks(4800).map(energy).collect();
        let (lo, hi) = parts
            .iter()
            .fold((f64::MAX, 0.0f64), |(a, b), &v| (a.min(v), b.max(v)));
        assert!(10.0 * (hi / lo).log10() < 0.01, "{lo} … {hi}");
    }

    #[test]
    fn sides_differ_in_the_hall_and_resemble_in_the_room() {
        for (kind, from, to) in [(SpaceKind::Hall, -0.1, 0.1), (SpaceKind::Room, 0.1, 0.35)] {
            let [l, r] = render(kind, spec(0.8), &[1.0], 1.0);
            let dot: f64 = l.iter().zip(&r).map(|(&x, &y)| x as f64 * y as f64).sum();
            let alike = dot / (energy(&l) * energy(&r)).sqrt();
            assert!((from..to).contains(&alike), "{kind:?}: связь сторон {alike:.3}");
            let tilt = 10.0 * (energy(&l) / energy(&r)).log10();
            assert!(tilt.abs() < 0.5, "{kind:?}: левая громче правой на {tilt:.2} дБ");
        }
    }

    #[test]
    fn bass_lifts_the_lows_only() {
        let lifted = |s: SpaceSpec| {
            let (a, b) = (
                render(SpaceKind::Hall, s, &[1.0], 1.5),
                render(SpaceKind::Hall, spec(1.5), &[1.0], 1.5),
            );
            [125.0, 4000.0].map(|hz| level(&a, hz) - level(&b, hz))
        };
        for bass in [6.0, -6.0] {
            let [low, high] = lifted(SpaceSpec {
                bass: Some(bass),
                ..spec(1.5)
            });
            assert!((low - bass).abs() < 0.5, "125 Гц: {low}");
            assert!(high.abs() < 0.3, "4 кГц: {high}");
        }
        // прежнее приложение шлёт время на низах: вдвое дольше — на 3 дБ громче
        let [low, _] = lifted(SpaceSpec {
            low_decay: Some(3.0),
            ..spec(1.5)
        });
        assert!((low - 3.0).abs() < 0.3, "{low}");
    }

    #[test]
    fn predelay_holds_the_start() {
        let s = SpaceSpec {
            predelay: 0.05,
            ..spec(1.0)
        };
        let y = render(SpaceKind::Hall, s, &[1.0], 0.2);
        let start = (0.05 * SR) as usize;
        assert!(
            y.iter().all(|y| y[..start].iter().all(|&v| v == 0.0)),
            "до неё тишина"
        );
        assert!(
            energy(&y[0][start..start + 480]) > 1e-6,
            "через 10 мс после неё звук есть"
        );
    }

    #[test]
    fn lines_are_distinct_primes_and_long_enough() {
        for kind in [SpaceKind::Hall, SpaceKind::Room] {
            for rate in [8_000.0, 44_100.0, 48_000.0, 96_000.0] {
                let s = Space::new(kind, spec(1.0), rate);
                for (c, &d) in s.delay.iter().enumerate() {
                    assert!(is_prime(d) && !s.delay[..c].contains(&d));
                    // такт читает из линии только то, что записано до него
                    assert!(d > QUANTUM, "{kind:?} {rate}: {d}");
                    assert!(s.taps.iter().flatten().all(|t| t.age < s.delay[t.line]));
                }
            }
        }
    }

    #[test]
    fn hadamard_keeps_energy_up_to_its_scale() {
        // без нормировки: энергия ×16 (нормировку 1/4 несут усиления до преобразования)
        let mut v: [[f32; QUANTUM]; N] =
            std::array::from_fn(|c| std::array::from_fn(|i| ((c * 7 + i) as f32 * 0.37).sin()));
        let sum = |v: &[[f32; QUANTUM]; N], i: usize| v.iter().map(|ch| ch[i] * ch[i]).sum::<f32>();
        let before: Vec<f32> = (0..QUANTUM).map(|i| sum(&v, i)).collect();
        hadamard(&mut v);
        for (i, b) in before.iter().enumerate() {
            assert!((sum(&v, i) - 16.0 * b).abs() < 1e-4 * b, "кадр {i}");
        }
    }

    #[test]
    fn ring_reads_any_place_in_one_piece() {
        let mut ring = Ring::new(500);
        for q in 0..20 {
            ring.write(q * QUANTUM, &std::array::from_fn(|i| (q * QUANTUM + i) as f32));
        }
        let w = 19 * QUANTUM;
        for delay in [0, 1, 127, 128, 333, 500] {
            let from = (w - delay) as f32;
            let want: [f32; QUANTUM] = std::array::from_fn(|i| from + i as f32);
            assert_eq!(ring.read(w, delay), &want, "{delay}");
        }
    }

    #[test]
    fn knobs_turn_without_clicks() {
        // ровный тон 220 Гц; на секунде 1 крутим все ручки. Щелчок — это скачок второй разности
        // выхода (у чистого тона она мала: (2π·220/48000)² от размаха)
        let mut s = Space::new(SpaceKind::Hall, spec(1.5), SR);
        let turn = 375 * QUANTUM;
        let (mut l, mut r) = (Vec::new(), Vec::new());
        let mut out = [[0.0f32; QUANTUM]; 2];
        for at in (0..525 * QUANTUM).step_by(QUANTUM) {
            if at == turn {
                s.tweak(SpaceSpec {
                    decay: 2.2,
                    high_decay: 0.8,
                    lowpass: 6000.0,
                    highpass: 120.0,
                    predelay: 0.04,
                    bass: Some(4.0),
                    low_decay: None,
                });
            }
            let x = std::array::from_fn(|i| 0.5 * (2.0 * PI * 220.0 * (at + i) as f64 / SR).sin() as f32);
            s.process(&x, &mut out);
            l.extend_from_slice(&out[0]);
            r.extend_from_slice(&out[1]);
        }
        // вторая разность к размаху в окнах по 50 мс: щелчок дал бы скачок отношения
        let jerk = |y: &[f32], from: usize| {
            let w = &y[from - 2..from + 2400];
            let d2 = w
                .windows(3)
                .map(|t| (t[2] - 2.0 * t[1] + t[0]).abs())
                .fold(0.0f32, f32::max);
            d2 / w.iter().fold(0.0f32, |m, v| m.max(v.abs()))
        };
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
    fn time_turned_down_shortens_the_ringing_tail() {
        let mut s = Space::new(SpaceKind::Hall, spec(8.0), SR);
        let mut out = [[0.0f32; QUANTUM]; 2];
        let mut x = [0.0f32; QUANTUM];
        x[0] = 1.0;
        let mut levels = Vec::new();
        for q in 0..375 {
            if q == 188 {
                s.tweak(spec(0.3));
            }
            s.process(&x, &mut out);
            x[0] = 0.0;
            levels.push(energy(&out[0]) + energy(&out[1]));
        }
        let near = |q: usize| levels[q - 20..q].iter().sum::<f64>();
        let drop = 10.0 * (near(188) / near(375)).log10();
        // за полсекунды при времени 0,3 с — около 90 дБ
        assert!((70.0..110.0).contains(&drop), "{drop}");
    }

    #[test]
    fn extreme_knobs_stay_stable() {
        // самые долгие и самые разные времена: хвост гаснет, чисел не теряем
        for (decay, high) in [(20.0, 40.0), (0.05, 40.0), (20.0, 0.05), (0.05, 0.05)] {
            let s = SpaceSpec {
                high_decay: high,
                bass: Some(24.0),
                ..spec(decay)
            };
            for kind in [SpaceKind::Hall, SpaceKind::Room] {
                let [l, _] = render(kind, s, &noise(SR as usize / 2), 3.0);
                assert!(l.iter().all(|v| v.is_finite() && v.abs() < 8.0), "{decay} {high}");
                let early = energy(&l[SR as usize..(1.5 * SR) as usize]);
                let late = energy(&l[(2.5 * SR) as usize..]);
                assert!(late <= early, "{decay} {high}: хвост не растёт");
            }
        }
    }

    #[test]
    fn falls_asleep_after_the_tail_and_wakes_up() {
        let mut s = Space::new(SpaceKind::Room, spec(0.3), SR);
        let mut x = [0.0f32; QUANTUM];
        x[0] = 1.0;
        let mut out = [[0.0f32; QUANTUM]; 2];
        s.process(&x, &mut out);
        let silence = [0.0f32; QUANTUM];
        let mut blocks = 0;
        while !s.asleep {
            s.process(&silence, &mut out);
            blocks += 1;
            assert!(blocks < 48_000 * 3 / QUANTUM, "хвост 0,3 с не кончился за 3 с");
        }
        // уснул на такте тише −140 дБ; дальше — точный ноль
        assert!(out.iter().flatten().all(|&v| v.abs() <= FLOOR));
        s.process(&silence, &mut out);
        assert_eq!(out, [[0.0; QUANTUM]; 2]);
        s.process(&x, &mut out);
        assert!(!s.asleep);
    }
}
