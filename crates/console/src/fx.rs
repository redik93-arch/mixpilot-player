//! Эффекты на шинах FX, как `buildFxProcessor` в `audio.ts`: реверб (свёртка с синтетическим
//! импульсом), дилей с обратной связью через фильтр и хорус из двух качающихся задержек.

use crate::convolver::Convolver;
use crate::ir::{make_ir, IrShape};
use crate::webaudio::{DelayLine, Lowpass};
use crate::QUANTUM;
use serde::{Deserialize, Serialize};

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
const CHORUS_MAX_SECONDS: f64 = 0.1;

struct Echo {
    line: DelayLine,
    delay_frames: f64,
    tone: Lowpass,
    /// Выход фильтра на прошлом такте: обратная связь в браузере опаздывает на такт.
    prev: [f32; QUANTUM],
    buf: [f32; QUANTUM],
    /// Сколько кадров подряд в линию задержки шли нули.
    quiet: usize,
}

struct Chorus {
    lines: [DelayLine; 2],
    base: [f64; 2],
    lfo_hz: [f64; 2],
    depth: f32,
    frame: u64,
    rate: f64,
    delays: [f32; QUANTUM],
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
}

impl FxProcessor {
    pub fn new(spec: EffectSpec, sample_rate: f64) -> FxProcessor {
        let kind = match spec {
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
                Kind::Reverb(Box::new(Convolver::new(&ir, sample_rate)))
            }
            EffectSpec::Echo { seconds } => {
                let seconds = if seconds.is_finite() {
                    seconds.clamp(0.0, ECHO_MAX_SECONDS)
                } else {
                    0.375
                };
                // время задержки — параметр Web Audio, то есть float
                let delay_frames = (seconds as f32) as f64 * sample_rate;
                Kind::Echo(Box::new(Echo {
                    line: DelayLine::new(ECHO_MAX_SECONDS, sample_rate),
                    delay_frames,
                    tone: Lowpass::new(sample_rate, ECHO_TONE_HZ, 1.0),
                    prev: [0.0; QUANTUM],
                    buf: [0.0; QUANTUM],
                    quiet: usize::MAX / 2,
                }))
            }
            EffectSpec::Chorus => Kind::Chorus(Box::new(Chorus {
                lines: [
                    DelayLine::new(CHORUS_MAX_SECONDS, sample_rate),
                    DelayLine::new(CHORUS_MAX_SECONDS, sample_rate),
                ],
                base: [(0.012f32) as f64, (0.018f32) as f64],
                lfo_hz: [(0.7f32) as f64, (1.0f32) as f64],
                depth: 0.003,
                frame: 0,
                rate: sample_rate,
                delays: [0.0; QUANTUM],
                quiet: usize::MAX / 2,
            })),
        };
        FxProcessor { spec, kind }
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
            Kind::Reverb(conv) => conv.process(input, &mut [out_l, out_r]),
            Kind::Echo(echo) => echo.process(input, out_l),
            Kind::Chorus(chorus) => chorus.process(input, out_l, out_r),
        }
    }
}

impl Echo {
    fn process(&mut self, input: &[f32], out: &mut [f32]) {
        // вход линии: посылы плюс обратная связь с прошлого такта
        let mut quiet = true;
        for ((b, &x), &p) in self.buf.iter_mut().zip(input).zip(&self.prev) {
            *b = x + p * ECHO_FEEDBACK;
            quiet &= b.abs() < 1e-30;
        }
        self.quiet = if quiet {
            self.quiet.saturating_add(QUANTUM)
        } else {
            0
        };
        if self.quiet > self.line.len() + QUANTUM {
            // в линии одни нули, а фильтр — в покое: на выходе ноль, считать нечего
            if !self.tone.is_quiet() || self.prev.iter().any(|&v| v != 0.0) {
                self.line.clear();
                self.tone = Lowpass::new_like(&self.tone);
                self.prev = [0.0; QUANTUM];
            }
            self.line.advance_silent(QUANTUM);
            out.fill(0.0);
            return;
        }
        let mut delayed = [0.0f32; QUANTUM];
        self.line
            .process_const(&self.buf, self.delay_frames, &mut delayed);
        self.tone.process(&delayed, out);
        self.prev.copy_from_slice(out);
    }
}

