//! Запись со входа в файлы.
//!
//! Звук из очереди обработчика карты (`input`) забирает отдельный поток: он делит каналы входа по
//! файлам, пишет их на диск и строит волну, которую лента рисует прямо во время записи. Файлы —
//! WAV 24 бита на частоте входа: пересчитывать частоту при записи незачем, лента умеет играть
//! любую. Раз в несколько секунд в заголовок дописывается длина: если программа оборвётся, файл
//! останется целым.
//!
//! В файл попадает всё, что пришло со входа с момента [`Input::record`](crate::Input::record), и
//! вместе с ним время первого кадра. Время своего начала называет каждый блок, и у одного блока оно
//! бывает неточным, поэтому момент считается по первой секунде записи. Где запись начинается на
//! ленте, решает тот, кто её просил: он знает, когда стал слышен проект
//! ([`Player::heard`](crate::Player::heard)).
//!
//! Звук, который пропал по дороге, заменяется тишиной той же длины. Иначе всё, что записано после
//! пропуска, уехало бы от музыки.

use crate::clock::{self, frames_nanos, nanos_frames};
use crate::input::{Block, Queue, Shared};
use crate::peaks::Peaks;
use crate::wav::{SampleFormat, WavWriter};
use std::collections::VecDeque;
use std::fmt;
use std::fs::{self, File};
use std::io;
use std::path::PathBuf;
use std::sync::atomic::Ordering::SeqCst;
use std::sync::{Arc, MutexGuard};
use std::time::{Duration, Instant};

/// Как часто поток записи забирает звук из очереди.
const PAUSE: Duration = Duration::from_millis(10);
/// Как часто в заголовок файла дописывается длина.
const SAVE_EVERY: Duration = Duration::from_secs(5);
/// По скольким последним блокам видно, что звук пропал: на Mac система говорит о пропуске не
/// сразу.
const STAMPS: usize = 8;
/// По скольким первым блокам считается момент первого кадра: это около секунды.
const OPENING: usize = 100;
/// Самый длинный пропуск, который заменяется тишиной, секунд: дольше бывает, когда компьютер спал.
const GAP_MAX: u64 = 10;

/// Что писать в один файл.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Take {
    pub path: PathBuf,
    /// Каналы входа, с нуля: один — файл моно, два — стерео.
    pub channels: Vec<u16>,
}

/// Файл для записи не создался.
#[derive(Debug)]
pub struct TakeError {
    pub path: PathBuf,
    pub error: io::Error,
}

impl fmt::Display for TakeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "«{}»: {}", self.path.display(), disk_text(&self.error))
    }
}

impl std::error::Error for TakeError {}

/// Записанный файл: он закрыт, и его можно читать.
pub struct RecordedFile {
    pub path: PathBuf,
    pub channels: u16,
    pub frames: u64,
    /// Волна, построенная на ходу. `None` — запись сорвалась, и волну строят по файлу.
    pub wave: Option<Peaks>,
}

/// Итог записи.
pub struct Recorded {
    pub rate: u32,
    /// Когда записан первый кадр файлов, по общим часам звука.
    pub started: u64,
    /// Файлы в том порядке, в котором их просили. Пусто, если со входа ничего не пришло: пустых
    /// файлов не остаётся.
    pub files: Vec<RecordedFile>,
    /// Сколько кадров пропало по дороге: вместо них в файлах тишина.
    pub lost: u64,
    /// Почему запись на диск оборвалась раньше, чем её остановили.
    pub problem: Option<String>,
}

/// Что записано к этой минуте. Пока значение живо, поток записи ждёт: держать его дольше, чем
/// рисуется кадр, нельзя.
pub struct Recording<'a> {
    live: MutexGuard<'a, Live>,
}

impl Recording<'_> {
    /// Когда записан первый кадр. `None` — со входа ещё ничего не пришло.
    pub fn started(&self) -> Option<u64> {
        (self.live.started > 0).then_some(self.live.started)
    }

    /// Сколько кадров записано.
    pub fn frames(&self) -> u64 {
        self.live.waves.first().map_or(0, Peaks::frames)
    }

    /// Волна файла номер `take`.
    pub fn wave(&self, take: usize) -> Option<&Peaks> {
        self.live.waves.get(take)
    }

    /// Запись на диск сорвалась: дальше не пишется, пора остановить.
    pub fn failed(&self) -> bool {
        self.live.failed
    }
}

