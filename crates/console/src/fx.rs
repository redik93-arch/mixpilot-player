//! Эффекты на шинах FX: реверб, дилей, хорус.
//!
//! С 0.1.0-beta.6 у эффектов есть ручки, как у процессоров Ui24R: реверб (зал или комната) —
//! время на серединах, низах и верхах, LPF, HPF, предзадержка ([`crate::space`]); дилей — время,
//! обратная связь (до удержания повторов) и LPF в петле; хорус — детюн, плотность и LPF. Числа
//! приходят уже в единицах: шкалы ручек пульта остаются в приложении. Ручки меняются на ходу,
//! без перестройки эффекта (см. [`EffectSpec::tweakable`]); перестраивается эффект только при
//! смене типа, размера помещения или времени дилея, и тогда прежний доигрывает свой хвост.
//!
//! Прежние эффекты без ручек остались для старого приложения, которое шлёт `reverb` (свёртка с
//! синтетическим импульсом, как `buildFxProcessor` в `audio.ts`), `echo` только со временем и
//! `chorus` без чисел. У дилея обратная связь замкнута на каждом отсчёте (в браузере она
//! опаздывала на такт), у хоруса задержка читается между отсчётами оконным sinc по 16 точкам, а
//! не линейно (линейная интерполяция качала верх на 2 дБ и давала призвуки −24 дБ на 10 кГц).

use crate::convolver::Convolver;
use crate::ir::{make_ir, IrShape};
use crate::space::{Space, SpaceKind, SpaceSpec};
use crate::webaudio::Lowpass;
use crate::QUANTUM;
use serde::{Deserialize, Serialize};
use std::f64::consts::PI;
use std::sync::OnceLock;

/// Какой эффект стоит на шине и с какими числами — решает приложение по типу эффекта пульта, его
/// пресету и ручкам.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum EffectSpec {
    /// Реверб-свёртка, как в браузере: импульс длиной `seconds` с предзадержкой. Без ручек.
    #[serde(rename_all = "camelCase")]
    Reverb {
        seconds: f64,
        damp: f64,
        predelay: f64,
        dense: bool,
    },
    /// Реверб «зал»: ранние отражения и плотный хвост, ручки на ходу.
    Hall(SpaceSpec),
    /// Реверб «комната»: отражения ближе и громче, диффузор короче.
    Room(SpaceSpec),
    /// Дилей: задержка `seconds` (до 4 с). Без `feedback` и `lowpass` — как в браузере: обратная
    /// связь 0,35 через фильтр 4 кГц. С ними — обратная связь 0…1 (1 — удержание повторов: вход
    /// закрыт, повторы идут по кругу) через LPF Баттерворта с частотой `lowpass`.
    #[serde(rename_all = "camelCase")]
    Echo {
        seconds: f64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        feedback: Option<f64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        lowpass: Option<f64>,
    },
    /// Хорус. Без чисел — как в браузере: две задержки 12 и 18 мс, качаются на 3 мс с частотой
    /// 0,7 и 1 Гц, левая и правая. С числами — до трёх голосов на сторону: `detune` — на сколько
    /// центов уходит высота голоса (знак минус — левые и правые голоса качаются навстречу, шире),
    /// `density` 0…1 — сколько голосов звучит, `lowpass` — LPF на выходе, Гц.
    #[serde(rename_all = "camelCase")]
    Chorus {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        detune: Option<f64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        density: Option<f64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        lowpass: Option<f64>,
    },
}

impl EffectSpec {
    /// Эффект шины, пока приложение не сказало другого: большой зал, как у браузера.
    pub const DEFAULT: EffectSpec = EffectSpec::Reverb {
        seconds: 2.4,
        damp: 0.45,
        predelay: 0.03,
        dense: false,
    };

    /// Хорус без чисел, как в браузере.
    pub const CHORUS: EffectSpec = EffectSpec::Chorus {
        detune: None,
        density: None,
        lowpass: None,
    };

    /// Эффект, построенный под `self`, можно перевести на `next` на ходу, без перестройки.
    pub fn tweakable(&self, next: &EffectSpec) -> bool {
        match (self, next) {
            (EffectSpec::Hall(a), EffectSpec::Hall(b)) | (EffectSpec::Room(a), EffectSpec::Room(b)) => {
                a.same_size(b)
            }
            (
                EffectSpec::Echo {
                    seconds: a,
                    feedback: Some(_),
                    lowpass: Some(_),
                },
                EffectSpec::Echo {
                    seconds: b,
                    feedback: Some(_),
                    lowpass: Some(_),
                },
            ) => a == b,
            (EffectSpec::Chorus { detune: Some(_), .. }, EffectSpec::Chorus { detune: Some(_), .. }) => true,
            _ => false,
        }
    }

