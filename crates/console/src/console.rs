//! Пульт целиком. Путь звука — как у настоящего Ui24R (замер 22.12.2026):
//!
//! ```text
//! вход → канал (преамп…де-эссер) ─┬→ фейдер × мьют → панорама ─┬→ соло ─────────────────→ мастер
//!                                 │                            └→ посыл после фейдера ─┐
//!                                 └→ панорама → посыл до фейдера ──────────────────────┴→ шина FX, стерео
//! шина FX → эффект → возврат × мьют → соло → панорама → мастер
//! мастер → компрессор → 31 полоса EQ, HPF, LPF → фейдер × мьют × dim → выход
//! ```
//!
//! Посылы берутся после панорамы, поэтому шины эффектов стерео: дилей и хорус считают стороны
//! отдельно, а реверб берёт их сумму.
//!
//! [`Console`] живёт в звуковом потоке и считает такты по 128 кадров; [`ConsoleControl`] — в
//! обычном: принимает изменения ([`Change`]), строит эффекты, отдаёт метры и спектр.
//!
//! Когда на шине меняют эффект или его пресет, прежний эффект не обрывается: новый звук идёт уже
//! в новый эффект, а прежний доигрывает свой хвост через тот же возврат, соло и панораму шины.
//! Хвостов на шине бывает не больше двух: когда приходит второй, первый уходит за 20 мс.

use crate::fx::{EffectSpec, FxProcessor};
use crate::glide::Glide;
use crate::master::{CompTargets, MasterParams, MasterStrip, MasterUpdate, SLOTS};
use crate::pan;
use crate::rta::{Analyser, BANDS};
use crate::strip::{lin_to_db, Strip, StripMeter, StripParams, StripSettings, StripUpdate, Svf};
use crate::QUANTUM;
use rtrb::{Consumer, Producer, RingBuffer};
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::fmt;

/// Входных каналов у пульта.
pub const CHANNELS: usize = 24;
/// Шин эффектов.
pub const FX_BUSES: usize = 4;
/// Наибольшее линейное усиление фейдера, посыла и мастера (+24 дБ): с запасом над +10 дБ Ui24R.
const MAX_GAIN: f64 = 16.0;
/// Сколько прежних эффектов шины доигрывают хвосты одновременно.
const SPILLS: usize = 2;
/// За сколько уходит хвост, когда ему нужно освободить место, секунды.
const SPILL_FADE: f64 = 0.02;
/// Тишина на вход эффекту, который доигрывает хвост.
const SILENCE: [f32; QUANTUM] = [0.0; QUANTUM];

/// Одно изменение на пульте. Цель одна: канал `ch` (с `send` — его посыл на шину), шина эффекта
/// `fx`, мастер (`master` — его фейдер, `masterStrip` — его EQ и компрессор) или точка RTA. Чего
/// нет — не меняется.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Change {
    /// Канал, с нуля.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ch: Option<usize>,
    /// Шина эффекта, с нуля; вместе с `ch` пишется как `send`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fx: Option<usize>,
    /// Посыл канала `ch` на шину с этим номером.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub send: Option<usize>,
    /// Фейдер канала или возврата шины, линейный множитель.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fader: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mute: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub solo: Option<bool>,
    /// Панорама, −1 (лево) … 1 (право).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pan: Option<f64>,
    /// Уровень посыла, линейный множитель (0 — посыл закрыт или заглушен).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub level: Option<f64>,
    /// Посыл после фейдера (иначе до).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub post: Option<bool>,
    /// Обработка канала.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub strip: Option<StripUpdate>,
    /// Эффект на шине.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub effect: Option<EffectSpec>,
    /// Мастер: итоговый линейный множитель (фейдер × мьют × dim).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub master: Option<f64>,
    /// Обработка мастера: графический EQ, HPF, LPF и компрессор (с 0.1.0-beta.7).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub master_strip: Option<MasterUpdate>,
    /// Точка RTA: `"i.7"` — канал 8 после обработки, `"f.0"` — выход эффекта шины 1, `"m"` —
    /// мастер до фейдера, `""` — выключить.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rta: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChangeError(pub String);

impl fmt::Display for ChangeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ChangeError {}

fn err<T>(text: impl Into<String>) -> Result<T, ChangeError> {
    Err(ChangeError(text.into()))
}

fn gain(name: &str, v: f64) -> Result<f32, ChangeError> {
    if !v.is_finite() || v < 0.0 {
        return err(format!("{name}: нужен множитель от 0, пришло {v}"));
    }
    Ok(v.min(MAX_GAIN) as f32)
}

fn pan_value(v: f64) -> Result<f32, ChangeError> {
    if !v.is_finite() {
        return err(format!("pan: нужно число от −1 до 1, пришло {v}"));
    }
    Ok(v.clamp(-1.0, 1.0) as f32)
}

/// Параметр с плавным ходом.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Param {
    Fader(usize),
    Solo(usize),
    /// Множитель стороны (0 — левая, 1 — правая) после панорамы.
    Pan(usize, usize),
    /// Посыл канала на шину: до фейдера.
    SendPre(usize, usize),
    /// Посыл канала на шину: после фейдера.
    SendPost(usize, usize),
    Return(usize),
    BusSolo(usize),
    BusPan(usize, usize),
    Master,
}

/// Откуда RTA берёт звук.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tap {
    Channel(usize),
    Bus(usize),
    Master,
}