/// То, что видно во время записи.
#[derive(Default)]
pub(crate) struct Live {
    started: u64,
    waves: Vec<Peaks>,
    failed: bool,
}

/// Команды потоку записи и его ответ.
#[derive(Default)]
pub(crate) struct Control {
    /// Номер последней записи: по нему звук прошлой не попадёт в новую.
    number: u64,
    /// Запись идёт: от команды до того, как забрали итог.
    active: bool,
    job: Option<Job>,
    stop: Option<Stop>,
    done: Option<Recorded>,
    pub quit: bool,
}

struct Job {
    number: u64,
    files: Vec<(Take, WavWriter)>,
}

/// Когда закончить: пришёл звук, записанный в момент `at` или позже, а если его нет — в `until`.
#[derive(Clone, Copy)]
struct Stop {
    at: u64,
    until: Instant,
}

/// Начать запись: создать файлы и попросить у обработчика карты звук.
pub(crate) fn start(shared: &Shared, rate: u32, takes: Vec<Take>) -> Result<(), TakeError> {
    let mut control = shared.control.lock().expect("замок записи");
    if control.active {
        return Err(TakeError {
            path: takes.into_iter().next().map(|take| take.path).unwrap_or_default(),
            error: io::Error::other("запись уже идёт"),
        });
    }
    let mut files: Vec<(Take, WavWriter)> = Vec::with_capacity(takes.len());
    for take in takes {
        let width = take.channels.len() as u16;
        match WavWriter::create_new(&take.path, rate, width, SampleFormat::Pcm24) {
            Ok(file) => files.push((take, file)),
            Err(error) => {
                for (made, file) in files {
                    // файл только что создан и пуст
                    drop(file);
                    let _ = fs::remove_file(&made.path);
                }
                return Err(TakeError {
                    path: take.path,
                    error,
                });
            }
        }
    }
    *shared.live.lock().expect("замок волны") = Live {
        waves: files
            .iter()
            .map(|(take, _)| Peaks::empty(take.channels.len()))
            .collect(),
        ..Live::default()
    };
    control.number += 1;
    control.active = true;
    control.stop = None;
    control.done = None;
    control.job = Some(Job {
        number: control.number,
        files,
    });
    // с этого момента обработчик карты складывает звук в очередь
    shared.wanted.store(control.number, SeqCst);
    drop(control);
    shared.wake.notify_all();
    Ok(())
}

/// Что записано к этой минуте.
pub(crate) fn watch(shared: &Shared) -> Option<Recording<'_>> {
    if !shared.control.lock().ok()?.active {
        return None;
    }
    Some(Recording {
        live: shared.live.lock().ok()?,
    })
}

/// Остановить запись и забрать итог. `alive` — работает ли поток записи: без него ждать некого.
pub(crate) fn finish(shared: &Shared, last_block: Duration, alive: impl Fn() -> bool) -> Option<Recorded> {
    let mut control = shared.control.lock().ok()?;
    if !control.active {
        return None;
    }
    control.stop = Some(Stop {
        at: clock::now(),
        until: Instant::now() + last_block,
    });
    shared.wake.notify_all();
    loop {
        if let Some(recorded) = control.done.take() {
            control.active = false;
            return Some(recorded);
        }
        if !alive() {
            control.active = false;
            return None;
        }
        control = shared.wake.wait_timeout(control, Duration::from_secs(1)).ok()?.0;
    }
}

