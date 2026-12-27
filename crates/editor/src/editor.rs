//! Редактор без окна: открытый проект, курсор, выделение, звук и команды над ними.
//!
//! Экран только показывает это состояние и вызывает команды. Поэтому всё, что редактор умеет,
//! проверяется тестами без единой нарисованной точки.

mod delay;
mod record;

pub use delay::{Correction, DelayState, DelayTrouble, Route, DELAY_RANGE};
pub use record::{InputChannels, InputChoice, InputState, LiveTake, FOLDER as RECORD_FOLDER};

use crate::autosave::{self, Autosave, Leftover};
use crate::collect::{self, Collected, Collecting, Placed};
use crate::drag::{length_text, Drag};
use crate::incoming::{self, Incoming};
use crate::media::{Media, Spectrum, Wave};
use crate::meters::Meters;
use crate::view::{TimeView, MAX_PX_PER_SEC, MIN_PX_PER_SEC};
use mixpilot_editor_audio::{
    item_peak, learn_noise, measure_file, render_to_file, Library, Measure, Player, PlayerState,
    RenderReport, RenderSpec, SampleFormat, SourceBank, WavFile,
};
use mixpilot_editor_core::{
    file, format_clock, parse_clock, Action, ActionError, ChainOf, EffectId, EffectKind, EffectType, Item,
    ItemGain, ItemId, Marker, MarkerId, Outcome, Project, Session, SourceId, Time, TrackId, GAIN_MAX_DB,
    MIN_ITEM_LEN, TICKS_PER_SECOND,
};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};
use std::sync::mpsc::{channel, Receiver, TryRecvError};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// Частота нового проекта, пока в нём нет записей. Первая запись приносит свою.
pub const DEFAULT_RATE: u32 = 48_000;

/// Длина автокроссфейда на стыке после «Удалить выделенную область», мс: стык не щёлкает, а
/// звука по краям вырезанного в нём почти не слышно.
pub const CROSSFADE_MS: i64 = 10;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoticeKind {
    Info,
    Warning,
    Error,
}

/// Сообщение в строке состояния: чем кончилась последняя команда.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notice {
    pub kind: NoticeKind,
    pub text: String,
}

/// Чем кончилась команда «Сохранить».
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Saved {
    Done,
    /// У проекта ещё нет файла: нужно спросить, куда сохранять.
    NeedsPath,
    Failed,
}

/// Чем занят экспорт.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExportStage {
    /// Проект сводится в файл.
    Writing,
    /// Готовый файл читается с диска и измеряется.
    Measuring,
}

/// Готовый файл последнего экспорта и то, что в нём получилось.
#[derive(Debug, Clone, PartialEq)]
pub struct Exported {
    pub path: PathBuf,
    /// Длина файла.
    pub length: Time,
    pub report: RenderReport,
    /// Измерение файла, прочитанного с диска: громкость, пики, тишина по краям, щелчки. Если
    /// измерения нет — причина словами.
    pub measure: Result<Measure, String>,
}

/// Чем кончился экспорт.
#[derive(Debug, Clone, PartialEq)]
// такое значение одно на экспорт: место, которое занимают пустые варианты, не важно
#[allow(clippy::large_enum_variant)]
pub enum ExportEnd {
    /// Файл записан. Внутри его измерение, как в [`Exported::measure`].
    Written(Result<Measure, String>),
    /// Экспорт остановили: файла нет.
    Cancelled,
    /// Файл не записался, и почему.
    Failed(String),
}

/// Экспорт, который кончился последним: какой файл писали и чем кончилось. В отличие от
/// [`Exported`], остаётся и после неудачи, и после того, как открыли другой проект.
#[derive(Debug, Clone, PartialEq)]
pub struct ExportEnded {
    pub path: PathBuf,
    pub end: ExportEnd,
}

/// Что вышло или не вышло с файлами. Программа вокруг редактора пишет об этом в журнал работы.
#[derive(Debug, Clone, PartialEq)]
pub enum Happened {
    OpenFailed(String),
    SaveFailed(String),
    /// Готовый файл записан: сколько в нём секунд и какой он частоты.
    Exported {
        seconds: f64,
        rate: u32,
    },
    ExportFailed(String),
    /// Запись со входа легла на дорожки: сколько в ней секунд, сколько дорожек и на сколько
    /// миллисекунд раньше её поставила измеренная задержка.
    Recorded {
        seconds: f64,
        tracks: usize,
        shift: f64,
    },
    RecordFailed(String),
    /// Задержку записи измерили: на сколько миллисекунд запись приходила позже.
    DelayMeasured(f64),
    /// Измерить её не вышло: причина одним словом.
    DelayFailed(&'static str),
}

/// Больше стольких событий не держим: редактор сам по себе их никому не отдаёт.
const HAPPENED_MOST: usize = 32;

/// Что ответил поток экспорта, когда файл записан.
struct Written {
    report: RenderReport,
    /// `Ok(None)` — измерение прервали.
    measure: Result<Option<Measure>, String>,
}

type ExportResult = Result<Option<Written>, String>;

struct Export {
    path: PathBuf,
    /// Частота готового файла.
    rate: u32,
    /// Готовая доля записи файла и его измерения, в тысячных.
    written: Arc<AtomicU32>,
    measured: Arc<AtomicU32>,
    cancel: Arc<AtomicBool>,
    done: Receiver<ExportResult>,
    worker: JoinHandle<()>,
}

impl Export {
    /// Остановить экспорт и дождаться его потока: пока поток жив, он держит открытыми записи
    /// проекта и готовый файл. Ждать недолго: поток проверяет отмену после каждого блока звука.
    /// Возвращает то, что поток успел: недописанный файл он убирает сам, записанный остаётся.
    fn stop(self) -> (PathBuf, u32, ExportResult) {
        self.cancel.store(true, Relaxed);
        let _ = self.worker.join();
        let result = self
            .done
            .try_recv()
            .unwrap_or_else(|_| Err("поток экспорта оборвался".into()));
        (self.path, self.rate, result)
    }
}

/// Измерить готовый файл. Он читается с диска заново: измеряется то, что на самом деле записано,
/// после округления до 24 бит и среза по полной шкале. `Ok(None)` — измерение прервали.
fn measure_written(
    path: &Path,
    progress: &AtomicU32,
    cancel: &AtomicBool,
) -> Result<Option<Measure>, String> {
    let file = WavFile::open(path).map_err(|e| e.to_string())?;
    measure_file(&file, progress, cancel).map_err(|e| e.to_string())
}

/// Шаг воспроизведения длиннее этого — уже не звук подряд, а перескок: он в отпечаток шума не идёт.
const LEARN_STEP_MAX: Time = Time(TICKS_PER_SECOND);

/// Шумоподавление запоминает шум, пока идёт звук: всё, что прозвучало, пойдёт в его отпечаток.
#[derive(Debug, Clone, PartialEq)]
struct NoiseLearning {
    chain: ChainOf,
    effect: EffectId,
    /// Отрезки ленты, которые прозвучали, по порядку.
    ranges: Vec<(Time, Time)>,
    /// Где был звук, когда на него смотрели в прошлый раз. Пока звук стоит, места нет.
    last: Option<Time>,
}

impl NoiseLearning {
    /// Звук дошёл до места `state`: отрезок от прошлого места до этого прозвучал.
    fn listen(&mut self, state: PlayerState) {
        if !state.playing {
            self.last = None;
            return;
        }
        let now = state.position;
        if let Some(last) = self.last {
            // повтор начался с начала, звук перескочил: такой шаг не прозвучал
            if now > last && now - last <= LEARN_STEP_MAX {
                match self.ranges.last_mut() {
                    Some(range) if range.1 == last => range.1 = now,
                    _ => self.ranges.push((last, now)),
                }
            }
        }
        self.last = Some(now);
    }

    /// Сколько звука уже запомнено.
    fn heard(&self) -> Time {
        self.ranges
            .iter()
            .fold(Time::ZERO, |sum, (from, to)| sum + (*to - *from))
    }
}

/// Сбор записей в папку проекта, который идёт сейчас. Открыли другой проект — сбор
/// останавливается.
struct Collect {
    job: Collecting,
    /// Записи, которых нет на диске: их не скопировать.
    missing: Vec<String>,
}

pub struct Editor {
    session: Session,
    library: Library,
    bank: SourceBank,
    /// Записи проекта, которые не открылись, и почему.
    missing: Vec<(SourceId, String)>,
    media: Media,
    player: Player,
    /// Как открыть выход на звуковую карту заново, если она пропала или система выбрала другую.
    reopen: Option<Box<dyn FnMut() -> Player>>,
    /// Вместо настоящей карты сейчас «карта без звука»: настоящую редактор продолжает искать.
    output_lost: bool,
    /// Когда выход открывали заново в последний раз.
    output_tried: Option<Instant>,
    /// Как часто открывать выход заново, пока звуковой карты нет или она не держится.
    pub output_retry: Duration,
    /// Состояние проекта во время незаконченного жеста (тянут ручку громкости, край элемента):
    /// его видно и слышно, но в историю оно попадёт только с концом жеста.
    preview: Option<Arc<Project>>,
    /// Жест мышью на ленте, который сейчас идёт: тянут край, элемент или ручку фейда.
    pub(crate) drag: Option<Drag>,
    cursor: Time,
    selection: BTreeSet<ItemId>,
    /// Выделение времени на линейке: от и до, начало раньше конца.
    time_sel: Option<(Time, Time)>,
    /// Автокроссфейд: стык после «Удалить выделенную область» сходится кроссфейдом.
    auto_crossfade: bool,
    /// Привязка: то, что тянут мышью, и курсор после щелчка по линейке прилипают к маркерам,
    /// краям регионов и элементов, курсору и началу проекта.
    snap: bool,
    /// Повтор: звук ходит по кругу в выделенном времени, а без выделения — по всему проекту.
    repeat: bool,
    /// Отрезок повтора, который плеер уже знает.
    applied_loop: Option<(Time, Time)>,
    /// Место, с которого начато прослушивание: к нему возвращает «стоп с возвратом».
    played_from: Time,
    pub view: TimeView,
    /// Ширина ленты в точках. Её сообщает экран; нужна, чтобы показать проект целиком.
    pub lane_width: f64,
    /// Показать проект целиком, как только экран сообщит ширину ленты.
    pub fit_pending: bool,
    /// Дорожка, до которой лента пролистается на следующем кадре.
    pub(crate) reveal_track: Option<TrackId>,
    notice: Option<Notice>,
    export: Option<Export>,
    exported: Option<Exported>,
    /// Сколько раз экспорт закончился записанным файлом.
    export_count: u64,
    /// Экспорт, который кончился последним, и сколько их кончилось всего, чем бы ни кончились.
    ended: Option<ExportEnded>,
    export_ends: u64,
    /// Чего ещё не забрали через [`Editor::take_happened`].
    happened: Vec<Happened>,
    collect: Option<Collect>,
    /// Выбранная дорожка: импорт кладёт запись на неё, новая дорожка встаёт под ней.
    selected_track: Option<TrackId>,
    /// Дорожки, под которыми видна полоса огибающей громкости.
    envelopes: BTreeSet<TrackId>,
    /// Чьё окно эффектов открыто: дорожки или мастера.
    effects_of: Option<ChainOf>,
    /// Эффект, настройки которого показывает окно эффектов.
    chosen_effect: Option<EffectId>,
    /// Шумоподавление запоминает шум, пока идёт звук.
    learning: Option<NoiseLearning>,
    /// Лента показывает спектрограммы записей вместо волн.
    spectrogram: bool,
    /// Индикаторы уровня дорожек и мастера.
    meters: Meters,
    /// Открыт ли микшер.
    mixer: bool,
    /// Номер открытого проекта: растёт, когда открывают другой проект или новый.
    epoch: u64,
    started: Instant,
    /// Копия проекта на случай сбоя.
    autosave: Autosave,
    /// Запись со входа: какие дорожки к ней готовы, что со входом и что пишется сейчас.
    recorder: record::Recorder,
    /// Окно «Задержка записи» и поправки, которые в нём измерили.
    delay: delay::Tuning,
    /// Как часто пробовать открыть вход снова, пока он не работает, а дорожка его ждёт.
    pub input_retry: Duration,
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.to_string_lossy().into_owned())
}

