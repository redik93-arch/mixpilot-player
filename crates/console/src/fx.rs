//! Эффекты на шинах FX, как `buildFxProcessor` в `audio.ts`: реверб (свёртка с синтетическим
//! импульсом), дилей с обратной связью через фильтр и хорус из двух качающихся задержек.
//!
//! Реверб тот же, что в браузере. Дилей и хорус переделаны: у дилея обратная связь замкнута на
//! каждом отсчёте (в браузере она опаздывала на такт, и каждый следующий повтор уплывал на 128
//! кадров), у хоруса задержка читается между отсчётами оконным sinc по 16 точкам, а не
//! линейно (линейная интерполяция качала верх на 2 дБ и давала призвуки −24 дБ на 10 кГц).

use crate::convolver::Convolver;
use crate::ir::{make_ir, IrShape};
use crate::webaudio::Lowpass;
use crate::QUANTUM;
use serde::{Deserialize, Serialize};
use std::f64::consts::PI;
use std::sync::OnceLock;

/// Какой эффект стоит на шине. Какой эффект и с какими числами — решает приложение по типу и
/// пресету эффекта пульта.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum EffectSpec {
    /// Реверб: импульс длиной `seconds` с предзадержкой.
    #[serde(rename_all = "camelCase")]
    Reverb {
        seconds: f64,
        damp: f64,
        predelay: f64,
        dense: bool,
    },
    /// Дилей: задержка `seconds` (до 2 с), обратная связь 0,35 через фильтр 4 кГц.
    Echo { seconds: f64 },
    /// Хорус: две задержки 12 и 18 мс, качаются на 3 мс с частотой 0,7 и 1 Гц, левая и правая.
    Chorus,
}

impl EffectSpec {
    /// Эффект шины, пока приложение не сказало другого: большой зал, как у браузера.
    pub const DEFAULT: EffectSpec = EffectSpec::Reverb {
        seconds: 2.4,
        damp: 0.45,
        predelay: 0.03,
        dense: false,
    };
}

const ECHO_MAX_SECONDS: f64 = 2.0;
const ECHO_FEEDBACK: f32 = 0.35;
const ECHO_TONE_HZ: f32 = 4000.0;
const CHORUS_BASE: [f64; 2] = [0.012, 0.018];
const CHORUS_LFO_HZ: [f64; 2] = [0.7, 1.0];
const CHORUS_DEPTH: f64 = 0.003;
/// Тише этого (−120 дБFS) выход эффекта — уже тишина: хвост старого эффекта кончился.
const TAIL_FLOOR: f32 = 1e-6;

/// Точек интерполятора хоруса.
const TAPS: usize = 16;
/// Шагов таблицы интерполятора на один отсчёт.
const PHASES: usize = 1024;

/// Таблица оконного sinc: `PHASES + 1` строк по `TAPS` чисел, строка `p` — дробная задержка
/// `p / PHASES` (точки `−7…8` вокруг отсчёта). Окно Кайзера (β 8,6), сумма строки — 1.
fn sinc_table() -> &'static [[f32; TAPS]] {
    static TABLE: OnceLock<Vec<[f32; TAPS]>> = OnceLock::new();
    TABLE.get_or_init(|| {
        // модифицированная функция Бесселя нулевого порядка, рядом
        let i0 = |x: f64| {
            let (mut sum, mut term, mut m) = (1.0f64, 1.0f64, 1.0f64);
            loop {
                term *= (x / (2.0 * m)) * (x / (2.0 * m));
                sum += term;
                if term < 1e-17 * sum {
                    return sum;
                }
                m += 1.0;
            }
        };
        let beta = 8.6;
        let half = TAPS as f64 / 2.0;
        (0..=PHASES)
            .map(|p| {
                let frac = p as f64 / PHASES as f64;
                let mut row = [0.0f64; TAPS];
                for (j, h) in row.iter_mut().enumerate() {
                    let t = frac - (j as f64 - 7.0);
                    let sinc = if t == 0.0 { 1.0 } else { (PI * t).sin() / (PI * t) };
                    let r = (1.0 - (t / half) * (t / half)).max(0.0);
                    *h = sinc * i0(beta * r.sqrt()) / i0(beta);
                }
                let sum: f64 = row.iter().sum();
                row.map(|h| (h / sum) as f32)
            })
            .collect()
    })
}

struct Echo {
    /// Линия задержки ровно на `delay` отсчётов.
    line: Vec<f32>,
    w: usize,
    tone: Lowpass,
    /// Сколько кадров подряд в линию задержки шли нули.
    quiet: usize,
}

