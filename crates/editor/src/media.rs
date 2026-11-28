//! Волны записей для ленты. Строятся в фоне: окно работает сразу, волна появляется по готовности.

use mixpilot_editor_audio::{Peaks, WavFile};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;
use std::thread::JoinHandle;

/// Что известно о волне записи.
#[derive(Clone)]
pub enum Wave {
    /// Строится; готовая доля в тысячных.
    Building(Arc<AtomicU32>),
    Ready(Arc<Peaks>),
    /// Запись не прочиталась.
    Failed(String),
}

struct Entry {
    wave: Wave,
    cancel: Arc<AtomicBool>,
    /// Поток, который строит волну. Пока он жив, запись открыта.
    worker: Option<JoinHandle<()>>,
}

type Done = (String, Result<Peaks, String>);

pub struct Media {
    waves: HashMap<String, Entry>,
    sender: Sender<Done>,
    receiver: Receiver<Done>,
    /// Разбудить экран, когда волна готова.
    wake: Arc<dyn Fn() + Send + Sync>,
}

impl Default for Media {
    fn default() -> Self {
        Media::new(Arc::new(|| {}))
    }
}

impl Media {
    pub fn new(wake: Arc<dyn Fn() + Send + Sync>) -> Media {
        let (sender, receiver) = channel();
        Media {
            waves: HashMap::new(),
            sender,
            receiver,
            wake,
        }
    }

    /// Чем будить экран по готовности волны.
    pub fn set_wake(&mut self, wake: Arc<dyn Fn() + Send + Sync>) {
        self.wake = wake;
    }

    /// Начать строить волну записи, если её ещё нет.
    pub fn request(&mut self, path: &str, file: &Arc<WavFile>) {
        if self.waves.contains_key(path) {
            return;
        }
        let progress = Arc::new(AtomicU32::new(0));
        let cancel = Arc::new(AtomicBool::new(false));
        self.waves.insert(
            path.to_string(),
            Entry {
                wave: Wave::Building(progress.clone()),
                cancel: cancel.clone(),
                worker: None,
            },
        );
        let (file, sender, wake, key) = (
            file.clone(),
            self.sender.clone(),
            self.wake.clone(),
            path.to_string(),
        );
        let spawned = std::thread::Builder::new()
            .name("mixpilot-editor-peaks".into())
            .spawn(move || {
                let result = match Peaks::build(&file, &progress, &cancel) {
                    Ok(Some(peaks)) => Ok(peaks),
                    // волну отменили: запись закрыта, отвечать некому
                    Ok(None) => return,
                    Err(e) => Err(e.to_string()),
                };
                let _ = sender.send((key, result));
                wake();
            });
        if let Some(entry) = self.waves.get_mut(path) {
            match spawned {
                Ok(worker) => entry.worker = Some(worker),
                Err(e) => entry.wave = Wave::Failed(format!("не запустился поток: {e}")),
            }
        }
    }

    /// Забрать готовые волны. Возвращает `true`, если что-то изменилось.
    pub fn poll(&mut self) -> bool {
        let mut changed = false;
        while let Ok((path, result)) = self.receiver.try_recv() {
            // запись могли закрыть, пока волна строилась
            if let Some(entry) = self.waves.get_mut(&path) {
                entry.wave = match result {
                    Ok(peaks) => Wave::Ready(Arc::new(peaks)),
                    Err(why) => Wave::Failed(why),
                };
                changed = true;
            }
        }
        changed
    }

    pub fn wave(&self, path: &str) -> Option<&Wave> {
        self.waves.get(path).map(|entry| &entry.wave)
    }

    /// Какая-то волна ещё строится.
    pub fn building(&self) -> bool {
        self.waves
            .values()
            .any(|entry| matches!(entry.wave, Wave::Building(_)))
    }

    /// Забыть все волны: открывается другой проект, и его записи читаются с диска заново.
    ///
    /// Потоки, которые ещё строят волны, останавливаются, и мы их дожидаемся: пока поток жив, он
    /// держит запись открытой, а открытый файл в Windows нельзя ни заменить, ни убрать вместе с
    /// папкой. Ждать недолго: поток проверяет отмену после каждого прочитанного куска.
    pub fn clear(&mut self) {
        for entry in self.waves.values() {
            entry.cancel.store(true, Relaxed);
        }
        for (_, entry) in self.waves.drain() {
            if let Some(worker) = entry.worker {
                let _ = worker.join();
            }
        }
    }
}

impl Drop for Media {
    fn drop(&mut self) {
        self.clear();
    }
}
