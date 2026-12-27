//! Запись со входа на дорожку.
//!
//! Дорожку готовят к записи красной кнопкой: программа открывает вход и показывает его уровень.
//! Пока ни одна дорожка не готова, вход закрыт, и микрофон никто не слушает. Запись идёт под
//! музыку: проект играет с курсора, а звук со входа пишется в файл. Когда запись остановили, файл
//! ложится на дорожку одним шагом отмены, туда, где музыкант слышал музыку, пока играл.
//!
//! Открывается вход не сразу: драйвер может думать секунду, а macOS сначала спрашивает человека.
//! Поэтому входы открывает отдельный поток, а редактор забирает его ответы в `tick`.

use super::{capitalize, db_text, same_file, Editor, Happened, Reminder, CROSSFADE_MS};
use crate::meters::Channel;
use crate::track_delay::delay_text;
use mixpilot_editor_audio::clock::{self, nanos_frames};
use mixpilot_editor_audio::{
    Access, Cue, Input, InputDevice, InputError, Inputs, Peaks, Player, Recorded, Recording, Take,
};
use mixpilot_editor_core::{format_clock, Action, Project, Time, TrackId, MIN_ITEM_LEN};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, Sender, TryRecvError};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Папка для записей рядом с файлом проекта.
pub const FOLDER: &str = "Записи";
/// Как часто смотреть, ответил ли человек на вопрос macOS о микрофоне.
const ASKED_EVERY: Duration = Duration::from_millis(250);
/// Пик, с которого звук считается перегруженным: у входа на 16 бит самый громкий сэмпл чуть меньше
/// единицы.
const OVERLOAD: f32 = 0.9999;
/// Пик тише этого (−60 дБFS) — на записи тишина: играли не в тот вход или канал.
const SILENT: f32 = 0.001;
/// Пик не громче этого (−100 дБFS) числом не называют: на записи почти одни нули.
const NO_PEAK: f32 = 1.0e-5;
/// Частоты, с которыми сводят музыку. Первая запись приносит проекту свою, если она из этих:
/// микрофон гарнитуры на 16 кГц весь проект под себя не меняет.
const PROJECT_RATES: [u32; 6] = [44_100, 48_000, 88_200, 96_000, 176_400, 192_000];
/// Самое длинное имя дорожки в имени файла, букв.
const NAME_MAX: usize = 60;

/// Какие каналы входа пишутся на дорожку, счёт с нуля.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum InputChannels {
    Mono(u16),
    /// Этот канал — левый, следующий за ним — правый.
    Stereo(u16),
}

impl InputChannels {
    fn first(self) -> u16 {
        match self {
            InputChannels::Mono(first) | InputChannels::Stereo(first) => first,
        }
    }

    /// Номера каналов по порядку.
    pub fn list(self) -> Vec<u16> {
        match self {
            InputChannels::Mono(channel) => vec![channel],
            InputChannels::Stereo(left) => vec![left, left.saturating_add(1)],
        }
    }

    /// Есть ли эти каналы у входа, у которого их `count`.
    pub fn fits(self, count: u16) -> bool {
        match self {
            InputChannels::Mono(channel) => channel < count,
            InputChannels::Stereo(left) => left.checked_add(1).is_some_and(|right| right < count),
        }
    }

    /// Из чего можно выбирать у входа, у которого `count` каналов: каждый канал отдельно и пары.
    pub fn choices(count: u16) -> Vec<InputChannels> {
        let mono = (0..count).map(InputChannels::Mono);
        let pairs = (0..count.saturating_sub(1)).step_by(2).map(InputChannels::Stereo);
        mono.chain(pairs).collect()
    }

    /// Как это названо на экране: у человека каналы считаются с единицы.
    pub fn text(self) -> String {
        let first = u32::from(self.first()) + 1;
        match self {
            InputChannels::Mono(_) => format!("Канал {first}"),
            InputChannels::Stereo(_) => format!("Каналы {first}–{}", first + 1),
        }
    }
}

/// Вход, который выбрал человек. По имени его называют, пока он не подключён.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InputChoice {
    pub id: String,
    pub name: String,
}

/// Что сейчас со входом.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InputState {
    /// Ни одна дорожка его не слушает: он закрыт.
    Closed,
    /// macOS спрашивает человека, можно ли программе слушать микрофон.
    Asking,
    Opening,
    Open {
        name: String,
        rate: u32,
        channels: u16,
    },
    Failed(InputError),
}

/// Входов нет: пока их не дали через [`Editor::use_inputs`].
struct NoInputs;

impl Inputs for NoInputs {
    fn devices(&self) -> Result<Vec<InputDevice>, InputError> {
        Ok(Vec::new())
    }

    fn open(&self, _: Option<&str>) -> Result<Input, InputError> {
        Err(InputError::Missing)
    }
}

enum Ask {
    Devices,
    Open { number: u64, id: Option<String> },
    Close(Input),
}

enum Answer {
    Devices(Result<Vec<InputDevice>, InputError>),
    Opened {
        number: u64,
        input: Result<Input, InputError>,
    },
}

/// Поток, который открывает и закрывает входы: драйвер может думать долго, и окно его не ждёт.
/// Поток один и живёт до конца программы: в Windows устройства держатся за поток, в котором их
/// нашли.
struct Desk {
    asks: Sender<Ask>,
    answers: Receiver<Answer>,
}

impl Desk {
    fn start(inputs: Arc<dyn Inputs>) -> std::io::Result<Desk> {
        let (asks, todo) = channel();
        let (reply, answers) = channel();
        std::thread::Builder::new()
            .name("mixpilot-editor-inputs".into())
            .spawn(move || {
                while let Ok(ask) = todo.recv() {
                    let answer = match ask {
                        Ask::Devices => Answer::Devices(inputs.devices()),
                        Ask::Open { number, id } => Answer::Opened {
                            number,
                            input: inputs.open(id.as_deref()),
                        },
                        Ask::Close(input) => {
                            drop(input);
                            continue;
                        }
                    };
                    if reply.send(answer).is_err() {
                        return;
                    }
                }
            })?;
        Ok(Desk { asks, answers })
    }
}

/// Линия от входа до программы.
enum Line {
    Closed,
    /// macOS спрашивает человека; `checked` — когда смотрели, не ответил ли он.
    Asking {
        checked: Instant,
    },
    /// Вход открывается. `after` — почему он не работал перед этим: тогда его пробуют открыть
    /// снова молча.
    Opening {
        number: u64,
        after: Option<InputError>,
    },
    Open(Input),
    Failed {
        why: InputError,
        at: Instant,
    },
}