// Настройки канала идут по значению, без Box: иначе звуковой поток освобождал бы память на каждом
// движении ручки EQ. Очередь от этого крупнее (около 2 МБ на 4096 команд), зато без аллокатора.
#[allow(clippy::large_enum_variant)]
enum Command {
    Strip(usize, StripSettings),
    Param(Param, f32),
    Effect(usize, FxProcessor),
    /// Новые ручки эффекта шины на ходу (тот же эффект, см. [`EffectSpec::tweakable`]).
    Tweak(usize, EffectSpec),
    Rta(Option<Tap>),
    /// Гнездо фильтра мастера: сторона, гнездо (срезы, за ними полосы EQ), цель.
    MasterFilter(usize, usize, Option<Svf>),
    /// EQ мастера работает (иначе обход).
    MasterEq(bool),
    MasterComp(CompTargets),
}

/// Метры всего пульта за последнее окно (около 50 мс).
#[derive(Debug, Clone, Copy)]
pub struct MeterFrame {
    pub inputs: [StripMeter; CHANNELS],
    /// Шины эффектов: выход эффекта L, R и после возврата L, R, дБFS.
    pub fx: [[f64; 4]; FX_BUSES],
    /// Мастер: до обработки и фейдера L, R и после фейдера L, R, дБFS.
    pub master: [f64; 4],
    /// Наибольшее сжатие компрессора мастера за окно, дБ (≥ 0).
    pub master_gr: f64,
}

impl Default for MeterFrame {
    fn default() -> Self {
        MeterFrame {
            inputs: [StripMeter::default(); CHANNELS],
            fx: [[-200.0; 4]; FX_BUSES],
            master: [-200.0; 4],
            master_gr: 0.0,
        }
    }
}

/// Пиковый метр стерео-шины, как `MeterProcessor`: пик L/R раз в окно.
#[derive(Debug, Clone)]
struct PeakMeter {
    every: i64,
    left: i64,
    pl: f64,
    pr: f64,
    last: [f64; 2],
}

impl PeakMeter {
    fn new(every: i64) -> PeakMeter {
        PeakMeter {
            every,
            left: every,
            pl: 0.0,
            pr: 0.0,
            last: [-200.0; 2],
        }
    }

    fn feed(&mut self, l: &[f32], r: &[f32]) {
        self.peak(l, r);
        self.tick(l.len());
    }

    /// Учесть пик, не сдвигая окно.
    fn peak(&mut self, l: &[f32], r: &[f32]) {
        for (&a, &b) in l.iter().zip(r) {
            let a = a.abs() as f64;
            if a > self.pl {
                self.pl = a;
            }
            let b = b.abs() as f64;
            if b > self.pr {
                self.pr = b;
            }
        }
    }

    /// Такт тишины.
    fn tick(&mut self, n: usize) {
        self.left -= n as i64;
        if self.left <= 0 {
            self.left = self.every;
            self.last = [lin_to_db(self.pl), lin_to_db(self.pr)];
            self.pl = 0.0;
            self.pr = 0.0;
        }
    }
}

struct ChannelMix {
    fader: Glide,
    solo: Glide,
    /// Множители сторон после панорамы.
    pan: [Glide; 2],
    /// На каждую шину: до фейдера и после (один из двух — ноль).
    sends: [[Glide; 2]; FX_BUSES],
}

/// Множители ручки на такт: одно число на весь такт или своё у каждого кадра, пока ручка в ходу.
enum Gains<'a> {
    Same(f32),
    Each(&'a Buf),
}

impl<'a> Gains<'a> {
    fn take(knob: &mut Glide, scratch: &'a mut Buf) -> Gains<'a> {
        if knob.steady() {
            Gains::Same(knob.value())
        } else {
            knob.fill(scratch);
            Gains::Each(scratch)
        }
    }

    /// Закрыто наглухо: на выходе нули.
    fn shut(&self) -> bool {
        matches!(self, Gains::Same(v) if *v == 0.0)
    }

    /// `out = input × множитель`.
    fn scale(&self, input: &[f32], out: &mut [f32]) {
        match self {
            Gains::Same(v) => {
                for (o, &x) in out.iter_mut().zip(input) {
                    *o = x * v;
                }
            }
            Gains::Each(vs) => {
                for ((o, &x), &v) in out.iter_mut().zip(input).zip(vs.iter()) {
                    *o = x * v;
                }
            }
        }
    }

    /// `acc += input × множитель`.
    fn add(&self, input: &[f32], acc: &mut [f32]) {
        match self {
            Gains::Same(v) => {
                for (a, &x) in acc.iter_mut().zip(input) {
                    *a += x * v;
                }
            }
            Gains::Each(vs) => {
                for ((a, &x), &v) in acc.iter_mut().zip(input).zip(vs.iter()) {
                    *a += x * v;
                }
            }
        }
    }
}

/// Путь шины к мастеру: возврат × мьют → соло → панорама (баланс сторон).
struct BusReturn {
    ret: Glide,
    solo: Glide,
    pan: [Glide; 2],
}

impl BusReturn {
    /// Провести выход эффекта `wet` на месте к сведению `mix`. `true` — после соло звук есть
    /// (он остался в `wet`, для метра); время ручек идёт в любом случае.
    fn route(&mut self, wet: &mut [Buf; 2], scratch: &mut Buf, mix: &mut [Buf; 2]) -> bool {
        let mut live = wet.iter().flatten().any(|&v| v != 0.0);
        for knob in [&mut self.ret, &mut self.solo] {
            if !live {
                knob.skip(QUANTUM);
                continue;
            }
            let gains = Gains::take(knob, scratch);
            live = !gains.shut();
            for x in wet.iter_mut() {
                let dry = *x;
                gains.scale(&dry, x);
            }
        }
        for ((knob, x), mix) in self.pan.iter_mut().zip(wet.iter()).zip(mix) {
            if live {
                Gains::take(knob, scratch).add(x, mix);
            } else {
                knob.skip(QUANTUM);
            }
        }
        live
    }
}

/// Прежний эффект шины: на вход ему ничего не идёт, он доигрывает хвост.
struct Spill {
    fx: FxProcessor,
    /// Уход хвоста: сколько кадров прошло и сколько всего, если уход начался.
    fade: Option<(usize, usize)>,
}

impl Spill {
    /// Хвост кончился сам или ушёл совсем.
    fn over(&self) -> bool {
        self.fx.tail_done() || matches!(self.fade, Some((done, total)) if done >= total)
    }

