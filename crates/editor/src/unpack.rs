//! Рабочие копии сжатых записей.
//!
//! Лента читает записи с любого места, а mp3, m4a, flac и остальные так не прочитать. Поэтому такой файл
//! один раз распаковывается целиком в обычный WAV (`mixpilot-ffmpeg`), и дальше Studio работает с ним.
//! Человек этих копий не видит: проект помнит сам файл, а копия лежит в данных программы и узнаётся по
//! содержимому файла ([`content::key`]) и времени, когда его меняли. Переложенный или переименованный файл
//! второй раз не распаковывают, а копии, которые давно не нужны, удаляются сами.
//!
//! Разбирает файл отдельный процесс: та же программа, запущенная с ключом [`KEY`]. Файлы приходят откуда
//! угодно, и испорченный может уронить того, кто его разбирает; Studio при этом остаётся открытой.

use crate::content;
use crate::helper::{self, End};
use mixpilot_editor_audio::WavFile;
use mixpilot_editor_core::Time;
use mixpilot_ffmpeg::{self as ffmpeg, Progress};
use mixpilot_mchat::{files, system, text};
use mixpilot_ui::os::Os;
use serde_json::{json, Value};
use std::collections::{HashMap, VecDeque};
use std::ffi::{OsStr, OsString};
use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::SeqCst};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, SystemTime};

/// Ключ, с которым Studio не открывает окно, а распаковывает один файл: `--unpack <файл> <копия>`.
pub const KEY: &str = "--unpack";
/// Чем копия отличается от тех, что сделаны иначе. Распаковка стала другой — число растёт, и прежние
/// копии больше не берутся.
const KIND: u32 = 1;
/// Копии, которых не касались столько дней, удаляются.
const KEPT: Duration = Duration::from_secs(14 * 24 * 3600);
/// Все копии вместе занимают не больше. Лишние удаляются, начиная с тех, которых не касались дольше всех.
const MOST: u64 = 10 << 30;
/// Копию, которую брали только что, не трогают: проект с ней может быть открыт в другом окне.
const FRESH: Duration = Duration::from_secs(24 * 3600);
/// Недописанная копия, которая столько не менялась, осталась от распаковки, которую оборвали.
const LEFT: Duration = Duration::from_secs(3600);
/// Столько места на диске остаётся свободным.
const SPARE: u64 = 500 << 20;

/// Папка рабочих копий среди данных программ этого человека. На Mac она среди того, что программа всегда
/// может собрать заново: такое система не кладёт в резервные копии. `None` — система папку не назвала.
pub fn default_dir(env: &dyn Fn(&str) -> Option<String>) -> Option<PathBuf> {
    dir_for(Os::HERE, env)
}

fn dir_for(os: Os, env: &dyn Fn(&str) -> Option<String>) -> Option<PathBuf> {
    let data = os.user_data(env)?;
    let folder = match os {
        Os::Windows => data.join("MixPilot").join("editor"),
        Os::MacOs => data.with_file_name("Caches").join("MixPilot Studio"),
        Os::Unix => data.join("mixpilot-editor"),
    };
    Some(folder.join("unpacked"))
}

// ---- программа, которая распаковывает ----

/// Распаковать файл и рассказать об этом строками JSON: `size`, `read`, а потом `done` или `error`. В этом
/// вся работа программы, запущенной с ключом [`KEY`].
pub fn child(args: impl Iterator<Item = OsString>) -> ExitCode {
    let mut paths = args.map(PathBuf::from);
    let (Some(from), Some(to)) = (paths.next(), paths.next()) else {
        eprintln!("после ключа {KEY} нужны запись и файл для её копии");
        return ExitCode::from(2);
    };
    fall_quietly();
    helper::leave_with_studio();
    let mut tell = |progress| {
        helper::say(&match progress {
            Progress::Size(bytes) => json!({ "t": "size", "bytes": bytes }),
            Progress::Read(share) => json!({ "t": "read", "share": share }),
        })
    };
    match ffmpeg::unpack(&from, &to, &AtomicBool::new(false), &mut tell) {
        Ok(ready) => {
            let channels = ready.info.file_channels;
            helper::say(&json!({ "t": "done", "channels": channels, "damaged": ready.damaged }));
            ExitCode::SUCCESS
        }
        Err(why) => {
            helper::say(&json!({ "t": "error", "message": why.to_string() }));
            ExitCode::FAILURE
        }
    }
}