/// Поток записи: ждёт команды, пишет файлы, отдаёт итог.
pub(crate) fn run(shared: Arc<Shared>, mut queue: Queue, rate: u32, channels: usize) {
    loop {
        let job = {
            let mut control = shared.control.lock().expect("замок записи");
            loop {
                if let Some(job) = control.job.take() {
                    break job;
                }
                if control.quit {
                    return;
                }
                control = shared.wake.wait(control).expect("замок записи");
            }
        };
        let mut session = Session::new(job, rate, channels);
        loop {
            session.drain(&shared, &mut queue);
            session.save_sizes();
            if session.problem.is_some() {
                break;
            }
            let control = shared.control.lock().expect("замок записи");
            let over = control
                .stop
                .is_some_and(|stop| session.end() >= stop.at || Instant::now() >= stop.until);
            // со входа, который отключили, ничего больше не придёт
            if control.quit || over || (control.stop.is_some() && shared.problem().is_some()) {
                break;
            }
            let _ = shared.wake.wait_timeout(control, PAUSE).expect("замок записи");
        }
        shared.wanted.store(0, SeqCst);
        // то, что обработчик успел положить до этой строки
        session.drain(&shared, &mut queue);
        let (recorded, files) = session.close(&shared);
        shared.control.lock().expect("замок записи").done = Some(recorded);
        shared.wake.notify_all();
        flush(files);
    }
}

/// Дождаться, пока диск запишет всё, в стороне от остальных дел: файлы уже можно читать, а новую
/// запись — начинать.
fn flush(files: Vec<File>) {
    if files.is_empty() {
        return;
    }
    let _ = std::thread::Builder::new()
        .name("mixpilot-editor-record-flush".into())
        .spawn(move || {
            for file in files {
                let _ = file.sync_all();
            }
        });
}

/// Одна запись.
struct Session {
    number: u64,
    rate: u32,
    /// Каналов у входа.
    channels: usize,
    files: Vec<(Take, WavWriter)>,
    /// Когда записан первый кадр, судя по каждому из первых блоков. Пусто — звука ещё не было.
    openings: Vec<u64>,
    frames: u64,
    lost: u64,
    /// Последние блоки: когда записан первый кадр и сколько кадров было до него.
    stamps: VecDeque<(u64, u64)>,
    /// Когда записан последний кадр.
    end: u64,
    scratch: Vec<f32>,
    saved: Instant,
    problem: Option<io::Error>,
}

impl Session {
    fn new(job: Job, rate: u32, channels: usize) -> Session {
        Session {
            number: job.number,
            rate,
            channels,
            files: job.files,
            openings: Vec::with_capacity(OPENING),
            frames: 0,
            lost: 0,
            stamps: VecDeque::with_capacity(STAMPS + 1),
            end: 0,
            scratch: Vec::new(),
            saved: Instant::now(),
            problem: None,
        }
    }

    fn end(&self) -> u64 {
        self.end
    }

    /// Записать всё, что лежит в очереди.
    fn drain(&mut self, shared: &Shared, queue: &mut Queue) {
        while let Ok(block) = queue.blocks.pop() {
            let Ok(chunk) = queue.samples.read_chunk(block.frames * self.channels) else {
                return;
            };
            // блок прошлой записи мог прийти, когда её уже закрыли
            if block.number == self.number && self.problem.is_none() {
                let (head, tail) = chunk.as_slices();
                if let Err(error) = self.block(shared, &block, [head, tail]) {
                    self.problem = Some(error);
                    if let Ok(mut live) = shared.live.lock() {
                        live.failed = true;
                    }
                }
            }
            chunk.commit_all();
        }
    }

    fn block(&mut self, shared: &Shared, block: &Block, samples: [&[f32]; 2]) -> io::Result<()> {
        if self.openings.is_empty() {
            if let Ok(mut live) = shared.live.lock() {
                live.started = block.captured.max(1);
            }
        } else {
            let gap = block.lost.max(if block.broken { self.jump(block) } else { 0 });
            if gap > 0 {
                self.silence(shared, gap)?;
                self.lost += gap;
                self.stamps.clear();
            }
        }
        self.stamps.push_back((block.captured, self.frames));
        if self.stamps.len() > STAMPS {
            self.stamps.pop_front();
        }
        if self.openings.len() < OPENING {
            let before = frames_nanos(self.frames, self.rate);
            self.openings.push(block.captured.saturating_sub(before).max(1));
        }
        self.write(shared, samples)?;
        self.end = block.captured + frames_nanos(block.frames as u64, self.rate);
        Ok(())
    }

