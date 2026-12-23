//! Эффекты на шинах FX: реверб, дилей, хорус. Вход у них стерео.
//!
//! Эффекты с ручками ведут себя, как процессоры настоящего Ui24R (замер 22.12.2026):
//!
//! - реверб (зал или комната) получает полусумму сторон ([`crate::space`]): канал у края звучит в
//!   нём на 6 дБ тише, чем в центре;
//! - дилей — две одинаковые линии, левая и правая: что пришло слева, слева и повторяется. LPF стоит
//!   после петли, поэтому повторы гаснут, но не темнеют от круга к кругу. На удержании (обратная
//!   связь 1) повторы не гаснут, а новый звук продолжает добавляться;
//! - хорус — тоже стороны отдельно. Он не качается: это два голоса с постоянной расстройкой, один
//!   вверх, другой вниз.
//!
//! Числа приходят уже в единицах: шкалы ручек пульта остаются в приложении. Ручки меняются на ходу,
//! без перестройки эффекта (см. [`EffectSpec::tweakable`]); перестраивается эффект только при смене
//! типа или времени дилея, и тогда прежний доигрывает свой хвост.
//!
//! Прежние эффекты без ручек остались для старого приложения, которое шлёт `reverb` (свёртка с
//! синтетическим импульсом, как `buildFxProcessor` в `audio.ts`), `echo` только со временем и
//! `chorus` без чисел. Вход у них моно, полусумма сторон. У дилея обратная связь замкнута на каждом
//! отсчёте (в браузере она опаздывала на такт), у хоруса задержка читается между отсчётами оконным
//! sinc по 16 точкам, а не линейно (линейная интерполяция качала верх на 2 дБ и давала призвуки
//! −24 дБ на 10 кГц).

use crate::convolver::Convolver;
use crate::ir::{make_ir, IrShape};
use crate::space::{Space, SpaceKind, SpaceSpec};
use crate::tone::{Tone, BUTTERWORTH};
use crate::webaudio::Lowpass;
use crate::{Stereo, QUANTUM};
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
    /// связь 0,35 через фильтр 4 кГц. С ними — обратная связь 0…1 (1 — удержание: повторы не
    /// гаснут) и LPF Баттерворта после петли с частотой `lowpass`, Гц (от 22 050 — выключен).
    #[serde(rename_all = "camelCase")]
    Echo {
        seconds: f64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        feedback: Option<f64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        lowpass: Option<f64>,
    },
    /// Хорус. Без чисел — как в браузере: две задержки 12 и 18 мс, качаются на 3 мс с частотой
    /// 0,7 и 1 Гц, левая и правая. С числами — два голоса на сторону: `detune` — расстройка
    /// первого, центы (второй расстроен настолько же в другую сторону), `density` 0…1 — сколько
    /// второго голоса, `lowpass` — LPF на выходе, Гц (от 22 050 — выключен).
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
            (EffectSpec::Hall(_), EffectSpec::Hall(_)) | (EffectSpec::Room(_), EffectSpec::Room(_)) => true,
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

/// Постоянная сглаживания ручек эффектов, секунды.
const KNOB_SECONDS: f64 = 0.02;

/// Дилей: по линии задержки на сторону.
struct Echo {
    /// Линии сторон ровно на свою задержку.
    lines: [Vec<f32>; 2],
    w: usize,
    /// Обратная связь сейчас и цель.
    fb: f32,
    fb_target: f32,
    /// Шаг сглаживания обратной связи на отсчёт.
    a: f32,
    lowpass: EchoLowpass,
    /// Сколько кадров подряд в линии шли нули.
    quiet: usize,
    /// Линии и фильтры обнулены: считать нечего, пока не придёт звук.
    asleep: bool,
}