/// До какого уровня нормализация поднимает или опускает пик элемента, дБFS: запас в 1 дБ до
/// полной шкалы, как у готового файла курса.
pub const NORMALIZE_PEAK_DB: f32 = -1.0;

/// Пик тише этого (−100 дБFS) — тишина: нормализовать в ней нечего.
const SILENCE: f32 = 1.0e-5;

/// Децибелы для показа: один знак после запятой, запятая и настоящий минус.
pub fn db_text(db: f32) -> String {
    if !db.is_finite() {
        return "−∞".into();
    }
    let rounded = (db * 10.0).round() / 10.0;
    let sign = if rounded < 0.0 {
        "−"
    } else if rounded > 0.0 {
        "+"
    } else {
        ""
    };
    format!("{sign}{:.1}", rounded.abs()).replace('.', ",")
}

/// Секунды для показа: один знак после запятой, «1,5».
pub fn seconds_text(time: Time) -> String {
    format!("{:.1}", time.as_secs_f64()).replace('.', ",")
}

pub(crate) fn rate_text(rate: u32) -> String {
    // все знаки, что есть: 22 050 Гц — это «22,05 кГц», а не «22,1 кГц»
    let khz = format!("{:.3}", f64::from(rate) / 1000.0);
    let khz = khz.trim_end_matches('0').trim_end_matches('.');
    format!("{} кГц", khz.replace('.', ","))
}

impl Editor {
    /// Редактор с пустым проектом. `player` — уже открытый выход на звуковую карту.
    pub fn new(player: Player) -> Editor {
        let mut editor = Editor {
            session: Session::new(Project::new(DEFAULT_RATE)),
            library: Library::default(),
            bank: SourceBank::default(),
            missing: Vec::new(),
            media: Media::default(),
            player,
            reopen: None,
            output_lost: false,
            output_tried: None,
            output_retry: Duration::from_secs(2),
            preview: None,
            drag: None,
            cursor: Time::ZERO,
            selection: BTreeSet::new(),
            time_sel: None,
            auto_crossfade: true,
            snap: true,
            repeat: false,
            applied_loop: None,
            played_from: Time::ZERO,
            view: TimeView::default(),
            lane_width: 1000.0,
            fit_pending: false,
            reveal_track: None,
            notice: None,
            export: None,
            exported: None,
            export_count: 0,
            ended: None,
            export_ends: 0,
            happened: Vec::new(),
            collect: None,
            selected_track: None,
            envelopes: BTreeSet::new(),
            effects_of: None,
            chosen_effect: None,
            learning: None,
            spectrogram: false,
            meters: Meters::default(),
            mixer: false,
            epoch: 1,
            started: Instant::now(),
            autosave: Autosave::off(),
            recorder: record::Recorder::default(),
            delay: delay::Tuning::default(),
            input_retry: Duration::from_secs(2),
        };
        editor.show_drawn_envelopes();
        if let Some(problem) = editor.player.output_problem() {
            editor.output_lost = true;
            editor.warn(format!("Звука не будет: {problem}"));
        }
        editor
    }

    /// С этого момента редактор следит за звуковой картой. Если она пропала или система выбрала
    /// другую (воткнули наушники, отключили колонки), он открывает выход заново через `open` и
    /// играет дальше с того же места. Пока карты нет совсем, работает «карта без звука», а
    /// настоящую редактор ищет раз в `output_retry`.
    pub fn follow_output(&mut self, open: impl FnMut() -> Player + 'static) {
        self.reopen = Some(Box::new(open));
    }

    // ---- что показывать ----

    /// Проект как он записан в истории.
    pub fn project(&self) -> &Project {
        self.session.project()
    }

    /// Проект, который сейчас видно и слышно: во время незаконченного жеста он уже изменён.
    pub fn shown(&self) -> &Project {
        self.preview.as_deref().unwrap_or(self.session.project())
    }

    /// Снимок того же проекта: с ним экран рисует кадр, пока редактор выполняет команды.
    pub fn shown_snapshot(&self) -> Arc<Project> {
        self.preview.clone().unwrap_or_else(|| self.session.snapshot())
    }

    pub fn session(&self) -> &Session {
        &self.session
    }

    /// Номер открытого проекта. Меняется, когда редактор открывает другой проект или новый: у
    /// каждого открытого проекта своя история и свой журнал.
    pub fn epoch(&self) -> u64 {
        self.epoch
    }

    pub fn cursor(&self) -> Time {
        self.cursor
    }

    pub fn selection(&self) -> &BTreeSet<ItemId> {
        &self.selection
    }

    pub fn is_selected(&self, item: ItemId) -> bool {
        self.selection.contains(&item)
    }

    pub fn notice(&self) -> Option<&Notice> {
        self.notice.as_ref()
    }

    pub fn player(&self) -> &Player {
        &self.player
    }

    pub fn playing(&self) -> bool {
        self.player.state().playing
    }

    /// Место, которое сейчас звучит. Пока звук стоит, его нет.
    pub fn playhead(&self) -> Option<Time> {
        let state = self.player.state();
        state.playing.then_some(state.position)
    }

    /// Место, к которому относятся команды «разрезать» и «маркер»: то, что звучит, а когда звук
    /// стоит — курсор.
    pub fn now(&self) -> Time {
        self.playhead().map(|t| self.on_grid(t)).unwrap_or(self.cursor)
    }

    /// Открытая запись: из неё лента читает сэмплы на крупном масштабе.
    pub fn file_of(&self, source: SourceId) -> Option<&Arc<WavFile>> {
        self.bank.get(source)
    }

    /// Волна записи для ленты.
    pub fn wave_of(&self, source: SourceId) -> Option<&Wave> {
        let source = self.shown().source(source)?;
        self.media.wave(&source.path)
    }

    /// Спектрограмма записи для ленты. Её строят, только пока лента показывает спектрограммы.
    pub fn spectrum_of(&self, source: SourceId) -> Option<&Spectrum> {
        let source = self.shown().source(source)?;
        self.media.spectrum(&source.path)
    }

    /// Индикаторы уровня дорожек и мастера.
    pub fn meters(&self) -> &Meters {
        &self.meters
    }

    /// Сбросить цифру пика на индикаторе дорожки.
    pub fn reset_track_peak(&mut self, track: TrackId) {
        self.meters.reset_track(track);
        self.reset_input_peak(track);
    }

    /// Сбросить цифры пиков на индикаторе мастера.
    pub fn reset_master_peak(&mut self) {
        self.meters.reset_master();
    }

    /// Записать в журнал занятия то, что проект не меняет: например, что открыли окно
    /// «Параметры проекта». По журналу урок видит, что ученик делал.
    pub fn note(&mut self, code: &str) {
        self.session.note(code);
    }

    /// Открыт ли микшер.
    pub fn mixer_open(&self) -> bool {
        self.mixer
    }

    /// Открыть или закрыть микшер (Ctrl+M): полосу внизу окна, в которой у каждой дорожки свой
    /// фейдер и индикатор уровня. В проект это не пишется, а в журнал занятия идёт.
    pub fn set_mixer_open(&mut self, open: bool) {
        if self.mixer == open {
            return;
        }
        self.mixer = open;
        if open {
            self.session.note("mixer");
            self.info(
                "Микшер: у каждой дорожки свой фейдер громкости и индикатор уровня, слева мастер. \
                 Ctrl+M закрывает его",
            );
        } else {
            self.info("Микшер закрыт");
        }
    }

    /// Поставить частоту проекта («Параметры проекта», Alt+Enter). С ней выходит готовый файл;
    /// записи с другой частотой пересчитываются при сведении, на ленте ничего не сдвигается.
    pub fn set_project_rate(&mut self, rate: u32) {
        if rate == self.project().sample_rate {
            return;
        }
        if self.apply(Action::SetSampleRate { rate }).is_some() {
            self.info(format!(
                "Частота проекта: {}. С ней выйдет готовый файл",
                rate_text(rate)
            ));
        }
    }

    /// Лента показывает спектрограммы записей вместо волн.
    pub fn spectrogram(&self) -> bool {
        self.spectrogram
    }

    /// Показывать на ленте спектрограммы вместо волн. Спектрограммы записей начинают строиться в
    /// фоне, когда их впервые попросили показать.
    pub fn set_spectrogram(&mut self, on: bool) {
        if self.spectrogram == on {
            return;
        }
        self.spectrogram = on;
        if !on {
            self.info("На ленте снова волна");
            return;
        }
        let project = self.session.snapshot();
        for source in &project.sources {
            if let Some(file) = self.bank.get(source.id) {
                self.media.request_spectrum(&source.path, file);
            }
        }
        self.session.note("spectrogram");
        self.info(
            "Спектрограмма: внизу низкие частоты, вверху высокие, чем ярче, тем громче. Ровный свист \
             (звон) виден яркой чертой поперёк записи, гул сети виден чертой у самого низа",
        );
    }

    /// Открытые записи проекта: по ним работа в своём потоке собирает готовые файлы.
    pub fn bank(&self) -> &SourceBank {
        &self.bank
    }

    /// Почему запись не открылась.
    pub fn missing(&self, source: SourceId) -> Option<&str> {
        self.missing
            .iter()
            .find(|(id, _)| *id == source)
            .map(|(_, why)| why.as_str())
    }