    /// Уход хвоста по плавной ступеньке `1 − p²(3 − 2p)`: без щелчка.
    fn fade_out(&mut self, [l, r]: &mut [Buf; 2]) {
        let Some((done, total)) = &mut self.fade else {
            return;
        };
        for (a, b) in l.iter_mut().zip(r.iter_mut()) {
            let p = (*done as f64 / *total as f64).min(1.0);
            let g = (1.0 - p * p * (3.0 - 2.0 * p)) as f32;
            *a *= g;
            *b *= g;
            *done += 1;
        }
    }
}

struct FxBus {
    fx: FxProcessor,
    /// Прежние эффекты, старший первым.
    spill: [Option<Spill>; SPILLS],
    out: BusReturn,
    meter_pre: PeakMeter,
    meter_post: PeakMeter,
}

impl FxBus {
    /// Есть ли куда деть прежний эффект, если его хвост ещё звучит.
    fn has_room(&self) -> bool {
        self.fx.tail_done() || self.spill.iter().any(Option::is_none)
    }

    /// Прежний эффект доигрывает хвост рядом с новым; если хвостов стало два, старший уходит.
    /// Дилей на удержании повторов сам не замолчит: он уходит сразу, за те же 20 мс.
    fn spill_tail(&mut self, fx: FxProcessor, fade_frames: usize) {
        if self.spill[0].is_none() {
            self.spill.swap(0, 1);
        }
        let slot = if self.spill[0].is_none() { 0 } else { 1 };
        debug_assert!(self.spill[slot].is_none(), "место проверил drain_commands");
        let fade = fx.endless().then_some((0, fade_frames));
        self.spill[slot] = Some(Spill { fx, fade });
        if slot == 1 {
            if let Some(older) = &mut self.spill[0] {
                older.fade.get_or_insert((0, fade_frames));
            }
        }
    }
}

type Buf = [f32; QUANTUM];

/// Пульт в звуковом потоке.
pub struct Console {
    strips: Vec<Strip>,
    chans: Vec<ChannelMix>,
    buses: Vec<FxBus>,
    master: Glide,
    master_strip: MasterStrip,
    master_gr: f64,
    master_pre: PeakMeter,
    master_post: PeakMeter,
    tap: Option<Tap>,
    commands: Consumer<Command>,
    trash: Producer<FxProcessor>,
    /// Эффект, который ещё не удалось вернуть управляющему потоку (очередь была полна).
    retired: Vec<FxProcessor>,
    /// Кадров в уходе хвоста.
    fade_frames: usize,
    meters: Producer<MeterFrame>,
    rta: Producer<f32>,
    bus_in: [[Buf; 2]; FX_BUSES],
    mix: [Buf; 2],
}

/// Управление пультом из обычного потока.
pub struct ConsoleControl {
    rate: f64,
    chans: Vec<ChannelState>,
    buses: Vec<BusState>,
    master: f64,
    master_strip: MasterParams,
    /// Последние отправленные цели фильтров мастера и его компрессора.
    master_filters: [[Option<Svf>; SLOTS]; 2],
    master_eq: bool,
    master_comp: Option<CompTargets>,
    tap: Option<Tap>,
    /// Последняя отправленная цель каждого параметра.
    sent: std::collections::HashMap<Param, f32>,
    commands: Producer<Command>,
    pending: VecDeque<Command>,
    trash: Consumer<FxProcessor>,
    meters_rx: Consumer<MeterFrame>,
    last: MeterFrame,
    rta_rx: Consumer<f32>,
    analyser: Analyser,
}

#[derive(Debug, Clone, Copy)]
struct SendState {
    level: f64,
    post: bool,
}

#[derive(Debug, Clone)]
struct ChannelState {
    fader: f64,
    mute: bool,
    solo: bool,
    pan: f64,
    sends: [SendState; FX_BUSES],
    strip: StripParams,
}

#[derive(Debug, Clone)]
struct BusState {
    fader: f64,
    mute: bool,
    solo: bool,
    pan: f64,
    /// Эффект с последними ручками.
    effect: EffectSpec,
    /// Под какие числа эффект построен: ручки дальше только подкручивают его.
    built: EffectSpec,
}

/// Создать пульт для частоты `sample_rate`. Эффекты на шинах — большой зал, как у браузера, пока
/// приложение не пришлёт свои; фейдеры каналов внизу, возвраты и мастер на 0 дБ (как у только что
/// созданных узлов Web Audio).
pub fn new_console(sample_rate: u32) -> (Console, ConsoleControl) {
    let rate = sample_rate as f64;
    let (command_tx, command_rx) = RingBuffer::new(4096);
    let (trash_tx, trash_rx) = RingBuffer::new(16);
    let (meter_tx, meter_rx) = RingBuffer::new(8);
    let (rta_tx, rta_rx) = RingBuffer::new(16384);
    let every = ((rate / 20.0).round() as i64).max(QUANTUM as i64);
    let glide = |v: f32| Glide::new(v, rate);
    let console = Console {
        strips: (0..CHANNELS).map(|_| Strip::new(rate)).collect(),
        chans: (0..CHANNELS)
            .map(|_| ChannelMix {
                fader: glide(0.0),
                solo: glide(1.0),
                pan: [glide(1.0), glide(1.0)],
                sends: std::array::from_fn(|_| [glide(0.0), glide(0.0)]),
            })
            .collect(),
        buses: (0..FX_BUSES)
            .map(|_| FxBus {
                fx: FxProcessor::new(EffectSpec::DEFAULT, rate),
                spill: [None, None],
                out: BusReturn {
                    ret: glide(1.0),
                    solo: glide(1.0),
                    pan: [glide(1.0), glide(1.0)],
                },
                meter_pre: PeakMeter::new(every),
                meter_post: PeakMeter::new(every),
            })
            .collect(),
        master: glide(1.0),
        master_strip: MasterStrip::new(rate),
        master_gr: 0.0,
        master_pre: PeakMeter::new(every),
        master_post: PeakMeter::new(every),
        tap: None,
        commands: command_rx,
        trash: trash_tx,
        retired: Vec::with_capacity(FX_BUSES * 4),
        fade_frames: ((rate * SPILL_FADE).round() as usize).max(1),
        meters: meter_tx,
        rta: rta_tx,
        bus_in: [[[0.0; QUANTUM]; 2]; FX_BUSES],
        mix: [[0.0; QUANTUM]; 2],
    };
    let control = ConsoleControl {
        rate,
        chans: (0..CHANNELS)
            .map(|_| ChannelState {
                fader: 0.0,
                mute: true,
                solo: false,
                pan: 0.0,
                sends: [SendState {
                    level: 0.0,
                    post: true,
                }; FX_BUSES],
                strip: StripParams::default(),
            })
            .collect(),
        buses: (0..FX_BUSES)
            .map(|_| BusState {
                fader: 1.0,
                mute: false,
                solo: false,
                pan: 0.0,
                effect: EffectSpec::DEFAULT,
                built: EffectSpec::DEFAULT,
            })
            .collect(),
        master: 1.0,
        master_strip: MasterParams::default(),
        master_filters: [[None; SLOTS]; 2],
        master_eq: true,
        master_comp: None,
        tap: None,
        sent: Default::default(),
        commands: command_tx,
        pending: VecDeque::new(),
        trash: trash_rx,
        meters_rx: meter_rx,
        last: MeterFrame::default(),
        rta_rx,
        analyser: Analyser::new(rate),
    };
    (console, control)
}

impl ChannelMix {
    /// Звук канала после обработки — к посылам `bus_in` и сведению `mix`.
    fn route(&mut self, dsp: &Buf, bus_in: &mut [[Buf; 2]; FX_BUSES], mix: &mut [Buf; 2]) {
        let (mut fader, mut solo, mut send) = ([0.0; QUANTUM], [0.0; QUANTUM], [0.0; QUANTUM]);
        let mut pans = [[0.0; QUANTUM]; 2];
        let fader = Gains::take(&mut self.fader, &mut fader);
        let solo = Gains::take(&mut self.solo, &mut solo);
        let mut post = [0.0; QUANTUM];
        fader.scale(dsp, &mut post);
        let [scratch_l, scratch_r] = &mut pans;
        let [pan_l, pan_r] = &mut self.pan;
        let pan = [Gains::take(pan_l, scratch_l), Gains::take(pan_r, scratch_r)];
        // после панорамы: звук до фейдера и после
        for (from, x, shut) in [(0, dsp, false), (1, &post, fader.shut())] {
            let mut sides: Option<[Buf; 2]> = None;
            let mut panned = || {
                let mut out = [[0.0; QUANTUM]; 2];
                for (pan, out) in pan.iter().zip(&mut out) {
                    pan.scale(x, out);
                }
                out
            };
            for (sends, bus) in self.sends.iter_mut().zip(bus_in.iter_mut()) {
                let send = Gains::take(&mut sends[from], &mut send);
                if shut || send.shut() {
                    continue;
                }
                let sides = sides.get_or_insert_with(&mut panned);
                for (x, acc) in sides.iter().zip(bus.iter_mut()) {
                    send.add(x, acc);
                }
            }
            if from == 1 && !shut && !solo.shut() {
                let sides = sides.get_or_insert_with(&mut panned);
                for (x, acc) in sides.iter().zip(mix.iter_mut()) {
                    solo.add(x, acc);
                }
            }
        }
    }