    /// Сколько кадров пропало перед блоком, судя по его времени: карта сказала только, что пропуск
    /// был.
    fn jump(&self, block: &Block) -> u64 {
        let Some(&(captured, before)) = self.stamps.front() else {
            return 0;
        };
        let rate = u64::from(self.rate);
        let passed = nanos_frames(block.captured.saturating_sub(captured), self.rate);
        let missing = passed.saturating_sub(self.frames - before);
        // меньше трёх миллисекунд — разброс времени блоков
        if missing > rate * 3 / 1000 {
            missing.min(rate * GAP_MAX)
        } else {
            0
        }
    }

    fn silence(&mut self, shared: &Shared, frames: u64) -> io::Result<()> {
        let empty = vec![0.0f32; 1024 * self.channels];
        let mut left = frames as usize;
        while left > 0 {
            let part = left.min(1024);
            self.write(shared, [&empty[..part * self.channels], &[]])?;
            left -= part;
        }
        Ok(())
    }

    /// Дописать кадры входа в каждый файл и в его волну.
    fn write(&mut self, shared: &Shared, samples: [&[f32]; 2]) -> io::Result<()> {
        for (number, (take, file)) in self.files.iter_mut().enumerate() {
            self.scratch.clear();
            // длина очереди кратна кадру, поэтому кадр не делится между её концом и началом
            for frame in samples.iter().flat_map(|part| part.chunks_exact(self.channels)) {
                self.scratch.extend(take.channels.iter().map(|&channel| {
                    let sample = frame.get(usize::from(channel)).copied().unwrap_or(0.0);
                    if sample.is_finite() {
                        sample
                    } else {
                        0.0
                    }
                }));
            }
            file.write(&self.scratch)?;
            if let Ok(mut live) = shared.live.lock() {
                if let Some(wave) = live.waves.get_mut(number) {
                    wave.push(&self.scratch);
                }
            }
        }
        self.frames += samples
            .iter()
            .map(|part| (part.len() / self.channels) as u64)
            .sum::<u64>();
        Ok(())
    }

    /// Раз в несколько секунд дописать в заголовки файлов их длину.
    fn save_sizes(&mut self) {
        if self.saved.elapsed() < SAVE_EVERY {
            return;
        }
        self.saved = Instant::now();
        for (_, file) in &mut self.files {
            if let Err(error) = file.checkpoint() {
                self.problem.get_or_insert(error);
            }
        }
    }

    /// Закрыть файлы. Второе значение — они же, чтобы дождаться диска.
    fn close(mut self, shared: &Shared) -> (Recorded, Vec<File>) {
        let waves = shared
            .live
            .lock()
            .map(|mut live| std::mem::take(&mut live.waves))
            .unwrap_or_default();
        let mut waves = waves.into_iter();
        let mut done = Vec::new();
        let mut open = Vec::new();
        for (take, mut writer) in self.files {
            let wave = waves.next();
            let closed = match writer.checkpoint() {
                Ok(()) => writer.close().map(|(frames, file)| (frames, Some(file))),
                Err(error) => {
                    self.problem.get_or_insert(error);
                    writer.salvage().map(|frames| (frames, None))
                }
            };
            match closed {
                Ok((0, file)) => {
                    drop(file);
                    let _ = fs::remove_file(&take.path);
                }
                Ok((frames, file)) => {
                    done.push(RecordedFile {
                        path: take.path,
                        channels: take.channels.len() as u16,
                        frames,
                        wave: wave.filter(|wave| wave.frames() == frames),
                    });
                    open.extend(file);
                }
                Err(error) => {
                    self.problem.get_or_insert(error);
                }
            }
        }
        let recorded = Recorded {
            rate: self.rate,
            started: middle(self.openings),
            files: done,
            lost: self.lost,
            problem: self.problem.as_ref().map(disk_text),
        };
        (recorded, open)
    }
}

/// Среднее по порядку: от нескольких неверных значений оно не зависит. Ноль, если их нет.
fn middle(mut values: Vec<u64>) -> u64 {
    values.sort_unstable();
    values
        .get(values.len().saturating_sub(1) / 2)
        .copied()
        .unwrap_or(0)
}

/// Отказ диска словами.
fn disk_text(error: &io::Error) -> String {
    match error.kind() {
        io::ErrorKind::StorageFull => "на диске кончилось место".into(),
        io::ErrorKind::PermissionDenied => "в эту папку нельзя писать".into(),
        _ => error.to_string(),
    }
}