/// Где у дилея стоит LPF.
enum EchoLowpass {
    /// Без ручек, как в браузере: 4 кГц в петле, у каждой стороны свой.
    Loop([Lowpass; 2]),
    /// С ручками: после петли.
    Out(Tone),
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

/// Голосов хоруса с ручками на сторону: расстроенный вверх и вниз.
const VOICES: usize = 2;
/// Окно голоса, секунды (1024 отсчёта при 48 кГц): столько проходит точка чтения от края до края.
const WINDOW: f64 = 1024.0 / 48_000.0;
/// Правая сторона отстаёт от левой на четверть окна.
const SIDE_SHIFT: f64 = 0.25;
/// Запас задержки для интерполятора, отсчётов.
const LATENCY: f64 = (TAPS / 2) as f64;
/// Полюс смягчения верха на выходе хоруса при 48 кГц.
const SOFTEN: f64 = 0.7;

/// Хорус с ручками: сдвиг высоты двумя точками чтения. Точка идёт по окну задержек с постоянной
/// скоростью (отсюда расстройка), громкость её — треугольник: ноль на краях окна, полная посередине.
/// Вторая точка идёт на полокна дальше, и вместе их громкость всегда одна.
struct Doubler {
    rings: [Vec<f32>; 2],
    mask: usize,
    w: usize,
    table: &'static [[f32; TAPS]],
    /// Окно, отсчётов.
    window: f64,
    /// Место первой точки голоса в окне, 0…1.
    phase: [f64; VOICES],
    /// Расстройка сейчас и цель, центы.
    cents: f64,
    cents_target: f64,
    /// Громкость голосов сейчас и цели.
    gain: [f32; VOICES],
    gain_target: [f32; VOICES],
    /// Доля оставшегося пути ручек за такт.
    a: f64,
    /// Смягчение верха: полюс и прошлый выход сторон.
    soften: f32,
    last: [f32; 2],
    lp: Tone,
    quiet: usize,
}

enum Kind {
    Reverb(Box<Convolver>),
    Space(Box<Space>),
    Echo(Box<Echo>),
    Chorus(Box<Chorus>),
    Doubler(Box<Doubler>),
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
                let (fb, lowpass) = match (feedback, lowpass) {
                    (Some(fb), Some(hz)) => {
                        let tone = Tone::low(BUTTERWORTH, sample_rate, hz);
                        (fb as f32, EchoLowpass::Out(tone))
                    }
                    _ => {
                        let side = || Lowpass::new(sample_rate, ECHO_TONE_HZ, 1.0);
                        (ECHO_FEEDBACK, EchoLowpass::Loop([side(), side()]))
                    }
                };
                let echo = Echo {
                    lines: [vec![0.0; delay], vec![0.0; delay]],
                    w: 0,
                    fb,
                    fb_target: fb,
                    a: (-1.0 / (sample_rate * KNOB_SECONDS)).exp() as f32,
                    lowpass,
                    quiet: usize::MAX / 2,
                    asleep: true,
                };
                (Kind::Echo(Box::new(echo)), delay + QUANTUM)
            }
            EffectSpec::Chorus {
                detune: Some(detune),
                density: Some(density),
                lowpass: Some(hz),
            } => {
                let window = WINDOW * sample_rate;
                let longest = (window + LATENCY).ceil() as usize + TAPS;
                let size = (longest + QUANTUM).next_power_of_two();
                let mut doubler = Doubler {
                    rings: [vec![0.0; size], vec![0.0; size]],
                    mask: size - 1,
                    w: 0,
                    table: sinc_table(),
                    window,
                    phase: [0.25, 0.0],
                    cents: 0.0,
                    cents_target: 0.0,
                    gain: [0.0; VOICES],
                    gain_target: [0.0; VOICES],
                    a: (-(QUANTUM as f64) / (sample_rate * KNOB_SECONDS)).exp(),
                    soften: SOFTEN.powf(48_000.0 / sample_rate) as f32,
                    last: [0.0; 2],
                    lp: Tone::low(BUTTERWORTH, sample_rate, hz),
                    quiet: usize::MAX / 2,
                };
                doubler.tweak(detune, density, hz);
                doubler.cents = doubler.cents_target;
                doubler.gain = doubler.gain_target;
                (Kind::Doubler(Box::new(doubler)), longest + QUANTUM)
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
        matches!(&self.kind, Kind::Echo(e) if e.fb_target >= 1.0)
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
                Kind::Doubler(e),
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

    /// Один такт.
    pub fn process(&mut self, input: &Stereo, out: &mut Stereo) {
        let [l, r] = input;
        let half_sum = || -> [f32; QUANTUM] { std::array::from_fn(|i| 0.5 * (l[i] + r[i])) };
        let [out_l, out_r] = &mut *out;
        match &mut self.kind {
            Kind::Reverb(conv) => conv.process(&half_sum(), &mut [out_l, out_r]),
            Kind::Space(space) => space.process(&half_sum(), out),
            Kind::Echo(echo) => match echo.lowpass {
                EchoLowpass::Loop(_) => echo.process(&[half_sum(); 2], out),
                EchoLowpass::Out(_) => echo.process(input, out),
            },
            Kind::Chorus(chorus) => chorus.process(&half_sum(), out_l, out_r),
            Kind::Doubler(doubler) => doubler.process(input, out),
        }
        let loud = |x: &Stereo| x.iter().flatten().any(|v| v.abs() > TAIL_FLOOR);
        self.quiet = if loud(input) || loud(out) {
            0
        } else {
            self.quiet.saturating_add(QUANTUM)
        };
    }

    /// Хвост кончился: вход и выход молчат дольше своей задержки эффекта, и без нового звука на
    /// входе эффект громче −120 дБFS уже ничего не скажет.
    pub fn tail_done(&self) -> bool {
        self.quiet > self.tail_hold
    }
}

impl Echo {
    fn tweak(&mut self, feedback: f64, lowpass: f64) {
        self.fb_target = feedback as f32;
        if let EchoLowpass::Out(lp) = &mut self.lowpass {
            lp.set(lowpass);
        }
    }

