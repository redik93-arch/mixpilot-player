//! Волны и спектрограммы записей для ленты. Строятся в фоне: окно работает сразу, а волна или
//! спектрограмма появляется по готовности.

use mixpilot_editor_audio::{Peaks, Spectrogram, WavFile};
use std::collections::HashMap;
use std::io;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// Записи, которые подготовили в фоне: сколько их, сколько в них секунд и сколько это заняло.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Prepared {
    pub files: usize,
    pub seconds: f64,
    pub took: Duration,
}

/// Фоновая работа над записями, от первой до последней.
#[derive(Default)]
pub struct Batch {
    since: Option<Instant>,
    files: usize,
    seconds: f64,
}

impl Batch {
    /// Работа есть: началась или продолжается.
    pub fn begin(&mut self) {
        self.since.get_or_insert_with(Instant::now);
    }

    /// Готова ещё одна запись такой длины.
    pub fn done(&mut self, seconds: f64) {
        self.files += 1;
        self.seconds += seconds;
    }

    /// Работы больше нет. `None` — её и не было, или ни одна запись не удалась.
    pub fn end(&mut self) -> Option<Prepared> {
        let Batch {
            since,
            files,
            seconds,
        } = std::mem::take(self);
        let took = since?.elapsed();
        (files > 0).then_some(Prepared { files, seconds, took })
    }
}

/// Сколько секунд в записи.
pub fn seconds_in(file: &WavFile) -> f64 {
    let info = file.info();
    info.frames as f64 / f64::from(info.sample_rate.max(1))
}

/// Что известно о картинке записи: о её волне или спектрограмме.
pub enum Build<T> {
    /// Строится; готовая доля в тысячных.
    Building(Arc<AtomicU32>),
    Ready(Arc<T>),
    /// Запись не прочиталась.
    Failed(String),
}

impl<T> Clone for Build<T> {
    fn clone(&self) -> Self {
        match self {
            Build::Building(progress) => Build::Building(progress.clone()),
            Build::Ready(ready) => Build::Ready(ready.clone()),
            Build::Failed(why) => Build::Failed(why.clone()),
        }
    }
}

/// Волна записи.
pub type Wave = Build<Peaks>;
/// Спектрограмма записи.
pub type Spectrum = Build<Spectrogram>;

/// Как строится картинка записи: по файлу, с долей готового и отменой.
type Maker<T> = fn(&WavFile, &AtomicU32, &AtomicBool) -> io::Result<Option<T>>;

struct Entry<T> {
    state: Build<T>,
    cancel: Arc<AtomicBool>,
    /// Поток, который строит картинку. Пока он жив, запись открыта.
    worker: Option<JoinHandle<()>>,
    /// Длина записи.
    seconds: f64,
}

type Done<T> = (String, Result<T, String>);

/// Картинки одного вида для всех записей.
struct Builds<T> {
    entries: HashMap<String, Entry<T>>,
    sender: Sender<Done<T>>,
    receiver: Receiver<Done<T>>,
    /// Имя потоков: его видно в отладчике и в отчёте о падении.
    thread: &'static str,
    make: Maker<T>,
    batch: Batch,
}

