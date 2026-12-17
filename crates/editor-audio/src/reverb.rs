//! Ревербератор дорожки.
//!
//! Отзвук собирается в два приёма. Сначала рассеивание: звук расходится на шестнадцать линий
//! задержки разной длины, линии перемешиваются между собой, и так три раза подряд. Из одного
//! щелчка за десятки миллисекунд получаются тысячи отражений: плотный отзвук без отдельных эхо.
//! Потом петля: шестнадцать линий подлиннее, выходы которых перемешиваются и возвращаются на
//! входы чуть тише. Петля держит отзвук столько, сколько задано временем затухания; фильтр в
//! каждой линии гасит верх быстрее низа, как воздух и стены настоящего помещения. Линий много,
//! чтобы у петли хватало собственных частот: тогда долгий отзвук не звенит на отдельных нотах.
//!
//! Все задержки — целое число сэмплов, и ничего не качается: один и тот же звук на входе всегда
//! даёт один и тот же отзвук, с какого места ни начни и какими блоками ни считай. Длины линий
//! заданы временем, поэтому на любой частоте проекта помещение одно и то же.
//!
//! Прямой звук идёт через ревербератор без задержки и без изменений; отзвук подмешивается к нему
//! по доле. При доле 0 сэмплы выходят бит в бит.

use crate::fx::Coefficients;
use mixpilot_editor_core::{Band, BandKind, Reverb, ReverbKind};
use std::f64::consts::PI;

/// Сколько линий задержки в рассеивании и в петле.
const LINES: usize = 16;
/// Сколько раз подряд звук рассеивается.
const STEPS: usize = 3;
/// Знаки, с которыми линии складываются в левый и правый канал выхода. Левый и правый каналы
/// друг на друга не похожи: знаки расходятся ровно у половины линий.
const LEFT: [f64; LINES] = [
    1.0, 1.0, 1.0, -1.0, 1.0, 1.0, 1.0, -1.0, 1.0, 1.0, 1.0, -1.0, -1.0, -1.0, -1.0, 1.0,
];
const RIGHT: [f64; LINES] = [
    1.0, -1.0, 1.0, 1.0, 1.0, -1.0, 1.0, 1.0, 1.0, -1.0, 1.0, 1.0, -1.0, 1.0, -1.0, -1.0,
];
/// Память меньше этого считается нулём: иначе затухающий хвост доходит до чисел, которые
/// процессор считает в сотню раз медленнее.
const TINY: f64 = 1e-30;

/// Склад помещения: чем виды ревербератора отличаются друг от друга.
struct Shape {
    /// Время рассеивания, мс: за него щелчок превращается в плотный отзвук. Чем оно больше,
    /// тем мягче отзвук начинается.
    diffusion_ms: f64,
    /// Самая короткая линия петли, мс. Она короче рассеивания: её отзвук приходит раньше, чем
    /// первые отражения успевают затихнуть, и между ними нет провала.
    loop_ms: f64,
    /// Во сколько раз самая длинная линия петли длиннее самой короткой. Чем длиннее линии, тем
    /// больше у петли собственных частот и тем ровнее долгий отзвук.
    spread: f64,
    /// Громкость первых отражений (того, что вышло из рассеивания) рядом с хвостом.
    early: f64,
    /// Во сколько раз быстрее низа гаснет верх выше частоты затухания.
    hf_ratio: f64,
    /// Громкость отзвука: подобрана так, что при обычном для вида времени затухания ровный шум
    /// даёт отзвук той же громкости, что и сам шум.
    level: f64,
    /// Зерно, из которого берутся длины линий: у каждого вида свой рисунок отражений.
    seed: u64,
}