impl Lowpass {
    /// Тот же фильтр с нулевым состоянием.
    fn new_like(other: &Lowpass) -> Lowpass {
        let mut f = other.clone();
        f.reset();
        f
    }
}

impl Chorus {
    fn process(&mut self, input: &[f32], out_l: &mut [f32], out_r: &mut [f32]) {
        let quiet = input.iter().all(|&v| v == 0.0);
        self.quiet = if quiet {
            self.quiet.saturating_add(QUANTUM)
        } else {
            0
        };
        let sleeping = self.quiet > self.lines[0].len() + QUANTUM;
        for (side, out) in [&mut *out_l, &mut *out_r].into_iter().enumerate() {
            if sleeping {
                self.lines[side].advance_silent(QUANTUM);
                out.fill(0.0);
                continue;
            }
            // время задержки — параметр: своё значение 12 (18) мс плюс генератор × 3 мс, во float
            let w = 2.0 * std::f64::consts::PI * self.lfo_hz[side] / self.rate;
            for (i, d) in self.delays.iter_mut().enumerate() {
                let lfo = ((self.frame + i as u64) as f64 * w).sin() as f32;
                *d = self.base[side] as f32 + lfo * self.depth;
            }
            self.lines[side].process_varying(input, &self.delays, self.rate as f32, out);
        }
        self.frame += QUANTUM as u64;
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

    #[test]
    fn echo_repeats_with_feedback_one_quantum_late() {
        let mut fx = FxProcessor::new(EffectSpec::Echo { seconds: 0.375 }, 48_000.0);
        assert!(!fx.stereo());
        let mut x = vec![0.0f32; 48_000];
        x[100] = 1.0;
        let (y, _) = run(&mut fx, &x);
        let first = 100 + 18_000;
        let second = first + 18_000 + QUANTUM;
        assert!(y[..first].iter().all(|&v| v == 0.0));
        assert!(y[first] > 0.0);
        let peak_near = |at: usize| y[at..at + 64].iter().fold(0.0f32, |m, v| m.max(v.abs()));
        assert!(y[second - 1].abs() < 1e-3 * peak_near(first));
        assert!(peak_near(second) > 0.3 * peak_near(first) && peak_near(second) < 0.36 * peak_near(first));
    }

    #[test]
    fn echo_goes_quiet_after_a_long_silence() {
        let mut fx = FxProcessor::new(EffectSpec::Echo { seconds: 0.1 }, 48_000.0);
        let mut x = vec![0.0f32; QUANTUM * 4];
        x[0] = 1.0;
        run(&mut fx, &x);
        // обратная связь 0,35 за 0,1 с: до 1e-30 — около 7 секунд, потом ещё длина линии
        let (y, _) = run(&mut fx, &vec![0.0f32; 48_000 * 12]);
        assert!(y[y.len() - QUANTUM..].iter().all(|&v| v == 0.0));
        let Kind::Echo(e) = &fx.kind else { unreachable!() };
        assert!(e.quiet > e.line.len());
    }

    #[test]
    fn chorus_is_stereo_and_delayed_by_about_12_and_18_ms() {
        let mut fx = FxProcessor::new(EffectSpec::Chorus, 48_000.0);
        assert!(fx.stereo());
        let mut x = vec![0.0f32; QUANTUM * 40];
        x[0] = 1.0;
        let (l, r) = run(&mut fx, &x);
        let first = |y: &[f32]| y.iter().position(|v| v.abs() > 1e-6).unwrap();
        // генератор на старте в нуле и растёт: к 12 мс он добавляет ещё около 8 кадров, к 18 мс — 16
        let at = |base: f64, hz: f64| {
            (0..2000)
                .find(|&n| {
                    n as f64 - (base + 144.0 * (2.0 * std::f64::consts::PI * hz * n as f64 / 48_000.0).sin())
                        > -1.0
                })
                .unwrap()
        };
        assert_eq!(first(&l), at(576.0, 0.7));
        assert_eq!(first(&r), at(864.0, 1.0));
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
    }
}