/// Если файл уронит эту программу, Windows не покажет об этом своё окно: Studio скажет сама.
fn fall_quietly() {
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::Diagnostics::Debug::{
            SetErrorMode, SEM_FAILCRITICALERRORS, SEM_NOGPFAULTERRORBOX,
        };
        // SAFETY: вызов меняет только то, как система сообщает об ошибках этого процесса
        unsafe { SetErrorMode(SEM_FAILCRITICALERRORS | SEM_NOGPFAULTERRORBOX) };
    }
}

/// Что стало известно о записи, пока её распаковывали.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Told {
    /// Каналов в самом файле.
    channels: u16,
    /// Кадров тишины на месте испорченного.
    damaged: u64,
}

enum Said {
    Progress(Progress),
    End(Result<Told, String>),
}

/// Строка программы, которая распаковывает.
fn read(line: &str) -> Option<Said> {
    let line: Value = serde_json::from_str(line).ok()?;
    let number = |key: &str| line.get(key).and_then(Value::as_u64).unwrap_or(0);
    Some(match line.get("t").and_then(Value::as_str)? {
        "size" => Said::Progress(Progress::Size(number("bytes"))),
        "read" => {
            let share = line.get("share").and_then(Value::as_f64).unwrap_or(0.0);
            Said::Progress(Progress::Read(share as f32))
        }
        "done" => Said::End(Ok(Told {
            channels: u16::try_from(number("channels")).unwrap_or(0),
            damaged: number("damaged"),
        })),
        "error" => {
            let why = line.get("message").and_then(Value::as_str).unwrap_or_default();
            Said::End(Err(why.to_string()))
        }
        _ => return None,
    })
}

/// Кто распаковывает.
#[derive(Debug, Clone)]
enum Way {
    /// Поток самой Studio: так её проверяют тесты.
    Here,
    /// Программа, запущенная с ключом [`KEY`].
    Program(PathBuf),
}

impl Way {
    fn unpack(
        &self,
        from: &Path,
        to: &Path,
        stop: &AtomicBool,
        on: &mut dyn FnMut(Progress),
    ) -> Result<Told, String> {
        let Way::Program(program) = self else {
            let ready = ffmpeg::unpack(from, to, stop, on).map_err(|e| e.to_string())?;
            return Ok(Told {
                channels: ready.info.file_channels,
                damaged: ready.damaged,
            });
        };
        let mut end = None;
        let args = [OsStr::new(KEY), from.as_os_str(), to.as_os_str()];
        let closed = helper::run(program, &args, stop, &mut |line| match read(line) {
            Some(Said::Progress(progress)) => on(progress),
            Some(Said::End(result)) => end = Some(result),
            None => {}
        })
        .map_err(|e| format!("распаковка не запустилась: {e}"))?;
        match (closed, end) {
            (End::Stopped, _) => Err(ffmpeg::Error::Stopped.to_string()),
            (End::Closed(_), Some(end)) => end,
            (End::Closed(_), None) => Err("файл испорчен: распаковка на нём обрывается".into()),
        }
    }
}

// ---- где лежат копии ----

/// Распакованная запись.
#[derive(Debug, Clone)]
pub struct Ready {
    /// Рабочая копия.
    pub file: Arc<WavFile>,
    /// Каналов в самом файле. Копия, которую распаковали раньше, этого не помнит.
    pub channels: Option<u16>,
    /// Сколько тишины встало на место испорченного.
    pub damaged: Time,
}

/// Папка с копиями.
struct Store {
    dir: PathBuf,
    /// Папка заведена на один раз и уйдёт вместе с редактором.
    own: bool,
}

impl Drop for Store {
    fn drop(&mut self) {
        if self.own {
            let _ = fs::remove_dir_all(&self.dir);
        }
    }
}

impl Store {
    fn new(dir: Option<PathBuf>) -> Store {
        let own = dir.is_none();
        let dir = dir.unwrap_or_else(|| {
            let name = format!("mixpilot-studio-{}", files::random_hex(6));
            std::env::temp_dir().join(name)
        });
        Store { dir, own }
    }