fn shape(kind: ReverbKind) -> Shape {
    match kind {
        ReverbKind::Room => Shape {
            diffusion_ms: 30.0,
            loop_ms: 16.0,
            spread: 4.0,
            early: 1.0,
            hf_ratio: 0.45,
            level: ROOM_LEVEL,
            seed: 0x524F_4F4D,
        },
        ReverbKind::Hall => Shape {
            diffusion_ms: 85.0,
            loop_ms: 30.0,
            spread: 3.2,
            early: 1.0,
            hf_ratio: 0.3,
            level: HALL_LEVEL,
            seed: 0x4841_4C4C,
        },
        ReverbKind::Plate => Shape {
            diffusion_ms: 28.0,
            loop_ms: 14.0,
            spread: 4.0,
            early: 0.7,
            hf_ratio: 0.55,
            level: PLATE_LEVEL,
            seed: 0x504C_4154,
        },
    }
}

/// За сколько секунд у ревербератора с такими настройками затихает на 60 дБ верх: то, что
/// выше его частоты затухания верхов. Низ и середина затихают за само время затухания. По
/// этому числу окно рисует, как гаснет отзвук.
pub fn reverb_top_decay(settings: &Reverb) -> f32 {
    settings.decay_sec * shape(settings.kind).hf_ratio as f32
}

/// Громкости видов: подобраны замером на ровном шуме при обычных настройках вида.
const ROOM_LEVEL: f64 = 0.638;
const HALL_LEVEL: f64 = 0.599;
const PLATE_LEVEL: f64 = 0.529;

/// Случайные числа с постоянным зерном: длины линий каждый раз одни и те же.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// Число от 0 до 1.
    fn unit(&mut self) -> f64 {
        (self.next() >> 11) as f64 / (1u64 << 53) as f64
    }
}

/// Ближайшее простое число, не меньше `n`. У линий петли длины простые: ни у каких двух нет
/// общего делителя, и их отзвуки не складываются в одно эхо.
fn prime_from(n: usize) -> usize {
    let is_prime = |n: usize| n >= 2 && (2..).take_while(|d| d * d <= n).all(|d| !n.is_multiple_of(d));
    (n.max(2)..).find(|n| is_prime(*n)).unwrap_or(2)
}

/// Линия задержки на целое число сэмплов: что записано, выходит через `len` сэмплов.
#[derive(Clone)]
struct Line {
    buf: Vec<f64>,
    at: usize,
}

impl Line {
    fn new(len: usize) -> Line {
        Line {
            buf: vec![0.0; len.max(1)],
            at: 0,
        }
    }

    #[inline]
    fn read(&self) -> f64 {
        self.buf[self.at]
    }

    /// То, что записано `delay` сэмплов назад (от 1 до длины линии).
    #[inline]
    fn tap(&self, delay: usize) -> f64 {
        let len = self.buf.len();
        let at = self.at + len - delay;
        self.buf[if at >= len { at - len } else { at }]
    }

    #[inline]
    fn write(&mut self, x: f64) {
        self.buf[self.at] = x;
        self.at += 1;
        if self.at == self.buf.len() {
            self.at = 0;
        }
    }
}

/// Перемешать линии так, чтобы каждая досталась всем поровну и энергия не изменилась (матрица
/// Адамара).
fn hadamard(v: &mut [f64; LINES]) {
    let mut half = 1;
    while half < LINES {
        let mut i = 0;
        while i < LINES {
            for j in i..i + half {
                let (a, b) = (v[j], v[j + half]);
                v[j] = a + b;
                v[j + half] = a - b;
            }
            i += 2 * half;
        }
        half *= 2;
    }
    let scale = (1.0 / LINES as f64).sqrt();
    for x in v {
        *x *= scale;
    }
}

/// Ступень рассеивания: задержки разной длины, потом перемешивание и смена знака у части
/// линий.
#[derive(Clone)]
struct Step {
    lines: [Line; LINES],
    flips: [f64; LINES],
}

/// Фильтр линии петли: полка первого порядка. Низ он убавляет так, чтобы отзвук гас за время
/// затухания, а верх — чтобы гас в несколько раз быстрее.
#[derive(Clone, Copy, Default)]
struct Shelf {
    b0: f64,
    b1: f64,
    a1: f64,
    z: f64,
}