    /// Проверка чисел от приложения.
    pub fn check(&self) -> Result<(), String> {
        let ok = |v: f64, lo: f64, hi: f64| v.is_finite() && (lo..=hi).contains(&v);
        match *self {
            EffectSpec::Reverb {
                seconds,
                damp,
                predelay,
                ..
            } => {
                if !ok(seconds, 0.0, 10.0) || !ok(damp, 0.0, 1.0) || !ok(predelay, 0.0, 1.0) {
                    return Err("реверб: seconds 0…10, damp 0…1, predelay 0…1".into());
                }
            }
            EffectSpec::Hall(s) | EffectSpec::Room(s) => s.check()?,
            EffectSpec::Echo {
                seconds,
                feedback,
                lowpass,
            } => {
                if feedback.is_some() != lowpass.is_some() {
                    return Err("дилей: feedback и lowpass приходят вместе".into());
                }
                if feedback.is_some_and(|v| !ok(v, 0.0, 1.0))
                    || lowpass.is_some_and(|v| !ok(v, 20.0, 96_000.0))
                {
                    return Err("дилей: feedback 0…1, lowpass 20…96 000 Гц".into());
                }
                if feedback.is_some() && !ok(seconds, 0.001, ECHO_MAX_SECONDS) {
                    return Err(format!("дилей: seconds 0,001…{ECHO_MAX_SECONDS}"));
                }
            }
            EffectSpec::Chorus {
                detune,
                density,
                lowpass,
            } => {
                if detune.is_some() != density.is_some() || detune.is_some() != lowpass.is_some() {
                    return Err("хорус: detune, density и lowpass приходят вместе".into());
                }
                if detune.is_some_and(|v| !ok(v, -100.0, 100.0))
                    || density.is_some_and(|v| !ok(v, 0.0, 1.0))
                    || lowpass.is_some_and(|v| !ok(v, 20.0, 96_000.0))
                {
                    return Err("хорус: detune −100…100 центов, density 0…1, lowpass 20…96 000 Гц".into());
                }
            }
        }
        Ok(())
    }
}

const ECHO_MAX_SECONDS: f64 = 4.0;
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

/// LPF Баттерворта (SVF Simper) на одном канале с плавным ходом частоты: петля дилея и выход
/// хоруса.
#[derive(Debug, Clone, Copy)]
struct SmoothLp {
    g: f64,
    target: f64,
    /// Шаг сглаживания на отсчёт.
    a: f64,
    ic1: f64,
    ic2: f64,
}

impl SmoothLp {
    fn new(rate: f64, hz: f64) -> SmoothLp {
        let g = Self::g_for(rate, hz);
        SmoothLp {
            g,
            target: g,
            a: (-1.0 / (rate * KNOB_SECONDS)).exp(),
            ic1: 0.0,
            ic2: 0.0,
        }
    }

    fn g_for(rate: f64, hz: f64) -> f64 {
        let hz = if hz.is_finite() { hz } else { 22_050.0 };
        (PI * hz.clamp(10.0, 0.49 * rate) / rate).tan()
    }

    fn set(&mut self, rate: f64, hz: f64) {
        self.target = Self::g_for(rate, hz);
    }

    #[inline]
    fn tick(&mut self, x: f32) -> f32 {
        const K: f64 = std::f64::consts::SQRT_2;
        if self.g != self.target {
            self.g = self.target + (self.g - self.target) * self.a;
            if (self.g - self.target).abs() <= 1e-9 * self.target {
                self.g = self.target;
            }
        }
        let g = self.g;
        let a1 = 1.0 / (1.0 + g * (g + K));
        let a2 = g * a1;
        let a3 = g * a2;
        let v3 = x as f64 - self.ic2;
        let v1 = a1 * self.ic1 + a2 * v3;
        let v2 = self.ic2 + a2 * self.ic1 + a3 * v3;
        self.ic1 = 2.0 * v1 - self.ic1;
        self.ic2 = 2.0 * v2 - self.ic2;
        v2 as f32
    }

    /// В конце такта: исчезающе малое состояние — ноль.
    fn flush(&mut self) {
        if self.ic1.abs() < 1e-30 {
            self.ic1 = 0.0;
        }
        if self.ic2.abs() < 1e-30 {
            self.ic2 = 0.0;
        }
    }

    fn reset(&mut self) {
        self.ic1 = 0.0;
        self.ic2 = 0.0;
        self.g = self.target;
    }

    fn is_quiet(&self) -> bool {
        self.ic1 == 0.0 && self.ic2 == 0.0
    }
}

/// Постоянная сглаживания ручек эффектов, секунды.
const KNOB_SECONDS: f64 = 0.02;

/// Фильтр в петле дилея: браузерный (4 кГц) или с ручкой LPF.
enum Tone {
    Browser(Lowpass),
    Knob(SmoothLp),
}