    /// Рабочая копия записи: та, что уже лежит, или сделанная сейчас.
    fn open(&self, way: &Way, path: &Path, job: &Job) -> Result<Ready, String> {
        let name = name(path).map_err(|e| format!("файл не читается: {e}"))?;
        let copy = self.dir.join(format!("{name}.wav"));
        if let Ok(file) = WavFile::open(&copy) {
            touch(&copy);
            return Ok(Ready {
                file: Arc::new(file),
                channels: None,
                damaged: Time::ZERO,
            });
        }
        fs::create_dir_all(&self.dir).map_err(|e| self.trouble(&e))?;
        let part = self.dir.join(format!("{name}-{}.part", files::random_hex(4)));
        let told = self.make(way, path, &part, job);
        if told.is_ok() {
            // второе окно Studio могло распаковать то же самое раньше, и копия уже занята: она такая же
            let _ = files::rename(&part, &copy);
        }
        let _ = fs::remove_file(&part);
        let told = told?;
        let file = WavFile::open(&copy).map_err(|e| self.trouble(&e))?;
        Ok(Ready {
            damaged: Time::from_frames(told.damaged as i64, file.info().sample_rate),
            channels: Some(told.channels),
            file: Arc::new(file),
        })
    }

    fn make(&self, way: &Way, path: &Path, part: &Path, job: &Job) -> Result<Told, String> {
        let mut no_room = None;
        let told = way.unpack(path, part, &job.stop, &mut |progress| match progress {
            Progress::Read(share) => job.share.store((share * 1000.0) as u32, SeqCst),
            Progress::Size(bytes) => {
                let needed = bytes.saturating_add(SPARE);
                if let Some(free) = system::free_space(&self.dir).filter(|free| *free < needed) {
                    no_room = Some(format!(
                        "на диске не хватает места: нужно {}, свободно {}",
                        text::size(needed),
                        text::size(free)
                    ));
                    job.stop.store(true, SeqCst);
                }
            }
        });
        no_room.map_or(told, Err)
    }

    fn trouble(&self, why: &dyn std::fmt::Display) -> String {
        format!("рабочая копия не записалась в {}: {why}", self.dir.display())
    }
}

/// Имя копии. Кроме содержимого, в нём время, когда файл меняли: отпечаток смотрит не весь файл, и правку
/// в середине несжатой записи он пропустит.
fn name(path: &Path) -> io::Result<String> {
    let changed = fs::metadata(path)?.modified()?;
    let changed = changed.duration_since(SystemTime::UNIX_EPOCH).unwrap_or_default();
    Ok(format!(
        "{}-{:x}-{KIND}",
        content::key(path)?,
        changed.as_millis()
    ))
}

/// Отметить, что копией пользуются: давно забытые удаляются.
fn touch(copy: &Path) {
    let _ = File::options()
        .write(true)
        .open(copy)
        .and_then(|file| file.set_modified(SystemTime::now()));
}

/// Убрать из папки то, что осталось от оборванных распаковок, и копии, которые давно не нужны. Остальные
/// вместе занимают не больше `most` байтов.
fn clean(dir: &Path, most: u64) {
    let mut copies = Vec::new();
    for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = entry.path();
        let Some(meta) = entry.metadata().ok().filter(|meta| meta.is_file()) else {
            continue;
        };
        let age = meta
            .modified()
            .ok()
            .and_then(|at| at.elapsed().ok())
            .unwrap_or_default();
        match path.extension().and_then(OsStr::to_str) {
            Some("part") if age > LEFT => {
                let _ = fs::remove_file(&path);
            }
            Some("wav") => copies.push((age, meta.len(), path)),
            _ => {}
        }
    }
    copies.sort_by_key(|(age, ..)| *age);
    let mut all = 0;
    for (age, size, path) in copies {
        all += size;
        if age > KEPT || (all > most && age > FRESH) {
            let _ = fs::remove_file(&path);
        }
    }
}

// ---- очередь ----

/// Распаковка одной записи.
#[derive(Default)]
struct Job {
    stop: AtomicBool,
    /// Прочитанная доля файла в тысячных.
    share: AtomicU32,
}