/// Запись, которая идёт сейчас.
struct Running {
    /// На какие дорожки она ляжет и в какие файлы пишется.
    tracks: Vec<(TrackId, PathBuf)>,
    /// Место на ленте, с которого её начали.
    from: Time,
    /// Место, с которого плеер знает время. Его нет, пока музыку не пустили и когда она дальше
    /// идёт из другой карты.
    cue: Option<Cue>,
    /// Когда какое место проекта стало слышно. Пока звук не дошёл до карты, неизвестно.
    heard: Option<(u64, Time)>,
    /// Когда звук пустили: если до карты он так и не дошёл, считаем от этого момента.
    asked: u64,
    /// На сколько звук приходит со входа позже, чем говорит система, наносекунды.
    late: i64,
    /// Сколько раз карте не хватало звука до начала записи.
    underruns: u64,
    /// Пока шла запись, сменилась звуковая карта.
    moved: bool,
    /// Запись включили под музыку, которая уже играла.
    joined: bool,
}

/// Где на ленте лежит звук записи.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Place {
    pos: Time,
    /// Сколько от начала файла записано раньше этого места.
    offset: Time,
}

impl Running {
    /// Узнать у плеера, когда стало слышно место, с которого он начал. На первых блоках плеер этот
    /// момент уточняет, поэтому спрашиваем каждый раз.
    fn listen(&mut self, player: &Player) {
        if let Some(cue) = &self.cue {
            if let Some(at) = player.heard(cue) {
                self.heard = Some((at, cue.from));
            }
        }
    }

    /// Место записи, первый кадр которой записан в момент `started`. `rate` — её частота, `grid` —
    /// частота проекта. Поправка сдвигает и музыку, которую слышно позже, чем говорит система, и
    /// звук, который приходит позже: на месте записи видна только их сумма.
    fn place(&self, started: u64, rate: u32, grid: u32) -> Place {
        let (at, place) = self.heard.unwrap_or((self.asked, self.from));
        let ahead = ((self.from - place).as_secs_f64() * 1e9).round() as i64;
        let heard = at as i64 + ahead + self.late;
        let early = heard - started as i64;
        if early >= 0 {
            // вход слушали раньше, чем стала слышна музыка: лишнее остаётся за левым краем
            Place {
                pos: self.from,
                offset: Time::from_frames(nanos_frames(early as u64, rate) as i64, rate),
            }
        } else {
            let late = Time::from_secs_f64(-early as f64 / 1e9);
            Place {
                pos: (self.from + late).snap_to_frames(grid),
                offset: Time::ZERO,
            }
        }
    }
}

/// Кусок записи, которая идёт сейчас: где он на ленте и какая у него волна. Пока значение живо,
/// запись на диск ждёт: держать его дольше, чем рисуется дорожка, нельзя.
pub struct LiveTake<'a> {
    recording: Recording<'a>,
    file: usize,
    pub pos: Time,
    pub len: Time,
    /// Сколько от начала файла записано раньше `pos`.
    pub offset: Time,
    /// Частота файла.
    pub rate: u32,
}

impl LiveTake<'_> {
    pub fn wave(&self) -> Option<&Peaks> {
        self.recording.wave(self.file)
    }
}

/// Всё, что нужно для записи со входа.
pub(super) struct Recorder {
    inputs: Arc<dyn Inputs>,
    desk: Option<Desk>,
    /// Вход, который выбрал человек. `None` — тот, который выбран в системе.
    choice: Option<InputChoice>,
    /// Входы, которые были подключены, когда о них спрашивали в последний раз.
    devices: Vec<InputDevice>,
    /// Папка для записей проекта, у которого ещё нет файла.
    loose: Option<PathBuf>,
    /// Каналы входа для каждой дорожки, которую хоть раз готовили к записи.
    wiring: BTreeMap<TrackId, InputChannels>,
    armed: BTreeSet<TrackId>,
    line: Line,
    /// Номер последней просьбы открыть вход: ответ на прежнюю уже не нужен.
    number: u64,
    levels: Vec<Channel>,
    /// Когда уровень смотрели в последний раз.
    fed: Option<Instant>,
    /// Запись попросили, а вход ещё открывается: начнётся, как только он откроется.
    wanted: bool,
    /// Дорожку подготовили к записи, а вход ещё открывается: о задержке, которая не настроена,
    /// напомним, как только он откроется.
    prepared: bool,
    /// Эту дорожку подготовила сама команда «Запись»: после записи она снова обычная.
    hired: Option<TrackId>,
    running: Option<Running>,
}

impl Default for Recorder {
    fn default() -> Self {
        Recorder {
            inputs: Arc::new(NoInputs),
            desk: None,
            choice: None,
            devices: Vec::new(),
            loose: None,
            wiring: BTreeMap::new(),
            armed: BTreeSet::new(),
            line: Line::Closed,
            number: 0,
            levels: Vec::new(),
            fed: None,
            wanted: false,
            prepared: false,
            hired: None,
            running: None,
        }
    }
}

impl Recorder {
    /// Вход открыт или открывается: экрану стоит перерисовываться.
    pub fn active(&self) -> bool {
        !matches!(self.line, Line::Closed)
    }

    pub fn running(&self) -> bool {
        self.running.is_some()
    }

    fn ask(&mut self, ask: Ask) -> Result<(), InputError> {
        let failed = |why: String| InputError::Failed(why);
        if self.desk.is_none() {
            let desk = Desk::start(self.inputs.clone()).map_err(|e| failed(e.to_string()))?;
            self.desk = Some(desk);
        }
        let desk = self.desk.as_ref().ok_or_else(|| failed("нет потока".into()))?;
        desk.asks
            .send(ask)
            .map_err(|_| failed("поток, который открывает входы, остановился".into()))
    }

    /// Отпустить вход. Закрывает его тот же поток, который открывал: окно этого не ждёт.
    fn close(&mut self) {
        // ответ на просьбу открыть вход, которая ещё в пути, больше не нужен
        self.number += 1;
        if let Line::Open(input) = std::mem::replace(&mut self.line, Line::Closed) {
            let _ = self.ask(Ask::Close(input));
        }
        self.levels.clear();
        self.fed = None;
        self.prepared = false;
    }

    /// Каналы для новой дорожки: первый канал, который не взяла другая.
    fn free_channel(&self) -> InputChannels {
        let used: BTreeSet<u16> = self
            .armed
            .iter()
            .filter_map(|track| self.wiring.get(track))
            .flat_map(|channels| channels.list())
            .collect();
        let count = match &self.line {
            Line::Open(input) => input.channels(),
            _ => u16::MAX,
        };
        let free = (0..count).find(|channel| !used.contains(channel));
        InputChannels::Mono(free.unwrap_or(0))
    }

    /// Уровень каналов опускается со временем и поднимается до пиков, которые пришли с прошлого
    /// раза.
    fn feed(&mut self, now: Instant) {
        let Line::Open(input) = &self.line else {
            return;
        };
        let passed = self
            .fed
            .map_or(0.0, |last| now.saturating_duration_since(last).as_secs_f32());
        self.fed = Some(now);
        let peaks = input.take_peaks();
        self.levels.resize(peaks.len(), Channel::default());
        for (level, peak) in self.levels.iter_mut().zip(peaks) {
            level.fall(passed);
            level.raise(if peak >= OVERLOAD { peak.max(1.0) } else { peak });
        }
    }
}