    /// На выходе канала нули: всё, что за ним, тоже нули; время ручек идёт.
    fn skip(&mut self) {
        let knobs = [&mut self.fader, &mut self.solo].into_iter();
        for knob in knobs.chain(&mut self.pan).chain(self.sends.iter_mut().flatten()) {
            knob.skip(QUANTUM);
        }
    }
}

impl Console {
    fn glide(&mut self, p: Param) -> &mut Glide {
        match p {
            Param::Fader(n) => &mut self.chans[n].fader,
            Param::Solo(n) => &mut self.chans[n].solo,
            Param::Pan(n, side) => &mut self.chans[n].pan[side],
            Param::SendPre(n, k) => &mut self.chans[n].sends[k][0],
            Param::SendPost(n, k) => &mut self.chans[n].sends[k][1],
            Param::Return(k) => &mut self.buses[k].out.ret,
            Param::BusSolo(k) => &mut self.buses[k].out.solo,
            Param::BusPan(k, side) => &mut self.buses[k].out.pan[side],
            Param::Master => &mut self.master,
        }
    }

    fn drain_commands(&mut self) {
        self.retire_tails();
        self.return_garbage();
        while let Ok(command) = self.commands.peek() {
            // старый эффект некуда деть, пока управляющий поток не заберёт прежние (расти
            // `retired` здесь не может, это аллокация) или пока на шине два хвоста (старший
            // уходит за 20 мс): смена подождёт следующего такта
            if let Command::Effect(k, _) = command {
                if self.retired.len() == self.retired.capacity() || !self.buses[*k].has_room() {
                    break;
                }
            }
            let Ok(command) = self.commands.pop() else { break };
            match command {
                Command::Strip(n, s) => self.strips[n].configure(&s),
                Command::Param(p, v) => self.glide(p).set(v),
                Command::Effect(k, fx) => {
                    let bus = &mut self.buses[k];
                    let old = std::mem::replace(&mut bus.fx, fx);
                    if old.tail_done() {
                        self.retired.push(old);
                        self.return_garbage();
                    } else {
                        bus.spill_tail(old, self.fade_frames);
                    }
                }
                Command::Tweak(k, spec) => self.buses[k].fx.tweak(spec),
                Command::Rta(tap) => self.tap = tap,
                Command::MasterFilter(side, slot, target) => self.master_strip.set_filter(side, slot, target),
                Command::MasterEq(on) => self.master_strip.set_eq(on),
                Command::MasterComp(t) => self.master_strip.set_comp(t),
            }
        }
    }