#[derive(Default)]
struct Queue {
    waiting: VecDeque<(String, Arc<Job>)>,
    /// Сколько потоков распаковывают.
    workers: usize,
}

type Done = (String, Arc<Job>, Result<Ready, String>);

/// Распаковывает записи в фоне, несколько сразу.
pub struct Unpacker {
    way: Way,
    store: Arc<Store>,
    /// Что распаковывается: по пути записи.
    jobs: HashMap<String, Arc<Job>>,
    /// Сколько записей готово с тех пор, как работы не было.
    ready: usize,
    queue: Arc<Mutex<Queue>>,
    threads: Vec<JoinHandle<()>>,
    sender: Sender<Done>,
    receiver: Receiver<Done>,
    /// Разбудить экран, когда запись готова.
    wake: Arc<dyn Fn() + Send + Sync>,
}

impl Default for Unpacker {
    /// Распаковка в потоках самой программы, копии — в папке, которая уйдёт вместе с редактором.
    fn default() -> Self {
        Unpacker::with(Way::Here, None)
    }
}

impl Unpacker {
    /// Распаковывать программой `program` и держать копии в папке `dir`. Без папки копии уходят вместе с
    /// редактором.
    pub fn new(program: PathBuf, dir: Option<PathBuf>) -> Unpacker {
        if let Some(dir) = dir.clone() {
            // старых копий бывает много гигабайт: запуск их не ждёт
            std::thread::spawn(move || clean(&dir, MOST));
        }
        Unpacker::with(Way::Program(program), dir)
    }

    fn with(way: Way, dir: Option<PathBuf>) -> Unpacker {
        let (sender, receiver) = channel();
        Unpacker {
            way,
            store: Arc::new(Store::new(dir)),
            jobs: HashMap::new(),
            ready: 0,
            queue: Arc::default(),
            threads: Vec::new(),
            sender,
            receiver,
            wake: Arc::new(|| {}),
        }
    }

    pub fn set_wake(&mut self, wake: Arc<dyn Fn() + Send + Sync>) {
        self.wake = wake;
    }

    pub fn wake(&self) -> Arc<dyn Fn() + Send + Sync> {
        self.wake.clone()
    }

    /// Распаковать запись, если она ещё не распаковывается. Ответ придёт в [`Unpacker::poll`].
    pub fn request(&mut self, path: &str) {
        if self.jobs.contains_key(path) {
            return;
        }
        let job = Arc::new(Job::default());
        self.jobs.insert(path.to_string(), job.clone());
        // ядра нужны и звуку, и окну
        let cores = std::thread::available_parallelism().map_or(2, usize::from);
        let mut queue = lock(&self.queue);
        queue.waiting.push_back((path.to_string(), job));
        if queue.workers >= (cores / 2).clamp(1, 4) {
            return;
        }
        let (way, store) = (self.way.clone(), self.store.clone());
        let (tasks, sender, wake) = (self.queue.clone(), self.sender.clone(), self.wake.clone());
        let work = move || loop {
            let next = {
                let mut queue = lock(&tasks);
                let next = queue.waiting.pop_front();
                if next.is_none() {
                    queue.workers -= 1;
                }
                next
            };
            let Some((path, job)) = next else {
                return;
            };
            let result = store.open(&way, Path::new(&path), &job);
            let _ = sender.send((path, job, result));
            wake();
        };
        self.threads.retain(|thread| !thread.is_finished());
        let thread = std::thread::Builder::new().name("mixpilot-editor-unpack".into());
        match thread.spawn(work) {
            Ok(thread) => {
                queue.workers += 1;
                self.threads.push(thread);
            }
            // потока не дали: записи дождутся тех, что уже работают, а если их нет, скажем, что не вышло
            Err(e) if queue.workers == 0 => {
                for (path, job) in queue.waiting.drain(..) {
                    let why = format!("распаковка не запустилась: {e}");
                    let _ = self.sender.send((path, job, Err(why)));
                }
            }
            Err(_) => {}
        }
    }