/// Что пойдёт в имя файла от имени дорожки: без знаков, которых в именах файлов не бывает.
fn file_stem(track: &str) -> String {
    let clean: String = track
        .chars()
        .map(|c| match c {
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' => ' ',
            c if c.is_control() => ' ',
            c => c,
        })
        .collect();
    let words = clean.split_whitespace().collect::<Vec<_>>().join(" ");
    let short: String = words.chars().take(NAME_MAX).collect();
    match short.trim_matches(|c: char| c == '.' || c == ' ') {
        "" => "Дорожка".into(),
        name => name.into(),
    }
}

/// Свободное имя файла для новой записи дорожки: «Вокал, запись 3.wav». `taken` — имена, которые
/// уже заняла эта же запись на других дорожках.
fn free_path(folder: &Path, track: &str, taken: &[PathBuf]) -> PathBuf {
    let stem = file_stem(track);
    let mut number = 1u32;
    loop {
        let path = folder.join(format!("{stem}, запись {number}.wav"));
        let twin = |other: &PathBuf| same_file(&other.to_string_lossy(), &path.to_string_lossy());
        // на диске может лежать и ссылка в никуда: такое имя тоже занято
        if fs::symlink_metadata(&path).is_err() && !taken.iter().any(twin) {
            return path;
        }
        number += 1;
    }
}

/// Самый громкий сэмпл записи с кадра `from`.
fn loudest(wave: &Peaks, from: u64) -> f32 {
    (0..wave.channels()).fold(0.0f32, |peak, channel| {
        let range = wave.range(channel, from, wave.frames());
        if range.is_empty() {
            peak
        } else {
            peak.max(-range.min).max(range.max)
        }
    })
}

/// «дорожку «Вокал»» или «дорожки «Вокал», «Гитара»».
fn onto(names: &[String]) -> String {
    let quoted: Vec<String> = names.iter().map(|name| format!("«{name}»")).collect();
    let word = if quoted.len() == 1 {
        "дорожку"
    } else {
        "дорожки"
    };
    format!("{word} {}", quoted.join(", "))
}

/// Можно ли выполнять такое действие, пока идёт запись. Громкость, задержка дорожек, эффекты и
/// маркеры записи не мешают, а монтаж ждёт: место, куда ляжет запись, под ней меняться не должно.
fn goes_with_recording(action: &Action) -> bool {
    matches!(
        action,
        Action::SetTrackGain { .. }
            | Action::SetTrackPan { .. }
            | Action::SetTrackDelay { .. }
            | Action::SetTrackMute { .. }
            | Action::SetTrackSolo { .. }
            | Action::SetMasterGain { .. }
            | Action::SetMasterMute { .. }
            | Action::RenameTrack { .. }
            | Action::AddMarker { .. }
            | Action::AddRegion { .. }
            | Action::RenameMarker { .. }
            | Action::MoveMarker { .. }
            | Action::RemoveMarker { .. }
            | Action::AddEffect { .. }
            | Action::RemoveEffect { .. }
            | Action::MoveEffect { .. }
            | Action::SetEffectEnabled { .. }
            | Action::SetEqualizer { .. }
            | Action::SetDenoise { .. }
            | Action::SetNoiseProfile { .. }
            | Action::SetGate { .. }
            | Action::SetCompressor { .. }
            | Action::SetDeEsser { .. }
            | Action::SetLimiter { .. }
            | Action::SetReverb { .. }
    )
}

impl Editor {
    // ---- вход ----

    /// Откуда брать звук для записи и куда класть записи проекта, у которого ещё нет файла. Пока
    /// этого не сказали, записывать не с чего.
    pub fn use_inputs(&mut self, inputs: Arc<dyn Inputs>, loose: Option<PathBuf>) {
        self.recorder.inputs = inputs;
        self.recorder.loose = loose;
    }

    /// Вход, который выбрал человек. `None` — тот, который выбран в системе.
    pub fn input_choice(&self) -> Option<&InputChoice> {
        self.recorder.choice.as_ref()
    }

    /// Выбрать вход; `None` — тот, который выбран в системе. Пока идёт запись, вход не меняют.
    pub fn choose_input(&mut self, choice: Option<InputChoice>) {
        if self.recorder.choice == choice || self.held_by_recording() {
            return;
        }
        self.forget_measured();
        self.recorder.choice = choice;
        if self.recorder.active() {
            self.recorder.close();
            self.open_input();
        }
    }

    /// Входы, которые были подключены, когда о них спрашивали в последний раз.
    pub fn input_devices(&self) -> &[InputDevice] {
        &self.recorder.devices
    }

    /// Спросить у системы, какие входы подключены сейчас. Ответ приходит чуть позже.
    pub fn refresh_inputs(&mut self) {
        let _ = self.recorder.ask(Ask::Devices);
    }

    pub fn input_state(&self) -> InputState {
        match &self.recorder.line {
            Line::Closed => InputState::Closed,
            Line::Asking { .. } => InputState::Asking,
            // вход пробуют открыть снова молча: на экране по-прежнему причина
            Line::Opening { after: Some(why), .. } | Line::Failed { why, .. } => {
                InputState::Failed(why.clone())
            }
            Line::Opening { after: None, .. } => InputState::Opening,
            Line::Open(input) => InputState::Open {
                name: input.name().to_string(),
                rate: input.rate(),
                channels: input.channels(),
            },
        }
    }

    /// Открыт ли вход: его уровень движется.
    pub fn input_open(&self) -> bool {
        matches!(self.recorder.line, Line::Open(_))
    }

    /// Уровень каждого канала открытого входа.
    pub fn input_levels(&self) -> &[Channel] {
        &self.recorder.levels
    }

    /// Вход, который откроется для следующей записи. `None` — какой из них выбран в системе, пока
    /// неизвестно.
    pub(super) fn next_input(&self) -> Option<&str> {
        match &self.recorder.choice {
            Some(choice) => Some(&choice.name),
            None => {
                let system = self.recorder.devices.iter().find(|device| device.default);
                system.map(|device| device.name.as_str())
            }
        }
    }

    /// Имя и частота открытого входа.
    pub(super) fn input_line(&self) -> Option<(String, u32)> {
        match &self.recorder.line {
            Line::Open(input) => Some((input.name().to_string(), input.rate())),
            _ => None,
        }
    }

    pub(super) fn line_input(&mut self) -> Option<&mut Input> {
        match &mut self.recorder.line {
            Line::Open(input) => Some(input),
            _ => None,
        }
    }

    /// Открыть вход для окна «Задержка записи». Запись, которая его ждала, под окном сама не
    /// начинается.
    pub(super) fn open_input_for_delay(&mut self) {
        self.call_off();
        self.recorder.prepared = false;
        self.open_input();
        self.refresh_inputs();
    }

    /// Ждёт ли входа хоть кто-то: дорожка, готовая к записи, или окно «Задержка записи».
    fn input_awaited(&self) -> bool {
        !self.recorder.armed.is_empty() || self.delay_open()
    }