struct Chorus {
    /// Кольцо прошлых отсчётов входа (длина — степень двойки).
    ring: Vec<f32>,
    mask: usize,
    /// Куда пишется следующий отсчёт.
    w: usize,
    table: &'static [[f32; TAPS]],
    frame: u64,
    rate: f64,
    /// Сколько кадров подряд на входе тишина.
    quiet: usize,
}

enum Kind {
    Reverb(Box<Convolver>),
    Echo(Box<Echo>),
    Chorus(Box<Chorus>),
}

/// Готовый к работе эффект. Строится в управляющем потоке (для реверба это импульс и его БПФ),
/// в звуковой поток переезжает целиком.
pub struct FxProcessor {
    spec: EffectSpec,
    kind: Kind,
    /// Сколько кадров подряд и вход, и выход тише −120 дБFS.
    quiet: usize,
    /// Сколько кадров такой тишины значат, что звук внутри кончился (своя задержка эффекта).
    tail_hold: usize,
}

impl FxProcessor {
    pub fn new(spec: EffectSpec, sample_rate: f64) -> FxProcessor {
        let (kind, tail_hold) = match spec {
            EffectSpec::Reverb {
                seconds,
                damp,
                predelay,
                dense,
            } => {
                let ir = make_ir(
                    IrShape {
                        seconds,
                        damp,
                        predelay,
                        dense,
                    },
                    sample_rate,
                );
                let pre = (sample_rate * predelay).max(0.0) as usize;
                (
                    Kind::Reverb(Box::new(Convolver::new(&ir, sample_rate))),
                    pre + 2 * QUANTUM,
                )
            }
            EffectSpec::Echo { seconds } => {
                let seconds = if seconds.is_finite() {
                    seconds.clamp(0.0, ECHO_MAX_SECONDS)
                } else {
                    0.375
                };
                // целое число отсчётов: каждый повтор приходит ровно через то же время
                let delay = ((seconds * sample_rate).round() as usize).max(1);
                let echo = Echo {
                    line: vec![0.0; delay],
                    w: 0,
                    tone: Lowpass::new(sample_rate, ECHO_TONE_HZ, 1.0),
                    quiet: usize::MAX / 2,
                };
                (Kind::Echo(Box::new(echo)), delay + QUANTUM)
            }
            EffectSpec::Chorus => {
                let longest = ((CHORUS_BASE[1] + CHORUS_DEPTH) * sample_rate).ceil() as usize + TAPS;
                let size = (longest + QUANTUM).next_power_of_two();
                let chorus = Chorus {
                    ring: vec![0.0; size],
                    mask: size - 1,
                    w: 0,
                    table: sinc_table(),
                    frame: 0,
                    rate: sample_rate,
                    quiet: usize::MAX / 2,
                };
                (Kind::Chorus(Box::new(chorus)), longest + QUANTUM)
            }
        };
        FxProcessor {
            spec,
            kind,
            quiet: usize::MAX / 2,
            tail_hold,
        }
    }

    pub fn spec(&self) -> EffectSpec {
        self.spec
    }

    /// Выход стерео (реверб, хорус) или моно (дилей).
    pub fn stereo(&self) -> bool {
        !matches!(self.kind, Kind::Echo(_))
    }

    /// Один такт. Моно-выход пишется в `out_l`, `out_r` не трогается.
    pub fn process(&mut self, input: &[f32], out_l: &mut [f32], out_r: &mut [f32]) {
        match &mut self.kind {
            Kind::Reverb(conv) => conv.process(input, &mut [&mut *out_l, &mut *out_r]),
            Kind::Echo(echo) => echo.process(input, out_l),
            Kind::Chorus(chorus) => chorus.process(input, out_l, out_r),
        }
        let loud = |x: &[f32]| x.iter().any(|v| v.abs() > TAIL_FLOOR);
        self.quiet = if loud(input) || loud(out_l) || (self.stereo() && loud(out_r)) {
            0
        } else {
            self.quiet.saturating_add(input.len())
        };
    }

    /// Хвост кончился: вход и выход молчат дольше своей задержки эффекта, и без нового звука на
    /// входе эффект громче −120 дБFS уже ничего не скажет.
    pub fn tail_done(&self) -> bool {
        self.quiet > self.tail_hold
    }
}

impl Echo {
    fn process(&mut self, input: &[f32], out: &mut [f32]) {
        let len = self.line.len();
        if self.quiet > len + QUANTUM && input.iter().all(|&v| v == 0.0) {
            // в линии одни нули, фильтр в покое: на выходе ноль, считать нечего
            if !self.tone.is_quiet() {
                self.line.fill(0.0);
                self.tone.reset();
            }
            out.fill(0.0);
            return;
        }
        let mut quiet = true;
        for (o, &x) in out.iter_mut().zip(input) {
            // из линии — то, что вошло ровно `len` отсчётов назад; обратно — вход плюс повтор
            let y = self.tone.tick(self.line[self.w]);
            let back = x + y * ECHO_FEEDBACK;
            quiet &= back.abs() < 1e-30;
            self.line[self.w] = back;
            self.w += 1;
            if self.w == len {
                self.w = 0;
            }
            *o = y;
        }
        self.tone.flush();
        self.quiet = if quiet {
            self.quiet.saturating_add(input.len())
        } else {
            0
        };
    }
}

