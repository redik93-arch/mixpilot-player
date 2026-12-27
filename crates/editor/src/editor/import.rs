//! Импорт: записи, которые выбрали или бросили в окно, ложатся на ленту.
//!
//! WAV лента читает сама, и он ложится сразу. Остальное сначала распаковывается в фоне ([`Unpacker`]):
//! импорт ждёт и кладёт всё, что просили, одним шагом. Так же готовятся сжатые записи проекта, который
//! открыли; пока они не готовы, их элементы молчат.

use super::{file_name, rate_text, seconds_text, Editor, Happened};
use crate::incoming::{self, Incoming};
use crate::media::{seconds_in, Batch};
use crate::unpack::Unpacker;
use mixpilot_editor_audio::Unopened;
use mixpilot_editor_core::{format_clock, Action, SourceId, Time, TrackId};
use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Частота ниже этой проекту от сжатой записи не достаётся: голосовое сообщение бывает и на 8 кГц, а
/// следом на ленту положат музыку.
const RATE_MIN: u32 = 44_100;

/// Что просили положить на ленту.
struct Import {
    /// Файлы с полными путями, вместо папок — записи из них.
    paths: Vec<PathBuf>,
    /// Что не ляжет и почему.
    failed: Vec<String>,
    /// Где стоял курсор и какая дорожка была выбрана.
    at: Time,
    track: Option<TrackId>,
}

/// Что сказать о распакованной записи, когда она ляжет на ленту.
struct Heard {
    /// Каналов в самом файле, если распаковали его сейчас.
    channels: Option<u16>,
    /// Сколько тишины встало на место испорченного.
    damaged: Time,
}

#[derive(Default)]
pub(super) struct Importer {
    /// Импорты, которые ждут распаковки, по порядку.
    waiting: VecDeque<Import>,
    heard: HashMap<String, Heard>,
    /// Запись проекта распакована, а проект её ещё не взял: идёт жест мышью.
    stale: bool,
    /// Запись проекта не распаковалась. Об этом скажем, когда кончат остальные.
    lost: bool,
    unpacker: Unpacker,
    /// Сколько распаковали с тех пор, как распаковывать было нечего.
    batch: Batch,
}

impl Importer {
    /// Идёт фоновая работа.
    pub fn active(&self) -> bool {
        !self.waiting.is_empty() || self.unpacker.progress().is_some()
    }

    pub fn set_wake(&mut self, wake: Arc<dyn Fn() + Send + Sync>) {
        self.unpacker.set_wake(wake);
    }

    /// Распаковать запись: ту, что есть в проекте, или ту, что в него кладут.
    pub fn request(&mut self, path: &str) {
        self.batch.begin();
        self.unpacker.request(path);
    }

    /// Открывают другой проект: прежние записи больше не нужны, и файлы их отпускаются.
    pub fn clear(&mut self) {
        self.unpacker.clear();
        self.waiting.clear();
        self.heard.clear();
        self.stale = false;
        self.lost = false;
        self.batch = Batch::default();
    }
}

impl Editor {
    /// Чем распаковывать сжатые записи. Без этого они распаковываются внутри программы, а копии живут,
    /// пока жив редактор.
    pub fn set_unpacker(&mut self, mut unpacker: Unpacker) {
        unpacker.set_wake(self.importer.unpacker.wake());
        self.importer.unpacker = unpacker;
    }

    /// Положить записи на ленту: каждую на новую дорожку, началом к курсору. Папка — это записи,
    /// которые в ней лежат, а запись, разбитая рекордером на файлы, ложится подряд на одну дорожку:
    /// и вся разом, и по частям, когда её начало уже на ленте. Возвращает, сколько записей легло. Сжатые
    /// записи лягут позже, когда распакуются: тогда ответ — ноль, а [`Editor::importing`] говорит, что их
    /// ждут.
    pub fn import_files(&mut self, paths: &[PathBuf]) -> usize {
        if self.held_by_recording() {
            return 0;
        }
        let (paths, empty) = incoming::unfold(paths);
        let import = Import {
            paths: paths
                .into_iter()
                .map(|path| std::path::absolute(&path).unwrap_or(path))
                .collect(),
            failed: empty
                .iter()
                .map(|folder| format!("в папке «{folder}» нет записей"))
                .collect(),
            at: self.cursor,
            // первая запись ложится на выбранную дорожку, остальные — каждая на свою новую
            track: self.selected_track(),
        };
        for path in &import.paths {
            // файл могли поправить или вернуть на место: прежняя неудача не в счёт
            self.library.forget_failure(&path.to_string_lossy());
        }
        let packed = self.unpack(&import.paths);
        match packed.as_slice() {
            [] => return self.place(import),
            [one] => self.info(format!("Распаковываю {}", file_name(Path::new(one)))),
            many => self.info(format!("Распаковываю записи: {}", many.len())),
        }
        self.importer.waiting.push_back(import);
        0
    }