    /// Почему вход не работает, вместе с тем, что с этим делать.
    pub fn input_trouble(&self, why: &InputError) -> String {
        match (why, &self.recorder.choice) {
            (InputError::Gone | InputError::Missing, Some(choice)) => format!(
                "Вход «{}» не подключён: подключите его или выберите другой",
                choice.name
            ),
            (InputError::Gone, None) => "Вход отключён: подключите его снова или выберите другой".into(),
            _ => capitalize(&why.to_string()),
        }
    }

    /// Готова ли дорожка к записи и с каких каналов входа она пишется.
    pub fn armed(&self, track: TrackId) -> Option<InputChannels> {
        self.recorder.armed.contains(&track).then(|| {
            let wiring = &self.recorder.wiring;
            wiring.get(&track).copied().unwrap_or(InputChannels::Mono(0))
        })
    }

    /// Подготовить дорожку к записи: открыть вход и показывать его уровень. Если задержка записи не
    /// настроена, самое время о ней напомнить.
    pub fn arm(&mut self, track: TrackId) {
        let Some(name) = self.project().track(track).map(|found| found.name.clone()) else {
            return;
        };
        if self.recorder.armed.contains(&track) || self.held_by_recording() {
            return;
        }
        self.wire(track);
        self.info(format!(
            "Дорожка «{name}» готова к записи. Начать: Ctrl+R или красная кнопка внизу"
        ));
        self.recorder.prepared = true;
        // о том, что вход не открылся, скажет `open_input`: это важнее
        self.open_input();
        // следом — список входов: к тому времени, как его откроют, он уже пришёл
        self.refresh_inputs();
        if self.input_open() {
            self.remind_prepared();
        }
    }

    /// Вход открыт: напомнить о задержке тому, кто только что подготовил дорожку.
    fn remind_prepared(&mut self) {
        if std::mem::take(&mut self.recorder.prepared) {
            self.remind(Reminder::Armed);
        }
    }

    fn wire(&mut self, track: TrackId) {
        let recorder = &mut self.recorder;
        if !recorder.wiring.contains_key(&track) {
            let channels = recorder.free_channel();
            recorder.wiring.insert(track, channels);
        }
        recorder.armed.insert(track);
        self.fit_channels();
    }

    /// Убрать дорожку из записи. Вместе с последней закрывается вход.
    pub fn disarm(&mut self, track: TrackId) {
        if self.recorder.armed.contains(&track) && !self.held_by_recording() {
            self.recorder.armed.remove(&track);
            self.close_idle_input();
        }
    }

    pub fn toggle_arm(&mut self, track: TrackId) {
        if self.recorder.armed.contains(&track) {
            self.disarm(track);
        } else {
            self.arm(track);
        }
    }

    /// Выбрать, с каких каналов входа пишется дорожка.
    pub fn set_input_channels(&mut self, track: TrackId, channels: InputChannels) {
        if self.armed(track) != Some(channels) && !self.held_by_recording() {
            self.recorder.wiring.insert(track, channels);
        }
    }

    /// Уровень входа на дорожке, которая готова к записи: у моно оба столбика одинаковы.
    pub fn input_level(&self, track: TrackId) -> Option<[Channel; 2]> {
        let channels = self.armed(track)?.list();
        let of = |channel: &u16| self.recorder.levels.get(usize::from(*channel)).copied();
        let left = of(channels.first()?)?;
        Some([left, of(channels.last()?)?])
    }

    /// Что показывает индикатор дорожки: то, что с неё звучит, а у готовой к записи — её вход, пока
    /// музыка стоит или идёт запись.
    pub fn track_level(&self, track: TrackId) -> [Channel; 2] {
        let input = match self.recording() || !self.playing() {
            true => self.input_level(track),
            false => None,
        };
        input.unwrap_or_else(|| self.meters().track(track))
    }

    /// Сбросить цифру пика входа.
    pub fn reset_input_peak(&mut self, track: TrackId) {
        let channels = self.armed(track).map(InputChannels::list).unwrap_or_default();
        for channel in channels {
            if let Some(level) = self.recorder.levels.get_mut(usize::from(channel)) {
                level.peak = 0.0;
            }
        }
    }

    /// Каналов, которых у входа нет, дорожка просить не может: она пишется с первого.
    fn fit_channels(&mut self) {
        let Line::Open(input) = &self.recorder.line else {
            return;
        };
        let count = input.channels();
        for track in &self.recorder.armed {
            if let Some(channels) = self.recorder.wiring.get_mut(track) {
                if !channels.fits(count) {
                    *channels = InputChannels::Mono(0);
                }
            }
        }
    }

    /// Открыть вход, если он закрыт или не работает.
    fn open_input(&mut self) {
        match &mut self.recorder.line {
            Line::Open(_) => return,
            Line::Asking { .. } => return self.wait_for_permission(),
            Line::Opening { after, .. } => {
                // теперь человек ждёт ответа: о неудаче нужно сказать
                *after = None;
                return;
            }
            Line::Closed | Line::Failed { .. } => {}
        }
        match self.recorder.inputs.access() {
            Access::Granted => self.start_opening(None),
            Access::NotAsked => {
                self.recorder.inputs.ask();
                self.recorder.line = Line::Asking {
                    checked: Instant::now(),
                };
                self.wait_for_permission();
            }
            Access::Denied => self.input_failed(InputError::Denied, false),
        }
    }

    /// Система спрашивает человека о микрофоне. Пока он читает вопрос, запись сама начаться не
    /// должна: он нажмёт её ещё раз.
    fn wait_for_permission(&mut self) {
        self.call_off();
        self.info(
            "macOS спрашивает, можно ли MixPilot Studio слушать микрофон: разрешите и начните запись \
             ещё раз",
        );
    }

    /// Попросить поток входов открыть вход. `after` — почему он не работал: с причиной попытка
    /// молчаливая.
    fn start_opening(&mut self, after: Option<InputError>) {
        let quiet = after.is_some();
        self.recorder.number += 1;
        let number = self.recorder.number;
        let id = self.recorder.choice.as_ref().map(|choice| choice.id.clone());
        match self.recorder.ask(Ask::Open { number, id }) {
            Ok(()) => self.recorder.line = Line::Opening { number, after },
            Err(why) => self.input_failed(why, quiet),
        }
    }

    /// Вход не открылся или перестал работать. Пока его ждёт хоть одна дорожка или окно «Задержка
    /// записи», редактор пробует открыть его снова.
    fn input_failed(&mut self, why: InputError, quiet: bool) {
        self.delay_lost_input();
        self.recorder.close();
        self.call_off();
        if self.input_awaited() {
            self.recorder.line = Line::Failed {
                why: why.clone(),
                at: Instant::now(),
            };
        }
        if !quiet {
            // журнал узнаёт причину, а как называется вход, знает только человек
            self.tell(Happened::RecordFailed(why.to_string()));
            let text = self.input_trouble(&why);
            self.error(text);
        }
    }