    fn process(&mut self, input: &Stereo, out: &mut Stereo) {
        let len = self.lines[0].len();
        let steady = self.fb == self.fb_target;
        if self.quiet > len + QUANTUM && steady && input.iter().flatten().all(|&v| v == 0.0) {
            // в линиях одни нули: на выходе ноль
            if !self.asleep {
                for line in &mut self.lines {
                    line.fill(0.0);
                }
                match &mut self.lowpass {
                    EchoLowpass::Loop(sides) => sides.iter_mut().for_each(Lowpass::reset),
                    EchoLowpass::Out(lp) => lp.reset(),
                }
                self.asleep = true;
            }
            *out = [[0.0; QUANTUM]; 2];
            return;
        }
        self.asleep = false;
        let mut quiet = true;
        for i in 0..QUANTUM {
            if !steady {
                self.fb = self.fb_target + (self.fb - self.fb_target) * self.a;
            }
            for (side, line) in self.lines.iter_mut().enumerate() {
                // из линии — то, что вошло ровно `len` отсчётов назад; обратно — вход плюс повтор
                let mut y = line[self.w];
                if let EchoLowpass::Loop(sides) = &mut self.lowpass {
                    y = sides[side].tick(y);
                }
                let back = input[side][i] + y * self.fb;
                quiet &= back.abs() < 1e-30;
                line[self.w] = back;
                out[side][i] = y;
            }
            self.w += 1;
            if self.w == len {
                self.w = 0;
            }
        }
        if (self.fb - self.fb_target).abs() < 1e-7 {
            self.fb = self.fb_target;
        }
        match &mut self.lowpass {
            EchoLowpass::Loop(sides) => sides.iter_mut().for_each(Lowpass::flush),
            EchoLowpass::Out(lp) => lp.run(out),
        }
        self.quiet = if quiet {
            self.quiet.saturating_add(QUANTUM)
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

impl Doubler {
    fn tweak(&mut self, detune: f64, density: f64, lowpass: f64) {
        self.cents_target = detune;
        self.gain_target = [(1.0 - 0.3 * density) as f32, (0.7 * density) as f32];
        self.lp.set(lowpass);
    }

    fn process(&mut self, input: &Stereo, out: &mut Stereo) {
        for i in 0..QUANTUM {
            let at = (self.w + i) & self.mask;
            for (ring, x) in self.rings.iter_mut().zip(input) {
                ring[at] = x[i];
            }
        }
        self.quiet = if input.iter().flatten().all(|&v| v == 0.0) {
            self.quiet.saturating_add(QUANTUM)
        } else {
            0
        };
        // ручки за такт: расстройка — на весь такт (место точек в окне от неё не скачет), громкость
        // голосов — линейно по кадрам
        self.cents = self.cents_target + (self.cents - self.cents_target) * self.a;
        if (self.cents - self.cents_target).abs() < 1e-6 {
            self.cents = self.cents_target;
        }
        let from = self.gain;
        for (gain, target) in self.gain.iter_mut().zip(self.gain_target) {
            *gain = target + (*gain - target) * self.a as f32;
            if (*gain - target).abs() < 1e-6 {
                *gain = target;
            }
        }
        *out = [[0.0; QUANTUM]; 2];
        let asleep = self.quiet > self.mask + 1 + QUANTUM;
        for (voice, cents) in [self.cents, -self.cents].into_iter().enumerate() {
            // звук выше — задержка убывает: на столько отсчётов за отсчёт, на сколько голос быстрее
            let speed = (2f64.powf(cents / 1200.0) - 1.0) / self.window;
            let phase = self.phase[voice];
            self.phase[voice] = (phase - speed * QUANTUM as f64).rem_euclid(1.0);
            let (g0, g1) = (from[voice], self.gain[voice]);
            if asleep || (g0 == 0.0 && g1 == 0.0) {
                continue;
            }
            for (side, out) in out.iter_mut().enumerate() {
                for tap in [0.0, 0.5] {
                    let start = phase + SIDE_SHIFT * side as f64 + tap;
                    for (i, y) in out.iter_mut().enumerate() {
                        let p = (start - speed * i as f64).rem_euclid(1.0);
                        let fade = (1.0 - (2.0 * p - 1.0).abs()) as f32;
                        let gain = g0 + (g1 - g0) * (i as f32 / QUANTUM as f32);
                        *y += gain * fade * self.read(side, i, p * self.window + LATENCY);
                    }
                }
            }
        }
        self.w = (self.w + QUANTUM) & self.mask;
        for (out, last) in out.iter_mut().zip(&mut self.last) {
            for y in out.iter_mut() {
                *last = *y + self.soften * (*last - *y);
                *y = *last;
            }
            if last.abs() < 1e-30 {
                *last = 0.0;
            }
        }
        self.lp.run(out);
    }

    /// Вход стороны `side` с задержкой `d` отсчётов (дробной) от кадра `i` этого такта — оконный
    /// sinc по 16 точкам.
    #[inline]
    fn read(&self, side: usize, i: usize, d: f64) -> f32 {
        let whole = d as usize;
        let pos = (1.0 - (d - whole as f64)) * PHASES as f64;
        let p = (pos as usize).min(PHASES - 1);
        let blend = (pos - p as f64) as f32;
        let (r0, r1) = (&self.table[p], &self.table[p + 1]);
        // точки −7…8 вокруг отсчёта возраста `whole + 1`
        let base = (self.w + i).wrapping_sub(whole + 8);
        let ring = &self.rings[side];
        let mut acc = 0.0f32;
        for j in 0..TAPS {
            let h = r0[j] + blend * (r1[j] - r0[j]);
            acc += ring[base.wrapping_add(j) & self.mask] * h;
        }
        acc
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Прогнать стерео тактами; перед тактом с кадра `at` — новые ручки `spec`.
    fn run_stereo(
        fx: &mut FxProcessor,
        l: &[f32],
        r: &[f32],
        turns: &[(usize, EffectSpec)],
    ) -> (Vec<f32>, Vec<f32>) {
        let (mut out_l, mut out_r) = (Vec::new(), Vec::new());
        for at in (0..l.len()).step_by(QUANTUM) {
            for (_, spec) in turns.iter().filter(|t| t.0 == at) {
                fx.tweak(*spec);
            }
            let input = [l, r].map(|x| std::array::from_fn(|i| x.get(at + i).copied().unwrap_or(0.0)));
            let mut out = [[0.0; QUANTUM]; 2];
            fx.process(&input, &mut out);
            out_l.extend(out[0]);
            out_r.extend(out[1]);
        }
        out_l.truncate(l.len());
        out_r.truncate(l.len());
        (out_l, out_r)
    }

    /// Прогнать звук из середины: обе стороны одинаковы.
    fn run(fx: &mut FxProcessor, x: &[f32]) -> (Vec<f32>, Vec<f32>) {
        run_stereo(fx, x, x, &[])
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

    fn space(decay: f64) -> SpaceSpec {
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

    /// Размах тона `hz` в куске `y`.
    fn tone_in(y: &[f32], hz: f64) -> f64 {
        let (mut c, mut s) = (0.0f64, 0.0f64);
        for (i, &v) in y.iter().enumerate() {
            let ph = 2.0 * PI * hz * i as f64 / SR;
            c += v as f64 * ph.cos();
            s += v as f64 * ph.sin();
        }
        2.0 * (c * c + s * s).sqrt() / y.len() as f64
    }

    #[test]
    fn echo_hold_keeps_the_repeats_and_takes_new_sound() {
        // обратная связь 0,6; после первого повтора — удержание: повторы больше не тише, а новый
        // всплеск (3 кГц) ложится к ним; ручку назад на 0,3 — всё гаснет
        let d = 4800;
        let mut fx = FxProcessor::new(echo(0.1, 0.6, 22_050.0), SR);
        let mut x = sine(1000.0, 2400, 0.5);
        x.resize(24_000, 0.0);
        x.extend(sine(3000.0, 2400, 0.5));
        x.resize(2 * SR as usize, 0.0);
        let turns = [
            (7_296, echo(0.1, 1.0, 22_050.0)),
            (48_000, echo(0.1, 0.3, 22_050.0)),
        ];
        assert!(turns.iter().all(|t| t.0 % QUANTUM == 0));
        let (y, _) = run_stereo(&mut fx, &x, &x, &turns);
        let level = |k: usize, hz: f64| tone_in(&y[k * d + 240..k * d + 2160], hz);
        let held = level(4, 1000.0);
        for k in 5..10 {
            assert!((level(k, 1000.0) / held - 1.0).abs() < 1e-3, "повтор {k} не тише");
        }
        for k in 6..10 {
            let new = level(k, 3000.0);
            assert!((new - 0.5).abs() < 1e-3, "новый звук в повторе {k}: {new}");
        }
        // ручка назад: за 5 повторов тише на 0,3⁵ (−52 дБ), первый круг ручка ещё идёт
        assert!(level(16, 1000.0) < 0.01 * held);
    }

    #[test]
    fn echo_repeats_do_not_get_darker() {
        // LPF стоит после петли: у каждого повтора верха срезаны одинаково
        let mut fx = FxProcessor::new(echo(0.1, 0.5, 2_000.0), SR);
        let mut x: Vec<f32> = sine(500.0, 2400, 0.25);
        for (v, h) in x.iter_mut().zip(sine(8000.0, 2400, 0.25)) {
            *v += h;
        }
        x.resize(SR as usize, 0.0);
        let (y, _) = run(&mut fx, &x);
        let tilt = |k: usize| {
            let part = &y[k * 4800 + 240..k * 4800 + 2160];
            db(tone_in(part, 8000.0), tone_in(part, 500.0))
        };
        assert!((tilt(1) + 26.0).abs() < 2.0, "24 дБ за две октавы: {}", tilt(1));
        for k in 2..6 {
            assert!((tilt(k) - tilt(1)).abs() < 0.05, "повтор {k}: {}", tilt(k));
        }
    }

    #[test]
    fn sides_stay_apart_in_echo_and_chorus_and_meet_in_the_reverb() {
        let x = sine(700.0, 9600, 0.5);
        let silence = vec![0.0; x.len()];
        for spec in [echo(0.05, 0.4, 9_000.0), chorus(20.0, 0.7, 9_000.0)] {
            let (l, r) = run_stereo(&mut FxProcessor::new(spec, SR), &x, &silence, &[]);
            assert!(rms(&l) > 0.05, "{spec:?}");
            assert!(r.iter().all(|&v| v == 0.0), "справа ничего не играли: {spec:?}");
        }
        // реверб: слева или справа — одно и то же, из середины — на 6 дБ громче
        let hall = || FxProcessor::new(EffectSpec::Hall(space(0.5)), SR);
        let left = run_stereo(&mut hall(), &x, &silence, &[]);
        let right = run_stereo(&mut hall(), &silence, &x, &[]);
        let middle = run(&mut hall(), &x);
        assert_eq!(left, right);
        assert!((db(rms(&middle.0), rms(&left.0)) - 6.02).abs() < 0.01);
    }

    #[test]
    fn echo_knobs_turn_without_clicks() {
        // тон 500 Гц ровно в такт задержке (0,25 с = 125 периодов): обратная связь 0,3 → 0,8 и
        // LPF 20 кГц → 2 кГц на ходу
        let mut fx = FxProcessor::new(echo(0.25, 0.3, 20_000.0), SR);
        let x = sine(500.0, 2 * SR as usize, 0.25);
        let turn = 375 * QUANTUM;
        let (y, _) = run_stereo(&mut fx, &x, &x, &[(turn, echo(0.25, 0.8, 2_000.0))]);
        let before = (1..=8).map(|k| jerk(&y, turn - k * 2400)).fold(0.0f32, f32::max);
        for k in 0..8 {
            let after = jerk(&y, turn + k * 2400);
            assert!(after < 1.5 * before, "окно {k}: {after:e} против {before:e}");
        }
    }

    #[test]
    fn chorus_detune_is_steady_and_exact() {
        // один голос (плотность 0). На 937,5 Гц между точками чтения ровно 10 периодов: они звучат
        // в фазе, и слышен чистый тон, сдвинутый ровно на детюн — всё время, без качания
        let hz = 937.5;
        for cents in [30.0, -30.0, 100.0] {
            let mut fx = FxProcessor::new(chorus(cents, 0.0, 22_050.0), SR);
            let (l, r) = run(&mut fx, &sine(hz, 2 * SR as usize, 0.5));
            for y in [&l, &r] {
                let ups: Vec<f64> = (SR as usize / 2..y.len())
                    .filter(|&i| y[i - 1] < 0.0 && y[i] >= 0.0)
                    .map(|i| (i - 1) as f64 + (-y[i - 1] / (y[i] - y[i - 1])) as f64)
                    .collect();
                // высота по десяткам периодов
                for w in ups.windows(11) {
                    let got = 1200.0 * (10.0 * SR / (w[10] - w[0]) / hz).log2();
                    assert!((got - cents).abs() < 1.0, "детюн {cents}: {got:.2} цента");
                }
            }
        }
    }

    #[test]
    fn chorus_density_adds_the_second_voice() {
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
        // голоса складываются по мощности: 0,85² + 0,35² и 0,7² + 0,7²
        for (lv, want) in levels.iter().zip([0.0, -0.73, -0.09]) {
            let got = lv - levels[0];
            assert!((got - want).abs() < 0.2, "{got:.2} дБ вместо {want}");
        }
    }

    #[test]
    fn chorus_knobs_turn_without_clicks() {
        let mut fx = FxProcessor::new(chorus(10.0, 0.2, 20_000.0), SR);
        let x = sine(440.0, 2 * SR as usize, 0.5);
        let turn = 375 * QUANTUM;
        let (l, r) = run_stereo(&mut fx, &x, &x, &[(turn, chorus(-60.0, 1.0, 3_000.0))]);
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
        let hall = |decay: f64| EffectSpec::Hall(space(decay));
        assert!(hall(2.4).tweakable(&hall(0.3)), "время реверба — на ходу");
        assert!(
            !hall(2.4).tweakable(&EffectSpec::Room(space(2.4))),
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
        let s = space(2.0);
        for bad in [
            EffectSpec::Hall(SpaceSpec { decay: 0.0, ..s }),
            EffectSpec::Room(SpaceSpec { predelay: 1.5, ..s }),
            EffectSpec::Hall(SpaceSpec {
                lowpass: f64::NAN,
                ..s
            }),
            EffectSpec::Hall(SpaceSpec {
                bass: Some(30.0),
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
        let mut x = vec![0.0f32; 96_000];
        x[100] = 1.0;
        let (y, r) = run(&mut fx, &x);
        assert_eq!(y, r);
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
        assert!(e.asleep);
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