    /// Доигравшие хвосты — в `retired` (если там есть место), оставшиеся — старший первым.
    fn retire_tails(&mut self) {
        for bus in &mut self.buses {
            for slot in &mut bus.spill {
                if self.retired.len() < self.retired.capacity() && slot.as_ref().is_some_and(Spill::over) {
                    if let Some(done) = slot.take() {
                        self.retired.push(done.fx);
                    }
                }
            }
            if bus.spill[0].is_none() {
                bus.spill.swap(0, 1);
            }
        }
    }

    /// Старые эффекты освобождает управляющий поток: память здесь не отдаём.
    fn return_garbage(&mut self) {
        while let Some(old) = self.retired.pop() {
            if let Err(rtrb::PushError::Full(old)) = self.trash.push(old) {
                self.retired.push(old);
                break;
            }
        }
    }

    fn tap_push(&mut self, l: &[f32], r: Option<&[f32]>) {
        if let Ok(chunk) = self.rta.write_chunk_uninit(QUANTUM) {
            match r {
                // сведение стерео в моно, как у AnalyserNode
                Some(r) => chunk.fill_from_iter(l.iter().zip(r).map(|(&a, &b)| 0.5 * (a + b))),
                None => chunk.fill_from_iter(l.iter().copied()),
            };
        }
    }

    /// Один такт обработки: по `QUANTUM` кадров на каждый вход и на выход.
    ///
    /// `inputs[n]` — сэмплы канала `n` или `None`, если к каналу ничего не подключено: у канала
    /// нет стема или транспорт стоит. Тогда, как в браузере, обработка канала замирает (выход —
    /// тишина), а эффекты и мастер продолжают звучать хвостами.
    pub fn process(&mut self, inputs: &[Option<&[f32]>], out_l: &mut [f32], out_r: &mut [f32]) {
        debug_assert!(out_l.len() == QUANTUM && out_r.len() == QUANTUM);
        self.drain_commands();
        self.mix = [[0.0; QUANTUM]; 2];
        self.bus_in = [[[0.0; QUANTUM]; 2]; FX_BUSES];

        for n in 0..CHANNELS {
            let input = inputs.get(n).copied().flatten();
            let mut dsp: Buf = [0.0; QUANTUM];
            let any = self.strips[n].process(input, &mut dsp);
            if self.tap == Some(Tap::Channel(n)) {
                self.tap_push(&dsp, None);
            }
            if any {
                self.chans[n].route(&dsp, &mut self.bus_in, &mut self.mix);
            } else {
                self.chans[n].skip();
            }
        }

        for k in 0..FX_BUSES {
            let bus = &mut self.buses[k];
            let mut wet = [[0.0f32; QUANTUM]; 2];
            bus.fx.process(&self.bus_in[k], &mut wet);
            // хвосты прежних эффектов идут тем же возвратом
            for spill in bus.spill.iter_mut().flatten() {
                if spill.over() {
                    continue;
                }
                let mut tail = [[0.0f32; QUANTUM]; 2];
                spill.fx.process(&[SILENCE; 2], &mut tail);
                spill.fade_out(&mut tail);
                for (a, b) in wet.iter_mut().flatten().zip(tail.iter().flatten()) {
                    *a += b;
                }
            }
            bus.meter_pre.feed(&wet[0], &wet[1]);
            if self.tap == Some(Tap::Bus(k)) {
                self.tap_push(&wet[0], Some(&wet[1]));
            }
            let bus = &mut self.buses[k];
            let mut scratch = [0.0f32; QUANTUM];
            if bus.out.route(&mut wet, &mut scratch, &mut self.mix) {
                bus.meter_post.feed(&wet[0], &wet[1]);
            } else {
                bus.meter_post.tick(QUANTUM);
            }
        }

        self.master_pre.feed(&self.mix[0], &self.mix[1]);
        let [mix_l, mix_r] = &mut self.mix;
        let gr = self.master_strip.process(mix_l, mix_r);
        self.master_gr = self.master_gr.max(gr);
        if self.tap == Some(Tap::Master) {
            let [l, r] = self.mix;
            self.tap_push(&l, Some(&r));
        }
        let mut scratch = [0.0f32; QUANTUM];
        let master = Gains::take(&mut self.master, &mut scratch);
        master.scale(&self.mix[0], out_l);
        master.scale(&self.mix[1], out_r);
        let before = self.master_post.left;
        self.master_post.feed(out_l, out_r);
        if self.master_post.left > before {
            // окно метров кончилось (у всех метров оно одно и то же): отдать кадр метров
            let mut frame = MeterFrame::default();
            for (m, s) in frame.inputs.iter_mut().zip(&self.strips) {
                *m = s.meter();
            }
            for (m, b) in frame.fx.iter_mut().zip(&self.buses) {
                *m = [
                    b.meter_pre.last[0],
                    b.meter_pre.last[1],
                    b.meter_post.last[0],
                    b.meter_post.last[1],
                ];
            }
            frame.master = [
                self.master_pre.last[0],
                self.master_pre.last[1],
                self.master_post.last[0],
                self.master_post.last[1],
            ];
            frame.master_gr = self.master_gr;
            self.master_gr = 0.0;
            let _ = self.meters.push(frame);
        }
    }
}

/// Метры в формате сообщения `engine-meters` страницы ученика.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct EngineMeters {
    /// На канал: пик до обработки, после, после фейдера (дБFS), сжатие 0…1 (1 = 20 дБ), гейт
    /// закрывался (0/1), вход и выход динамики (дБFS), на сколько де-эссер приглушал середину своей
    /// полосы 0…1 (1 = 20 дБ, с 0.1.0-beta.9).
    pub inputs: Vec<[f64; 8]>,
    /// На шину эффекта: выход эффекта L, R и после возврата L, R.
    pub fx: Vec<[f64; 4]>,
    /// Мастер: до обработки и фейдера L, R и после фейдера L, R (дБFS), сжатие компрессора мастера
    /// 0…1 (1 = 20 дБ, с 0.1.0-beta.7).
    pub master: [f64; 5],
}

