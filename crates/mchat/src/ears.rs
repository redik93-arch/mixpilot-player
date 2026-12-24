//! Слух Studio: модели, которые слушают запись на этом компьютере.
//!
//! Модели готовые и свободные, выложены вместе с программой sherpa-onnx на GitHub. Их три: слова
//! (GigaAM v4, Сбер), вид звука (CED-mini, Xiaomi) и голоса (CAM++, Alibaba). Studio скачивает их один
//! раз и сверяет суммы, дальше слушает без интернета. Слушает запись отдельная программа
//! `mixpilot-listen`: ей называют папку [`EarsSync::dir`].

use crate::fetch::{fetch, on_disk, Remote, Speed, Trouble};
use crate::journal::Journal;
use crate::log::Log;
use crate::media::Timing;
use crate::{files, lock, system, text, Wake};
use serde_json::json;
use std::collections::HashMap;
use std::fs::File;
use std::io::{self, BufReader};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::watch;

/// Папка слуха в папке данных. Другие модели — другое имя: старые файлы с новыми не смешаются.
const FOLDER: &str = "ears-1";
/// Кроме самих файлов, на диске нужно место, чтобы их распаковать.
const SPARE: u64 = 400 * 1024 * 1024;

/// Одна закачка: файл или архив и то, что из него нужно.
#[derive(Debug, Clone)]
pub struct Part {
    pub url: String,
    pub size: u64,
    pub sha256: String,
    /// Имя файла в архиве `.tar.bz2` и имя, под которым он ляжет в папку слуха. Не архив — одна пара,
    /// первое имя в ней не важно.
    pub take: Vec<(String, String)>,
}

impl Part {
    fn new(url: &str, size: u64, sha256: &str, take: &[(&str, &str)]) -> Part {
        let pair = |(from, to): &(&str, &str)| (from.to_string(), to.to_string());
        Part {
            url: format!("https://github.com/k2-fsa/sherpa-onnx/releases/download/{url}"),
            size,
            sha256: sha256.into(),
            take: take.iter().map(pair).collect(),
        }
    }

    fn packed(&self) -> bool {
        self.url.ends_with(".tar.bz2")
    }

    fn is_here(&self, dir: &Path) -> bool {
        let whole = |name: &str| std::fs::metadata(dir.join(name)).is_ok_and(|meta| meta.len() > 0);
        self.take.iter().all(|(_, name)| whole(name))
    }
}

/// Что скачивается. Имена файлов ждёт `mixpilot-listen`, поэтому они здесь те же, что у него.
pub fn parts() -> Vec<Part> {
    vec![
        // слова: GigaAM v4 с пунктуацией, Сбер, MIT
        Part::new(
            "asr-models/sherpa-onnx-nemo-transducer-punct-giga-am-v4-ru-en-2026-11-28.tar.bz2",
            166_999_918,
            "e4221f872c942dd8b552df3c855eb7a7a01ab11893a0aceae7578bef2b5b2b23",
            &[
                ("encoder.int8.onnx", "words-encoder.onnx"),
                ("decoder.onnx", "words-decoder.onnx"),
                ("joiner.onnx", "words-joiner.onnx"),
                ("tokens.txt", "words-tokens.txt"),
                ("LICENSE", "words-license.txt"),
            ],
        ),
        // вид звука: CED-mini, Xiaomi, Apache-2.0
        Part::new(
            "audio-tagging-models/sherpa-onnx-ced-mini-audio-tagging-2024-04-19.tar.bz2",
            47_658_399,
            "bec8bfa0af2c20ec3a9e7c6dd6c92d0fb6e96d6b25370ebe7a48e7283a60a02c",
            &[
                ("model.int8.onnx", "sounds.onnx"),
                ("class_labels_indices.csv", "sounds-names.csv"),
            ],
        ),
        // голоса: CAM++ из 3D-Speaker, Alibaba
        Part::new(
            "speaker-recongition-models/3dspeaker_speech_campplus_sv_zh_en_16k-common_advanced.onnx",
            28_281_165,
            "53cab20ba8f2eb2f6e2d89ecc18e88ef3222169b61b4419cbc13666744a4574b",
            &[("", "voices.onnx")],
        ),
    ]
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Phase {
    #[default]
    Idle,
    Downloading,
    Unpacking,
    /// Попросили остановиться: файл закрывается.
    Stopping,
}

/// Что показывает экран.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Ears {
    /// Все файлы на месте: можно слушать.
    pub ready: bool,
    pub phase: Phase,
    /// Скачано и нужно скачать, байтов.
    pub done: u64,
    pub need: u64,
    /// Байтов в секунду.
    pub speed: u64,
    /// Связь прервалась: сколько ждём, словами. Пусто — качается.
    pub retry: String,
    /// Почему не скачалось.
    pub error: String,
}