    /// Начать распаковку тех записей, которым она нужна. Возвращает их.
    fn unpack(&mut self, paths: &[PathBuf]) -> Vec<String> {
        let mut packed = Vec::new();
        for path in paths {
            let path = path.to_string_lossy();
            if let Err(Unopened::Packed(_)) = self.library.open(&path) {
                self.importer.request(&path);
                packed.push(path.into_owned());
            }
        }
        packed
    }

    /// Импорт ждёт, пока его записи распакуются.
    pub fn importing(&self) -> bool {
        !self.importer.waiting.is_empty()
    }

    /// Готовая доля распаковки от 0 до 1, пока она идёт: и для импорта, и для записей проекта.
    pub fn unpack_progress(&self) -> Option<f32> {
        self.importer.unpacker.progress()
    }

    /// Запись проекта ещё распаковывается: какая её доля готова.
    pub fn preparing(&self, source: SourceId) -> Option<f32> {
        if self.file_of(source).is_some() || self.missing(source).is_some() {
            return None;
        }
        let path = &self.shown().source(source)?.path;
        Some(self.importer.unpacker.share(path).unwrap_or(1.0))
    }

    /// Не класть на ленту то, что ещё распаковывается.
    pub fn cancel_import(&mut self) {
        for import in std::mem::take(&mut self.importer.waiting) {
            for path in &import.paths {
                let path = path.to_string_lossy();
                // запись, которая нужна и самому проекту, распаковывается дальше
                if !self.in_project(&path) {
                    self.importer.unpacker.cancel(&path);
                    self.importer.heard.remove(path.as_ref());
                    self.library.forget(&path);
                }
            }
        }
        self.info("Импорт остановлен");
    }

    fn in_project(&self, path: &str) -> bool {
        self.project().sources.iter().any(|source| source.path == path)
    }

    /// Забрать распакованные записи: проект начинает их читать, а импорт, который их ждал, ложится на
    /// ленту.
    pub(super) fn importer_tick(&mut self) {
        for (path, result) in self.importer.unpacker.poll() {
            let used = self.in_project(&path);
            let opened = match result {
                Ok(ready) => {
                    // копия, которую сделали раньше, времени не заняла
                    if ready.channels.is_some() {
                        self.importer.batch.done(seconds_in(&ready.file));
                    }
                    let heard = Heard {
                        channels: ready.channels,
                        damaged: ready.damaged,
                    };
                    self.importer.heard.insert(path.clone(), heard);
                    Ok(ready.file)
                }
                Err(why) => {
                    self.importer.lost |= used;
                    // о записи, которую кладут на ленту, скажет `place`
                    if used {
                        self.tell(not_opened(&path, &why));
                    }
                    Err(Unopened::Broken(why))
                }
            };
            self.library.put(&path, opened);
            self.importer.stale |= used;
        }
        if self.importer.unpacker.progress().is_none() {
            if let Some(done) = self.importer.batch.end() {
                self.tell(Happened::Unpacked(done));
            }
        }
        // жест мышью доводят до конца: проект возьмёт записи сразу после него
        if self.drag.is_some() || self.previewing() {
            return;
        }
        if std::mem::take(&mut self.importer.stale) {
            self.sync();
        }
        if self.importer.lost && !self.opening() {
            self.importer.lost = false;
            self.warn_of_missing();
        }
        if self.recording() {
            return;
        }
        while let Some(import) = self.importer.waiting.pop_front() {
            if !self.unpack(&import.paths).is_empty() {
                self.importer.waiting.push_front(import);
                break;
            }
            self.place(import);
        }
    }

    /// Записи скопированы в папку проекта: распакованное читается и дальше из тех же рабочих копий.
    pub(super) fn keep_unpacked(&mut self, copied: &[(SourceId, String)]) {
        for (id, to) in copied {
            let Some(from) = self.project().source(*id).map(|source| source.path.clone()) else {
                continue;
            };
            let unpacked = self.library.open(&from).ok();
            if let Some(file) = unpacked.filter(|file| file.path() != Path::new(&from)) {
                self.library.put(to, Ok(file));
            }
        }
    }

    /// Какие-то записи проекта ещё распаковываются.
    pub(crate) fn opening(&self) -> bool {
        let sources = &self.project().sources;
        sources.iter().any(|source| self.preparing(source.id).is_some())
    }