/// Округление как `Math.round` в JavaScript (половина — вверх).
fn js_round(v: f64) -> f64 {
    (v + 0.5).floor()
}

/// Как `r1` в `audio.ts`: до десятой, −200 — тишина.
fn r1(v: f64) -> f64 {
    if v <= -199.0 {
        -200.0
    } else {
        js_round(v * 10.0) / 10.0
    }
}

/// Сжатие в дБ → доля от 20 дБ, 0…1, до сотой.
fn r20(db: f64) -> f64 {
    (js_round(db / 20.0 * 100.0) / 100.0).min(1.0)
}

impl ConsoleControl {
    pub fn sample_rate(&self) -> f64 {
        self.rate
    }

    fn send(&mut self, command: Command) {
        // звукового пульта больше нет (карта закрыта): состояние помним, команды не копим —
        // новый пульт получит всё сразу (`rebuild`)
        if self.commands.is_abandoned() {
            return;
        }
        let command = if self.pending.is_empty() {
            match self.commands.push(command) {
                Ok(()) => None,
                Err(rtrb::PushError::Full(c)) => Some(c),
            }
        } else {
            Some(command)
        };
        self.pending.extend(command);
    }

    /// Дослать команды, которые не влезли в очередь (звуковой поток не забирал их).
    /// Возвращает, сколько ещё ждёт.
    pub fn flush(&mut self) -> usize {
        if self.commands.is_abandoned() {
            self.pending.clear();
        }
        while let Some(c) = self.pending.pop_front() {
            if let Err(rtrb::PushError::Full(c)) = self.commands.push(c) {
                self.pending.push_front(c);
                break;
            }
        }
        self.pending.len()
    }

    fn param(&mut self, p: Param, v: f32) {
        if self.sent.get(&p) == Some(&v) {
            return;
        }
        self.sent.insert(p, v);
        self.send(Command::Param(p, v));
    }

    /// Панорама — множителями сторон.
    fn send_pan(&mut self, side: impl Fn(usize) -> Param, pan: f32) {
        for (k, v) in pan::sides(pan).into_iter().enumerate() {
            self.param(side(k), v);
        }
    }

    /// Цели мастера звуковому потоку: только то, что сменилось.
    fn send_master(&mut self) {
        let p = self.master_strip;
        for side in 0..2 {
            let targets = p.filters(side, self.rate);
            for (slot, t) in targets.into_iter().enumerate() {
                if self.master_filters[side][slot] != t {
                    self.master_filters[side][slot] = t;
                    self.send(Command::MasterFilter(side, slot, t));
                }
            }
        }
        if self.master_eq != p.eq_on {
            self.master_eq = p.eq_on;
            self.send(Command::MasterEq(p.eq_on));
        }
        let comp = p.comp_targets(self.rate);
        if self.master_comp != Some(comp) {
            self.master_comp = Some(comp);
            self.send(Command::MasterComp(comp));
        }
    }

    fn update_solo(&mut self) {
        let any = self.chans.iter().any(|c| c.solo) || self.buses.iter().any(|b| b.solo);
        for n in 0..CHANNELS {
            let v = if any && !self.chans[n].solo { 0.0 } else { 1.0 };
            self.param(Param::Solo(n), v);
        }
        for k in 0..FX_BUSES {
            let v = if any && !self.buses[k].solo { 0.0 } else { 1.0 };
            self.param(Param::BusSolo(k), v);
        }
    }

