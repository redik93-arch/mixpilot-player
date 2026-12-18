//! Пульт целиком, как граф узлов в `audio.ts`:
//!
//! ```text
//! вход → канал (преамп…компрессор) ─┬→ фейдер × мьют ─┬→ соло → панорама ─────────→ мастер
//!                                   │                 └→ посыл после фейдера ─┐
//!                                   └→ посыл до фейдера ──────────────────────┴→ шина FX
//! шина FX → эффект → возврат × мьют → соло → панорама → мастер
//! мастер → HPF, 31 полоса EQ, LPF → компрессор → фейдер × мьют × dim → выход
//! ```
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
    Pan(usize),
    /// Посыл канала на шину: до фейдера.
    SendPre(usize, usize),
    /// Посыл канала на шину: после фейдера.
    SendPost(usize, usize),
    Return(usize),
    BusSolo(usize),
    BusPan(usize),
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
    /// Гнездо фильтра мастера: сторона, гнездо (0 — HPF, 1…31 — полосы, 32 — LPF), цель.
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
    pan: Glide,
    /// На каждую шину: до фейдера и после (один из двух — ноль).
    sends: [[Glide; 2]; FX_BUSES],
}

/// Путь шины к мастеру: возврат × мьют → соло → панорама.
#[derive(Clone)]
struct BusReturn {
    ret: Glide,
    solo: Glide,
    pan: Glide,
}