    /// Записи, распаковка которых кончилась: рабочая копия или причина, по которой её нет.
    pub fn poll(&mut self) -> Vec<(String, Result<Ready, String>)> {
        let mut done = Vec::new();
        while let Ok((path, job, result)) = self.receiver.try_recv() {
            // запись могли отменить и попросить заново: ответ прежней распаковки уже не нужен
            if self.jobs.get(&path).is_some_and(|now| Arc::ptr_eq(now, &job)) {
                self.jobs.remove(&path);
                self.ready += 1;
                done.push((path, result));
            }
        }
        if self.jobs.is_empty() {
            self.ready = 0;
        }
        done
    }

    /// Остановить распаковку записи: ответа не будет.
    pub fn cancel(&mut self, path: &str) {
        if let Some(job) = self.jobs.remove(path) {
            job.stop.store(true, SeqCst);
            lock(&self.queue)
                .waiting
                .retain(|(_, other)| !Arc::ptr_eq(other, &job));
        }
    }

    /// Прочитанная доля записи, от 0 до 1. `None` — она не распаковывается.
    pub fn share(&self, path: &str) -> Option<f32> {
        let job = self.jobs.get(path)?;
        Some(job.share.load(SeqCst) as f32 / 1000.0)
    }

    /// Готовая доля всего, что просили распаковать. `None` — распаковывать нечего.
    pub fn progress(&self) -> Option<f32> {
        if self.jobs.is_empty() {
            return None;
        }
        let read: f32 = self.jobs.keys().filter_map(|path| self.share(path)).sum();
        Some((self.ready as f32 + read) / (self.ready + self.jobs.len()) as f32)
    }

    /// Остановить всё и дождаться потоков: пока поток жив, он держит запись открытой, а открытый файл в
    /// Windows нельзя ни заменить, ни удалить.
    pub fn clear(&mut self) {
        for (_, job) in self.jobs.drain() {
            job.stop.store(true, SeqCst);
        }
        lock(&self.queue).waiting.clear();
        for thread in self.threads.drain(..) {
            let _ = thread.join();
        }
        self.ready = 0;
        while self.receiver.try_recv().is_ok() {}
    }
}

impl Drop for Unpacker {
    fn drop(&mut self) {
        self.clear();
    }
}