    /// Применить изменение. Ошибка — изменение не применено ни в какой части.
    pub fn apply(&mut self, c: &Change) -> Result<(), ChangeError> {
        let targets = [
            c.ch.is_some(),
            c.fx.is_some() && c.ch.is_none(),
            c.master.is_some(),
            c.master_strip.is_some(),
            c.rta.is_some(),
        ];
        if targets.iter().filter(|&&t| t).count() != 1 {
            return err("в изменении должно быть что-то одно: ch, fx, master, masterStrip или rta");
        }
        if let Some(n) = c.ch {
            if n >= CHANNELS {
                return err(format!("канала {n} нет: каналы 0…{}", CHANNELS - 1));
            }
            if c.fx.is_some() || c.effect.is_some() || c.master.is_some() {
                return err("у канала нет fx, effect и master");
            }
            if let Some(k) = c.send {
                if k >= FX_BUSES {
                    return err(format!("шины {k} нет: шины 0…{}", FX_BUSES - 1));
                }
                if c.fader.is_some()
                    || c.mute.is_some()
                    || c.solo.is_some()
                    || c.pan.is_some()
                    || c.strip.is_some()
                {
                    return err("у посыла есть только level и post");
                }
                let level = c.level.map(|v| gain("level", v)).transpose()?;
                let s = &mut self.chans[n].sends[k];
                if let Some(level) = c.level.filter(|_| level.is_some()) {
                    s.level = level.min(MAX_GAIN);
                }
                if let Some(post) = c.post {
                    s.post = post;
                }
                let (lin, post) = (s.level as f32, s.post);
                self.param(Param::SendPre(n, k), if post { 0.0 } else { lin });
                self.param(Param::SendPost(n, k), if post { lin } else { 0.0 });
                return Ok(());
            }
            if c.level.is_some() || c.post.is_some() {
                return err("level и post — у посыла: укажи send");
            }
            let fader = c.fader.map(|v| gain("fader", v)).transpose()?;
            let pan = c.pan.map(pan_value).transpose()?;
            let ch = &mut self.chans[n];
            if fader.is_some() || c.mute.is_some() {
                if let Some(v) = c.fader {
                    ch.fader = v.min(MAX_GAIN);
                }
                if let Some(m) = c.mute {
                    ch.mute = m;
                }
                let v = if ch.mute { 0.0 } else { ch.fader as f32 };
                self.param(Param::Fader(n), v);
            }
            if let (Some(p), Some(v)) = (pan, c.pan) {
                self.chans[n].pan = v;
                self.send_pan(|side| Param::Pan(n, side), p);
            }
            if let Some(u) = &c.strip {
                let ch = &mut self.chans[n];
                if ch.strip.update(u) {
                    let s = ch.strip.settings(self.rate);
                    self.send(Command::Strip(n, s));
                }
            }
            if let Some(solo) = c.solo {
                self.chans[n].solo = solo;
                self.update_solo();
            }
            return Ok(());
        }
        if let Some(k) = c.fx {
            if k >= FX_BUSES {
                return err(format!("шины {k} нет: шины 0…{}", FX_BUSES - 1));
            }
            if c.send.is_some() || c.level.is_some() || c.post.is_some() || c.strip.is_some() {
                return err("у шины нет send, level, post и strip");
            }
            let fader = c.fader.map(|v| gain("fader", v)).transpose()?;
            let pan = c.pan.map(pan_value).transpose()?;
            if let Some(spec) = &c.effect {
                spec.check().map_err(ChangeError)?;
            }
            let bus = &mut self.buses[k];
            if fader.is_some() || c.mute.is_some() {
                if let Some(v) = c.fader {
                    bus.fader = v.min(MAX_GAIN);
                }
                if let Some(m) = c.mute {
                    bus.mute = m;
                }
                let v = if bus.mute { 0.0 } else { bus.fader as f32 };
                self.param(Param::Return(k), v);
            }
            if let (Some(p), Some(v)) = (pan, c.pan) {
                self.buses[k].pan = v;
                self.send_pan(|side| Param::BusPan(k, side), p);
            }
            if let Some(spec) = c.effect {
                let bus = &mut self.buses[k];
                if spec != bus.effect {
                    bus.effect = spec;
                    if bus.built.tweakable(&spec) {
                        // тот же эффект: ручки на ходу, хвост гаснет уже по-новому
                        self.send(Command::Tweak(k, spec));
                    } else {
                        bus.built = spec;
                        let fx = FxProcessor::new(spec, self.rate);
                        self.send(Command::Effect(k, fx));
                    }
                }
            }
            if let Some(solo) = c.solo {
                self.buses[k].solo = solo;
                self.update_solo();
            }
            return Ok(());
        }
        if let Some(v) = c.master {
            let g = gain("master", v)?;
            self.master = v.min(MAX_GAIN);
            self.param(Param::Master, g);
            return Ok(());
        }
        if let Some(u) = &c.master_strip {
            u.check().map_err(ChangeError)?;
            if self.master_strip.update(u) {
                self.send_master();
            }
            return Ok(());
        }
        if let Some(target) = &c.rta {
            let tap = parse_tap(target)?;
            if tap != self.tap {
                self.tap = tap;
                self.send(Command::Rta(tap));
                // сэмплы прежней точки в очереди больше не нужны
                self.poll();
                self.analyser.reset();
            }
        }
        Ok(())
    }