impl Shelf {
    /// Полка с усилением `low` внизу и `high` наверху и переходом на частоте `freq`.
    fn set(&mut self, low: f64, high: f64, freq: f64, rate: f64) {
        let k = (PI * freq.min(0.45 * rate) / rate).tan();
        let root = (high / low).sqrt();
        let (a, b) = (root / k, 1.0 / (root * k));
        self.b0 = low * (1.0 + a) / (1.0 + b);
        self.b1 = low * (1.0 - a) / (1.0 + b);
        self.a1 = (1.0 - b) / (1.0 + b);
    }

    /// Усиление на частоте `freq`, дБ.
    #[cfg(test)]
    fn response_db(&self, freq: f64, rate: f64) -> f64 {
        let w = 2.0 * PI * freq / rate;
        let (sin, cos) = w.sin_cos();
        let (nr, ni) = (self.b0 + self.b1 * cos, -self.b1 * sin);
        let (dr, di) = (1.0 + self.a1 * cos, -self.a1 * sin);
        10.0 * ((nr * nr + ni * ni) / (dr * dr + di * di)).log10()
    }
}

#[derive(Clone)]
pub(crate) struct ReverbStage {
    rate: f64,
    pub(crate) settings: Reverb,
    /// Предзадержка: последние сэмплы входа по кругу.
    pre: Vec<[f64; 2]>,
    pre_at: usize,
    predelay: usize,
    /// Срез низа на входе в ревербератор.
    low_cut: Coefficients,
    low_cut_state: [[f64; 2]; 2],
    steps: [Step; STEPS],
    lines: [Line; LINES],
    /// Длины линий петли, секунды.
    lengths: [f64; LINES],
    /// Откуда каждая линия петли отдаёт звук в выход: сколько сэмплов назад. Не с конца линии,
    /// а из её середины, у каждой из своего места: тогда то, что вернулось в петлю, и то, что
    /// ушло в выход, расходятся по времени, и повторов в отзвуке не слышно.
    taps: [usize; LINES],
    shelves: [Shelf; LINES],
    early: f64,
    hf_ratio: f64,
    level: f64,
    mix: f64,
}

impl ReverbStage {
    pub(crate) fn new(settings: &Reverb, rate: f64) -> ReverbStage {
        let shape = shape(settings.kind);
        let mut rng = Rng(shape.seed);
        let samples = |ms: f64| ((ms / 1000.0 * rate).round() as usize).max(1);
        // каждая следующая ступень вдвое короче: первая разносит отражения широко, последняя
        // заполняет промежутки
        let mut range = shape.diffusion_ms;
        let steps = std::array::from_fn(|_| {
            range *= 0.5;
            let lines = std::array::from_fn(|c| {
                // линия берёт задержку из своей доли времени ступени: задержки не слипаются
                let (low, high) = (
                    range * c as f64 / LINES as f64,
                    range * (c + 1) as f64 / LINES as f64,
                );
                Line::new(samples(low + rng.unit() * (high - low)))
            });
            let flips = std::array::from_fn(|_| if rng.next() & 1 == 0 { 1.0 } else { -1.0 });
            Step { lines, flips }
        });
        let mut lengths = [0.0; LINES];
        let mut taps = [1; LINES];
        let lines = std::array::from_fn(|c| {
            let len = prime_from(samples(
                shape.loop_ms * shape.spread.powf(c as f64 / (LINES - 1) as f64),
            ));
            lengths[c] = len as f64 / rate;
            taps[c] = ((len as f64 * (0.35 + 0.6 * rng.unit())).round() as usize).clamp(1, len);
            Line::new(len)
        });
        let mut stage = ReverbStage {
            rate,
            settings: *settings,
            pre: vec![[0.0; 2]; samples(f64::from(mixpilot_editor_core::effect::REVERB_PREDELAY_MAX_MS)) + 2],
            pre_at: 0,
            predelay: 0,
            low_cut: Coefficients::IDENTITY,
            low_cut_state: [[0.0; 2]; 2],
            steps,
            lines,
            lengths,
            taps,
            shelves: [Shelf::default(); LINES],
            early: shape.early,
            hf_ratio: shape.hf_ratio,
            level: shape.level,
            mix: 0.0,
        };
        stage.configure();
        stage
    }