fn lock(queue: &Mutex<Queue>) -> MutexGuard<'_, Queue> {
    queue.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("mixpilot-unpack-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// Файл с кадрами тишины, который лента сама не читает.
    fn silence(path: &Path, frames: u32) {
        let mut bytes = b".snd".to_vec();
        for number in [24, frames * 2, 3, 48_000, 1] {
            bytes.extend_from_slice(&number.to_be_bytes());
        }
        bytes.resize(24 + frames as usize * 2, 0);
        fs::write(path, bytes).unwrap();
    }

    fn wait(unpacker: &mut Unpacker, count: usize) -> Vec<(String, Result<Ready, String>)> {
        let deadline = Instant::now() + Duration::from_secs(20);
        let mut done = Vec::new();
        while done.len() < count {
            assert!(Instant::now() < deadline, "распаковка не кончилась");
            done.append(&mut unpacker.poll());
            std::thread::sleep(Duration::from_millis(2));
        }
        done
    }

    #[test]
    fn the_copies_live_among_the_data_of_the_person() {
        let env = |name: &str| match name {
            "LOCALAPPDATA" => Some(r"C:\L".to_string()),
            "HOME" => Some("/h".to_string()),
            _ => None,
        };
        let mac = dir_for(Os::MacOs, &env).unwrap();
        assert_eq!(mac, Path::new("/h/Library/Caches/MixPilot Studio/unpacked"));
        let windows = dir_for(Os::Windows, &env).unwrap();
        assert!(windows.starts_with(r"C:\L") && windows.ends_with("editor/unpacked"));
        assert_eq!(dir_for(Os::Windows, &|_| None), None);
    }

    #[test]
    fn many_recordings_are_unpacked_and_counted() {
        let dir = scratch("many");
        let mut unpacker = Unpacker::with(Way::Here, Some(dir.join("копии")));
        assert_eq!(unpacker.progress(), None);
        let paths: Vec<String> = (0..12)
            .map(|n| {
                let path = dir.join(format!("{n}.au"));
                silence(&path, 48_000 + n);
                path.to_string_lossy().into_owned()
            })
            .collect();
        for path in paths.iter().chain(&paths) {
            unpacker.request(path);
        }
        assert!(unpacker.progress().is_some_and(|share| share < 1.0));
        let done = wait(&mut unpacker, 12);
        assert_eq!(unpacker.progress(), None);
        for (path, ready) in done {
            let n = paths.iter().position(|known| *known == path).unwrap() as u64;
            let ready = ready.unwrap();
            assert_eq!(ready.file.info().frames, 48_000 + n);
            assert_eq!((ready.channels, ready.damaged), (Some(1), Time::ZERO));
        }
        assert_eq!(files::names(&dir.join("копии")).len(), 12);

        // второй раз берётся готовая копия, а исправленный файл распаковывается заново
        unpacker.request(&paths[0]);
        let again = wait(&mut unpacker, 1).remove(0).1.unwrap();
        assert_eq!(again.channels, None);
        let later = SystemTime::now() + Duration::from_secs(5);
        let file = File::options().write(true).open(&paths[0]).unwrap();
        file.set_modified(later).unwrap();
        unpacker.request(&paths[0]);
        let fresh = wait(&mut unpacker, 1).remove(0).1.unwrap();
        assert_ne!(fresh.file.path(), again.file.path());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_cancelled_recording_gives_no_answer() {
        let dir = scratch("cancel");
        let mut unpacker = Unpacker::with(Way::Here, Some(dir.join("копии")));
        let path = dir.join("долгая.au");
        silence(&path, 48_000_000);
        let path = path.to_string_lossy().into_owned();
        unpacker.request(&path);
        unpacker.cancel(&path);
        assert_eq!((unpacker.share(&path), unpacker.progress()), (None, None));
        // просят снова: отвечает новая распаковка, а не прежняя
        let short = dir.join("долгая.au");
        silence(&short, 480);
        unpacker.request(&path);
        let (_, ready) = wait(&mut unpacker, 1).remove(0);
        assert_eq!(ready.unwrap().file.info().frames, 480);
        assert!(unpacker.poll().is_empty());
        unpacker.clear();
        let left = files::names(&dir.join("копии"));
        assert!(left.iter().all(|name| name.ends_with(".wav")), "{left:?}");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn old_copies_go_away() {
        let dir = scratch("clean");
        let days = |n: u64| Duration::from_secs(n * 24 * 3600);
        let put = |name: &str, age: Duration, size: u64| {
            let file = File::create(dir.join(name)).unwrap();
            file.set_len(size).unwrap();
            file.set_modified(SystemTime::now() - age).unwrap();
        };
        put("свежая.wav", days(0), 100);
        put("вчерашняя.wav", days(2), 100);
        put("забытая.wav", days(15), 100);
        put("идёт.part", days(0), 100);
        put("оборвалась.part", days(1), 100);
        put("чужое.txt", days(400), 100);
        clean(&dir, 1000);
        assert_eq!(
            files::names(&dir),
            ["вчерашняя.wav", "идёт.part", "свежая.wav", "чужое.txt"]
        );

        // места мало: уходят те, которых не касались дольше, но не сегодняшние
        put("давняя.wav", days(9), 100);
        put("сегодняшняя.wav", days(0), 900);
        clean(&dir, 1050);
        assert_eq!(
            files::names(&dir),
            ["идёт.part", "свежая.wav", "сегодняшняя.wav", "чужое.txt"]
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_lines_of_the_program_are_understood() {
        assert!(matches!(
            read(r#"{"t":"size","bytes":1764044}"#),
            Some(Said::Progress(Progress::Size(1_764_044)))
        ));
        assert!(matches!(
            read(r#"{"t":"read","share":0.25}"#),
            Some(Said::Progress(Progress::Read(share))) if share == 0.25
        ));
        let done = Told {
            channels: 6,
            damaged: 480,
        };
        assert!(matches!(
            read(r#"{"t":"done","channels":6,"damaged":480}"#),
            Some(Said::End(Ok(told))) if told == done
        ));
        assert!(matches!(
            read(r#"{"t":"error","message":"в файле нет звука"}"#),
            Some(Said::End(Err(why))) if why == "в файле нет звука"
        ));
        for line in ["", "[mp3 @ 0x1] Header missing", "{}", r#"{"t":"new"}"#] {
            assert!(read(line).is_none(), "{line}");
        }
    }
}