    /// Вход больше никому не нужен: закрыть его.
    pub(super) fn close_idle_input(&mut self) {
        if !self.input_awaited() && !self.recorder.wanted && !self.recording() {
            self.recorder.close();
            self.renew_reminder();
        }
    }

    // ---- каждый кадр ----

    /// Забрать ответы потока входов, показать уровень, заметить, что вход отключили или диск
    /// отказал.
    pub(super) fn recorder_tick(&mut self, now: Instant) {
        self.take_answers();
        self.watch_input(now);
        self.recorder.feed(now);
        self.hear_recording();
        if !self.recording() {
            return;
        }
        let failed = match &self.recorder.line {
            Line::Open(input) => input.recording().is_none_or(|recording| recording.failed()),
            _ => true,
        };
        if failed {
            self.stop_recording(false);
        }
    }

    /// Запомнить, когда стала слышна музыка, под которую идёт запись.
    pub(super) fn hear_recording(&mut self) {
        if let Some(running) = &mut self.recorder.running {
            running.listen(&self.player);
        }
    }

    fn take_answers(&mut self) {
        loop {
            let Some(desk) = &self.recorder.desk else {
                return;
            };
            match desk.answers.try_recv() {
                Ok(Answer::Devices(found)) => {
                    // не ответили — список остаётся прежним
                    if let Ok(devices) = found {
                        self.recorder.devices = devices;
                    }
                }
                Ok(Answer::Opened { number, input }) => self.input_answered(number, input),
                Err(TryRecvError::Empty) => return,
                Err(TryRecvError::Disconnected) => {
                    // поток оборвался внутри драйвера: в следующий раз начнём новый
                    self.recorder.desk = None;
                    if let Line::Opening { after, .. } = &self.recorder.line {
                        let quiet = after.is_some();
                        self.input_failed(InputError::Failed("драйвер отказал".into()), quiet);
                    }
                    return;
                }
            }
        }
    }

    /// Поток входов ответил на просьбу `number` открыть вход.
    fn input_answered(&mut self, number: u64, answer: Result<Input, InputError>) {
        let after = match &self.recorder.line {
            Line::Opening {
                number: wanted,
                after,
            } if *wanted == number => after.clone(),
            _ => {
                // вход уже передумали открывать
                if let Ok(input) = answer {
                    let _ = self.recorder.ask(Ask::Close(input));
                }
                return;
            }
        };
        match answer {
            Ok(input) => {
                if after.is_some() {
                    self.info(format!("Вход «{}» снова работает", input.name()));
                }
                self.recorder.line = Line::Open(input);
                self.fit_channels();
                if self.recorder.wanted {
                    self.recorder.prepared = false;
                    self.begin_or_remind();
                } else {
                    self.remind_prepared();
                }
            }
            Err(why) => self.input_failed(why, after.is_some()),
        }
    }

    fn watch_input(&mut self, now: Instant) {
        match &mut self.recorder.line {
            Line::Closed | Line::Opening { .. } => {}
            Line::Asking { checked } => {
                if now.saturating_duration_since(*checked) < ASKED_EVERY {
                    return;
                }
                *checked = now;
                match self.recorder.inputs.access() {
                    Access::NotAsked => {}
                    Access::Granted if !self.input_awaited() => {
                        self.recorder.close();
                        self.info("Микрофон разрешён: начинайте запись (Ctrl+R)");
                    }
                    Access::Granted => self.start_opening(None),
                    Access::Denied => self.input_failed(InputError::Denied, false),
                }
            }
            Line::Open(input) => {
                let Some(why) = input.problem() else {
                    return;
                };
                if self.recording() {
                    // то, что успели записать, ложится на дорожку; о входе скажет итог записи
                    self.stop_recording(false);
                } else {
                    self.input_failed(why, false);
                }
            }
            Line::Failed { why, at } => {
                if now.saturating_duration_since(*at) < self.input_retry {
                    return;
                }
                *at = now;
                let why = why.clone();
                if self.recorder.inputs.access() == Access::Granted {
                    self.start_opening(Some(why));
                }
            }
        }
    }

    // ---- запись ----

    /// Идёт ли запись.
    pub fn recording(&self) -> bool {
        self.recorder.running()
    }

    /// Запись попросили, и она начнётся, как только откроется вход и человек ответит на
    /// напоминание о задержке, если оно на экране.
    pub fn record_waits(&self) -> bool {
        self.recorder.wanted
    }

    /// Идёт запись, и команда, которая ей помешает, не выполняется: сказать об этом.
    pub(crate) fn held_by_recording(&mut self) -> bool {
        let held = self.recording();
        if held {
            self.warn(
                "Идёт запись: сначала остановите её. Громкость, эффекты и маркеры работают и во время \
                 записи",
            );
        }
        held
    }

    /// То же для действия над проектом: громкости, эффектам и маркерам запись не мешает.
    pub(super) fn refused_by_recording(&mut self, actions: &[Action]) -> bool {
        self.recording() && !actions.iter().all(goes_with_recording) && self.held_by_recording()
    }

    /// То же для жеста, который ещё идёт: на каждом его кадре об этом не говорим.
    pub(super) fn blocked_by_recording(&self, action: &Action) -> bool {
        self.recording() && !goes_with_recording(action)
    }

    /// Начать запись, а если она идёт — закончить (Ctrl+R). Пишутся дорожки, готовые к записи. Если
    /// таких нет, пишется выбранная, когда правее курсора на ней пусто, а иначе новая.
    pub fn toggle_record(&mut self) {
        if self.recording() {
            self.stop_recording(false);
            return;
        }
        if self.recorder.wanted {
            self.call_off();
            self.close_idle_input();
            self.info("Запись отменена");
            return;
        }
        if self.record_folder().is_none() {
            self.warn("Сначала сохраните проект: записи лягут в его папку");
            return;
        }
        self.cancel_drag();
        self.end_preview();
        self.recorder.wanted = true;
        self.open_input();
        if matches!(self.recorder.line, Line::Open(_)) {
            self.begin_or_remind();
        }
    }

    /// Вход открыт: начать запись, которую ждут. Пока задержка не настроена, программа сначала
    /// напоминает о ней, и запись ждёт ответа. Под музыку, которая уже играет, запись включают на
    /// ходу, в нужном месте: тут ждать нельзя, и напоминание придёт после неё.
    fn begin_or_remind(&mut self) {
        if self.playing() || !self.remind(Reminder::Before) {
            self.begin_awaited();
        }
    }

    /// Начать запись, которая ждала входа или ответа на напоминание.
    pub(super) fn begin_awaited(&mut self) {
        if std::mem::take(&mut self.recorder.wanted) {
            self.begin_take();
        }
    }

    /// Запись, которую ждали, не начнётся.
    fn call_off(&mut self) {
        self.recorder.wanted = false;
        self.drop_reminder();
    }

    /// Куда пишутся файлы: в папку проекта, а у проекта без файла — в общую папку записей.
    pub fn record_folder(&self) -> Option<PathBuf> {
        match self.session.file().and_then(Path::parent) {
            Some(folder) => Some(folder.join(FOLDER)),
            None => self.recorder.loose.clone(),
        }
    }