    fn configure(&mut self) {
        let s = self.settings;
        self.mix = f64::from(s.mix).clamp(0.0, 1.0);
        self.predelay =
            ((f64::from(s.predelay_ms) / 1000.0 * self.rate).round() as usize).min(self.pre.len() - 1);
        self.low_cut = Coefficients::band(&Band::new(BandKind::HighPass, s.low_cut_hz), self.rate);
        let decay = f64::from(s.decay_sec).max(0.05);
        for (shelf, len) in self.shelves.iter_mut().zip(self.lengths) {
            // за время затухания звук проходит линию decay / len раз и теряет 60 дБ
            let low = 10f64.powf(-3.0 * len / decay);
            let high = 10f64.powf(-3.0 * len / (decay * self.hf_ratio));
            shelf.set(low, high, f64::from(s.damping_hz), self.rate);
        }
    }

    pub(crate) fn update(&mut self, settings: &Reverb) {
        if *settings == self.settings {
            return;
        }
        if settings.kind != self.settings.kind {
            // другое помещение — другие линии: отзвук начинается заново
            *self = ReverbStage::new(settings, self.rate);
            return;
        }
        self.settings = *settings;
        self.configure();
    }

    pub(crate) fn process(&mut self, io: &mut [f32]) {
        // в каждый канал выхода идут все линии: громкость делится на корень из их числа
        let (mix, early) = (self.mix, self.early);
        let level = self.level / (LINES as f64).sqrt();
        let c = self.low_cut;
        for frame in io.chunks_exact_mut(2) {
            let dry = [f64::from(frame[0]), f64::from(frame[1])];
            // предзадержка
            self.pre[self.pre_at] = dry;
            let mut from = self.pre_at + self.pre.len() - self.predelay;
            if from >= self.pre.len() {
                from -= self.pre.len();
            }
            let mut x = self.pre[from];
            self.pre_at += 1;
            if self.pre_at == self.pre.len() {
                self.pre_at = 0;
            }
            // срез низа
            for (x, z) in x.iter_mut().zip(self.low_cut_state.iter_mut()) {
                let y = c.b0 * *x + z[0];
                z[0] = c.b1 * *x - c.a1 * y + z[1];
                z[1] = c.b2 * *x - c.a2 * y;
                if z[0].abs() < TINY && z[1].abs() < TINY {
                    *z = [0.0; 2];
                }
                *x = y;
            }
            // рассеивание: левый канал идёт в чётные линии, правый — в нечётные
            let mut v: [f64; LINES] = std::array::from_fn(|line| x[line % 2]);
            for step in &mut self.steps {
                for (value, line) in v.iter_mut().zip(step.lines.iter_mut()) {
                    let delayed = line.read();
                    line.write(*value);
                    *value = delayed;
                }
                hadamard(&mut v);
                for (value, flip) in v.iter_mut().zip(step.flips) {
                    *value *= flip;
                }
            }
            // в выход идут первые отражения и звук из середины каждой линии петли, у каждой со
            // своим знаком
            let mut wet = [0.0f64; 2];
            for line in 0..LINES {
                let heard = self.lines[line].tap(self.taps[line]) + early * v[line];
                wet[0] += LEFT[line] * heard;
                wet[1] += RIGHT[line] * heard;
            }
            // петля: выходы линий перемешиваются, гаснут в фильтрах и вместе с новым звуком идут
            // обратно в линии. Перемешивание полное: звук каждой линии расходится по всем поровну
            let mut back: [f64; LINES] = std::array::from_fn(|line| self.lines[line].read());
            hadamard(&mut back);
            for line in 0..LINES {
                // после перемешивания линии ещё и меняются местами: путь из первой линии во
                // вторую и обратный путь перестают быть одинаковыми и не складываются в повтор
                let mixed = back[(5 * line + 3) % LINES];
                let shelf = &mut self.shelves[line];
                let kept = shelf.b0 * mixed + shelf.z;
                shelf.z = shelf.b1 * mixed - shelf.a1 * kept;
                if shelf.z.abs() < TINY {
                    shelf.z = 0.0;
                }
                let mut into = v[line] + kept;
                if into.abs() < TINY {
                    into = 0.0;
                }
                self.lines[line].write(into);
            }
            frame[0] = (dry[0] * (1.0 - mix) + wet[0] * level * mix) as f32;
            frame[1] = (dry[1] * (1.0 - mix) + wet[1] * level * mix) as f32;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mixing_keeps_the_energy() {
        let mut v: [f64; LINES] = std::array::from_fn(|i| (i as f64 * 1.7).sin() * 3.0);
        let energy: f64 = v.iter().map(|x| x * x).sum();
        hadamard(&mut v);
        let mixed: f64 = v.iter().map(|x| x * x).sum();
        assert!((energy - mixed).abs() < 1e-12);
        // и одна линия расходится по всем поровну
        let mut one = [0.0; LINES];
        one[3] = 1.0;
        hadamard(&mut one);
        for x in one {
            assert!((x.abs() - (1.0 / LINES as f64).sqrt()).abs() < 1e-12);
        }
    }

    #[test]
    fn loop_lines_are_prime_and_grow() {
        assert_eq!(prime_from(8), 11);
        assert_eq!(prime_from(13), 13);
        assert_eq!(prime_from(0), 2);
        for kind in ReverbKind::ALL {
            for rate in [44_100.0, 48_000.0, 96_000.0] {
                let stage = ReverbStage::new(&kind.usual(), rate);
                let lens: Vec<usize> = stage.lines.iter().map(|line| line.buf.len()).collect();
                assert!(lens.windows(2).all(|pair| pair[0] < pair[1]), "{lens:?}");
                assert!(lens.iter().all(|len| prime_from(*len) == *len));
            }
        }
    }

    /// Отзвук гаснет до настоящего нуля: в памяти не остаётся чисел, которые процессор считает
    /// в сотню раз медленнее обычных.
    #[test]
    fn the_tail_fades_to_exact_silence() {
        let settings = Reverb {
            decay_sec: 0.2,
            ..ReverbKind::Hall.usual()
        };
        let mut stage = ReverbStage::new(&settings, 48_000.0);
        let mut io = vec![0.0f32; 48_000 * 2];
        io[0] = 1.0;
        io[1] = -0.5;
        stage.process(&mut io);
        // за секунду отзвук с временем 0,2 с теряет 300 дБ: это ещё не ноль
        let alive = |stage: &ReverbStage| stage.lines.iter().any(|line| line.buf.iter().any(|x| *x != 0.0));
        assert!(alive(&stage));
        for _ in 0..3 {
            io.fill(0.0);
            stage.process(&mut io);
        }
        assert!(!alive(&stage));
        assert!(stage.shelves.iter().all(|shelf| shelf.z == 0.0));
        assert!(stage.low_cut_state.iter().flatten().all(|z| *z == 0.0));
        assert!(stage
            .steps
            .iter()
            .all(|step| step.lines.iter().all(|line| line.buf.iter().all(|x| *x == 0.0))));
        assert!(io.iter().all(|s| *s == 0.0));
    }

    #[test]
    fn the_line_filter_decays_the_top_faster() {
        let mut shelf = Shelf::default();
        // линия в 100 мс при затухании 2 с: низ теряет 3 дБ за проход, верх втрое больше
        let (low, high) = (10f64.powf(-0.15), 10f64.powf(-0.45));
        shelf.set(low, high, 5000.0, 48_000.0);
        assert!((shelf.response_db(20.0, 48_000.0) + 3.0).abs() < 0.05);
        assert!((shelf.response_db(23_900.0, 48_000.0) + 9.0).abs() < 0.05);
        // на частоте перехода — посередине
        assert!((shelf.response_db(5000.0, 48_000.0) + 6.0).abs() < 0.05);
        // и между ними только вниз
        let mut last = 0.0;
        for step in 1..240 {
            let now = shelf.response_db(step as f64 * 100.0, 48_000.0);
            assert!(now <= last + 1e-9);
            last = now;
        }
    }
}
