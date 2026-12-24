//! Волны и спектрограммы записей для ленты. Строятся в фоне: окно работает сразу, а волна или
//! спектрограмма появляется по готовности.

use mixpilot_editor_audio::{Peaks, Spectrogram, WavFile};
use std::collections::HashMap;
use std::io;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;
use std::thread::JoinHandle;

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
            },
        );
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
        };
        self.entries.insert(path.to_string(), entry);
    }

    fn poll(&mut self) -> bool {
        let mut changed = false;
        while let Ok((path, result)) = self.receiver.try_recv() {
            // запись могли закрыть, пока картинка строилась
            if let Some(entry) = self.entries.get_mut(&path) {
                entry.state = match result {
                    Ok(ready) => Build::Ready(Arc::new(ready)),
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