    /// Забрать у звукового потока сэмплы для RTA. Звать регулярно, хотя бы раз в 100 мс: очередь
    /// рассчитана на треть секунды, а что в неё не влезло, пропадает (тогда кадр RTA один раз
    /// покажет старое).
    pub fn poll(&mut self) {
        let n = self.rta_rx.slots();
        if let Ok(chunk) = self.rta_rx.read_chunk(n) {
            let (a, b) = chunk.as_slices();
            if self.tap.is_some() {
                self.analyser.push(a);
                self.analyser.push(b);
            }
            chunk.commit_all();
        }
    }

    /// Освободить эффекты, которые звуковой поток заменил.
    pub fn collect_garbage(&mut self) -> usize {
        let mut n = 0;
        while self.trash.pop().is_ok() {
            n += 1;
        }
        n
    }

    /// Последний кадр метров, как его считает звуковой поток.
    pub fn meter_frame(&mut self) -> MeterFrame {
        while let Ok(frame) = self.meters_rx.pop() {
            self.last = frame;
        }
        self.last
    }

    /// Метры в формате `engine-meters`.
    pub fn meters(&mut self) -> EngineMeters {
        let f = self.meter_frame();
        let inputs = f
            .inputs
            .iter()
            .zip(&self.chans)
            .map(|(m, c)| {
                let fader_db = lin_to_db(c.fader);
                let post_fader = if c.mute { -200.0 } else { m.post + fader_db };
                [
                    r1(m.pre),
                    r1(m.post),
                    r1(post_fader),
                    r20(m.gr),
                    m.gate,
                    r1(m.din),
                    r1(m.dout),
                    r20(m.deess),
                ]
            })
            .collect();
        let fx = f.fx.iter().map(|b| b.map(r1)).collect();
        let [pl, pr, ol, or] = f.master.map(r1);
        EngineMeters {
            inputs,
            fx,
            master: [pl, pr, ol, or, r20(f.master_gr)],
        }
    }

    /// Кадр RTA: 122 байта, или `None`, если RTA выключен.
    pub fn rta_frame(&mut self) -> Option<[u8; BANDS]> {
        self.tap?;
        self.poll();
        Some(self.analyser.frame())
    }

    /// Метры, если с прошлого вызова звуковой поток прислал новый кадр (около 20 раз в секунду).
    pub fn fresh_meters(&mut self) -> Option<EngineMeters> {
        let mut fresh = false;
        while let Ok(frame) = self.meters_rx.pop() {
            self.last = frame;
            fresh = true;
        }
        fresh.then(|| self.meters())
    }

    /// Новый звуковой пульт с тем же состоянием, для заново открытой звуковой карты (частота
    /// может быть другой). Прежний [`Console`] команд больше не получает. Ручки, которые стоят
    /// не там, где у нового пульта, приходят к своим местам обычным плавным ходом.
    pub fn rebuild(&mut self, sample_rate: u32) -> Console {
        let (console, mut fresh) = new_console(sample_rate);
        fresh.chans = std::mem::take(&mut self.chans);
        fresh.buses = std::mem::take(&mut self.buses);
        fresh.master = self.master;
        fresh.master_strip = self.master_strip;
        let tap = self.tap;
        *self = fresh;
        for n in 0..CHANNELS {
            let c = &self.chans[n];
            let fader = if c.mute { 0.0 } else { c.fader as f32 };
            let pan = c.pan.clamp(-1.0, 1.0) as f32;
            let sends = c.sends;
            let strip = c.strip;
            self.param(Param::Fader(n), fader);
            self.send_pan(|side| Param::Pan(n, side), pan);
            for (k, s) in sends.iter().enumerate() {
                let lin = s.level as f32;
                self.param(Param::SendPre(n, k), if s.post { 0.0 } else { lin });
                self.param(Param::SendPost(n, k), if s.post { lin } else { 0.0 });
            }
            if strip != StripParams::default() {
                let settings = strip.settings(self.rate);
                self.send(Command::Strip(n, settings));
            }
        }
        for k in 0..FX_BUSES {
            let b = &self.buses[k];
            let ret = if b.mute { 0.0 } else { b.fader as f32 };
            let (pan, effect) = (b.pan.clamp(-1.0, 1.0) as f32, b.effect);
            self.param(Param::Return(k), ret);
            self.send_pan(|side| Param::BusPan(k, side), pan);
            self.buses[k].built = effect;
            if effect != EffectSpec::DEFAULT {
                let fx = FxProcessor::new(effect, self.rate);
                self.send(Command::Effect(k, fx));
            }
        }
        self.update_solo();
        self.param(Param::Master, self.master as f32);
        if self.master_strip != MasterParams::default() {
            self.send_master();
        }
        if tap.is_some() {
            self.tap = tap;
            self.send(Command::Rta(tap));
        }
        console
    }
}

fn parse_tap(s: &str) -> Result<Option<Tap>, ChangeError> {
    if s.is_empty() {
        return Ok(None);
    }
    if s == "m" {
        return Ok(Some(Tap::Master));
    }
    let bad = || ChangeError(format!("rta: нужно «i.N», «f.N», «m» или пусто, пришло «{s}»"));
    let (kind, n) = s.split_once('.').ok_or_else(bad)?;
    let n: usize = n.parse().map_err(|_| bad())?;
    match kind {
        "i" if n < CHANNELS => Ok(Some(Tap::Channel(n))),
        "f" if n < FX_BUSES => Ok(Some(Tap::Bus(n))),
        _ => Err(bad()),
    }
}