    /// Имя проекта: имя его файла, а у несохранённого — «Новый проект».
    pub fn project_name(&self) -> String {
        match self.session.file() {
            Some(path) => path
                .file_stem()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| file_name(path)),
            None => "Новый проект".into(),
        }
    }

    /// Заголовок окна. Звёздочка — есть несохранённые правки.
    pub fn title(&self) -> String {
        let mark = if self.session.is_dirty() { "*" } else { "" };
        format!("{}{mark} — MixPilot Studio", self.project_name())
    }

    /// Частота проекта и его длина: строка для угла окна.
    pub fn summary(&self) -> String {
        let project = self.shown();
        format!(
            "{} · {}",
            rate_text(project.sample_rate),
            format_clock(project.end())
        )
    }

    /// Идёт фоновая работа: экрану стоит перерисовываться, даже если мышь не двигается.
    pub fn busy(&self) -> bool {
        self.playing()
            || self.media.building()
            || self.export.is_some()
            || self.collect.is_some()
            || self.recorder.active()
    }

    /// Чем будить экран, когда фоновая работа закончилась.
    pub fn set_wake(&mut self, wake: Arc<dyn Fn() + Send + Sync>) {
        self.media.set_wake(wake);
    }

    // ---- сообщения ----

    /// Показать сообщение в строке состояния.
    pub fn notify(&mut self, kind: NoticeKind, text: impl Into<String>) {
        self.notice = Some(Notice {
            kind,
            text: text.into(),
        });
    }

    pub(crate) fn info(&mut self, text: impl Into<String>) {
        self.notice = Some(Notice {
            kind: NoticeKind::Info,
            text: text.into(),
        });
    }

    fn warn(&mut self, text: impl Into<String>) {
        self.notice = Some(Notice {
            kind: NoticeKind::Warning,
            text: text.into(),
        });
    }

    fn error(&mut self, text: impl Into<String>) {
        self.notice = Some(Notice {
            kind: NoticeKind::Error,
            text: text.into(),
        });
    }

    fn tell(&mut self, what: Happened) {
        if self.happened.len() < HAPPENED_MOST {
            self.happened.push(what);
        }
    }

    /// Забрать то, что случилось с файлами с прошлого раза.
    pub fn take_happened(&mut self) -> Vec<Happened> {
        std::mem::take(&mut self.happened)
    }

    // ---- каждый кадр ----

    /// Вызывается экраном перед каждой отрисовкой: забирает готовые волны, замечает конец
    /// проекта и конец экспорта, следит за входом и записью с него.
    pub fn tick(&mut self) {
        self.session.now_ms = self.started.elapsed().as_millis() as u64;
        self.media.poll();
        self.watch_output();
        self.recorder_tick(Instant::now());
        self.delay_tick();
        self.sync_loop();
        let state = self.player.state();
        if let Some(learning) = &mut self.learning {
            learning.listen(state);
        }
        self.meters
            .feed(self.player.take_levels().as_ref(), Instant::now());
        // индикаторы удалённых дорожек не нужны
        let project = self.session.project();
        self.meters.retain(|id| project.track(id).is_some());
        if state.playing && state.at_end {
            self.player.stop();
            self.cursor = self.on_grid(self.project().end());
            self.session.note("stop-at-end");
        }
        self.poll_export();
        self.poll_collect();
        self.autosave_tick(Instant::now());
    }

    /// Записать копию проекта на случай сбоя, если пора. Это делает `tick`; время здесь
    /// названо явно, чтобы тесты не ждали минуту.
    pub fn autosave_tick(&mut self, now: Instant) {
        let key = (self.epoch, self.session.serial());
        let (project, file) = (self.session.project(), self.session.file());
        if let Some(why) = self
            .autosave
            .tick(now, project, file, self.session.is_dirty(), key)
        {
            self.warn(format!(
                "Автосохранение не записалось: {why}. Сохраните проект сами"
            ));
        }
    }

    /// Включить автосохранение или выключить его (`Autosave::off()`).
    pub fn set_autosave(&mut self, autosave: Autosave) {
        self.autosave.discard();
        self.autosave = autosave;
    }

    pub fn autosave(&self) -> &Autosave {
        &self.autosave
    }

    /// Копия проекта из файла `path`, которая новее этого файла: в прошлый раз редактор
    /// закрылся, не сохранив правки. Её предлагают открыть вместо файла.
    pub fn newer_copy(&self, path: &Path) -> Option<Leftover> {
        let path = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
        autosave::newer_copy(&path)
    }

    /// Брошенные копии проектов без файла, самая новая первой.
    pub fn leftovers(&self) -> Vec<Leftover> {
        self.autosave.dir().map(autosave::leftovers).unwrap_or_default()
    }

    /// Открыть проект из копии. Правок из неё нет в файле проекта, поэтому проект открывается
    /// несохранённым. Возвращает `false`, если копия не прочиталась.
    pub fn restore(&mut self, leftover: &Leftover) -> bool {
        let project = match file::load(&leftover.copy) {
            Ok(project) => project,
            Err(e) => {
                self.tell(Happened::OpenFailed(e.why()));
                self.error(format!("Автосохранение не открылось. {e}"));
                return false;
            }
        };
        let when = leftover.when();
        self.replace_session(Session::restored(project, leftover.project.clone()));
        self.autosave.adopt(leftover);
        self.fit_pending = true;
        self.report_opened(match &leftover.project {
            Some(_) => format!(
                "Открыто автосохранение от {when}: сохраните проект, чтобы правки остались в его файле"
            ),
            None => {
                format!("Восстановлен проект из автосохранения от {when}: сохраните его, чтобы он остался")
            }
        });
        true
    }

    /// Удалить брошенную копию: её решили не возвращать.
    pub fn forget_leftover(&mut self, leftover: &Leftover) {
        autosave::remove(leftover);
        self.info("Автосохранение удалено");
    }

    /// Окно закрывается как обычно: копия открытого проекта больше не нужна.
    pub fn discard_copy(&mut self) {
        self.autosave.discard();
    }

    /// Звуковая карта не работает: открыть выход заново. Сломавшуюся карту меняем сразу, а потом
    /// пробуем не чаще, чем раз в `output_retry`: карта, которая открывается и тут же отказывает,
    /// не должна занимать редактор каждый кадр.
    fn watch_output(&mut self) {
        if self.reopen.is_none() || self.player.output_problem().is_none() {
            return;
        }
        if self
            .output_tried
            .is_some_and(|at| at.elapsed() < self.output_retry)
        {
            return;
        }
        self.output_tried = Some(Instant::now());
        let Some(open) = &mut self.reopen else {
            return;
        };
        let fresh = open();
        match fresh.output_problem() {
            None => {
                let name = fresh.output_name().unwrap_or("звуковую карту").to_string();
                self.replace_player(fresh);
                self.output_lost = false;
                self.info(format!("Звук теперь идёт в «{name}»"));
            }
            // карты как не было, так и нет: остаёмся на «карте без звука» и ищем дальше
            Some(_) if self.output_lost => {}
            Some(problem) => {
                self.replace_player(fresh);
                self.output_lost = true;
                self.warn(format!("Звуковая карта отключилась, звука нет: {problem}"));
            }
        }
    }

    /// Поставить другой плеер на место прежнего: тот же проект, то же место, и если звук шёл,
    /// он идёт дальше.
    fn replace_player(&mut self, fresh: Player) {
        let state = self.player.state();
        self.hear_recording();
        // прежний плеер уходит целиком: его поток сведения отпускает записи
        self.player = fresh;
        self.play_shown();
        self.player.set_loop(self.applied_loop);
        if state.playing && !self.carry_recording(state.position) {
            self.player.play(state.position);
        }
    }

    /// Дать плееру проект, который сейчас на экране. Звук, который идёт, не прерывается.
    fn play_shown(&self) {
        self.player.set_project(self.audible(), self.bank.clone());
    }

    /// Ближайшая граница сэмпла на частоте проекта: курсор и все правки стоят на этой сетке,
    /// поэтому нетронутые куски записи проходят в готовый файл без пересчёта.
    fn on_grid(&self, time: Time) -> Time {
        time.max(Time::ZERO)
            .snap_to_frames(self.session.project().sample_rate)
    }

    /// Привести звук, волны и выделение в согласие с проектом после любой его перемены.
    fn sync(&mut self) {
        self.preview = None;
        // проект переменился: жест, начатый над прежним, продолжать не с чего
        self.drag = None;
        let project = self.session.snapshot();
        let (bank, missing) = self.library.bank(&project);
        for source in &project.sources {
            if let Some(file) = bank.get(source.id) {
                self.media.request(&source.path, file);
                if self.spectrogram {
                    self.media.request_spectrum(&source.path, file);
                }
            }
        }
        self.bank = bank;
        self.missing = missing;
        self.play_shown();
        self.selection.retain(|id| project.find_item(*id).is_some());
        // дорожки не стало (отмена, удаление): её номер может достаться новой дорожке, а та
        // выбранной не была
        if self
            .selected_track
            .is_some_and(|track| project.track(track).is_none())
        {
            self.selected_track = None;
        }
        self.envelopes.retain(|track| project.track(*track).is_some());
        self.retain_armed();
        // дорожки или эффекта не стало (отмена, удаление): окно эффектов показывает то, что есть
        match self.effects_of.and_then(|of| project.chain(of)) {
            None => {
                self.effects_of = None;
                self.chosen_effect = None;
            }
            Some(fx) => {
                if !fx.iter().any(|effect| Some(effect.id) == self.chosen_effect) {
                    self.chosen_effect = fx.first().map(|effect| effect.id);
                }
            }
        }
        let denoise = |learning: &NoiseLearning| {
            project
                .effect(learning.chain, learning.effect)
                .is_some_and(|effect| matches!(effect.kind, EffectKind::Denoise(_)))
        };
        if self.learning.as_ref().is_some_and(|learning| !denoise(learning)) {
            self.learning = None;
        }
    }

    /// Идёт жест: на экране и в звуке изменение, которого ещё нет в истории.
    pub fn previewing(&self) -> bool {
        self.preview.is_some()
    }

    // ---- проект ----

    /// Новый пустой проект. Несохранённое в прежнем пропадает: спросить об этом — дело экрана.
    pub fn new_project(&mut self) {
        self.replace_session(Session::new(Project::new(DEFAULT_RATE)));
        self.view = TimeView::default();
        self.info("Новый проект");
    }

    fn replace_session(&mut self, session: Session) {
        self.forget_recording();
        // прежний проект либо сохранён, либо его правки решили не сохранять: копия не нужна
        self.autosave.discard();
        self.player.stop();
        self.cancel_export();
        // записи прежнего проекта новому не нужны: то, что уже скопировано, остаётся в его папке
        if let Some(collect) = self.collect.take() {
            let _ = collect.job.stop();
        }
        // готовый файл прежнего проекта к новому не относится
        self.exported = None;
        self.session = session;
        self.epoch += 1;
        self.session.now_ms = self.started.elapsed().as_millis() as u64;
        self.cursor = Time::ZERO;
        self.played_from = Time::ZERO;
        self.selection.clear();
        self.selected_track = None;
        self.show_drawn_envelopes();
        // окно эффектов прежнего проекта закрывается, а шум, который запоминали, забывается
        self.effects_of = None;
        self.chosen_effect = None;
        self.learning = None;
        self.time_sel = None;
        self.meters.clear();
        // записи прежнего проекта отпускаем: их можно перезаписать или удалить, а если проект
        // откроют снова, файлы прочитаются с диска заново. Отпускаем сразу, а не «скоро»: экспорт
        // уже остановлен, потоки волн останавливает `clear`, а поток сведения дожидаемся в конце
        self.library = Library::default();
        self.media.clear();
        self.sync();
        self.player.release_old_project();
    }

    /// Открыть проект из файла. Возвращает `false`, если не получилось (причина в сообщении).
    pub fn open_project(&mut self, path: &Path) -> bool {
        let path = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
        match file::load(&path) {
            Ok(project) => {
                self.replace_session(Session::opened(project, path.clone()));
                self.fit_pending = true;
                self.report_opened(format!("Открыт проект «{}»", self.project_name()));
                true
            }
            Err(e) => {
                self.tell(Happened::OpenFailed(e.why()));
                self.error(format!("Проект «{}» не открылся: {}", file_name(&path), e.why()));
                false
            }
        }
    }

    /// Сказать, что проект открыт, или предупредить о записях, которые не открылись.
    fn report_opened(&mut self, done: String) {
        if self.missing.is_empty() {
            self.info(done);
        } else {
            let names: Vec<String> = self
                .missing
                .iter()
                .filter_map(|(id, _)| self.project().source(*id))
                .map(|source| file_name(Path::new(&source.path)))
                .collect();
            self.warn(format!(
                "Не открылись записи: {}. Эти элементы молчат, пока файлы не вернутся на место.",
                names.join(", ")
            ));
        }
    }

    /// Сохранить проект в его файл.
    pub fn save(&mut self) -> Saved {
        match self.session.file().map(Path::to_path_buf) {
            Some(path) => {
                if self.save_as(&path) {
                    Saved::Done
                } else {
                    Saved::Failed
                }
            }
            None => Saved::NeedsPath,
        }
    }

    /// Сохранить проект в файл `path`; дальше «Сохранить» пишет в него же.
    pub fn save_as(&mut self, path: &Path) -> bool {
        let mut path = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
        if path.extension().is_none() {
            path.set_extension(file::EXTENSION);
        }
        match file::save(&path, self.session.project()) {
            Ok(()) => {
                let moved = self.session.file() != Some(path.as_path());
                self.autosave.saved(&path);
                self.session.mark_saved(path.clone());
                let mut text = format!("Сохранено: {}", file_name(&path));
                if moved && self.has_loose_recordings() {
                    text += ". Записи со входа лежат отдельно: рядом с проектом их соберёт «Файл → Собрать \
                             записи в папку проекта»";
                }
                self.info(text);
                true
            }
            Err(e) => {
                self.tell(Happened::SaveFailed(e.why()));
                self.error(format!("Проект не сохранился. {e}"));
                false
            }
        }
    }

    /// Дорожка, на которой уже лежит начало записи `files`, и место сразу за ним. Выбрана другая дорожка —
    /// значит, человек сам показал, куда класть.
    fn beginning_of(&self, files: &[Incoming]) -> Option<(TrackId, Time)> {
        let project = self.project();
        let chosen = self.selected_track();
        let mut tracks = project.tracks.iter();
        tracks.find_map(|track| {
            let last = track.items.last()?;
            let source = project.source(last.source)?;
            // конец начала на месте: его не подрезали
            let whole = last.source_end().to_frames_round(source.sample_rate) >= source.frames as i64;
            if !whole || chosen.is_some_and(|chosen| chosen != track.id) {
                return None;
            }
            let mut laid: Vec<Incoming> = track
                .items
                .iter()
                .filter_map(|item| project.source(item.source))
                .map(Incoming::laid)
                .collect();
            // запись, разрезанная на месте, — всё та же запись
            laid.dedup();
            incoming::goes_on(&laid, files).then(|| (track.id, track.end()))
        })
    }

    /// Положить записи на ленту: каждую на новую дорожку, началом к курсору. Папка — это записи,
    /// которые в ней лежат, а запись, разбитая рекордером на файлы, ложится подряд на одну дорожку:
    /// и вся разом, и по частям, когда её начало уже на ленте. Возвращает, сколько записей легло.
    pub fn import_files(&mut self, paths: &[PathBuf]) -> usize {
        if self.held_by_recording() {
            return 0;
        }
        let pristine = self.project().sources.is_empty();
        // первая запись ложится на выбранную дорожку, остальные — каждая на свою новую
        let mut target = self.selected_track();
        let onto = target
            .and_then(|track| self.project().track(track))
            .map(|track| track.name.clone());
        let (paths, empty) = incoming::unfold(paths);
        let mut failed: Vec<String> = empty
            .iter()
            .map(|folder| format!("в папке «{folder}» нет записей WAV"))
            .collect();
        let mut files = Vec::new();
        for path in &paths {
            let absolute = std::path::absolute(path).unwrap_or_else(|_| path.clone());
            let text = absolute.to_string_lossy();
            match self.library.open(&text) {
                Ok(file) => {
                    let info = file.info();
                    files.push(Incoming {
                        size: incoming::size(&absolute),
                        path: absolute,
                        rate: info.sample_rate,
                        channels: info.channels,
                        frames: info.frames,
                    });
                }
                Err(why) => {
                    // неудачу не запоминаем: файл могут поправить и попробовать ещё раз
                    self.library.forget(&text);
                    failed.push(format!("{}: {why}", file_name(&absolute)));
                }
            }
        }
        let mut in_order = files.clone();
        in_order.sort_by(|a, b| incoming::by_name(&a.path, &b.path));
        let beginning = self.beginning_of(&in_order);
        let in_a_row = beginning.is_some() || incoming::is_one_recording(&files);
        if in_a_row {
            files = in_order;
        }
        let mut actions = Vec::new();
        let mut pos = self.cursor;
        if let Some((track, end)) = beginning {
            (target, pos) = (Some(track), end);
        }
        for file in &files {
            let action = Action::ImportFile {
                path: file.path.to_string_lossy().into_owned(),
                sample_rate: file.rate,
                channels: file.channels,
                frames: file.frames,
                track: target,
                pos,
            };
            if in_a_row {
                // номер новой дорожки проект назовёт сам: он будет тем же и при настоящем импорте
                target = target.or_else(|| self.project().applied(&action).ok()?.1.track);
                pos += file.length();
            } else {
                target = None;
            }
            actions.push(action);
        }
        let first = files.first().map(|file| {
            let channels = match file.channels {
                1 => "моно".to_string(),
                2 => "стерео".to_string(),
                n => format!("{n} каналов"),
            };
            let (name, rate) = (file_name(&file.path), rate_text(file.rate));
            (
                file.rate,
                format!("{name} ({rate}, {channels}, {})", format_clock(file.length())),
            )
        });
        let count = actions.len();
        if let Some((rate, _)) = &first {
            // первая запись задаёт частоту проекта: тогда её сэмплы идут в готовый файл как есть
            if pristine && *rate != self.project().sample_rate {
                actions.push(Action::SetSampleRate { rate: *rate });
            }
        }
        let mut imported = 0;
        if count > 0 {
            match self.session.apply_all(actions) {
                Ok(outcomes) => {
                    imported = count;
                    self.sync();
                    self.selection = outcomes.iter().flat_map(|o| o.items.iter().copied()).collect();
                    if pristine {
                        self.fit_pending = true;
                    }
                }
                Err(e) => failed.push(e.to_string()),
            }
        }
        let done = match (&first, imported) {
            (Some(_), n) if n > 0 && beginning.is_some() => {
                let length = format_clock(self.project().end());
                format!("Продолжение записи легло сразу за её началом. На ленте теперь {length}")
            }
            (Some((_, text)), 1) => match &onto {
                Some(name) => format!("Импортировано на дорожку «{name}»: {text}"),
                None => format!("Импортировано: {text}"),
            },
            (_, n) if n > 1 && in_a_row => {
                let length = format_clock(pos - self.cursor);
                format!("Запись из {n} файлов легла подряд на одну дорожку: {length}")
            }
            (_, n) if n > 1 => format!("Импортировано записей: {n}"),
            _ => String::new(),
        };
        if failed.is_empty() {
            if !done.is_empty() {
                self.info(done);
            }
        } else {
            let prefix = if done.is_empty() {
                String::new()
            } else {
                format!("{done}. ")
            };
            self.error(format!("{prefix}Не открылось: {}", failed.join("; ")));
        }
        imported
    }

    // ---- записи в папке проекта ----

    /// Собрать записи в папку проекта: те, что лежат вне её, копируются туда в фоне, потом проект
    /// берёт копии и сохраняется. Проект должен быть уже сохранён: папка — это его папка.
    /// Возвращает, начался ли сбор; если нет, причина в сообщении.
    pub fn collect_media(&mut self) -> bool {
        if self.collect.is_some() {
            self.warn("Записи уже копируются в папку проекта");
            return false;
        }
        let Some(folder) = self.session.file().and_then(Path::parent).map(Path::to_path_buf) else {
            self.warn("Сначала сохраните проект: записи собираются в его папку");
            return false;
        };
        let mut sources = Vec::new();
        let mut missing = Vec::new();
        for source in &self.session.project().sources {
            let path = PathBuf::from(&source.path);
            if collect::inside(&folder, &path) {
                continue;
            }
            if self.bank.get(source.id).is_some() {
                sources.push((source.id, path));
            } else {
                missing.push(file_name(&path));
            }
        }
        if sources.is_empty() {
            if missing.is_empty() {
                self.info("Все записи проекта уже лежат в его папке");
            } else {
                self.warn(format!(
                    "Не найдены записи: {}. Копировать нечего",
                    missing.join(", ")
                ));
            }
            return false;
        }
        match Collecting::start(sources, folder) {
            Ok(job) => {
                self.collect = Some(Collect { job, missing });
                self.info("Записи копируются в папку проекта");
                true
            }
            Err(e) => {
                self.error(format!("Копирование не началось: {e}"));
                false
            }
        }
    }

    /// Готовая доля сбора записей от 0 до 1, пока он идёт.
    pub fn collect_progress(&self) -> Option<f32> {
        self.collect.as_ref().map(|collect| collect.job.progress())
    }

    /// Остановить сбор записей. Недокопированный файл убирается, скопированные целиком остаются
    /// в папке проекта, а проект берёт записи с прежних мест.
    pub fn cancel_collect(&mut self) {
        if let Some(collect) = self.collect.take() {
            let outcome = collect.job.stop();
            self.finish_collect(collect.missing, outcome.map(|_| None));
        }
    }

    fn poll_collect(&mut self) {
        // жест мышью доводят до конца: проект возьмёт копии сразу после него
        if self.drag.is_some() || self.preview.is_some() {
            return;
        }
        let Some(collect) = &mut self.collect else {
            return;
        };
        let Some(outcome) = collect.job.finished() else {
            return;
        };
        if let Some(collect) = self.collect.take() {
            let _ = collect.job.join();
            self.finish_collect(collect.missing, outcome);
        }
    }

    /// Сбор кончился: проект берёт копии и сохраняется, а сообщение говорит, что вышло.
    fn finish_collect(&mut self, mut missing: Vec<String>, outcome: collect::Outcome) {
        let Collected {
            placed,
            missing: lost,
        } = match outcome {
            Ok(Some(collected)) => collected,
            Ok(None) => {
                return self.info("Копирование остановлено: проект берёт записи с прежних мест");
            }
            Err(e) => return self.error(format!("Записи не скопировались. {e}")),
        };
        missing.extend(lost);
        if placed.is_empty() {
            return self.warn(format!(
                "Не найдены записи: {}. Копировать нечего",
                missing.join(", ")
            ));
        }
        let folder = placed.first().and_then(|(_, place)| place.path().parent());
        if self.session.file().and_then(Path::parent) != folder {
            return self
                .warn("Проект сохранили в другую папку, пока шло копирование. Соберите записи ещё раз");
        }
        // записи, которых в проекте уже нет (их импорт отменили), проекту не нужны
        let placed: Vec<(SourceId, Placed)> = placed
            .into_iter()
            .filter(|(id, _)| self.project().source(*id).is_some())
            .collect();
        let copied = placed
            .iter()
            .filter(|(_, place)| matches!(place, Placed::Copied(_)))
            .count();
        let paths: Vec<(SourceId, String)> = placed
            .into_iter()
            .map(|(id, place)| (id, place.path().to_string_lossy().into_owned()))
            .collect();
        match self.session.apply(Action::CollectMedia { paths }) {
            Ok(_) => self.sync(),
            Err(ActionError::Nothing(_)) => {}
            Err(e) => return self.error(format!("Проект не взял копии записей: {e}")),
        }
        if self.save() != Saved::Done {
            // почему не сохранилось, уже сказано
            return;
        }
        let mut text = format!("Записи собраны в папку проекта (скопировано: {copied}), проект сохранён");
        if missing.is_empty() {
            self.info(text);
        } else {
            text += &format!(". Не найдены: {}", missing.join(", "));
            self.warn(text);
        }
    }

    // ---- экспорт ----

    /// Записать проект целиком в файл WAV: стерео, 24 бита, частота проекта. Работа идёт в фоне.
    /// Возвращает, начался ли экспорт; если нет, причина стоит в сообщении.
    pub fn export_wav(&mut self, path: &Path) -> bool {
        if self.export.is_some() {
            self.warn("Экспорт уже идёт");
            return false;
        }
        if self.held_by_recording() {
            return false;
        }
        let mut path = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
        if path.extension().is_none() {
            path.set_extension("wav");
        }
        let project = self.session.snapshot();
        if project.end().is_zero() {
            self.warn("Экспортировать нечего: на ленте нет ни одной записи");
            return false;
        }
        // запись, из которой собран проект, перезаписать нельзя: она нужна, чтобы его собрать
        let target = path.to_string_lossy();
        if project.sources.iter().any(|s| same_file(&s.path, &target)) {
            self.error(format!(
                "Файл {} — исходная запись проекта. Выберите для готового файла другое имя.",
                file_name(&path)
            ));
            return false;
        }
        let bank = self.bank.clone();
        let spec = RenderSpec {
            format: SampleFormat::Pcm24,
            ..RenderSpec::whole_project(&project, path.clone())
        };
        let rate = spec.sample_rate;
        let written = Arc::new(AtomicU32::new(0));
        let measured = Arc::new(AtomicU32::new(0));
        let cancel = Arc::new(AtomicBool::new(false));
        let (sender, done) = channel();
        let (thread_written, thread_measured, thread_cancel) =
            (written.clone(), measured.clone(), cancel.clone());
        let spawned = std::thread::Builder::new()
            .name("mixpilot-editor-export".into())
            .spawn(move || {
                let rendered = render_to_file(&project, &bank, &spec, &thread_written, &thread_cancel)
                    .map_err(|e| e.to_string());
                // записи проекта больше не нужны: дальше читается только готовый файл
                drop((project, bank));
                let result = rendered.map(|written| {
                    written.map(|report| Written {
                        report,
                        measure: measure_written(&spec.path, &thread_measured, &thread_cancel),
                    })
                });
                let _ = sender.send(result);
            });
        match spawned {
            Ok(worker) => {
                self.session.note("export");
                self.export = Some(Export {
                    path,
                    rate,
                    written,
                    measured,
                    cancel,
                    done,
                    worker,
                });
                true
            }
            Err(e) => {
                self.error(format!("Экспорт не начался: {e}"));
                false
            }
        }
    }

    /// Готовая доля экспорта от 0 до 1, пока он идёт: первая половина — запись файла, вторая —
    /// его измерение.
    pub fn export_progress(&self) -> Option<f32> {
        self.export
            .as_ref()
            .map(|e| (e.written.load(Relaxed) + e.measured.load(Relaxed)) as f32 / 2000.0)
    }

    /// Чем экспорт занят сейчас.
    pub fn export_stage(&self) -> Option<ExportStage> {
        self.export.as_ref().map(|e| {
            if e.written.load(Relaxed) < 1000 {
                ExportStage::Writing
            } else {
                ExportStage::Measuring
            }
        })
    }

    /// Готовый файл последнего экспорта этого проекта и его измерение.
    pub fn last_export(&self) -> Option<&Exported> {
        self.exported.as_ref()
    }

    /// Сколько раз экспорт закончился записанным файлом: по этому счёту экран замечает новый.
    pub fn export_count(&self) -> u64 {
        self.export_count
    }

    /// Сколько экспортов кончилось всего: записанных, отменённых и неудачных.
    pub fn export_ends(&self) -> u64 {
        self.export_ends
    }

    /// Экспорт, который кончился последним. Его ждёт урок: он сам просил собрать готовый файл.
    pub fn export_ended(&self) -> Option<&ExportEnded> {
        self.ended.as_ref()
    }

    /// Остановить экспорт. Недописанный файл убирается. Если файл уже записан и шло его
    /// измерение, файл остаётся, только без измерения.
    pub fn cancel_export(&mut self) {
        if let Some(export) = self.export.take() {
            let (path, rate, result) = export.stop();
            self.finish_export(path, rate, result);
        }
    }

    fn poll_export(&mut self) {
        let Some(export) = &self.export else {
            return;
        };
        let result = match export.done.try_recv() {
            Ok(result) => result,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => Err("поток экспорта оборвался".into()),
        };
        // поток уже ответил и кончается: с ним закрываются и его копии записей
        if let Some(export) = self.export.take() {
            let _ = export.worker.join();
            self.finish_export(export.path, export.rate, result);
        }
    }

    /// Экспорт кончился: сказать чем и запомнить готовый файл.
    fn finish_export(&mut self, path: PathBuf, rate: u32, result: ExportResult) {
        let name = file_name(&path);
        let Written { report, measure } = match result {
            Ok(Some(written)) => written,
            Ok(None) => {
                self.end_export(path, ExportEnd::Cancelled);
                return self.info("Экспорт отменён");
            }
            Err(e) => {
                self.tell(Happened::ExportFailed(e.clone()));
                self.end_export(path, ExportEnd::Failed(e.clone()));
                return self.error(format!("Экспорт не удался. {e}"));
            }
        };
        let length = Time::from_frames(report.frames as i64, rate);
        self.tell(Happened::Exported {
            seconds: length.as_secs_f64(),
            rate,
        });
        let clock = format_clock(length);
        let peak = db_text(20.0 * report.peak.max(1e-10).log10());
        let (kind, text, measure) = match measure {
            Ok(Some(measure)) => {
                let mut text = format!(
                    "Готово: {name}, {clock} · {} LUFS · пик {} dBTP",
                    db_text(measure.lufs_integrated as f32),
                    db_text(measure.true_peak_db as f32)
                );
                if measure.clicks > 0 {
                    text += &format!(" · щелчков: {}", measure.clicks);
                }
                let kind = if measure.clip_runs > 0 {
                    text += &format!(". В файле перегруз, мест: {}.", measure.clip_runs);
                    NoticeKind::Warning
                } else {
                    NoticeKind::Info
                };
                (kind, text, Ok(measure))
            }
            Ok(None) => (
                NoticeKind::Info,
                format!("Готово: {name}, {clock}, пик {peak} дБ. Измерение прервано."),
                Err("измерение прервано".to_string()),
            ),
            Err(e) => (
                NoticeKind::Warning,
                format!("Готово: {name}, {clock}, пик {peak} дБ. Измерить файл не удалось: {e}"),
                Err(format!("файл не прочитался ({e})")),
            ),
        };
        if report.over > 0 {
            // звук вышел за полную шкалу ещё до записи: это важнее остальных чисел
            self.warn(format!(
                "Готово: {name}, {clock}. Пик {peak} дБ: звук громче полной шкалы, срезано сэмплов: {}. \
                 Убавьте громкость и экспортируйте ещё раз.",
                report.over
            ));
        } else {
            self.notify(kind, text);
        }
        self.end_export(path.clone(), ExportEnd::Written(measure.clone()));
        self.exported = Some(Exported {
            path,
            length,
            report,
            measure,
        });
        self.export_count += 1;
    }

    fn end_export(&mut self, path: PathBuf, end: ExportEnd) {
        self.ended = Some(ExportEnded { path, end });
        self.export_ends += 1;
    }

    // ---- правки ----

    /// Выполнить действие над проектом. Ошибка уходит в строку состояния.
    pub fn apply(&mut self, action: Action) -> Option<Outcome> {
        if self.refused_by_recording(std::slice::from_ref(&action)) {
            self.end_preview();
            return None;
        }
        match self.session.apply(action) {
            Ok(outcome) => {
                self.sync();
                Some(outcome)
            }
            Err(e) => {
                // незаконченный жест не записался: на экране и в звуке снова записанное состояние
                self.end_preview();
                self.report(e);
                None
            }
        }
    }

    /// Несколько действий одним шагом отмены. Ошибка уходит в строку состояния.
    fn apply_all(&mut self, actions: Vec<Action>) -> Option<Vec<Outcome>> {
        if self.refused_by_recording(&actions) {
            self.end_preview();
            return None;
        }
        match self.session.apply_all(actions) {
            Ok(outcomes) => {
                self.sync();
                Some(outcomes)
            }
            Err(e) => {
                self.end_preview();
                self.report(e);
                None
            }
        }
    }

    fn report(&mut self, error: ActionError) {
        match error {
            // «ничего не изменилось» — не ошибка: команда просто не нашла, что делать
            ActionError::Nothing(why) => self.info(capitalize(why)),
            other => self.error(capitalize(&other.to_string())),
        }
    }

    /// Показать и дать услышать действие, не записывая его в историю: жест ещё не закончен.
    /// Возвращает, показано ли оно. Действие, которое ничего не меняет или невыполнимо, не
    /// показывается: на экране и в звуке остаётся записанное состояние.
    pub fn preview(&mut self, action: &Action) -> bool {
        if self.blocked_by_recording(action) {
            self.end_preview();
            return false;
        }
        match self.session.project().applied(action) {
            Ok((project, _)) => {
                // тот же результат, что уже показан: звук не трогаем
                if self.preview.as_deref() != Some(&project) {
                    self.preview = Some(Arc::new(project));
                    self.play_shown();
                }
                true
            }
            Err(_) => {
                self.end_preview();
                false
            }
        }
    }

    /// Жест отменён: вернуть на экран и в звук записанное состояние.
    pub fn end_preview(&mut self) {
        if self.preview.take().is_some() {
            self.play_shown();
        }
    }

    pub fn undo(&mut self) {
        if self.held_by_recording() {
            return;
        }
        match self.session.undo_label() {
            Some(label) => {
                self.session.undo();
                self.sync();
                self.info(format!("Отменено: {label}"));
            }
            None => self.info("Отменять нечего"),
        }
    }

    pub fn redo(&mut self) {
        if self.held_by_recording() {
            return;
        }
        match self.session.redo_label() {
            Some(label) => {
                self.session.redo();
                self.sync();
                self.info(format!("Возвращено: {label}"));
            }
            None => self.info("Возвращать нечего"),
        }
    }

    /// Разрезать по курсору (а во время звука — по тому месту, которое звучит). Режутся
    /// выделенные элементы под курсором; если таких нет — все элементы под курсором.
    pub fn split(&mut self) {
        let at = self.now();
        let project = self.project();
        let inside = |id: ItemId| {
            project
                .item(id)
                .is_some_and(|item| item.pos < at && at < item.end())
        };
        let mut targets: Vec<ItemId> = self.selection.iter().copied().filter(|id| inside(*id)).collect();
        if targets.is_empty() {
            targets = project
                .tracks
                .iter()
                .flat_map(|track| track.items.iter())
                .filter(|item| inside(item.id))
                .map(|item| item.id)
                .collect();
        }
        if targets.is_empty() {
            self.info("Под курсором нет элемента, который можно разрезать");
            return;
        }
        let selected: Vec<bool> = targets.iter().map(|id| self.selection.contains(id)).collect();
        let action = Action::Split { items: targets, at };
        if let Some(outcome) = self.apply(action) {
            // у выделенного элемента выделенными остаются обе половины
            for (right, was_selected) in outcome.items.iter().zip(selected) {
                if was_selected {
                    self.selection.insert(*right);
                }
            }
            self.info(format!("Разрезано на {}", format_clock(at)));
        }
    }

    /// Разрезать элементы по обоим краям выделения времени (Shift+S) одним шагом отмены. Режутся
    /// выделенные элементы, которые задевает выделение, а если таких нет, все задетые им. Куски
    /// внутри выделения становятся выделенными: их можно сразу назвать, перенести или удалить.
    /// Выделение времени остаётся.
    pub fn split_at_time_selection(&mut self) {
        let Some((from, to)) = self.time_sel else {
            self.info("Выделения времени нет: протяните мышью по линейке над дорожками");
            return;
        };
        if to - from < MIN_ITEM_LEN {
            self.info("Выделение короче 1 мс: между его краями не поместится ни один кусок");
            return;
        }
        let project = self.project();
        let touched = |item: &&Item| item.pos < to && item.end() > from;
        let all = || {
            project
                .tracks
                .iter()
                .flat_map(|track| &track.items)
                .filter(touched)
        };
        let mut targets: Vec<(ItemId, Time, Time)> = all()
            .filter(|item| self.selection.contains(&item.id))
            .map(|item| (item.id, item.pos, item.end()))
            .collect();
        if targets.is_empty() {
            targets = all().map(|item| (item.id, item.pos, item.end())).collect();
        }
        // у самого края элемента разреза нет, как и у разреза по курсору
        let cuts = |pos: Time, end: Time, at: Time| pos + MIN_ITEM_LEN <= at && at <= end - MIN_ITEM_LEN;
        let at_end: Vec<ItemId> = targets
            .iter()
            .filter(|(_, pos, end)| cuts(*pos, *end, to))
            .map(|(id, ..)| *id)
            .collect();
        // выделение не короче 1 мс: разрезанный по правому краю элемент режется и по левому, если
        // резался бы по нему целым
        let at_start: Vec<ItemId> = targets
            .iter()
            .filter(|(_, pos, end)| cuts(*pos, *end, from))
            .map(|(id, ..)| *id)
            .collect();
        if at_end.is_empty() && at_start.is_empty() {
            self.info("На краях выделения нет элемента, который можно разрезать");
            return;
        }
        // внутри остаются нетронутые элементы, левые половины разрезанных только справа и правые
        // половины разреза по левому краю; элемент, который заходит в выделение меньше чем на
        // 1 мс, лежит снаружи
        let mut inside: BTreeSet<ItemId> = targets
            .iter()
            .filter(|(id, pos, end)| {
                !at_start.contains(id) && (*end).min(to) - (*pos).max(from) >= MIN_ITEM_LEN
            })
            .map(|(id, ..)| *id)
            .collect();
        let split_start = !at_start.is_empty();
        let mut actions = Vec::new();
        if !at_end.is_empty() {
            actions.push(Action::Split {
                items: at_end,
                at: to,
            });
        }
        if split_start {
            actions.push(Action::Split {
                items: at_start,
                at: from,
            });
        }
        let Some(outcomes) = self.apply_all(actions) else {
            return;
        };
        if split_start {
            inside.extend(outcomes.last().into_iter().flat_map(|o| o.items.iter().copied()));
        }
        let pieces = if inside.len() == 1 {
            "кусок внутри выделен"
        } else {
            "куски внутри выделены"
        };
        self.selection = inside;
        self.info(format!(
            "Разрезано по краям выделения {}–{}, {pieces}",
            format_clock(from),
            format_clock(to)
        ));
    }

    /// Нормализовать выделенные элементы, по порядку на ленте.
    pub fn normalize_selected(&mut self) {
        let items: Vec<ItemId> = self
            .project()
            .tracks
            .iter()
            .flat_map(|track| &track.items)
            .map(|item| item.id)
            .filter(|id| self.selection.contains(id))
            .collect();
        self.normalize(&items);
    }

    /// Нормализовать элементы: каждый получает свою громкость, при которой его пик (того, что из
    /// него звучит, с режимом каналов) встаёт на `NORMALIZE_PEAK_DB`. Все одним шагом отмены.
    /// Элемент без звука не трогается: поднимать в нём нечего.
    pub fn normalize(&mut self, items: &[ItemId]) {
        if items.is_empty() {
            self.info("Сначала выделите элементы, которые нужно нормализовать");
            return;
        }
        let mut gains = Vec::new();
        let (mut silent, mut unread, mut limited) = (0, 0, 0);
        for id in items {
            let Some(item) = self.project().item(*id) else {
                continue;
            };
            let peak = self
                .bank
                .get(item.source)
                .and_then(|file| item_peak(file, item).ok());
            match peak {
                None => unread += 1,
                Some(peak) if peak < SILENCE => silent += 1,
                Some(peak) => {
                    let wanted = NORMALIZE_PEAK_DB - 20.0 * peak.log10();
                    if wanted > GAIN_MAX_DB {
                        limited += 1;
                    }
                    let gain_db = ((wanted * 100.0).round() / 100.0).min(GAIN_MAX_DB);
                    gains.push(ItemGain { item: *id, gain_db });
                }
            }
        }
        let count = |n: usize| mixpilot_editor_lesson::fmt::count(n, "элемент", "элемента", "элементов");
        let mut notes = Vec::new();
        if silent > 0 {
            notes.push(format!("Без звука, не тронуты: {}.", count(silent)));
        }
        if unread > 0 {
            notes.push(format!("Запись не прочиталась: {}.", count(unread)));
        }
        if limited > 0 {
            notes.push(format!(
                "Слишком тихие, подняты только на +{GAIN_MAX_DB:.0} дБ: {}.",
                count(limited)
            ));
        }
        let level = format!("{} дБFS", db_text(NORMALIZE_PEAK_DB));
        let project = self.project();
        let unchanged = gains.iter().all(|gain| {
            project
                .item(gain.item)
                .is_some_and(|item| item.gain_db == gain.gain_db)
        });
        let done = gains.len();
        let head = if done == 0 {
            "Нормализовать нечего.".to_string()
        } else if unchanged && limited == 0 {
            format!("Уже нормализовано: пик на {level}.")
        } else if unchanged {
            // слишком тихое уже поднято до предела: выше его не поднять
            "Громкость не изменилась.".to_string()
        } else {
            if self.apply(Action::Normalize { gains }).is_none() {
                // почему не вышло, редактор уже сказал
                return;
            }
            if done == 1 {
                format!("Элемент нормализован: его пик теперь {level}.")
            } else {
                format!("Нормализовано: {}, пик каждого теперь {level}.", count(done))
            }
        };
        notes.insert(0, head);
        self.info(notes.join(" "));
    }

    /// «Переместить элементы к курсору»: выделенные элементы едут вместе, каждый по своей дорожке,
    /// так что первый из них начинается у курсора (а во время звука — там, где звучит).
    pub fn move_to_cursor(&mut self) {
        let at = self.now();
        let project = self.project();
        let earliest = self
            .selection
            .iter()
            .filter_map(|id| project.item(*id))
            .map(|item| item.pos)
            .min();
        let Some(earliest) = earliest else {
            self.info("Ничего не выделено: щёлкните по элементу, который нужно переместить");
            return;
        };
        let items: Vec<ItemId> = self.selection.iter().copied().collect();
        let count = items.len();
        if earliest == at {
            self.info(if count == 1 {
                format!("Элемент уже начинается на {}", format_clock(at))
            } else {
                format!("Элементы уже начинаются на {}", format_clock(at))
            });
            return;
        }
        let action = Action::Move {
            items,
            delta: at - earliest,
            track_delta: 0,
        };
        if self.apply(action).is_some() {
            self.info(if count == 1 {
                format!("Элемент перемещён к курсору, на {}", format_clock(at))
            } else {
                format!("Элементы перемещены к курсору, на {}", format_clock(at))
            });
        }
    }

    // ---- выделение времени ----

    /// Выделение времени: от и до, начало раньше конца.
    pub fn time_selection(&self) -> Option<(Time, Time)> {
        self.time_sel
    }

    /// Выделить время между `a` и `b`, в каком порядке их ни назови. Края встают на границы
    /// сэмплов и не уходят левее начала проекта; выделение нулевой длины снимается.
    pub fn select_time(&mut self, a: Time, b: Time) {
        let (from, to) = (self.on_grid(a.min(b)), self.on_grid(a.max(b)));
        self.time_sel = (to > from).then_some((from, to));
    }

    pub fn clear_time_selection(&mut self) {
        self.time_sel = None;
    }

    /// Автокроссфейд включён.
    pub fn auto_crossfade(&self) -> bool {
        self.auto_crossfade
    }

    pub fn set_auto_crossfade(&mut self, on: bool) {
        self.auto_crossfade = on;
        self.info(if on {
            "Автокроссфейд включён: стык после «Удалить выделенную область» сойдётся кроссфейдом 10 мс"
        } else {
            "Автокроссфейд выключен: после «Удалить выделенную область» куски встанут встык"
        });
    }

    /// Привязка включена.
    pub fn snap(&self) -> bool {
        self.snap
    }

    pub fn set_snap(&mut self, on: bool) {
        self.snap = on;
        self.info(if on {
            "Привязка включена: края, маркеры и курсор прилипают к маркерам, краям регионов и элементов; с Alt не прилипают"
        } else {
            "Привязка выключена: ничего не прилипает; с Alt прилипает"
        });
    }

    /// Прилипать ли в жесте мышью: Alt на время жеста меняет привязку, включённая не действует,
    /// выключенная действует.
    pub fn snapping(&self, alt: bool) -> bool {
        self.snap != alt
    }

    /// Повтор включён.
    pub fn repeat(&self) -> bool {
        self.repeat
    }

    pub fn set_repeat(&mut self, on: bool) {
        self.repeat = on;
        if on {
            self.session.note("repeat");
        }
        self.sync_loop();
        self.info(match (on, self.time_sel.is_some()) {
            (true, true) => "Повтор включён: звук идёт по кругу в выделенном времени",
            (true, false) => {
                "Повтор включён: звук идёт по кругу по всему проекту, а если выделить время — по нему"
            }
            (false, _) => "Повтор выключен",
        });
    }

    /// Что повторяется: выделенное время, а без него весь проект. Без повтора ничего, и во время
    /// записи тоже: она пишется подряд.
    pub fn loop_range(&self) -> Option<(Time, Time)> {
        if !self.repeat || self.recording() {
            return None;
        }
        self.time_sel.or_else(|| {
            let end = self.project().end();
            (!end.is_zero()).then_some((Time::ZERO, end))
        })
    }

    /// Сказать плееру, что повторять, если это переменилось: выделение сдвинули, проект
    /// удлинился, повтор включили или выключили. Звук при этом не прерывается.
    fn sync_loop(&mut self) {
        let wanted = self.loop_range();
        if wanted != self.applied_loop {
            self.player.set_loop(wanted);
            self.applied_loop = wanted;
        }
    }

    /// «Удалить выделенную область»: выделенное время уходит со всех дорожек вместе с маркерами в
    /// нём, а всё правее подтягивается к его началу. С автокроссфейдом куски на стыке заходят
    /// друг на друга на 10 мс и сходятся кроссфейдом. Курсор встаёт на стык, выделение снимается.
    pub fn delete_time_selection(&mut self) {
        let Some((from, to)) = self.time_sel else {
            self.info("Выделения времени нет: протяните мышью по линейке над дорожками");
            return;
        };
        let xfade = if self.auto_crossfade {
            Time::from_millis(CROSSFADE_MS).snap_to_frames(self.project().sample_rate)
        } else {
            Time::ZERO
        };
        let action = Action::DeleteRange {
            from,
            to,
            tracks: Vec::new(),
            ripple: true,
            xfade,
        };
        if self.apply(action).is_none() {
            return;
        }
        self.time_sel = None;
        self.set_cursor(from);
        // кроссфейд выходит не всегда: за краем куска может не быть звука
        let crossfaded = !xfade.is_zero()
            && self.project().tracks.iter().any(|track| {
                track
                    .items
                    .iter()
                    .any(|item| item.pos < from && item.end() > from && item.fade_out.len == xfade)
            });
        let joint = if crossfaded {
            format!(", на стыке кроссфейд {CROSSFADE_MS} мс")
        } else {
            String::new()
        };
        self.info(format!(
            "Удалено {}–{} ({}), всё правее подтянулось{joint}",
            format_clock(from),
            format_clock(to),
            length_text(to - from)
        ));
    }

    /// Удалить выделенные элементы. С `ripple` всё, что правее на той же дорожке, подтягивается.
    pub fn delete(&mut self, ripple: bool) {
        if self.selection.is_empty() {
            self.info("Ничего не выделено: щёлкните по элементу, который нужно удалить");
            return;
        }
        let items: Vec<ItemId> = self.selection.iter().copied().collect();
        let count = items.len();
        if self.apply(Action::Delete { items, ripple }).is_some() {
            self.selection.clear();
            self.info(match (count, ripple) {
                (1, false) => "Элемент удалён".to_string(),
                (1, true) => "Элемент удалён, правая часть подтянута".to_string(),
                (n, false) => format!("Удалено элементов: {n}"),
                (n, true) => format!("Удалено элементов: {n}, правая часть подтянута"),
            });
        }
    }

    /// Поставить маркер туда, где сейчас звук или курсор. Возвращает его.
    pub fn add_marker(&mut self) -> Option<MarkerId> {
        let pos = self.now();
        let outcome = self.apply(Action::AddMarker {
            pos,
            name: String::new(),
        })?;
        self.info(format!("Маркер на {}", format_clock(pos)));
        outcome.marker
    }

    /// Создать регион из выделения времени (Shift+R). Выделение остаётся. Возвращает регион.
    pub fn add_region(&mut self) -> Option<MarkerId> {
        let Some((from, to)) = self.time_sel else {
            self.info("Выделения времени нет: протяните мышью по линейке, потом Shift+R");
            return None;
        };
        let outcome = self.apply(Action::AddRegion {
            from,
            to,
            name: String::new(),
        })?;
        self.info(format!(
            "Регион {}–{}: имя даёт двойной щелчок по нему на линейке",
            format_clock(from),
            format_clock(to)
        ));
        outcome.marker
    }

    /// Назвать элемент; пустое имя убирает прежнее. Пробелы по краям не в счёт. Возвращает,
    /// изменилось ли имя: то же самое имя не оставляет ни шага отмены, ни сообщения.
    pub fn rename_item(&mut self, item: ItemId, name: &str) -> bool {
        let name = name.trim();
        if self.project().item(item).is_some_and(|found| found.name == name) {
            return false;
        }
        let renamed = self
            .apply(Action::RenameItem {
                item,
                name: name.to_string(),
            })
            .is_some();
        if renamed {
            self.info(if name.is_empty() {
                "Имя элемента убрано".to_string()
            } else {
                format!("Элемент назван «{name}»")
            });
        }
        renamed
    }

    /// Назвать маркер или регион; пустое имя убирает прежнее. Пробелы по краям не в счёт.
    /// Возвращает, изменилось ли имя: то же самое имя не оставляет ни шага отмены, ни сообщения.
    pub fn rename_marker(&mut self, marker: MarkerId, name: &str) -> bool {
        let name = name.trim();
        let found = self.project().marker(marker);
        if found.is_some_and(|m| m.name == name) {
            return false;
        }
        // маркера нет — об этом скажет само действие
        let region = found.is_some_and(Marker::is_region);
        let renamed = self
            .apply(Action::RenameMarker {
                marker,
                name: name.to_string(),
            })
            .is_some();
        if renamed {
            self.info(match (region, name.is_empty()) {
                (false, true) => "Имя маркера убрано".to_string(),
                (true, true) => "Имя региона убрано".to_string(),
                (false, false) => format!("Маркер назван «{name}»"),
                (true, false) => format!("Регион назван «{name}»"),
            });
        }
        renamed
    }

    pub fn remove_marker(&mut self, marker: MarkerId) {
        let region = self.project().marker(marker).is_some_and(Marker::is_region);
        if self.apply(Action::RemoveMarker { marker }).is_some() {
            self.info(if region {
                "Регион удалён"
            } else {
                "Маркер удалён"
            });
        }
    }

    /// Поставить курсор на маркер, а у региона — в его начало.
    pub fn go_to_marker(&mut self, marker: MarkerId) {
        if let Some(pos) = self.project().marker(marker).map(|m| m.pos) {
            self.set_cursor(pos);
        }
    }

    /// Поставить курсор в конец региона.
    pub fn go_to_region_end(&mut self, region: MarkerId) {
        if let Some(end) = self.project().marker(region).and_then(|m| m.end) {
            self.set_cursor(end);
        }
    }

    /// Выделить время региона.
    pub fn select_region(&mut self, region: MarkerId) {
        if let Some((pos, Some(end))) = self.project().marker(region).map(|m| (m.pos, m.end)) {
            self.select_time(pos, end);
        }
    }

    pub fn set_track_mute(&mut self, track: TrackId, mute: bool) {
        self.apply(Action::SetTrackMute { track, mute });
    }

    pub fn set_track_solo(&mut self, track: TrackId, solo: bool) {
        self.apply(Action::SetTrackSolo { track, solo });
    }

    // ---- дорожки ----

    /// Выбранная дорожка. Дорожки, которой не стало (отмена, удаление, другой проект), в выборе
    /// нет: выбор снимается вместе с ней.
    pub fn selected_track(&self) -> Option<TrackId> {
        self.selected_track
    }

    /// Выбрать дорожку, как щелчком по её панели: импорт ляжет на неё, новая дорожка встанет
    /// под ней.
    pub fn select_track(&mut self, track: TrackId) {
        if self.project().track(track).is_some() {
            self.selected_track = Some(track);
        }
    }

    /// Снять выбор дорожки: импорт снова кладёт каждую запись на свою новую дорожку.
    pub fn unselect_track(&mut self) {
        self.selected_track = None;
    }

    /// Новая пустая дорожка под выбранной, а без выбранной или с `last` — последней. Новая
    /// дорожка становится выбранной: следующий импорт ляжет на неё.
    pub fn add_track(&mut self, last: bool) -> Option<TrackId> {
        let index = match self.selected_track() {
            Some(track) if !last => self.project().track_index(track).map(|index| index + 1),
            _ => None,
        };
        let track = self
            .apply(Action::AddTrack {
                name: String::new(),
                index,
            })?
            .track?;
        self.selected_track = Some(track);
        let name = self
            .project()
            .track(track)
            .map(|found| found.name.clone())
            .unwrap_or_default();
        self.info(format!("Добавлена дорожка «{name}»"));
        Some(track)
    }

    // ---- огибающие ----

    /// Только что открытый проект: огибающие с точками видны сразу, остальные скрыты.
    fn show_drawn_envelopes(&mut self) {
        self.envelopes = self
            .session
            .project()
            .tracks
            .iter()
            .filter(|track| !track.volume_envelope.is_empty())
            .map(|track| track.id)
            .collect();
    }

    /// Видна ли под дорожкой полоса её огибающей громкости.
    pub fn envelope_shown(&self, track: TrackId) -> bool {
        self.envelopes.contains(&track)
    }

    /// Дорожка, огибающую которой показывает клавиша V: выбранная, а без неё — дорожка первого
    /// выделенного элемента.
    pub fn envelope_target(&self) -> Option<TrackId> {
        let project = self.project();
        self.selected_track.or_else(|| {
            project
                .tracks
                .iter()
                .find(|track| track.items.iter().any(|item| self.selection.contains(&item.id)))
                .map(|track| track.id)
        })
    }

    /// Показать или скрыть полосу огибающей громкости дорожки. Скрытая огибающая звучит
    /// по-прежнему: убрана только её полоса.
    pub fn toggle_envelope(&mut self, track: TrackId) {
        let Some(index) = self.project().track_index(track) else {
            return;
        };
        let number = index + 1;
        if self.envelopes.insert(track) {
            self.info(format!(
                "Огибающая громкости дорожки {number}: двойной щелчок по её полосе ставит точку"
            ));
            return;
        }
        self.envelopes.remove(&track);
        let points = self.project().tracks[index].volume_envelope.len();
        if points == 0 {
            self.info(format!("Огибающая громкости дорожки {number} скрыта"));
        } else {
            self.info(format!(
                "Огибающая громкости дорожки {number} скрыта, но звучит: на ней {}",
                mixpilot_editor_lesson::fmt::count(points, "точка", "точки", "точек")
            ));
        }
    }

    /// Показать полосу огибающей громкости дорожки молча: так она открывается вместе с
    /// решением преподавателя, у которого на этой дорожке есть точки.
    pub fn reveal_envelope(&mut self, track: TrackId) {
        if self.project().track(track).is_some() {
            self.envelopes.insert(track);
        }
    }

    /// Клавиша V: огибающая громкости выбранной дорожки.
    pub fn toggle_chosen_envelope(&mut self) {
        match self.envelope_target() {
            Some(track) => self.toggle_envelope(track),
            None => self.info("Сначала выберите дорожку: щёлкните по её панели слева"),
        }
    }

    /// Назвать дорожку. Пробелы по краям не в счёт, а без имени дорожка не остаётся: пустое имя
    /// оставляет прежнее. Возвращает, изменилось ли имя.
    pub fn rename_track(&mut self, track: TrackId, name: &str) -> bool {
        let name = name.trim();
        let Some(old) = self.project().track(track).map(|found| found.name.clone()) else {
            return false;
        };
        if name.is_empty() {
            self.info(format!(
                "Без имени дорожка не остаётся: её имя по-прежнему «{old}»"
            ));
            return false;
        }
        if name == old {
            return false;
        }
        let renamed = self
            .apply(Action::RenameTrack {
                track,
                name: name.to_string(),
            })
            .is_some();
        if renamed {
            self.info(format!("Дорожка названа «{name}»"));
        }
        renamed
    }

    /// Удалить дорожку вместе с её элементами. Отмена возвращает её на место.
    pub fn remove_track(&mut self, track: TrackId) -> bool {
        let Some(name) = self.project().track(track).map(|found| found.name.clone()) else {
            return false;
        };
        let removed = self.apply(Action::RemoveTrack { track }).is_some();
        if removed {
            self.info(format!("Дорожка «{name}» удалена"));
        }
        removed
    }

    /// Заглушить мастер или включить обратно: заглушённый не даёт ни звука, ни звука в готовом
    /// файле.
    pub fn set_master_mute(&mut self, mute: bool) {
        self.apply(Action::SetMasterMute { mute });
    }

    /// Громкость мастера: всего, что слышно и что уходит в готовый файл.
    pub fn set_master_gain(&mut self, gain_db: f32) {
        self.apply(Action::SetMasterGain { gain_db });
    }

    // ---- эффекты дорожек и мастера ----

    /// Чьё окно эффектов открыто: дорожки или мастера.
    pub fn effects_of(&self) -> Option<ChainOf> {
        self.effects_of
    }

    /// Эффект, настройки которого показывает окно эффектов.
    pub fn chosen_effect(&self) -> Option<EffectId> {
        self.chosen_effect
    }

    /// Открыть окно эффектов дорожки или мастера, в нём выбран первый эффект. Дорожка при этом
    /// становится выбранной, а мастер выбранную дорожку не меняет.
    pub fn open_effects(&mut self, of: impl Into<ChainOf>) {
        let of = of.into();
        let Some(first) = self.project().chain(of).map(|fx| fx.first().map(|e| e.id)) else {
            return;
        };
        if self.effects_of != Some(of) {
            self.finish_learning();
            self.effects_of = Some(of);
            self.chosen_effect = first;
            self.session.note("fx-window");
        }
        if let Some(track) = of.track() {
            self.selected_track = Some(track);
        }
    }

    /// Закрыть окно эффектов. Если шумоподавление запоминало шум, отпечаток снимается.
    pub fn close_effects(&mut self) {
        self.finish_learning();
        self.effects_of = None;
        self.chosen_effect = None;
    }

    /// Кнопка FX дорожки или мастера: открыть окно эффектов, а если оно открыто — закрыть.
    pub fn toggle_effects(&mut self, of: impl Into<ChainOf>) {
        let of = of.into();
        if self.effects_of == Some(of) {
            self.close_effects();
        } else {
            self.open_effects(of);
        }
    }

    /// Команда «Эффекты дорожки» (клавиша F): окно эффектов выбранной дорожки, а без неё —
    /// дорожки первого выделенного элемента. Если оно уже открыто, закрыть.
    pub fn toggle_chosen_effects(&mut self) {
        match self.envelope_target() {
            Some(track) => self.toggle_effects(track),
            None => self.info("Сначала выберите дорожку: щёлкните по её панели слева"),
        }
    }

    /// Показать в окне эффектов настройки этого эффекта.
    pub fn choose_effect(&mut self, effect: EffectId) {
        let known = self
            .effects_of
            .and_then(|of| self.project().effect(of, effect))
            .is_some();
        if known {
            self.chosen_effect = Some(effect);
        }
    }

    /// Добавить эффект в конец цепочки дорожки или мастера. В открытом окне эффектов он сразу
    /// выбран.
    pub fn add_effect(&mut self, of: impl Into<ChainOf>, kind: EffectType) -> Option<EffectId> {
        let chain = of.into();
        let place = match chain {
            ChainOf::Master => "на мастер".to_string(),
            ChainOf::Track(track) => format!("на дорожку {}", self.project().track_index(track)? + 1),
        };
        let effect = self
            .apply(Action::AddEffect {
                chain,
                effect: kind.fresh(),
                index: None,
            })?
            .effect?;
        if self.effects_of == Some(chain) {
            self.chosen_effect = Some(effect);
        }
        self.info(match kind {
            EffectType::Denoise => format!(
                "Шумоподавление добавлено {place}. Пока нет отпечатка шума, звук идёт как есть: выделите \
                 паузу, где слышен только шум, и снимите отпечаток"
            ),
            other => format!("Эффект «{}» добавлен {place}", other.title()),
        });
        Some(effect)
    }

    /// Убрать эффект из цепочки дорожки или мастера. В окне эффектов выбирается соседний.
    pub fn remove_effect(&mut self, of: impl Into<ChainOf>, effect: EffectId) -> bool {
        let chain = of.into();
        let Some(fx) = self.project().chain(chain) else {
            return false;
        };
        let Some(index) = fx.iter().position(|found| found.id == effect) else {
            return false;
        };
        let title = fx[index].title();
        // следующий эффект, а у последнего — прежний
        let neighbour = fx
            .get(index + 1)
            .or_else(|| index.checked_sub(1).and_then(|before| fx.get(before)))
            .map(|e| e.id);
        let chosen = self.chosen_effect == Some(effect);
        let removed = self.apply(Action::RemoveEffect { chain, effect }).is_some();
        if removed {
            if chosen && self.effects_of == Some(chain) {
                self.chosen_effect = neighbour;
            }
            self.info(format!("Эффект «{title}» удалён"));
        }
        removed
    }

    /// Переставить эффект на место `index` в цепочке, с нуля: звук проходит эффекты сверху вниз.
    pub fn move_effect(&mut self, of: impl Into<ChainOf>, effect: EffectId, index: usize) {
        self.apply(Action::MoveEffect {
            chain: of.into(),
            effect,
            index,
        });
    }

    /// Включить эффект или поставить в обход: в обходе звук идёт мимо него, а настройки остаются.
    pub fn set_effect_enabled(&mut self, of: impl Into<ChainOf>, effect: EffectId, enabled: bool) {
        let chain = of.into();
        let Some(title) = self.project().effect(chain, effect).map(|found| found.title()) else {
            return;
        };
        if self
            .apply(Action::SetEffectEnabled {
                chain,
                effect,
                enabled,
            })
            .is_some()
        {
            if enabled {
                self.info(format!("Эффект «{title}» включён"));
            } else {
                self.info(format!(
                    "Эффект «{title}» в обходе: звук идёт мимо него, настройки остаются"
                ));
            }
        }
    }

    /// Снять отпечаток шума для шумоподавления с выделенного времени: там должна быть пауза, где
    /// слышен только шум.
    pub fn learn_noise_from_selection(&mut self, of: impl Into<ChainOf>, effect: EffectId) -> bool {
        match self.time_sel {
            Some(range) => self.take_noise_profile(of.into(), effect, &[range]),
            None => {
                self.info("Выделите на линейке паузу, где слышен только шум, и снимите отпечаток ещё раз");
                false
            }
        }
    }

    /// Снять отпечаток шума с отрезков ленты и записать его в шумоподавление.
    fn take_noise_profile(&mut self, chain: ChainOf, effect: EffectId, ranges: &[(Time, Time)]) -> bool {
        match learn_noise(self.project(), &self.bank, chain, effect, ranges) {
            Ok(profile) => {
                let (from, len) = (profile.from, profile.len);
                let taken = self
                    .apply(Action::SetNoiseProfile {
                        chain,
                        effect,
                        profile: Some(profile),
                    })
                    .is_some();
                if taken {
                    self.info(format!(
                        "Отпечаток шума снят: {} с звука от {}",
                        seconds_text(len),
                        format_clock(from)
                    ));
                }
                taken
            }
            Err(why) => {
                self.warn(capitalize(&why));
                false
            }
        }
    }

    /// Забыть отпечаток шума: шумоподавление снова пропускает звук как есть.
    pub fn reset_noise_profile(&mut self, of: impl Into<ChainOf>, effect: EffectId) {
        if self
            .apply(Action::SetNoiseProfile {
                chain: of.into(),
                effect,
                profile: None,
            })
            .is_some()
        {
            self.info("Отпечаток шума сброшен: пока нового нет, звук идёт как есть");
        }
    }

    /// Шумоподавление, которое сейчас запоминает шум, и сколько звука оно уже запомнило.
    pub fn noise_learning(&self) -> Option<(ChainOf, EffectId, Time)> {
        self.learning
            .as_ref()
            .map(|learning| (learning.chain, learning.effect, learning.heard()))
    }

    /// «Запоминать шум»: пока включено, всё, что звучит, идёт в отпечаток шума этого
    /// шумоподавления. Выключили — отпечаток снят с того, что прозвучало.
    pub fn set_noise_learning(&mut self, of: impl Into<ChainOf>, effect: EffectId, on: bool) {
        let chain = of.into();
        let this = |learning: &NoiseLearning| learning.chain == chain && learning.effect == effect;
        if !on {
            if self.learning.as_ref().is_some_and(this) {
                self.finish_learning();
            }
            return;
        }
        if self.learning.as_ref().is_some_and(this) {
            return;
        }
        let denoise = self
            .project()
            .effect(chain, effect)
            .is_some_and(|found| matches!(found.kind, EffectKind::Denoise(_)));
        if !denoise {
            return;
        }
        self.finish_learning();
        self.learning = Some(NoiseLearning {
            chain,
            effect,
            ranges: Vec::new(),
            last: self.playhead(),
        });
        if self.playing() {
            self.info("Запоминаю шум: когда пауза кончится, выключите «Запоминать шум»");
        } else {
            self.info(
                "Запоминаю шум, пока идёт звук: пустите звук с паузы, где слышен только шум, а потом \
                 выключите «Запоминать шум»",
            );
        }
    }

    /// Закончить запоминание шума: то, что прозвучало, становится отпечатком.
    fn finish_learning(&mut self) {
        let Some(mut learning) = self.learning.take() else {
            return;
        };
        learning.listen(self.player.state());
        if learning.ranges.is_empty() {
            self.info("Отпечаток шума не снят: пока его запоминали, звук не шёл");
            return;
        }
        self.take_noise_profile(learning.chain, learning.effect, &learning.ranges);
    }

    // ---- курсор и выделение ----

    /// Поставить курсор. Если звук идёт, он перескакивает на это место. Запись под звук, который
    /// прыгает, не ложится, поэтому во время записи курсор стоит.
    pub fn set_cursor(&mut self, time: Time) {
        if self.held_by_recording() {
            return;
        }
        let time = self.on_grid(time);
        self.cursor = time;
        if self.playing() {
            self.played_from = time;
            self.player.play(time);
            // звук перескочил: шаг до нового места не прозвучал, а с нового места звучит
            if let Some(learning) = &mut self.learning {
                learning.last = Some(time);
            }
            self.session.note("seek");
        } else {
            self.session.note("cursor");
        }
    }

    /// Курсор на набранное время: «12:34», «1:02:03,5» или секунды числом. Возвращает, понял ли
    /// редактор набранное; если нет, он говорит, как набирать. Во время звука звук идёт оттуда.
    pub fn go_to_typed(&mut self, text: &str) -> bool {
        match parse_clock(text) {
            // набранное понято, а почему курсор стоит, уже сказано
            Some(_) if self.held_by_recording() => true,
            Some(time) => {
                self.set_cursor(time);
                self.view.reveal(self.cursor, self.lane_width);
                self.info(format!("Курсор на {}", format_clock(self.cursor)));
                true
            }
            None => {
                self.warn(format!(
                    "Время «{}» не понято: наберите минуты и секунды через двоеточие (12:34) или секунды \
                     числом (754)",
                    text.trim()
                ));
                false
            }
        }
    }

    /// Щелчок по элементу: выделить его одного, а с `add` — добавить к выделению или убрать.
    pub fn click_item(&mut self, item: ItemId, add: bool) {
        if add {
            if !self.selection.remove(&item) {
                self.selection.insert(item);
            }
        } else {
            self.selection.clear();
            self.selection.insert(item);
        }
    }

    pub fn clear_selection(&mut self) {
        self.selection.clear();
    }

    pub fn select_all(&mut self) {
        self.selection = self
            .project()
            .tracks
            .iter()
            .flat_map(|track| track.items.iter().map(|item| item.id))
            .collect();
    }

    // ---- звук ----

    /// Пуск, а если звук идёт — стоп. Курсор остаётся там, где звук остановили: следующий пуск
    /// продолжает с этого места. У конца проекта пуск начинает с начала. Если идёт запись, она
    /// кончается и ложится на дорожку.
    pub fn toggle_play(&mut self) {
        if self.recording() {
            self.stop_recording(false);
        } else if self.playing() {
            let position = self.player.state().position;
            self.player.stop();
            self.cursor = self.on_grid(position);
            self.session.note("stop");
        } else {
            let end = self.project().end();
            if !end.is_zero() && self.cursor >= end {
                self.cursor = Time::ZERO;
            }
            self.played_from = self.cursor;
            self.player.play(self.cursor);
            // шум, который запоминают, звучит с этого места
            if let Some(learning) = &mut self.learning {
                learning.last = Some(self.cursor);
            }
            self.session.note("play");
        }
    }

    /// Стоп с возвратом курсора туда, откуда начали слушать. Запись, если она шла, ложится на
    /// дорожку.
    pub fn stop_and_return(&mut self) {
        if self.recording() {
            self.stop_recording(true);
        } else if self.playing() {
            self.player.stop();
            self.cursor = self.played_from;
            self.session.note("stop");
        }
    }

    pub fn go_start(&mut self) {
        if self.held_by_recording() {
            return;
        }
        self.set_cursor(Time::ZERO);
        self.view.left = 0.0;
    }

    pub fn go_end(&mut self) {
        if self.held_by_recording() {
            return;
        }
        let end = self.project().end();
        self.set_cursor(end);
        self.view.reveal(end, self.lane_width);
    }

    // ---- вид ----

    /// Изменить масштаб в `factor` раз вокруг курсора, а если его не видно — вокруг середины.
    pub fn zoom(&mut self, factor: f64) {
        let x = self.view.x_of(self.now());
        let anchor = if (0.0..=self.lane_width).contains(&x) {
            x
        } else {
            self.lane_width / 2.0
        };
        self.view.zoom_around(anchor, factor);
    }

    /// Показать отрезок ленты во всю ширину окна, секунды.
    pub fn show_time(&mut self, from: f64, to: f64) {
        let from = from.max(0.0);
        self.view.px_per_sec =
            (self.lane_width / (to - from).max(0.01)).clamp(MIN_PX_PER_SEC, MAX_PX_PER_SEC);
        self.view.left = from;
        self.fit_pending = false;
    }

    /// Выбрать дорожку и пролистать ленту до неё.
    pub fn show_track(&mut self, track: TrackId) {
        if self.project().track(track).is_some() {
            self.select_track(track);
            self.reveal_track = Some(track);
        }
    }

    /// Показать проект целиком.
    pub fn zoom_fit(&mut self) {
        self.view.fit(self.shown().end(), self.lane_width);
        self.fit_pending = false;
    }
}