    /// Дорожка для записи, когда ни одну не подготовили: выбранная, если правее курсора на ней
    /// пусто, иначе новая.
    fn hire_track(&mut self, from: Time) -> Option<TrackId> {
        let free = |track: &TrackId| {
            let track = self.project().track(*track);
            track.is_some_and(|track| track.items.iter().all(|item| item.end() <= from))
        };
        let track = match self.selected_track().filter(free) {
            Some(track) => track,
            None => self.add_track(false)?,
        };
        self.select_track(track);
        self.wire(track);
        self.recorder.hired = Some(track);
        Some(track)
    }

    /// Вход открыт: создать файлы и пустить музыку.
    fn begin_take(&mut self) {
        // пока вход открывался, на ленте могли начать жест
        self.cancel_drag();
        self.end_preview();
        if self.recorder.armed.is_empty() {
            let from = self.now();
            if self.hire_track(from).is_none() {
                self.close_idle_input();
                return;
            }
        }
        if let Err(why) = self.start_take() {
            self.release_hired();
            self.record_failed(format!("Запись не началась. {why}"));
        }
    }

    fn start_take(&mut self) -> Result<(), String> {
        let folder = self.record_folder().ok_or("Сначала сохраните проект")?;
        fs::create_dir_all(&folder).map_err(|e| format!("Папка {} не создалась: {e}", folder.display()))?;
        let project = self.session.snapshot();
        let mut tracks: Vec<(TrackId, PathBuf)> = Vec::new();
        let mut takes = Vec::new();
        let mut names = Vec::new();
        for track in &project.tracks {
            let Some(channels) = self.armed(track.id) else {
                continue;
            };
            let taken: Vec<PathBuf> = tracks.iter().map(|(_, path)| path.clone()).collect();
            let path = free_path(&folder, &track.name, &taken);
            tracks.push((track.id, path.clone()));
            names.push(track.name.clone());
            takes.push(Take {
                path,
                channels: channels.list(),
            });
        }
        let Line::Open(input) = &mut self.recorder.line else {
            return Err("Вход закрылся".into());
        };
        // сначала файлы: их создание может занять секунду, если диск спал. Музыка идёт следом, а
        // то, что записано до неё, останется за левым краем
        input
            .record(takes)
            .map_err(|e| format!("Файл не создался: {e}"))?;
        for level in &mut self.recorder.levels {
            level.peak = 0.0;
        }
        let from = self.now();
        let late = self.record_lateness();
        // музыка, которая уже идёт, не прерывается
        let cue = self.player.play_on();
        let joined = cue.is_some();
        // место, с которого пишут, на виду, даже если ленту прокрутили в сторону
        self.view.reveal(from, self.lane_width);
        self.recorder.running = Some(Running {
            tracks,
            from,
            cue,
            heard: None,
            asked: clock::now(),
            late,
            underruns: self.player.state().underruns,
            moved: false,
            joined,
        });
        // дорожки, на которые идёт запись, молчат: их прежний звук она заменит. Повтор выключен
        self.play_shown();
        self.sync_loop();
        if cue.is_none() {
            self.played_from = from;
            let cue = self.player.play_through(from);
            if let Some(running) = &mut self.recorder.running {
                running.cue = Some(cue);
                running.asked = clock::now();
            }
        }
        self.session.note("record-start");
        self.info(format!(
            "Идёт запись. Закончить: Ctrl+R или Пробел. Пишется на {}",
            onto(&names)
        ));
        Ok(())
    }

    /// Проект, который играет плеер: тот, что на экране, а во время записи без звука дорожек, на
    /// которые она идёт.
    pub(super) fn audible(&self) -> Arc<Project> {
        let shown = self.shown_snapshot();
        let Some(running) = &self.recorder.running else {
            return shown;
        };
        let mut project = Project::clone(&shown);
        for track in &mut project.tracks {
            if running.tracks.iter().any(|(id, _)| *id == track.id) {
                Arc::make_mut(track).items.clear();
            }
        }
        Arc::new(project)
    }

    /// Звуковую карту сменили на ходу: запись идёт дальше, а музыка продолжается с места `at`.
    /// Возвращает, шла ли запись.
    pub(super) fn carry_recording(&mut self, at: Time) -> bool {
        let late = self.record_lateness();
        let Some(running) = &mut self.recorder.running else {
            return false;
        };
        let cue = self.player.play_through(at);
        // место записи считается от первой карты, если музыка успела из неё прозвучать
        running.cue = running.heard.is_none().then_some(cue);
        if running.heard.is_none() {
            // музыка станет слышна уже из новой карты, и поправка нужна её
            running.late = late;
        }
        running.underruns = 0;
        running.moved = true;
        true
    }

    /// Закончить запись: звук останавливается, а записанное ложится на дорожки одним шагом отмены.
    /// С `back` курсор возвращается туда, откуда начали слушать, иначе встаёт в конец записи.
    pub fn stop_recording(&mut self, back: bool) {
        let Some(mut running) = self.recorder.running.take() else {
            return;
        };
        running.listen(&self.player);
        let state = self.player.state();
        let slipped = running.moved || state.underruns > running.underruns;
        self.player.stop();
        self.session.note("stop");
        let (recorded, trouble) = match &mut self.recorder.line {
            Line::Open(input) => (input.finish(), input.problem()),
            _ => (None, None),
        };
        self.cursor = running.from;
        match recorded {
            Some(recorded) => self.place_take(&running, recorded, slipped, trouble.as_ref()),
            None => self.record_failed("Запись оборвалась: программа не дождалась конца файла".into()),
        }
        if back {
            self.cursor = self.played_from;
        }
        // на дорожках снова слышно всё, что на них лежит
        self.play_shown();
        self.release_hired();
        if let Some(why) = trouble {
            // чем кончилась запись, уже сказано, и вход там назван
            self.input_failed(why, true);
        }
    }

    fn record_failed(&mut self, text: String) {
        self.tell(Happened::RecordFailed(text.clone()));
        self.error(text);
    }

    /// Дорожка, которую подготовила сама команда «Запись», снова обычная.
    fn release_hired(&mut self) {
        if let Some(track) = self.recorder.hired.take() {
            self.recorder.armed.remove(&track);
        }
        self.close_idle_input();
    }