struct Echo {
    /// Линия задержки ровно на `delay` отсчётов.
    line: Vec<f32>,
    w: usize,
    tone: Tone,
    /// Обратная связь сейчас и цель.
    fb: f32,
    fb_target: f32,
    /// Вход в петлю сейчас и цель: при удержании повторов вход закрыт.
    gate: f32,
    gate_target: f32,
    /// Шаг сглаживания обратной связи и входа на отсчёт.
    a: f32,
    rate: f64,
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

/// Голосов хоруса с ручками на сторону.
const VOICES: usize = 3;
/// Средние задержки голосов, секунды: слева и справа.
const ENSEMBLE_BASE: [[f64; VOICES]; 2] = [[0.011, 0.017, 0.023], [0.013, 0.019, 0.026]];
/// Частоты качания голосов, Гц (у левого и правого голоса с одним номером — одна).
const ENSEMBLE_RATE: [f64; VOICES] = [0.71, 0.97, 1.23];
/// Наибольший размах качания задержки, секунды: при большом детюне голос качается чаще.
const ENSEMBLE_MAX_DEPTH: f64 = 0.009;
/// За сколько правые голоса переходят из «вместе» в «навстречу» (при смене знака детюна), секунды.
const ENSEMBLE_FLIP_SECONDS: f64 = 1.0;

/// Хорус с ручками: до трёх голосов на сторону, каждый — задержка, которую качает свой генератор.
struct Ensemble {
    ring: Vec<f32>,
    mask: usize,
    w: usize,
    table: &'static [[f32; TAPS]],
    rate: f64,
    /// Генераторы голосов: `(cos, sin)` фазы.
    phasor: [(f64, f64); VOICES],
    /// Частота и размах (секунды) голосов сейчас и цели.
    hz: [f64; VOICES],
    hz_target: [f64; VOICES],
    depth: [f64; VOICES],
    depth_target: [f64; VOICES],
    /// Сдвиг фазы правых голосов: 0 — вместе с левыми, π — навстречу.
    offset: f64,
    offset_target: f64,
    /// Громкость голосов сейчас и цели.
    gain: [f32; VOICES],
    gain_target: [f32; VOICES],
    /// Шаг сглаживания ручек на отсчёт.
    a: f64,
    lp: [SmoothLp; 2],
    quiet: usize,
}

enum Kind {
    Reverb(Box<Convolver>),
    Space(Box<Space>),
    Echo(Box<Echo>),
    Chorus(Box<Chorus>),
    Ensemble(Box<Ensemble>),
}

/// Готовый к работе эффект. Строится в управляющем потоке (для реверба это импульс и его БПФ или
/// линии сети), в звуковой поток переезжает целиком.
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
            EffectSpec::Hall(p) | EffectSpec::Room(p) => {
                let kind = if matches!(spec, EffectSpec::Hall(_)) {
                    SpaceKind::Hall
                } else {
                    SpaceKind::Room
                };
                let space = Space::new(kind, p, sample_rate);
                let hold = space.tail_hold() + QUANTUM;
                (Kind::Space(Box::new(space)), hold)
            }
            EffectSpec::Echo {
                seconds,
                feedback,
                lowpass,
            } => {
                let seconds = if seconds.is_finite() {
                    seconds.clamp(0.0, ECHO_MAX_SECONDS)
                } else {
                    0.375
                };
                // целое число отсчётов: каждый повтор приходит ровно через то же время
                let delay = ((seconds * sample_rate).round() as usize).max(1);
                let (tone, fb, gate) = match (feedback, lowpass) {
                    (Some(fb), Some(hz)) => {
                        let (fb, gate) = echo_loop(fb);
                        (Tone::Knob(SmoothLp::new(sample_rate, hz)), fb, gate)
                    }
                    _ => (
                        Tone::Browser(Lowpass::new(sample_rate, ECHO_TONE_HZ, 1.0)),
                        ECHO_FEEDBACK,
                        1.0,
                    ),
                };
                let echo = Echo {
                    line: vec![0.0; delay],
                    w: 0,
                    tone,
                    fb,
                    fb_target: fb,
                    gate,
                    gate_target: gate,
                    a: (-1.0 / (sample_rate * KNOB_SECONDS)).exp() as f32,
                    rate: sample_rate,
                    quiet: usize::MAX / 2,
                };
                (Kind::Echo(Box::new(echo)), delay + QUANTUM)
            }
            EffectSpec::Chorus {
                detune: Some(detune),
                density: Some(density),
                lowpass: Some(hz),
            } => {
                let longest = ((ENSEMBLE_BASE[1][VOICES - 1] + ENSEMBLE_MAX_DEPTH) * sample_rate).ceil()
                    as usize
                    + TAPS;
                let size = (longest + QUANTUM).next_power_of_two();
                let mut ens = Ensemble {
                    ring: vec![0.0; size],
                    mask: size - 1,
                    w: 0,
                    table: sinc_table(),
                    rate: sample_rate,
                    phasor: [(1.0, 0.0); VOICES],
                    hz: [0.0; VOICES],
                    hz_target: [0.0; VOICES],
                    depth: [0.0; VOICES],
                    depth_target: [0.0; VOICES],
                    offset: 0.0,
                    offset_target: 0.0,
                    gain: [0.0; VOICES],
                    gain_target: [0.0; VOICES],
                    a: (-1.0 / (sample_rate * KNOB_SECONDS)).exp(),
                    lp: [SmoothLp::new(sample_rate, hz); 2],
                    quiet: usize::MAX / 2,
                };
                ens.tweak(detune, density, hz);
                ens.hz = ens.hz_target;
                ens.depth = ens.depth_target;
                ens.offset = ens.offset_target;
                ens.gain = ens.gain_target;
                // голоса начинают с разных фаз
                for (k, p) in ens.phasor.iter_mut().enumerate() {
                    let phi = 2.0 * PI * k as f64 / VOICES as f64;
                    *p = (phi.cos(), phi.sin());
                }
                (Kind::Ensemble(Box::new(ens)), longest + QUANTUM)
            }
            EffectSpec::Chorus { .. } => {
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

    /// Эффект сам не замолчит: дилей держит повторы (обратная связь на удержании).
    pub fn endless(&self) -> bool {
        matches!(&self.kind, Kind::Echo(e) if e.gate_target == 0.0)
    }

    /// Выход стерео (реверб, хорус) или моно (дилей).
    pub fn stereo(&self) -> bool {
        !matches!(self.kind, Kind::Echo(_))
    }

    /// Новые ручки на ходу, без перестройки (только если [`EffectSpec::tweakable`]); в звуковом
    /// потоке, без выделения памяти.
    pub fn tweak(&mut self, spec: EffectSpec) {
        match (&mut self.kind, spec) {
            (Kind::Space(s), EffectSpec::Hall(p) | EffectSpec::Room(p)) => {
                s.tweak(p);
                self.tail_hold = s.tail_hold() + QUANTUM;
            }
            (
                Kind::Echo(e),
                EffectSpec::Echo {
                    feedback: Some(fb),
                    lowpass: Some(hz),
                    ..
                },
            ) => e.tweak(fb, hz),
            (
                Kind::Ensemble(e),
                EffectSpec::Chorus {
                    detune: Some(d),
                    density: Some(n),
                    lowpass: Some(hz),
                },
            ) => e.tweak(d, n, hz),
            _ => return,
        }
        self.spec = spec;
    }

    /// Один такт. Моно-выход пишется в `out_l`, `out_r` не трогается.
    pub fn process(&mut self, input: &[f32], out_l: &mut [f32], out_r: &mut [f32]) {
        match &mut self.kind {
            Kind::Reverb(conv) => conv.process(input, &mut [&mut *out_l, &mut *out_r]),
            Kind::Space(space) => space.process(input, out_l, out_r),
            Kind::Echo(echo) => echo.process(input, out_l),
            Kind::Chorus(chorus) => chorus.process(input, out_l, out_r),
            Kind::Ensemble(ens) => ens.process(input, out_l, out_r),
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

/// Обратная связь и вход петли дилея по ручке: 1 — удержание повторов (вход закрыт).
fn echo_loop(feedback: f64) -> (f32, f32) {
    let fb = if feedback.is_finite() {
        feedback.clamp(0.0, 1.0)
    } else {
        ECHO_FEEDBACK as f64
    };
    if fb >= 1.0 {
        (1.0, 0.0)
    } else {
        (fb as f32, 1.0)
    }
}

impl Echo {
    fn tweak(&mut self, feedback: f64, lowpass: f64) {
        let (fb, gate) = echo_loop(feedback);
        self.fb_target = fb;
        self.gate_target = gate;
        if let Tone::Knob(lp) = &mut self.tone {
            lp.set(self.rate, lowpass);
        }
    }

    fn process(&mut self, input: &[f32], out: &mut [f32]) {
        let len = self.line.len();
        let tone_quiet = match &self.tone {
            Tone::Browser(lp) => lp.is_quiet(),
            Tone::Knob(lp) => lp.is_quiet(),
        };
        let steady = self.fb == self.fb_target && self.gate == self.gate_target;
        if self.quiet > len + QUANTUM && input.iter().all(|&v| v == 0.0) && steady {
            // в линии одни нули, фильтр в покое: на выходе ноль, считать нечего
            if !tone_quiet {
                self.line.fill(0.0);
                match &mut self.tone {
                    Tone::Browser(lp) => lp.reset(),
                    Tone::Knob(lp) => lp.reset(),
                }
            }
            out.fill(0.0);
            return;
        }
        let mut quiet = true;
        for (o, &x) in out.iter_mut().zip(input) {
            if !steady {
                self.fb = self.fb_target + (self.fb - self.fb_target) * self.a;
                self.gate = self.gate_target + (self.gate - self.gate_target) * self.a;
                if (self.fb - self.fb_target).abs() < 1e-7 {
                    self.fb = self.fb_target;
                }
                if (self.gate - self.gate_target).abs() < 1e-7 {
                    self.gate = self.gate_target;
                }
            }
            // из линии — то, что вошло ровно `len` отсчётов назад; обратно — вход плюс повтор
            let y = match &mut self.tone {
                Tone::Browser(lp) => lp.tick(self.line[self.w]),
                Tone::Knob(lp) => lp.tick(self.line[self.w]),
            };
            let back = x * self.gate + y * self.fb;
            quiet &= back.abs() < 1e-30;
            self.line[self.w] = back;
            self.w += 1;
            if self.w == len {
                self.w = 0;
            }
            *o = y;
        }
        match &mut self.tone {
            Tone::Browser(lp) => lp.flush(),
            Tone::Knob(lp) => lp.flush(),
        }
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

impl Ensemble {
    fn tweak(&mut self, detune: f64, density: f64, lowpass: f64) {
        let cents = if detune.is_finite() {
            detune.clamp(-100.0, 100.0)
        } else {
            0.0
        };
        // наибольшее отклонение высоты голоса: 2^(c/1200) − 1 = размах · 2π · частота качания;
        // если размаха не хватает, все голоса качаются чаще в одно число раз (частоты не
        // сходятся в одну)
        let dev = 2f64.powf(cents.abs() / 1200.0) - 1.0;
        let faster = (dev / (2.0 * PI * ENSEMBLE_MAX_DEPTH * ENSEMBLE_RATE[0])).max(1.0);
        for ((hz, depth), rate) in self
            .hz_target
            .iter_mut()
            .zip(&mut self.depth_target)
            .zip(ENSEMBLE_RATE)
        {
            *hz = rate * faster;
            *depth = dev / (2.0 * PI * *hz);
        }
        self.offset_target = if cents < 0.0 { PI } else { 0.0 };
        let d = if density.is_finite() {
            density.clamp(0.0, 1.0)
        } else {
            0.5
        } as f32;
        let g = [1.0f32, (2.0 * d).clamp(0.0, 1.0), (2.0 * d - 1.0).clamp(0.0, 1.0)];
        let norm = 1.0 / g.iter().map(|x| x * x).sum::<f32>().sqrt();
        for (t, g) in self.gain_target.iter_mut().zip(g) {
            *t = g * norm;
        }
        for lp in &mut self.lp {
            lp.set(self.rate, lowpass);
        }
    }

    fn process(&mut self, input: &[f32], out_l: &mut [f32], out_r: &mut [f32]) {
        let n = input.len();
        let silent = input.iter().all(|&v| v == 0.0);
        self.quiet = if silent { self.quiet.saturating_add(n) } else { 0 };
        if self.quiet > self.ring.len() + QUANTUM && self.lp.iter().all(SmoothLp::is_quiet) {
            // в кольце одни нули и фильтры в покое: выход — ноль
            out_l.fill(0.0);
            out_r.fill(0.0);
            self.w = (self.w + n) & self.mask;
            return;
        }
        // ручки за такт: частота и сдвиг — на весь такт, размах и громкость — линейно по кадрам
        let an = self.a.powi(n as i32);
        let mut step = [(1.0f64, 0.0f64); VOICES];
        let mut depth0 = [0.0f64; VOICES];
        let mut ddepth = [0.0f64; VOICES];
        let mut gain0 = [0.0f32; VOICES];
        let mut dgain = [0.0f32; VOICES];
        for k in 0..VOICES {
            self.hz[k] = self.hz_target[k] + (self.hz[k] - self.hz_target[k]) * an;
            let w = 2.0 * PI * self.hz[k] / self.rate;
            step[k] = (w.cos(), w.sin());
            depth0[k] = self.depth[k];
            self.depth[k] = self.depth_target[k] + (self.depth[k] - self.depth_target[k]) * an;
            ddepth[k] = (self.depth[k] - depth0[k]) / n as f64;
            gain0[k] = self.gain[k];
            self.gain[k] = self.gain_target[k] + (self.gain[k] - self.gain_target[k]) * an as f32;
            dgain[k] = (self.gain[k] - gain0[k]) / n as f32;
        }
        let off0 = self.offset;
        let max_move = PI * n as f64 / (self.rate * ENSEMBLE_FLIP_SECONDS);
        self.offset += (self.offset_target - self.offset).clamp(-max_move, max_move);
        let doff = (self.offset - off0) / n as f64;

        for i in 0..n {
            self.ring[self.w] = input[i];
            let off = off0 + doff * i as f64;
            let (oc, os) = (off.cos(), off.sin());
            let (mut l, mut r) = (0.0f32, 0.0f32);
            for k in 0..VOICES {
                let (c, s) = self.phasor[k];
                self.phasor[k] = (c * step[k].0 - s * step[k].1, s * step[k].0 + c * step[k].1);
                let depth = depth0[k] + ddepth[k] * i as f64;
                let g = gain0[k] + dgain[k] * i as f32;
                if g == 0.0 {
                    continue;
                }
                for (side, base) in ENSEMBLE_BASE.iter().enumerate() {
                    // синус фазы голоса; у правого — со сдвигом
                    let sinv = if side == 0 { s } else { s * oc + c * os };
                    let d = (base[k] + depth * sinv) * self.rate;
                    let acc = self.read(d);
                    if side == 0 {
                        l += g * acc;
                    } else {
                        r += g * acc;
                    }
                }
            }
            out_l[i] = self.lp[0].tick(l);
            out_r[i] = self.lp[1].tick(r);
            self.w = (self.w + 1) & self.mask;
        }
        for (c, s) in self.phasor.iter_mut() {
            let m = (*c * *c + *s * *s).sqrt();
            *c /= m;
            *s /= m;
        }
        for lp in &mut self.lp {
            lp.flush();
        }
    }

    /// Вход с задержкой `d` отсчётов (дробной) — оконный sinc по 16 точкам, как у хоруса.
    #[inline]
    fn read(&self, d: f64) -> f32 {
        let whole = d.floor();
        let a = whole as usize + 1;
        let frac = 1.0 - (d - whole);
        let pos = frac * PHASES as f64;
        let p = (pos as usize).min(PHASES - 1);
        let blend = (pos - p as f64) as f32;
        let (r0, r1) = (&self.table[p], &self.table[p + 1]);
        let base = self.w.wrapping_sub(a + 7);
        let mut acc = 0.0f32;
        for j in 0..TAPS {
            let h = r0[j] + blend * (r1[j] - r0[j]);
            acc += self.ring[base.wrapping_add(j) & self.mask] * h;
        }
        acc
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

    const SR: f64 = 48_000.0;

    fn sine(hz: f64, frames: usize, amp: f32) -> Vec<f32> {
        (0..frames)
            .map(|i| amp * (2.0 * PI * hz * i as f64 / SR).sin() as f32)
            .collect()
    }

    fn rms(y: &[f32]) -> f64 {
        (y.iter().map(|&v| (v as f64).powi(2)).sum::<f64>() / y.len() as f64).sqrt()
    }

    fn db(a: f64, b: f64) -> f64 {
        20.0 * (a / b).log10()
    }

    /// Прогнать `x` тактами, перед тактом с кадра `at` — новые ручки `spec`.
    fn run_turning(fx: &mut FxProcessor, x: &[f32], turns: &[(usize, EffectSpec)]) -> (Vec<f32>, Vec<f32>) {
        let mut l = vec![0.0; x.len()];
        let mut r = vec![0.0; x.len()];
        for (q, ((i, a), b)) in x
            .chunks(QUANTUM)
            .zip(l.chunks_mut(QUANTUM))
            .zip(r.chunks_mut(QUANTUM))
            .enumerate()
        {
            for (at, spec) in turns {
                if *at == q * QUANTUM {
                    fx.tweak(*spec);
                }
            }
            fx.process(i, a, b);
        }
        (l, r)
    }

    /// Наибольшая вторая разность к размаху в окне 50 мс с кадра `from`: у тона мала, щелчок
    /// даёт скачок.
    fn jerk(y: &[f32], from: usize) -> f32 {
        let w = &y[from - 2..from + 2400];
        let d2 = w
            .windows(3)
            .map(|t| (t[2] - 2.0 * t[1] + t[0]).abs())
            .fold(0.0f32, f32::max);
        d2 / w.iter().fold(0.0f32, |m, v| m.max(v.abs()))
    }

    fn echo(seconds: f64, feedback: f64, lowpass: f64) -> EffectSpec {
        EffectSpec::Echo {
            seconds,
            feedback: Some(feedback),
            lowpass: Some(lowpass),
        }
    }

    fn chorus(detune: f64, density: f64, lowpass: f64) -> EffectSpec {
        EffectSpec::Chorus {
            detune: Some(detune),
            density: Some(density),
            lowpass: Some(lowpass),
        }
    }

    #[test]
    fn echo_knob_repeats_lose_the_feedback_each_time() {
        // всплеск тона 1 кГц 50 мс; повторы через 0,25 с: первый — как вход, дальше каждый тише
        // на обратную связь 0,5 (−6 дБ), LPF 20 кГц на 1 кГц почти не режет
        let mut fx = FxProcessor::new(echo(0.25, 0.5, 20_000.0), SR);
        let mut x = sine(1000.0, 2400, 0.5);
        x.resize(2 * SR as usize, 0.0);
        let (y, _) = run(&mut fx, &x);
        assert!(y[..12_000].iter().all(|&v| v == 0.0), "до первого повтора тишина");
        let level = |k: usize| rms(&y[k * 12_000 + 200..k * 12_000 + 2200]);
        assert!(
            db(level(1), rms(&x[200..2200])).abs() < 0.05,
            "первый повтор — как вход"
        );
        for k in 1..6 {
            let step = db(level(k + 1), level(k));
            assert!((step + 6.02).abs() < 0.05, "повтор {}: {step:.3} дБ", k + 1);
        }
    }

    #[test]
    fn echo_hold_keeps_the_repeats_and_shuts_the_input() {
        // обратная связь 0,6; после первого повтора — удержание: повторы больше не тише, новый звук
        // (тон 3 кГц) в петлю не входит; ручку назад на 0,3 — повторы гаснут
        let d = 4800;
        let mut fx = FxProcessor::new(echo(0.1, 0.6, 20_000.0), SR);
        let mut x = sine(1000.0, 2400, 0.5);
        x.resize(SR as usize / 2, 0.0);
        x.extend(sine(3000.0, SR as usize / 2, 0.5));
        x.resize(2 * SR as usize, 0.0);
        let turns = [
            (7_296, echo(0.1, 1.0, 20_000.0)),
            (48_000, echo(0.1, 0.3, 20_000.0)),
        ];
        assert!(turns.iter().all(|t| t.0 % QUANTUM == 0));
        let (y, _) = run_turning(&mut fx, &x, &turns);
        let level = |k: usize| rms(&y[k * d + 200..k * d + 2200]);
        let held = level(4);
        for k in 5..10 {
            assert!(
                db(level(k), held).abs() < 0.01,
                "повтор {k} на удержании: {:.4} дБ",
                db(level(k), held)
            );
        }
        // тон 3 кГц шёл на вход с 0,5 с, а в петле его нет: проекция выхода на него ничтожна
        let (mut c, mut s) = (0.0f64, 0.0f64);
        for (i, &v) in y.iter().enumerate().take(48_000).skip(26_400) {
            let ph = 2.0 * PI * 3000.0 * i as f64 / SR;
            c += v as f64 * ph.cos();
            s += v as f64 * ph.sin();
        }
        let amp = 2.0 * (c * c + s * s).sqrt() / (48_000.0 - 26_400.0);
        assert!(amp < 1e-4, "3 кГц на выходе: {amp:e}");
        // ручка назад: за 5 повторов тише на 0,3⁵ (−26 дБ)
        assert!(
            db(level(16), held) < -24.0,
            "после удержания повторы гаснут: {:.1} дБ",
            db(level(16), held)
        );
    }

    #[test]
    fn echo_knobs_turn_without_clicks() {
        // тон 500 Гц ровно в такт задержке (0,25 с = 125 периодов): обратная связь 0,3 → 0,8 и
        // LPF 20 кГц → 2 кГц на ходу
        let mut fx = FxProcessor::new(echo(0.25, 0.3, 20_000.0), SR);
        let x = sine(500.0, 2 * SR as usize, 0.25);
        let turn = 375 * QUANTUM;
        let (y, _) = run_turning(&mut fx, &x, &[(turn, echo(0.25, 0.8, 2_000.0))]);
        let before = (1..=8).map(|k| jerk(&y, turn - k * 2400)).fold(0.0f32, f32::max);
        for k in 0..8 {
            let after = jerk(&y, turn + k * 2400);
            assert!(after < 1.5 * before, "окно {k}: {after:e} против {before:e}");
        }
    }

    /// Частота по переходам через ноль вверх, по периодам: `(время, Гц)`.
    fn periods(y: &[f32]) -> Vec<(f64, f64)> {
        let mut ups = Vec::new();
        for i in 1..y.len() {
            if y[i - 1] < 0.0 && y[i] >= 0.0 {
                let t = (i - 1) as f64 + (-y[i - 1] / (y[i] - y[i - 1])) as f64;
                ups.push(t / SR);
            }
        }
        ups.windows(2).map(|w| (w[0], 1.0 / (w[1] - w[0]))).collect()
    }

    #[test]
    fn chorus_detune_reaches_the_knob() {
        // один голос (плотность 0), тон 1 кГц: высота ходит вверх ровно до детюна
        for cents in [10.0, 30.0, 100.0] {
            let mut fx = FxProcessor::new(chorus(cents, 0.0, 22_050.0), SR);
            let (l, _) = run(&mut fx, &sine(1000.0, 3 * SR as usize, 0.5));
            let top = periods(&l[SR as usize / 2..])
                .iter()
                .map(|p| p.1)
                .fold(0.0, f64::max);
            let got = 1200.0 * (top / 1000.0).log2();
            assert!(
                (got - cents).abs() < 0.02 * cents + 0.3,
                "детюн {cents}: вверх на {got:.2} цента"
            );
        }
    }

    #[test]
    fn negative_detune_swings_the_sides_apart() {
        // знак детюна: плюс — левый и правый голоса качаются вместе, минус — навстречу (шире)
        for (cents, sign) in [(30.0, 1.0), (-30.0, -1.0)] {
            let mut fx = FxProcessor::new(chorus(cents, 0.0, 22_050.0), SR);
            let (l, r) = run(&mut fx, &sine(1000.0, 3 * SR as usize, 0.5));
            let (pl, pr) = (periods(&l[SR as usize..]), periods(&r[SR as usize..]));
            let n = pl.len().min(pr.len());
            let mean = |p: &[(f64, f64)]| p.iter().map(|x| x.1).sum::<f64>() / n as f64;
            let (ml, mr) = (mean(&pl[..n]), mean(&pr[..n]));
            let (mut sxy, mut sxx, mut syy) = (0.0, 0.0, 0.0);
            for k in 0..n {
                let (a, b) = (pl[k].1 - ml, pr[k].1 - mr);
                sxy += a * b;
                sxx += a * a;
                syy += b * b;
            }
            let corr = sxy / (sxx * syy).sqrt();
            assert!(
                corr * sign > 0.9,
                "детюн {cents}: высота слева и справа связана на {corr:.3}"
            );
        }
    }

    #[test]
    fn chorus_density_adds_voices_at_one_level() {
        let x: Vec<f32> = {
            let mut seed = 7u32;
            (0..2 * SR as usize)
                .map(|_| {
                    seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                    (seed as f64 / 4_294_967_296.0 - 0.5) as f32
                })
                .collect()
        };
        let mut levels = Vec::new();
        for density in [0.0, 0.5, 1.0] {
            let mut fx = FxProcessor::new(chorus(20.0, density, 22_050.0), SR);
            let (l, r) = run(&mut fx, &x);
            let from = SR as usize / 2;
            levels.push(db((rms(&l[from..]) + rms(&r[from..])) / 2.0, rms(&x[from..])));
        }
        // у одного голоса белый шум теряет на самом верху (LPF у Найквиста, интерполятор) около
        // 0,5 дБ; голоса добавляются без прибавки громкости
        for (d, lv) in [0.0, 0.5, 1.0].iter().zip(&levels) {
            assert!(lv.abs() < 1.0, "плотность {d}: {lv:.2} дБ к входу");
            assert!(
                (lv - levels[0]).abs() < 0.3,
                "плотность {d}: {lv:.2} дБ, один голос {:.2}",
                levels[0]
            );
        }
    }

    #[test]
    fn chorus_knobs_turn_without_clicks() {
        let mut fx = FxProcessor::new(chorus(10.0, 0.2, 20_000.0), SR);
        let x = sine(440.0, 2 * SR as usize, 0.5);
        let turn = 375 * QUANTUM;
        let (l, r) = run_turning(&mut fx, &x, &[(turn, chorus(-60.0, 1.0, 3_000.0))]);
        for y in [&l, &r] {
            let before = (1..=8).map(|k| jerk(y, turn - k * 2400)).fold(0.0f32, f32::max);
            for k in 0..8 {
                let after = jerk(y, turn + k * 2400);
                assert!(after < 1.5 * before, "окно {k}: {after:e} против {before:e}");
            }
        }
    }

    #[test]
    fn knobs_turn_only_the_same_effect() {
        let hall = |decay: f64| {
            EffectSpec::Hall(SpaceSpec {
                decay,
                low_decay: decay,
                high_decay: decay,
                lowpass: 22_050.0,
                highpass: 20.0,
                predelay: 0.0,
            })
        };
        assert!(hall(2.4).tweakable(&hall(3.0)));
        assert!(!hall(2.4).tweakable(&hall(0.6)), "другой размер — новый реверб");
        let EffectSpec::Hall(s) = hall(2.4) else {
            unreachable!()
        };
        assert!(
            !hall(2.4).tweakable(&EffectSpec::Room(s)),
            "зал и комната — разные"
        );
        assert!(echo(0.3, 0.2, 9_000.0).tweakable(&echo(0.3, 1.0, 2_000.0)));
        assert!(
            !echo(0.3, 0.2, 9_000.0).tweakable(&echo(0.4, 0.2, 9_000.0)),
            "другое время — новый дилей"
        );
        let old = EffectSpec::Echo {
            seconds: 0.3,
            feedback: None,
            lowpass: None,
        };
        assert!(!old.tweakable(&old) && !old.tweakable(&echo(0.3, 0.2, 9_000.0)));
        assert!(chorus(10.0, 0.0, 9_000.0).tweakable(&chorus(-80.0, 1.0, 500.0)));
        assert!(!EffectSpec::CHORUS.tweakable(&chorus(10.0, 0.0, 9_000.0)));
    }

    #[test]
    fn numbers_out_of_range_are_refused() {
        let s = SpaceSpec {
            decay: 2.0,
            low_decay: 2.0,
            high_decay: 2.0,
            lowpass: 22_050.0,
            highpass: 20.0,
            predelay: 0.0,
        };
        for bad in [
            EffectSpec::Hall(SpaceSpec { decay: 0.0, ..s }),
            EffectSpec::Room(SpaceSpec { predelay: 1.5, ..s }),
            EffectSpec::Hall(SpaceSpec {
                lowpass: f64::NAN,
                ..s
            }),
            EffectSpec::Echo {
                seconds: 0.3,
                feedback: Some(0.5),
                lowpass: None,
            },
            echo(5.0, 0.5, 9_000.0),
            echo(0.3, 1.5, 9_000.0),
            EffectSpec::Chorus {
                detune: Some(10.0),
                density: None,
                lowpass: Some(9_000.0),
            },
            chorus(150.0, 0.5, 9_000.0),
            chorus(10.0, -0.1, 9_000.0),
        ] {
            assert!(bad.check().is_err(), "{bad:?}");
        }
        for good in [
            EffectSpec::Hall(s),
            echo(4.0, 1.0, 20.0),
            chorus(-100.0, 1.0, 96_000.0),
            EffectSpec::CHORUS,
        ] {
            assert!(good.check().is_ok(), "{good:?}");
        }
    }

    #[test]
    fn echo_repeats_exactly_every_delay() {
        let mut fx = FxProcessor::new(
            EffectSpec::Echo {
                seconds: 0.375,
                feedback: None,
                lowpass: None,
            },
            48_000.0,
        );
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
        let mut fx = FxProcessor::new(
            EffectSpec::Echo {
                seconds: 0.1,
                feedback: None,
                lowpass: None,
            },
            48_000.0,
        );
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
        let mut fx = FxProcessor::new(EffectSpec::CHORUS, 48_000.0);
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
        let mut fx = FxProcessor::new(EffectSpec::CHORUS, 48_000.0);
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