impl Drop for Editor {
    fn drop(&mut self) {
        if let Some(export) = self.export.take() {
            let _ = export.stop();
        }
    }
}

pub(crate) fn capitalize(text: &str) -> String {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
        None => String::new(),
    }
}

/// Один и тот же файл, записанный по-разному: в Windows и macOS регистр букв не важен, а в Windows и
/// вид черты.
fn same_file(a: &str, b: &str) -> bool {
    let norm = |p: &str| {
        let p = p.replace('\\', "/");
        if cfg!(any(windows, target_os = "macos")) {
            p.to_lowercase()
        } else {
            p
        }
    };
    norm(a) == norm(b)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decibels_read_naturally() {
        assert_eq!(db_text(0.0), "0,0");
        assert_eq!(db_text(-0.04), "0,0");
        assert_eq!(db_text(-3.25), "−3,3");
        assert_eq!(db_text(2.0), "+2,0");
        assert_eq!(db_text(f32::NEG_INFINITY), "−∞");
    }

    #[test]
    fn rates_read_naturally() {
        assert_eq!(rate_text(48_000), "48 кГц");
        assert_eq!(rate_text(44_100), "44,1 кГц");
        assert_eq!(rate_text(22_050), "22,05 кГц");
        assert_eq!(rate_text(11_025), "11,025 кГц");
        assert_eq!(rate_text(100_000), "100 кГц");
    }

    #[test]
    fn the_same_file_is_recognised() {
        assert!(same_file("C:/a/b.wav", "C:\\a\\b.wav"));
        assert!(!same_file("/a/b.wav", "/a/c.wav"));
        assert_eq!(capitalize("ничего не изменилось"), "Ничего не изменилось");
    }

    #[test]
    fn a_refused_batch_changes_nothing_and_says_why() {
        let (player, _card) = Player::new(DEFAULT_RATE);
        let mut editor = Editor::new(player);
        let before = editor.session().serial();
        let said = |editor: &Editor| editor.notice().map(|notice| (notice.kind, notice.text.clone()));

        // ядро отказало: шага нет, ошибка названа
        let split = |items: Vec<ItemId>| Action::Split {
            items,
            at: Time::from_secs_f64(1.0),
        };
        assert!(editor.apply_all(vec![split(vec![ItemId(7)])]).is_none());
        assert_eq!(editor.session().serial(), before);
        assert_eq!(
            said(&editor),
            Some((NoticeKind::Error, "Элемента с номером 7 нет".into()))
        );
        // делать было нечего: это не ошибка, а подсказка
        assert!(editor.apply_all(vec![split(Vec::new())]).is_none());
        assert_eq!(
            said(&editor),
            Some((
                NoticeKind::Info,
                "В этом месте нет элемента, который можно разрезать".into()
            ))
        );
        assert_eq!(editor.session().serial(), before);
    }
}