impl BusReturn {
    /// Провести выход эффекта к сведению `mix`. Отдаёт сигнал после соло (для метра) или `None`,
    /// если до сведения ничего не дошло; время ручек идёт в любом случае.
    fn route(
        &mut self,
        stereo: bool,
        wet: [&Buf; 2],
        gains: &mut Buf,
        mix: [&mut Buf; 2],
    ) -> Option<[Buf; 2]> {
        let silent = wet.iter().all(|w| w.iter().all(|&v| v == 0.0));
        let mut ret = [[0.0f32; QUANTUM]; 2];
        if silent {
            self.ret.skip(QUANTUM);
        }
        if silent || {
            let [rl, rr] = &mut ret;
            gain_stereo(&mut self.ret, [wet[0], wet[1]], [rl, rr], gains)
        } {
            self.solo.skip(QUANTUM);
            self.pan.skip(QUANTUM);
            return None;
        }
        let mut solo = [[0.0f32; QUANTUM]; 2];
        {
            let [sl, sr] = &mut solo;
            if gain_stereo(&mut self.solo, [&ret[0], &ret[1]], [sl, sr], gains) {
                self.pan.skip(QUANTUM);
                return None;
            }
        }
        let [l, r] = mix;
        let [sl, sr] = &solo;
        if self.pan.steady() {
            let p = self.pan.value();
            if stereo {
                pan::add_stereo(sl, sr, p, l, r);
            } else {
                pan::add_mono(sl, p, l, r);
            }
        } else {
            self.pan.fill(gains);
            if stereo {
                pan::add_stereo_varying(sl, sr, gains, l, r);
            } else {
                pan::add_mono_varying(sl, gains, l, r);
            }
        }
        Some(solo)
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
    fn fade_out(&mut self, l: &mut Buf, r: &mut Buf) {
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
    dsp: Buf,
    fader_out: Buf,
    solo_out: Buf,
    gains: Buf,
    bus_in: [Buf; FX_BUSES],
    wet_l: Buf,
    wet_r: Buf,
    /// Хвост прежнего эффекта и хвосты с другой панорамой (моно, когда эффект шины стерео, и наоборот).
    tail_l: Buf,
    tail_r: Buf,
    apart_l: Buf,
    apart_r: Buf,
    mix_l: Buf,
    mix_r: Buf,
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
                pan: glide(0.0),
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
                    pan: glide(0.0),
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
        dsp: [0.0; QUANTUM],
        fader_out: [0.0; QUANTUM],
        solo_out: [0.0; QUANTUM],
        gains: [0.0; QUANTUM],
        bus_in: [[0.0; QUANTUM]; FX_BUSES],
        wet_l: [0.0; QUANTUM],
        wet_r: [0.0; QUANTUM],
        tail_l: [0.0; QUANTUM],
        tail_r: [0.0; QUANTUM],
        apart_l: [0.0; QUANTUM],
        apart_r: [0.0; QUANTUM],
        mix_l: [0.0; QUANTUM],
        mix_r: [0.0; QUANTUM],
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

/// `out = input × усиление`, как `GainNode`. `true` — усиление стоит на нуле, выход — нули.
#[inline]
fn gain_into(g: &mut Glide, input: &[f32], out: &mut [f32], scratch: &mut [f32]) -> bool {
    if g.steady() {
        let v = g.value();
        if v == 0.0 {
            return true;
        }
        for (o, &x) in out.iter_mut().zip(input) {
            *o = x * v;
        }
    } else {
        g.fill(scratch);
        for ((o, &x), &v) in out.iter_mut().zip(input).zip(scratch.iter()) {
            *o = x * v;
        }
    }
    false
}

/// `acc += input × усиление`.
#[inline]
fn gain_add(g: &mut Glide, input: &[f32], acc: &mut [f32], scratch: &mut [f32]) {
    if g.steady() {
        let v = g.value();
        if v == 0.0 {
            return;
        }
        for (a, &x) in acc.iter_mut().zip(input) {
            *a += x * v;
        }
    } else {
        g.fill(scratch);
        for ((a, &x), &v) in acc.iter_mut().zip(input).zip(scratch.iter()) {
            *a += x * v;
        }
    }
}

/// Стерео-вариант `gain_into`: оба канала одним и тем же множителем.
#[inline]
fn gain_stereo(g: &mut Glide, input: [&[f32]; 2], out: [&mut [f32]; 2], scratch: &mut [f32]) -> bool {
    let [il, ir] = input;
    let [ol, or] = out;
    if g.steady() {
        let v = g.value();
        if v == 0.0 {
            return true;
        }
        for (o, &x) in ol.iter_mut().zip(il) {
            *o = x * v;
        }
        for (o, &x) in or.iter_mut().zip(ir) {
            *o = x * v;
        }
    } else {
        g.fill(scratch);
        for ((o, &x), &v) in ol.iter_mut().zip(il).zip(scratch.iter()) {
            *o = x * v;
        }
        for ((o, &x), &v) in or.iter_mut().zip(ir).zip(scratch.iter()) {
            *o = x * v;
        }
    }
    false
}

impl Console {
    fn glide(&mut self, p: Param) -> &mut Glide {
        match p {
            Param::Fader(n) => &mut self.chans[n].fader,
            Param::Solo(n) => &mut self.chans[n].solo,
            Param::Pan(n) => &mut self.chans[n].pan,
            Param::SendPre(n, k) => &mut self.chans[n].sends[k][0],
            Param::SendPost(n, k) => &mut self.chans[n].sends[k][1],
            Param::Return(k) => &mut self.buses[k].out.ret,
            Param::BusSolo(k) => &mut self.buses[k].out.solo,
            Param::BusPan(k) => &mut self.buses[k].out.pan,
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
        self.mix_l = [0.0; QUANTUM];
        self.mix_r = [0.0; QUANTUM];
        for b in &mut self.bus_in {
            *b = [0.0; QUANTUM];
        }

        for n in 0..CHANNELS {
            let input = inputs.get(n).copied().flatten();
            let any = self.strips[n].process(input, &mut self.dsp);
            if self.tap == Some(Tap::Channel(n)) {
                let dsp = self.dsp;
                self.tap_push(&dsp, None);
            }
            let ch = &mut self.chans[n];
            if !any {
                // на выходе канала нули: всё, что за ним, тоже нули; время параметров идёт
                ch.fader.skip(QUANTUM);
                ch.solo.skip(QUANTUM);
                ch.pan.skip(QUANTUM);
                for s in ch.sends.iter_mut().flatten() {
                    s.skip(QUANTUM);
                }
                continue;
            }
            let fader_zero = gain_into(&mut ch.fader, &self.dsp, &mut self.fader_out, &mut self.gains);
            for (k, [pre, post]) in ch.sends.iter_mut().enumerate() {
                gain_add(pre, &self.dsp, &mut self.bus_in[k], &mut self.gains);
                if fader_zero {
                    post.skip(QUANTUM);
                } else {
                    gain_add(post, &self.fader_out, &mut self.bus_in[k], &mut self.gains);
                }
            }
            if fader_zero || gain_into(&mut ch.solo, &self.fader_out, &mut self.solo_out, &mut self.gains) {
                if fader_zero {
                    ch.solo.skip(QUANTUM);
                }
                ch.pan.skip(QUANTUM);
                continue;
            }
            if ch.pan.steady() {
                pan::add_mono(&self.solo_out, ch.pan.value(), &mut self.mix_l, &mut self.mix_r);
            } else {
                ch.pan.fill(&mut self.gains);
                pan::add_mono_varying(&self.solo_out, &self.gains, &mut self.mix_l, &mut self.mix_r);
            }
        }

        for k in 0..FX_BUSES {
            let bus = &mut self.buses[k];
            bus.fx.process(&self.bus_in[k], &mut self.wet_l, &mut self.wet_r);
            let stereo = bus.fx.stereo();
            if !stereo {
                self.wet_r = self.wet_l;
            }
            // хвосты прежних эффектов: такие же (стерео или моно) — вместе с эффектом, другие —
            // своим путём через копию ручек шины (у моно и стерео разные законы панорамы)
            let mut apart = false;
            for spill in bus.spill.iter_mut().flatten() {
                if spill.over() {
                    continue;
                }
                spill.fx.process(&SILENCE, &mut self.tail_l, &mut self.tail_r);
                let same = spill.fx.stereo() == stereo;
                if !spill.fx.stereo() {
                    self.tail_r = self.tail_l;
                }
                spill.fade_out(&mut self.tail_l, &mut self.tail_r);
                if !same && !apart {
                    apart = true;
                    self.apart_l = [0.0; QUANTUM];
                    self.apart_r = [0.0; QUANTUM];
                }
                let (l, r) = if same {
                    (&mut self.wet_l, &mut self.wet_r)
                } else {
                    (&mut self.apart_l, &mut self.apart_r)
                };
                for (a, b) in l.iter_mut().zip(&self.tail_l) {
                    *a += b;
                }
                for (a, b) in r.iter_mut().zip(&self.tail_r) {
                    *a += b;
                }
            }
            if apart {
                bus.meter_pre.peak(&self.apart_l, &self.apart_r);
                let mut other = bus.out.clone();
                let post = other.route(
                    !stereo,
                    [&self.apart_l, &self.apart_r],
                    &mut self.gains,
                    [&mut self.mix_l, &mut self.mix_r],
                );
                if let Some([l, r]) = post {
                    bus.meter_post.peak(&l, &r);
                }
            }
            bus.meter_pre.feed(&self.wet_l, &self.wet_r);
            if self.tap == Some(Tap::Bus(k)) {
                let (l, r) = (self.wet_l, self.wet_r);
                self.tap_push(&l, stereo.then_some(&r[..]));
            }
            let bus = &mut self.buses[k];
            let post = bus.out.route(
                stereo,
                [&self.wet_l, &self.wet_r],
                &mut self.gains,
                [&mut self.mix_l, &mut self.mix_r],
            );
            match post {
                Some([l, r]) => bus.meter_post.feed(&l, &r),
                None => bus.meter_post.tick(QUANTUM),
            }
        }

        self.master_pre.feed(&self.mix_l, &self.mix_r);
        let gr = self.master_strip.process(&mut self.mix_l, &mut self.mix_r);
        self.master_gr = self.master_gr.max(gr);
        if self.tap == Some(Tap::Master) {
            let (l, r) = (self.mix_l, self.mix_r);
            self.tap_push(&l, Some(&r));
        }
        if gain_stereo(
            &mut self.master,
            [&self.mix_l, &self.mix_r],
            [out_l, out_r],
            &mut self.gains,
        ) {
            out_l.fill(0.0);
            out_r.fill(0.0);
        }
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
    /// закрывался (0/1), вход и выход динамики (дБFS).
    pub inputs: Vec<[f64; 7]>,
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
                self.param(Param::Pan(n), p);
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
                self.param(Param::BusPan(k), p);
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
                    (js_round(m.gr / 20.0 * 100.0) / 100.0).min(1.0),
                    m.gate,
                    r1(m.din),
                    r1(m.dout),
                ]
            })
            .collect();
        let fx = f.fx.iter().map(|b| b.map(r1)).collect();
        let [pl, pr, ol, or] = f.master.map(r1);
        EngineMeters {
            inputs,
            fx,
            master: [
                pl,
                pr,
                ol,
                or,
                (js_round(f.master_gr / 20.0 * 100.0) / 100.0).min(1.0),
            ],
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
            self.param(Param::Pan(n), pan);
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
            self.param(Param::BusPan(k), pan);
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