impl Chorus {
    fn process(&mut self, input: &[f32], out_l: &mut [f32], out_r: &mut [f32]) {
        let n = input.len();
        let quiet = input.iter().all(|&v| v == 0.0);
        self.quiet = if quiet { self.quiet.saturating_add(n) } else { 0 };
        if self.quiet > self.ring.len() + QUANTUM {
            // в кольце одни нули: выход — ноль
            out_l.fill(0.0);
            out_r.fill(0.0);
            self.w = (self.w + n) & self.mask;
            self.frame += n as u64;
            return;
        }
        let w = [
            2.0 * PI * CHORUS_LFO_HZ[0] / self.rate,
            2.0 * PI * CHORUS_LFO_HZ[1] / self.rate,
        ];
        for i in 0..n {
            self.ring[self.w] = input[i];
            let t = (self.frame + i as u64) as f64;
            for side in 0..2 {
                // задержка в отсчётах: своя у каждого кадра, её качает генератор
                let d = (CHORUS_BASE[side] + CHORUS_DEPTH * (t * w[side]).sin()) * self.rate;
                let whole = d.floor();
                // читаем между отсчётами a + 1 и a: дробь 0 < frac ≤ 1 от более старого
                let a = whole as usize + 1;
                let frac = 1.0 - (d - whole);
                let pos = frac * PHASES as f64;
                let p = (pos as usize).min(PHASES - 1);
                let blend = (pos - p as f64) as f32;
                let (r0, r1) = (&self.table[p], &self.table[p + 1]);
                // точки −7…8 вокруг отсчёта возраста a: возраст a + 7 − j
                let base = self.w.wrapping_sub(a + 7);
                let mut acc = 0.0f32;
                for j in 0..TAPS {
                    let h = r0[j] + blend * (r1[j] - r0[j]);
                    acc += self.ring[base.wrapping_add(j) & self.mask] * h;
                }
                if side == 0 {
                    out_l[i] = acc;
                } else {
                    out_r[i] = acc;
                }
            }
            self.w = (self.w + 1) & self.mask;
        }
        self.frame += n as u64;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(fx: &mut FxProcessor, x: &[f32]) -> (Vec<f32>, Vec<f32>) {
        let mut l = vec![0.0; x.len()];
        let mut r = vec![0.0; x.len()];
        for ((i, a), b) in x
            .chunks(QUANTUM)
            .zip(l.chunks_mut(QUANTUM))
            .zip(r.chunks_mut(QUANTUM))
        {
            fx.process(i, a, b);
        }
        (l, r)
    }

    fn peak_near(y: &[f32], at: usize) -> f32 {
        y[at..at + 64].iter().fold(0.0f32, |m, v| m.max(v.abs()))
    }

    #[test]
    fn echo_repeats_exactly_every_delay() {
        let mut fx = FxProcessor::new(EffectSpec::Echo { seconds: 0.375 }, 48_000.0);
        assert!(!fx.stereo());
        let mut x = vec![0.0f32; 96_000];
        x[100] = 1.0;
        let (y, _) = run(&mut fx, &x);
        let first = 100 + 18_000;
        assert!(y[..first].iter().all(|&v| v == 0.0));
        assert!(y[first] > 0.0);
        // каждый повтор — ровно через 18 000 отсчётов, тише прежнего в 0,35 раза с фильтром
        let mut prev = peak_near(&y, first);
        for k in 2..=4 {
            let at = 100 + k * 18_000;
            assert!(y[at - 1].abs() < 1e-3 * prev, "до повтора {k} тихо");
            assert!(y[at] > 0.0, "повтор {k} начинается ровно в {at}");
            let p = peak_near(&y, at);
            assert!(p > 0.3 * prev && p < 0.36 * prev, "повтор {k}: {p} после {prev}");
            prev = p;
        }
    }

    #[test]
    fn echo_goes_quiet_after_a_long_silence() {
        let mut fx = FxProcessor::new(EffectSpec::Echo { seconds: 0.1 }, 48_000.0);
        let mut x = vec![0.0f32; QUANTUM * 4];
        x[0] = 1.0;
        run(&mut fx, &x);
        assert!(!fx.tail_done());
        // обратная связь 0,35 за 0,1 с: до −120 дБ — около 1,4 с, до 1e-30 — около 7 секунд
        let (y, _) = run(&mut fx, &vec![0.0f32; 48_000 * 3]);
        assert!(fx.tail_done(), "хвост дилея кончился");
        assert!(y[..48_000].iter().any(|&v| v != 0.0));
        let (y, _) = run(&mut fx, &vec![0.0f32; 48_000 * 9]);
        assert!(y[y.len() - QUANTUM..].iter().all(|&v| v == 0.0));
        let Kind::Echo(e) = &fx.kind else { unreachable!() };
        assert!(e.quiet > e.line.len());
    }

    #[test]
    fn sinc_rows_sum_to_one_and_hit_samples_at_whole_delays() {
        let t = sinc_table();
        assert_eq!(t.len(), PHASES + 1);
        for row in t {
            let s: f64 = row.iter().map(|&h| h as f64).sum();
            assert!((s - 1.0).abs() < 1e-6);
        }
        // дробь 0 — ровно отсчёт 0 (точка 7), дробь 1 — ровно отсчёт 1 (точка 8)
        assert!(
            (t[0][7] - 1.0).abs() < 1e-6 && t[0].iter().enumerate().all(|(j, &h)| j == 7 || h.abs() < 1e-6)
        );
        assert!((t[PHASES][8] - 1.0).abs() < 1e-6);
    }

    #[test]
    fn chorus_is_stereo_and_delayed_by_about_12_and_18_ms() {
        let mut fx = FxProcessor::new(EffectSpec::Chorus, 48_000.0);
        assert!(fx.stereo());
        let mut x = vec![0.0f32; QUANTUM * 40];
        x[0] = 1.0;
        let (l, r) = run(&mut fx, &x);
        let top = |y: &[f32]| {
            y.iter()
                .enumerate()
                .fold(
                    (0, 0.0f32),
                    |(at, m), (i, &v)| if v.abs() > m { (i, v.abs()) } else { (at, m) },
                )
                .0
        };
        // генератор на старте в нуле и растёт: к 12 мс он добавляет около 8 кадров, к 18 мс — 16
        let want = |base: f64, hz: f64| {
            (0..2000)
                .map(|n| {
                    (
                        n,
                        n as f64 - (base + 144.0 * (2.0 * PI * hz * n as f64 / 48_000.0).sin()),
                    )
                })
                .min_by(|a, b| a.1.abs().total_cmp(&b.1.abs()))
                .unwrap()
                .0
        };
        assert!(
            top(&l).abs_diff(want(576.0, 0.7)) <= 1,
            "{} против {}",
            top(&l),
            want(576.0, 0.7)
        );
        assert!(
            top(&r).abs_diff(want(864.0, 1.0)) <= 1,
            "{} против {}",
            top(&r),
            want(864.0, 1.0)
        );
    }

    #[test]
    fn chorus_keeps_highs_level_and_clean() {
        // тон 10 кГц через качающуюся задержку: уровень не качается, а призвуков вдали от тона нет
        let mut fx = FxProcessor::new(EffectSpec::Chorus, 48_000.0);
        let x: Vec<f32> = (0..48_000 * 3)
            .map(|i| (0.5 * (2.0 * PI * 10_000.0 * i as f64 / 48_000.0).sin()) as f32)
            .collect();
        let (l, _) = run(&mut fx, &x);
        // огибающая по окнам в 2 мс: между самым тихим и самым громким окном меньше 0,05 дБ
        let env: Vec<f32> = l[48_000..]
            .chunks(96)
            .map(|c| c.iter().fold(0.0f32, |m, v| m.max(v.abs())))
            .collect();
        let (lo, hi) = env
            .iter()
            .fold((f32::MAX, 0.0f32), |(a, b), &v| (a.min(v), b.max(v)));
        let swing = 20.0 * (hi / lo).log10();
        assert!(swing < 0.05, "уровень качается на {swing} дБ");
    }

    #[test]
    fn reverb_is_stereo_and_starts_after_predelay() {
        let mut fx = FxProcessor::new(
            EffectSpec::Reverb {
                seconds: 0.7,
                damp: 0.9,
                predelay: 0.012,
                dense: false,
            },
            48_000.0,
        );
        assert!(fx.stereo());
        let mut x = vec![0.0f32; QUANTUM * 40];
        x[0] = 1.0;
        let (l, r) = run(&mut fx, &x);
        assert!(l[..576].iter().all(|v| v.abs() < 1e-6));
        assert!(l[576..].iter().any(|v| v.abs() > 1e-4));
        assert_ne!(l, r);
        assert!(!fx.tail_done());
        run(&mut fx, &vec![0.0f32; 48_000]);
        assert!(fx.tail_done(), "через секунду тишины хвоста 0,7 с нет");
    }
}