impl Ears {
    /// Доля скачанного, от 0 до 1.
    pub fn progress(&self) -> f32 {
        (self.done as f64 / self.need.max(1) as f64).clamp(0.0, 1.0) as f32
    }
}

#[derive(Default)]
struct State {
    view: Ears,
    /// Сколько байтов есть от каждой закачки: по её месту в списке.
    got: HashMap<usize, u64>,
    speed: Speed,
    told_at: Option<Instant>,
}

pub struct EarsSync {
    client: reqwest::Client,
    dir: PathBuf,
    parts: Vec<Part>,
    log: Arc<Log>,
    journal: Arc<Journal>,
    timing: Timing,
    wake: Wake,
    state: Mutex<State>,
    /// Растёт, когда просят остановиться.
    stop: watch::Sender<u64>,
}

impl EarsSync {
    pub fn new(
        client: reqwest::Client,
        data: &Path,
        parts: Vec<Part>,
        log: Arc<Log>,
        journal: Arc<Journal>,
        timing: Timing,
        wake: Wake,
    ) -> Arc<EarsSync> {
        let sync = EarsSync {
            client,
            dir: data.join(FOLDER),
            parts,
            log,
            journal,
            timing,
            wake,
            state: Mutex::default(),
            stop: watch::Sender::new(0),
        };
        sync.look();
        Arc::new(sync)
    }

    /// Папка с файлами слуха.
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub fn view(&self) -> Ears {
        lock(&self.state).view.clone()
    }

    /// Что уже есть на диске и сколько ещё качать.
    fn look(&self) {
        let mut state = lock(&self.state);
        state.got.clear();
        for (n, part) in self.parts.iter().enumerate() {
            let have = if part.is_here(&self.dir) {
                part.size
            } else {
                std::fs::metadata(self.partial(n)).map_or(0, |meta| meta.len().min(part.size))
            };
            state.got.insert(n, have);
        }
        state.view.ready = self.parts.iter().all(|part| part.is_here(&self.dir));
        state.view.need = self.parts.iter().map(|part| part.size).sum();
        state.view.done = state.got.values().sum();
    }

    fn partial(&self, n: usize) -> PathBuf {
        self.dir.join(format!("{n}.part"))
    }

    fn set(&self, change: impl FnOnce(&mut Ears)) {
        change(&mut lock(&self.state).view);
        (self.wake)();
    }

    /// Начать. Уже качается или всё есть — ничего не делает. Звать внутри tokio.
    pub fn start(self: &Arc<Self>) {
        self.look();
        {
            let mut state = lock(&self.state);
            if state.view.phase != Phase::Idle || state.view.ready {
                return;
            }
            state.speed.clear();
            state.told_at = None;
            state.view.phase = Phase::Downloading;
            state.view.speed = 0;
            state.view.retry.clear();
            state.view.error.clear();
        }
        (self.wake)();
        let view = self.view();
        let left = text::size(view.need - view.done);
        self.log.say(&format!("слух: качаю {left}"));
        self.journal
            .event("ears.download_start", json!({ "bytes": view.need - view.done }));
        tokio::spawn(self.clone().work());
    }

    /// Остановиться. Недокачанное останется и продолжится в следующий раз.
    pub fn stop(&self) {
        {
            let mut state = lock(&self.state);
            if state.view.phase != Phase::Downloading {
                return;
            }
            state.view.phase = Phase::Stopping;
        }
        self.stop.send_modify(|count| *count += 1);
        (self.wake)();
    }

    async fn work(self: Arc<Self>) {
        let started = Instant::now();
        let result = self.all().await;
        self.look();
        let why = match result {
            Ok(()) => {
                let seconds = started.elapsed().as_secs();
                self.log.say(&format!("слух: на месте, {seconds} с"));
                self.journal
                    .event("ears.download_done", json!({ "seconds": seconds }));
                String::new()
            }
            Err(Trouble::Stopped) => {
                self.log.say("слух: скачивание остановлено");
                self.journal.event("ears.download_stopped", json!({}));
                String::new()
            }
            Err(Trouble::Net(why) | Trouble::Fatal(why)) => {
                self.log.say(&format!("слух: не скачался — {why}"));
                self.journal.event("ears.error", json!({ "message": why }));
                format!("Слух не скачался: {why}")
            }
        };
        self.set(|view| {
            view.phase = Phase::Idle;
            view.speed = 0;
            view.retry.clear();
            view.error = why;
        });
    }