    /// Положить записанное на дорожки и сказать, что вышло.
    fn place_take(
        &mut self,
        running: &Running,
        recorded: Recorded,
        slipped: bool,
        trouble: Option<&InputError>,
    ) {
        let Recorded {
            rate,
            started,
            files,
            lost,
            problem,
        } = recorded;
        let broken = trouble
            .map(|_| "Вход отключился".to_string())
            .or_else(|| problem.map(|why| format!("Запись оборвалась: {why}")));
        if files.is_empty() {
            let why = broken.unwrap_or_else(|| "Со входа не пришло ни одного звука".into());
            return self.record_failed(format!("{why}. На дорожку ничего не легло"));
        }

        let mut actions = Vec::new();
        let mut grid = self.project().sample_rate;
        // первая запись задаёт частоту проекта: тогда её сэмплы идут в готовый файл как есть
        if self.project().sources.is_empty() && rate != grid && PROJECT_RATES.contains(&rate) {
            actions.push(Action::SetSampleRate { rate });
            grid = rate;
        }
        let place = running.place(started, rate, grid);
        let skipped = place.offset.to_frames_round(rate).max(0) as u64;
        let xfade = if self.auto_crossfade {
            Time::from_millis(CROSSFADE_MS).snap_to_frames(grid)
        } else {
            Time::ZERO
        };
        let (mut length, mut peak) = (Time::ZERO, None::<f32>);
        let mut names = Vec::new();
        let mut waves = Vec::new();
        for file in files {
            let Some((track, _)) = running.tracks.iter().find(|(_, path)| *path == file.path) else {
                continue;
            };
            let text = file.path.to_string_lossy().into_owned();
            length = length.max(Time::from_frames(file.frames as i64, rate) - place.offset);
            names.extend(self.project().track(*track).map(|found| found.name.clone()));
            actions.push(Action::Record {
                track: *track,
                path: text.clone(),
                sample_rate: rate,
                channels: file.channels,
                frames: file.frames,
                pos: place.pos,
                offset: place.offset,
                xfade,
            });
            if let Some(wave) = file.wave {
                let found = loudest(&wave, skipped);
                peak = Some(peak.map_or(found, |peak| peak.max(found)));
                waves.push((text, wave));
            }
        }
        if length < MIN_ITEM_LEN {
            // звука в этих файлах нет: их только что создала сама запись
            for (_, path) in &running.tracks {
                let _ = fs::remove_file(path);
            }
            let short = "Запись слишком короткая: на дорожку ничего не легло";
            return match broken {
                Some(why) => self.record_failed(format!("{why}. На дорожку ничего не легло")),
                None => self.info(short),
            };
        }
        for (path, wave) in waves {
            self.media.insert_wave(&path, wave);
        }
        let folder = running.tracks.first().and_then(|(_, path)| path.parent());
        let folder = folder.map(|path| path.display().to_string()).unwrap_or_default();
        let outcomes = match self.session.apply_all(actions) {
            Ok(outcomes) => outcomes,
            Err(e) => {
                return self.record_failed(format!(
                    "Записанное не легло на дорожку: {e}. Файл остался в папке {folder}"
                ));
            }
        };
        self.sync();
        self.selection = outcomes
            .iter()
            .filter_map(|made| made.items.first().copied())
            .collect();
        self.cursor = self.on_grid(place.pos + length);
        self.tell(Happened::Recorded {
            seconds: length.as_secs_f64(),
            tracks: names.len(),
            shift: running.late as f64 / 1e6,
        });

        let clock = format_clock(length);
        let mut text = format!("Записано на {}: {clock}", onto(&names));
        // о полной тишине скажет замечание ниже: пика у неё нет
        if let Some(peak) = peak.filter(|peak| *peak > NO_PEAK) {
            text += &format!(", пик {} дБ", db_text(20.0 * peak.log10()));
        }
        // запись лежит точно под музыкой, но звучать будет с задержкой своей дорожки: о ней легко
        // забыть
        let mut recorded = running
            .tracks
            .iter()
            .filter_map(|(track, _)| self.project().track(*track));
        if let Some(track) = recorded.find(|track| !track.delay.is_zero()) {
            let delay = delay_text(track.delay.as_millis_f64());
            text += &format!(
                ". У дорожки «{}» своя задержка {delay}, и запись звучит с ней",
                track.name
            );
        }
        // чем бы запись ни кончилась, то, что успели записать, уже на дорожке
        if let Some(why) = broken {
            self.tell(Happened::RecordFailed(why.clone()));
            return self.error(format!("{why}. {text}"));
        }
        let lost_time = Time::from_frames(lost as i64, rate);
        // без музыки сбиваться не с чем
        let music = self.project().tracks.iter().any(|track| {
            !track.items.is_empty() && !running.tracks.iter().any(|(recorded, _)| *recorded == track.id)
        });
        let remark = match peak {
            Some(peak) if peak >= OVERLOAD => {
                Some("Звук перегружен: убавьте уровень на входе и запишите ещё раз".to_string())
            }
            Some(peak) if peak < SILENT => Some(
                "На записи тишина: проверьте, тот ли вход и канал выбран и не убавлен ли микрофон"
                    .to_string(),
            ),
            _ if lost > 0 => Some(format!(
                "Часть звука со входа пропала ({}), на её месте тишина: компьютер не успевал",
                super::length_text(lost_time)
            )),
            _ if slipped && music => Some(
                "Музыка во время записи прерывалась: дальше этих мест запись может с ней не сойтись"
                    .to_string(),
            ),
            _ => None,
        };
        match remark {
            Some(remark) => self.warn(format!("{text}. {remark}")),
            None => {
                self.info(text);
                if running.joined && music {
                    self.remind(Reminder::After);
                }
            }
        }
    }

    /// Открывают другой проект, а запись идёт: закрыть файл. Он остаётся на диске, но ни на какую
    /// дорожку уже не ляжет. Экран до этого не доводит: он сначала заканчивает запись.
    pub(super) fn forget_recording(&mut self) {
        self.close_delay();
        if self.recorder.running.take().is_some() {
            if let Line::Open(input) = &mut self.recorder.line {
                let _ = input.finish();
            }
        }
        self.call_off();
        self.recorder.hired = None;
        self.recorder.armed.clear();
        self.recorder.wiring.clear();
        self.close_idle_input();
    }

    /// Дорожек не стало (отмена, удаление): их номера могут достаться новым, а те к записи не
    /// готовили.
    pub(super) fn retain_armed(&mut self) {
        let project = self.session.project();
        let recorder = &mut self.recorder;
        let before = recorder.armed.len();
        recorder.armed.retain(|track| project.track(*track).is_some());
        recorder.wiring.retain(|track, _| project.track(*track).is_some());
        if recorder.armed.len() != before {
            self.close_idle_input();
        }
    }