impl<T: Send + Sync + 'static> Builds<T> {
    fn new(thread: &'static str, make: Maker<T>) -> Builds<T> {
        let (sender, receiver) = channel();
        Builds {
            entries: HashMap::new(),
            sender,
            receiver,
            thread,
            make,
            batch: Batch::default(),
        }
    }

    fn request(&mut self, path: &str, file: &Arc<WavFile>, wake: &Arc<dyn Fn() + Send + Sync>) {
        if self.entries.contains_key(path) {
            return;
        }
        let progress = Arc::new(AtomicU32::new(0));
        let cancel = Arc::new(AtomicBool::new(false));
        self.entries.insert(
            path.to_string(),
            Entry {
                state: Build::Building(progress.clone()),
                cancel: cancel.clone(),
                worker: None,
                seconds: seconds_in(file),
            },
        );
        self.batch.begin();
        let (file, sender, wake, key, make) = (
            file.clone(),
            self.sender.clone(),
            wake.clone(),
            path.to_string(),
            self.make,
        );
        let spawned = std::thread::Builder::new()
            .name(self.thread.into())
            .spawn(move || {
                let result = match make(&file, &progress, &cancel) {
                    Ok(Some(ready)) => Ok(ready),
                    // отменили: запись закрыта, отвечать некому
                    Ok(None) => return,
                    Err(e) => Err(e.to_string()),
                };
                let _ = sender.send((key, result));
                wake();
            });
        if let Some(entry) = self.entries.get_mut(path) {
            match spawned {
                Ok(worker) => entry.worker = Some(worker),
                Err(e) => entry.state = Build::Failed(format!("не запустился поток: {e}")),
            }
        }
    }

    fn insert(&mut self, path: &str, ready: T) {
        let entry = Entry {
            state: Build::Ready(Arc::new(ready)),
            cancel: Arc::default(),
            worker: None,
            seconds: 0.0,
        };
        self.entries.insert(path.to_string(), entry);
    }

    fn poll(&mut self) -> bool {
        let mut changed = false;
        while let Ok((path, result)) = self.receiver.try_recv() {
            // запись могли закрыть, пока картинка строилась
            if let Some(entry) = self.entries.get_mut(&path) {
                entry.state = match result {
                    Ok(ready) => {
                        self.batch.done(entry.seconds);
                        Build::Ready(Arc::new(ready))
                    }
                    Err(why) => Build::Failed(why),
                };
                changed = true;
            }
        }
        changed
    }

    fn get(&self, path: &str) -> Option<&Build<T>> {
        self.entries.get(path).map(|entry| &entry.state)
    }

    fn building(&self) -> bool {
        self.entries
            .values()
            .any(|entry| matches!(entry.state, Build::Building(_)))
    }

    fn clear(&mut self) {
        for entry in self.entries.values() {
            entry.cancel.store(true, Relaxed);
        }
        for (_, entry) in self.entries.drain() {
            if let Some(worker) = entry.worker {
                let _ = worker.join();
            }
        }
        self.batch = Batch::default();
    }
}

pub struct Media {
    waves: Builds<Peaks>,
    spectra: Builds<Spectrogram>,
    /// Разбудить экран, когда картинка готова.
    wake: Arc<dyn Fn() + Send + Sync>,
}

impl Default for Media {
    fn default() -> Self {
        Media::new(Arc::new(|| {}))
    }
}

impl Media {
    pub fn new(wake: Arc<dyn Fn() + Send + Sync>) -> Media {
        Media {
            waves: Builds::new("mixpilot-editor-peaks", Peaks::build),
            spectra: Builds::new("mixpilot-editor-spectrum", Spectrogram::build),
            wake,
        }
    }

    /// Чем будить экран по готовности картинки.
    pub fn set_wake(&mut self, wake: Arc<dyn Fn() + Send + Sync>) {
        self.wake = wake;
    }

    /// Начать строить волну записи, если её ещё нет.
    pub fn request(&mut self, path: &str, file: &Arc<WavFile>) {
        self.waves.request(path, file, &self.wake);
    }

    /// Взять готовую волну записи: запись со входа строит её на ходу.
    pub fn insert_wave(&mut self, path: &str, wave: Peaks) {
        self.waves.insert(path, wave);
    }

    /// Начать строить спектрограмму записи, если её ещё нет. Её строят, только когда лента
    /// показывает спектрограммы: это дольше, чем волна.
    pub fn request_spectrum(&mut self, path: &str, file: &Arc<WavFile>) {
        self.spectra.request(path, file, &self.wake);
    }

    /// Забрать готовые волны и спектрограммы. Возвращает `true`, если что-то изменилось.
    pub fn poll(&mut self) -> bool {
        // обе очереди разбираются, даже если в первой что-то было
        let waves = self.waves.poll();
        self.spectra.poll() || waves
    }

    /// Волны, которых ждали, нарисованы все. Говорит об этом один раз.
    pub fn drawn(&mut self) -> Option<Prepared> {
        (!self.waves.building()).then(|| self.waves.batch.end()).flatten()
    }

    pub fn wave(&self, path: &str) -> Option<&Wave> {
        self.waves.get(path)
    }

    pub fn spectrum(&self, path: &str) -> Option<&Spectrum> {
        self.spectra.get(path)
    }

    /// Какая-то волна или спектрограмма ещё строится.
    pub fn building(&self) -> bool {
        self.waves.building() || self.spectra.building()
    }

    /// Забыть все волны и спектрограммы: открывается другой проект, и его записи читаются с
    /// диска заново.
    ///
    /// Потоки, которые ещё строят картинки, останавливаются, и мы их дожидаемся: пока поток жив,
    /// он держит запись открытой, а открытый файл в Windows нельзя ни заменить, ни убрать вместе
    /// с папкой. Ждать недолго: поток проверяет отмену после каждого прочитанного куска.
    pub fn clear(&mut self) {
        self.waves.clear();
        self.spectra.clear();
    }
}

impl Drop for Media {
    fn drop(&mut self) {
        self.clear();
    }
}