    async fn all(&self) -> Result<(), Trouble> {
        let mut stopped = self.stop.subscribe();
        std::fs::create_dir_all(&self.dir).map_err(on_disk)?;
        let view = self.view();
        let need = (view.need - view.done) + SPARE;
        if let Some(free) = system::free_space(&self.dir).filter(|free| *free < need) {
            return Err(Trouble::Fatal(format!(
                "на диске мало места: нужно {}, свободно {}",
                text::size(need),
                text::size(free)
            )));
        }
        for (n, part) in self.parts.iter().enumerate() {
            if part.is_here(&self.dir) {
                continue;
            }
            self.keep_trying(n, part, &mut stopped).await?;
            self.set(|view| {
                if view.phase == Phase::Downloading {
                    view.phase = Phase::Unpacking;
                }
            });
            let (dir, partial, packed) = (self.dir.clone(), self.partial(n), part.packed());
            let take = part.take.clone();
            let put = tokio::task::spawn_blocking(move || put(&dir, &partial, packed, &take)).await;
            put.unwrap_or_else(|_| Err(io::Error::other("распаковка оборвалась")))
                .map_err(on_disk)?;
            let stopping = lock(&self.state).view.phase == Phase::Stopping;
            if stopping {
                return Err(Trouble::Stopped);
            }
            self.set(|view| view.phase = Phase::Downloading);
        }
        Ok(())
    }

    /// Одна закачка: связь рвётся — ждать и продолжать с того же места.
    async fn keep_trying(
        &self,
        n: usize,
        part: &Part,
        stopped: &mut watch::Receiver<u64>,
    ) -> Result<(), Trouble> {
        let address = reqwest::Url::parse(&part.url).map_err(|_| Trouble::Fatal("неверный адрес".into()))?;
        let mut attempt = 1;
        loop {
            let remote = Remote {
                address: address.clone(),
                size: part.size,
                sha256: &part.sha256,
            };
            let mut got = |bytes: u64| {
                if self.count(n, bytes) {
                    (self.wake)();
                }
            };
            let partial = self.partial(n);
            let stall = self.timing.stall;
            let why = match fetch(&self.client, &remote, &partial, stall, stopped, &mut got).await {
                Ok(()) => return Ok(()),
                Err(Trouble::Net(why)) if attempt < self.timing.tries => why,
                Err(trouble) => return Err(trouble),
            };
            let wait = (self.timing.pause * attempt).min(self.timing.pause_max);
            let words = text::wait(wait.as_millis() as i64);
            self.log
                .say(&format!("слух: {why}; повтор {attempt} через {words}"));
            self.set(|view| {
                view.retry = format!("Связь прервалась ({why}). Продолжу через {words}");
            });
            tokio::select! {
                _ = tokio::time::sleep(wait) => {}
                _ = stopped.changed() => return Err(Trouble::Stopped),
            }
            attempt += 1;
        }
    }

    /// От закачки `n` есть столько байтов. `true` — пора показать: чаще двух раз в секунду незачем.
    fn count(&self, n: usize, bytes: u64) -> bool {
        let at = Instant::now();
        let mut state = lock(&self.state);
        state.got.insert(n, bytes);
        state.view.retry.clear();
        let recent = |told: Instant| at.duration_since(told) < Duration::from_millis(500);
        if state.told_at.is_some_and(recent) {
            return false;
        }
        state.told_at = Some(at);
        let done = state.got.values().sum();
        state.view.done = done;
        state.view.speed = state.speed.count(at, done);
        true
    }
}

/// Положить скачанное на место: файл — под его именем, из архива — только нужное.
fn put(dir: &Path, partial: &Path, packed: bool, take: &[(String, String)]) -> io::Result<()> {
    if packed {
        let packed = BufReader::with_capacity(1 << 20, File::open(partial)?);
        let mut archive = tar::Archive::new(bzip2::read::BzDecoder::new(packed));
        let mut left: Vec<&(String, String)> = take.iter().collect();
        for entry in archive.entries()? {
            let mut entry = entry?;
            let path = entry.path()?.into_owned();
            let named = |(inside, _): &&(String, String)| {
                path.file_name().is_some_and(|name| name == inside.as_str())
            };
            let Some(at) = left.iter().position(named) else {
                continue;
            };
            let (_, name) = left.swap_remove(at);
            let fresh = dir.join(format!("{name}.new"));
            io::copy(&mut entry, &mut File::create(&fresh)?)?;
            files::rename(&fresh, &dir.join(name))?;
            if left.is_empty() {
                break;
            }
        }
        if let Some((inside, _)) = left.first() {
            return Err(io::Error::other(format!("в архиве нет {inside}")));
        }
        std::fs::remove_file(partial)
    } else {
        match take.first() {
            Some((_, name)) => files::rename(partial, &dir.join(name)),
            None => Ok(()),
        }
    }
}