    /// Дорожка, на которой уже лежит начало записи `files`, и место сразу за ним. Выбрана другая дорожка,
    /// `chosen`, — значит, человек сам показал, куда класть.
    fn beginning_of(&self, files: &[Incoming], chosen: Option<TrackId>) -> Option<(TrackId, Time)> {
        let project = self.project();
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

    /// Все записи импорта открыты или не открылись: положить на ленту те, что есть. Возвращает, сколько
    /// их легло.
    fn place(&mut self, import: Import) -> usize {
        let pristine = self.project().sources.is_empty();
        let mut target = import.track;
        let onto = target
            .and_then(|track| self.project().track(track))
            .map(|track| track.name.clone());
        if onto.is_none() {
            // дорожку убрали, пока запись распаковывалась
            target = None;
        }
        let mut failed = import.failed;
        let mut notes = Vec::new();
        let mut damaged = false;
        let mut unpacked = Vec::new();
        let mut files = Vec::new();
        for path in &import.paths {
            let text = path.to_string_lossy();
            match self.library.open(&text) {
                Ok(file) => {
                    let info = file.info();
                    files.push(Incoming {
                        path: path.clone(),
                        rate: info.sample_rate,
                        channels: info.channels,
                        frames: info.frames,
                        size: incoming::size(path),
                    });
                    if file.path() != path {
                        unpacked.push(path);
                    }
                    let Some(heard) = self.importer.heard.remove(text.as_ref()) else {
                        continue;
                    };
                    let name = file_name(path);
                    if let Some(channels) = heard.channels.filter(|channels| *channels > info.channels) {
                        notes.push(format!("В {name} каналов {channels}, они сведены в стерео"));
                    }
                    if heard.damaged > Time::ZERO {
                        damaged = true;
                        let silence = seconds_text(heard.damaged.max(Time::from_millis(100)));
                        notes.push(format!(
                            "{name} испорчен: вместо нечитаемых мест тишина, {silence} с"
                        ));
                    }
                }
                Err(why) => {
                    let why = why.why().to_string();
                    self.tell(not_opened(&text, &why));
                    failed.push(format!("{}: {why}", file_name(path)));
                }
            }
        }
        let mut in_order = files.clone();
        in_order.sort_by(|a, b| incoming::by_name(&a.path, &b.path));
        let beginning = self.beginning_of(&in_order, target);
        let in_a_row = beginning.is_some() || incoming::is_one_recording(&files);
        if in_a_row {
            files = in_order;
        }
        let mut actions = Vec::new();
        let start = self.on_grid(import.at);
        let mut pos = start;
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
            format!("{name} ({rate}, {channels}, {})", format_clock(file.length()))
        });
        let count = actions.len();
        if let Some(first) = files.first() {
            // первая запись задаёт частоту проекта: тогда её сэмплы идут в готовый файл как есть
            let fits = first.rate >= RATE_MIN || !unpacked.contains(&&first.path);
            if pristine && fits && first.rate != self.project().sample_rate {
                actions.push(Action::SetSampleRate { rate: first.rate });
            }
        }
        let mut imported = 0;
        if count > 0 {
            match self.session.apply_all(actions) {
                Ok(outcomes) => {
                    imported = count;
                    self.sync();
                    self.choose_items(outcomes.iter().flat_map(|o| o.items.iter().copied()).collect());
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
            (Some(text), 1) => match &onto {
                Some(name) => format!("Импортировано на дорожку «{name}»: {text}"),
                None => format!("Импортировано: {text}"),
            },
            (_, n) if n > 1 && in_a_row => {
                let length = format_clock(pos - start);
                format!("Запись из {n} файлов легла подряд на одну дорожку: {length}")
            }
            (_, n) if n > 1 => format!("Импортировано записей: {n}"),
            _ => String::new(),
        };
        if imported == 0 {
            notes.clear();
        }
        let text = |parts: Vec<String>| {
            let parts: Vec<String> = parts.into_iter().filter(|part| !part.is_empty()).collect();
            parts.join(". ")
        };
        if !failed.is_empty() {
            let failed = format!("Не открылось: {}", failed.join("; "));
            notes.insert(0, done);
            notes.push(failed);
            self.error(text(notes));
        } else if damaged && imported > 0 {
            notes.insert(0, done);
            self.warn(text(notes));
        } else if !done.is_empty() {
            notes.insert(0, done);
            self.info(text(notes));
        }
        imported
    }
}

/// Запись не открылась. По расширению файла в журнале видно, какие записи не открываются.
fn not_opened(path: &str, why: &str) -> Happened {
    let extension = Path::new(path).extension().unwrap_or_default();
    Happened::ImportFailed {
        extension: extension.to_string_lossy().to_lowercase(),
        why: why.to_string(),
    }
}