    /// Запись, которая идёт на дорожку `track`: где она лежит и какая у неё волна.
    pub fn live_take(&self, track: TrackId) -> Option<LiveTake<'_>> {
        let running = self.recorder.running.as_ref()?;
        let file = running.tracks.iter().position(|(id, _)| *id == track)?;
        let Line::Open(input) = &self.recorder.line else {
            return None;
        };
        let recording = input.recording()?;
        let rate = input.rate();
        let place = running.place(recording.started()?, rate, self.project().sample_rate);
        let len = Time::from_frames(recording.frames() as i64, rate) - place.offset;
        Some(LiveTake {
            recording,
            file,
            pos: place.pos,
            len: len.max(Time::ZERO),
            offset: place.offset,
            rate,
        })
    }

    /// Сколько уже идёт запись.
    pub fn recorded_time(&self) -> Option<Time> {
        let running = self.recorder.running.as_ref()?;
        Some((self.now() - running.from).max(Time::ZERO))
    }

    /// Лежат ли записи проекта в общей папке записей, а не рядом с ним: туда они попадают, пока у
    /// проекта нет файла.
    pub(super) fn has_loose_recordings(&self) -> bool {
        let Some(loose) = &self.recorder.loose else {
            return false;
        };
        // проект могли сохранить и туда, где эта папка внутри: тогда его записи уже при нём
        let folder = self.session.file().and_then(Path::parent);
        if folder.is_some_and(|folder| loose.starts_with(folder)) {
            return false;
        }
        let sources = &self.project().sources;
        sources
            .iter()
            .any(|source| Path::new(&source.path).starts_with(loose))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_input_offers_every_channel_and_every_pair() {
        use InputChannels::{Mono, Stereo};
        assert_eq!(InputChannels::choices(1), [Mono(0)]);
        assert_eq!(InputChannels::choices(2), [Mono(0), Mono(1), Stereo(0)]);
        assert_eq!(
            InputChannels::choices(5),
            [Mono(0), Mono(1), Mono(2), Mono(3), Mono(4), Stereo(0), Stereo(2)]
        );
        assert!(InputChannels::choices(0).is_empty());
        for count in 1..=64 {
            assert!(InputChannels::choices(count).iter().all(|c| c.fits(count)));
        }
        assert!(!Mono(1).fits(1) && !Stereo(0).fits(1) && !Stereo(u16::MAX).fits(u16::MAX));
        assert_eq!(
            (Mono(0).text(), Stereo(2).text()),
            ("Канал 1".into(), "Каналы 3–4".into())
        );
        assert_eq!((Mono(4).list(), Stereo(2).list()), (vec![4], vec![2, 3]));
    }

    #[test]
    fn a_track_name_makes_a_file_name() {
        assert_eq!(file_stem("Вокал"), "Вокал");
        assert_eq!(file_stem("Гитара: дубль 2/3?"), "Гитара дубль 2 3");
        assert_eq!(file_stem("  a \t b\n"), "a b");
        assert_eq!(file_stem("..."), "Дорожка");
        assert_eq!(file_stem(""), "Дорожка");
        assert_eq!(file_stem("Бас."), "Бас");
        assert_eq!(file_stem(&"щ".repeat(200)).chars().count(), NAME_MAX);
    }

    #[test]
    fn a_new_recording_never_takes_a_name_that_is_in_use() {
        let dir = std::env::temp_dir().join(format!("mixpilot-record-names-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let first = free_path(&dir, "Вокал", &[]);
        assert_eq!(first, dir.join("Вокал, запись 1.wav"));
        // такое же имя у соседней дорожки той же записи, файла которой ещё нет
        assert_eq!(
            free_path(&dir, "Вокал", std::slice::from_ref(&first)),
            dir.join("Вокал, запись 2.wav")
        );
        fs::write(&first, "звук").unwrap();
        fs::write(dir.join("Вокал, запись 3.wav"), "звук").unwrap();
        assert_eq!(free_path(&dir, "Вокал", &[]), dir.join("Вокал, запись 2.wav"));
        assert_eq!(free_path(&dir, "Бас", &[]), dir.join("Бас, запись 1.wav"));
        let _ = fs::remove_dir_all(&dir);
    }

    /// Запись с места `from`, у которой место `place` стало слышно в момент `at`.
    fn running(from: Time, heard: Option<(u64, Time)>) -> Running {
        let (player, _card) = Player::new(48_000);
        Running {
            tracks: Vec::new(),
            from,
            cue: Some(player.play_through(from)),
            heard,
            asked: 1_000_000_000,
            late: 0,
            underruns: 0,
            moved: false,
            joined: false,
        }
    }

    #[test]
    fn a_recording_lies_where_the_music_was_heard() {
        let at = Time::from_secs(10);
        // вход слушали уже 100 мс, когда музыка дошла до ушей: эти 100 мс — до начала
        let take = running(at, Some((2_000_000_000, at)));
        let place = take.place(1_900_000_000, 48_000, 48_000);
        assert_eq!((place.pos, place.offset), (at, Time::from_frames(4800, 48_000)));
        // вход опоздал на 5 мс: запись начинается на 5 мс правее
        let place = take.place(2_005_000_000, 48_000, 48_000);
        assert_eq!((place.pos, place.offset), (at + Time::from_millis(5), Time::ZERO));
        // начали на ходу: известно, когда было слышно место на 0,5 с раньше
        let on_the_go = running(at, Some((2_000_000_000, at - Time::from_millis(500))));
        let place = on_the_go.place(2_490_000_000, 44_100, 48_000);
        assert_eq!((place.pos, place.offset), (at, Time::from_frames(441, 44_100)));
        // звук до карты так и не дошёл: считаем от пуска
        let place = running(at, None).place(990_000_000, 48_000, 48_000);
        assert_eq!((place.pos, place.offset), (at, Time::from_frames(480, 48_000)));
    }

    #[test]
    fn a_known_delay_moves_the_recording_to_the_left() {
        let at = Time::from_secs(10);
        let take = |late: i64| Running {
            late,
            ..running(at, Some((2_000_000_000, at)))
        };
        // звук приходит на 40 мс позже, чем говорит система: в файле он лежит на столько же правее
        let place = take(40_000_000).place(1_900_000_000, 48_000, 48_000);
        assert_eq!((place.pos, place.offset), (at, Time::from_frames(6720, 48_000)));
        let place = take(40_000_000).place(2_005_000_000, 48_000, 48_000);
        assert_eq!((place.pos, place.offset), (at, Time::from_frames(1680, 48_000)));
        // бывает и раньше: тогда запись сдвигается вправо
        let place = take(-3_000_000).place(2_005_000_000, 48_000, 48_000);
        assert_eq!((place.pos, place.offset), (at + Time::from_millis(8), Time::ZERO));
    }

    #[test]
    fn the_loudest_sample_is_found_in_every_channel() {
        let wave = Peaks::from_samples(2, &[0.9, 0.0, 0.1, -0.5, 0.2, 0.3]);
        assert_eq!(loudest(&wave, 0), 0.9);
        assert_eq!(loudest(&Peaks::empty(1), 0), 0.0);
    }

    #[test]
    fn mixing_goes_on_during_a_recording_and_cutting_waits() {
        let track = TrackId(1);
        assert!(goes_with_recording(&Action::SetTrackMute { track, mute: true }));
        assert!(goes_with_recording(&Action::AddMarker {
            pos: Time::ZERO,
            name: String::new()
        }));
        assert!(!goes_with_recording(&Action::RemoveTrack { track }));
        assert!(!goes_with_recording(&Action::SetSampleRate { rate: 44_100 }));
        assert!(!goes_with_recording(&Action::Delete {
            items: Vec::new(),
            ripple: false
        }));
    }
}
