//! Записи к урокам: `Материалы\<папка>\…` из хранилища.
//!
//! В хранилище лежит `media.json` — список файлов с размерами и суммами SHA-256. Программа
//! сверяет его с тем, что уже есть на диске (по размеру: это быстро), и качает недостающее — для
//! одного урока или всё сразу. Файл качается рядом под именем `….part`: оборвалась связь — ждём и
//! продолжаем с того же места; скачался — сверяем сумму и только тогда ставим на место.
//!
//! Записи, которые уже скачал MixPilot, второй раз не качаются: они читаются из его папки.

use crate::fetch::{fetch, on_disk, Remote, Speed, Trouble};
use crate::journal::Journal;
use crate::log::Log;
use crate::{api, files, lock, text, Wake};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::watch;

/// Папка записей: так она называется и в хранилище, и на диске.
pub const FOLDER: &str = "Материалы";
/// Сколько файлов качать сразу: на медленном канале несколько соединений быстрее одного.
const PARALLEL: usize = 3;
/// Сколько ждать список.
const LIST_TIMEOUT: Duration = Duration::from_secs(10);
/// Список старше этого спрашивается заново.
const LIST_FRESH_MS: i64 = 60_000;
/// Список уроков — десятки килобайт.
const LIST_MAX: usize = 4 * 1024 * 1024;

/// Файл из списка хранилища.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Recording {
    /// Путь в хранилище: `Материалы/Проповедь/raw.wav`.
    pub path: String,
    pub size: u64,
    /// Уже есть на этом компьютере.
    pub here: bool,
    sha256: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Phase {
    #[default]
    Idle,
    Checking,
    Downloading,
    /// Попросили остановиться: файлы закрываются.
    Stopping,
}

/// Что показывает экран.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Media {
    /// Адрес хранилища есть в настройках.
    pub enabled: bool,
    /// Список получен.
    pub known: bool,
    pub checked_at: Option<i64>,
    pub files: Vec<Recording>,
    pub phase: Phase,
    /// Скачано и нужно скачать в этот раз, байтов.
    pub done: u64,
    pub need: u64,
    /// Байтов в секунду.
    pub speed: u64,
    /// Связь прервалась: сколько ждём, словами. Пусто — качается.
    pub retry: String,
    /// Почему не получен список. Работать не мешает: что скачано, то есть.
    pub check_error: String,
    /// Почему не скачалось.
    pub error: String,
}

/// Чего не хватает.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Missing {
    pub files: usize,
    pub bytes: u64,
}

impl Media {
    /// Чего не хватает из `wanted` — путей в хранилище. `None` — из всего списка.
    pub fn missing(&self, wanted: Option<&[String]>) -> Missing {
        let mut missing = Missing::default();
        for file in &self.files {
            if !file.here && wanted.is_none_or(|wanted| wanted.contains(&file.path)) {
                missing.files += 1;
                missing.bytes += file.size;
            }
        }
        missing
    }

    /// Доля скачанного, от 0 до 1.
    pub fn progress(&self) -> f32 {
        if self.need == 0 {
            return 0.0;
        }
        (self.done as f64 / self.need as f64).clamp(0.0, 1.0) as f32
    }
}

/// Сроки: в проверках они короче.
#[derive(Debug, Clone)]
pub struct Timing {
    /// Соединение, из которого столько ничего не приходит, зависло.
    pub stall: Duration,
    /// Сколько раз пробовать один файл.
    pub tries: u32,
    /// Пауза перед повтором: попытка, умноженная на это…
    pub pause: Duration,
    /// …но не дольше этого.
    pub pause_max: Duration,
}

impl Default for Timing {
    fn default() -> Timing {
        Timing {
            stall: Duration::from_secs(60),
            tries: 30,
            pause: Duration::from_secs(5),
            pause_max: Duration::from_secs(60),
        }
    }
}

#[derive(Default)]
struct State {
    view: Media,
    /// Что ещё не начали качать: номера файлов в списке.
    queue: VecDeque<usize>,
    /// Что качается сейчас или уже скачано в этот раз: сколько байтов.
    got: HashMap<usize, u64>,
    workers: usize,
    speed: Speed,
    told_at: Option<Instant>,
    started_at: Option<Instant>,
}

pub struct MediaSync {
    client: reqwest::Client,
    address: Option<reqwest::Url>,
    /// Своя папка записей: сюда качаем.
    dir: PathBuf,
    /// Где ещё записи уже могут лежать.
    also: Vec<PathBuf>,
    log: Arc<Log>,
    journal: Arc<Journal>,
    wake: Wake,
    timing: Timing,
    state: Mutex<State>,
    /// Растёт, когда просят остановиться.
    stop: watch::Sender<u64>,
}

/// Чем кончилось скачивание.
struct End {
    stopped: bool,
    failed: bool,
    done: u64,
    need: u64,
    /// Сколько файлов так и не начали.
    left: usize,
    seconds: u64,
}

impl End {
    fn of(state: &mut State) -> End {
        let end = End {
            stopped: state.view.phase == Phase::Stopping,
            failed: !state.view.error.is_empty(),
            done: state.view.done,
            need: state.view.need,
            left: state.queue.len(),
            seconds: state.started_at.map_or(0, |at| at.elapsed().as_secs()),
        };
        state.view.phase = Phase::Idle;
        state.view.speed = 0;
        state.view.retry.clear();
        state.queue.clear();
        end
    }
}

/// Путь внутри папки записей для пути из списка. `None` — путь не оттуда: список чужой, и
/// писать мимо своей папки по нему нельзя.
pub fn inside(path: &str) -> Option<PathBuf> {
    let mut parts = path.split('/');
    if parts.next() != Some(FOLDER) {
        return None;
    }
    let mut inside = PathBuf::new();
    for part in parts {
        let plain = !part.is_empty()
            && part != "."
            && part != ".."
            && !part.ends_with(['.', ' '])
            && !part
                .chars()
                .any(|c| c.is_control() || matches!(c, '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|'));
        if !plain {
            return None;
        }
        inside.push(part);
    }
    (!inside.as_os_str().is_empty()).then_some(inside)
}

/// Найти файл записи: в одной из папок, где он уже лежит.
pub fn find(places: &[PathBuf], path: &str) -> Option<PathBuf> {
    let inside = inside(path)?;
    places
        .iter()
        .map(|place| place.join(&inside))
        .find(|file| file.is_file())
}

fn read_list(bytes: &[u8]) -> Result<Vec<Recording>, String> {
    let raw: Value = serde_json::from_slice(bytes).map_err(|_| "в media.json не JSON".to_string())?;
    let files = raw
        .get("files")
        .and_then(Value::as_array)
        .ok_or("в media.json нет списка файлов")?;
    let mut seen = HashSet::new();
    Ok(files
        .iter()
        .filter_map(|file| {
            let path = file.get("path")?.as_str()?;
            inside(path)?;
            let sha256 = file.get("sha256")?.as_str()?.to_lowercase();
            let whole = sha256.len() == 64 && sha256.bytes().all(|b| b.is_ascii_hexdigit());
            (whole && seen.insert(path.to_string())).then_some(Recording {
                path: path.to_string(),
                size: file.get("size")?.as_u64()?,
                here: false,
                sha256,
            })
        })
        .collect())
}

impl MediaSync {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        client: reqwest::Client,
        address: Option<&str>,
        dir: PathBuf,
        also: Vec<PathBuf>,
        log: Arc<Log>,
        journal: Arc<Journal>,
        timing: Timing,
        wake: Wake,
    ) -> Arc<MediaSync> {
        let address = address
            .and_then(|address| {
                let address = address.trim();
                let slash = if address.ends_with('/') { "" } else { "/" };
                reqwest::Url::parse(&format!("{address}{slash}")).ok()
            })
            .filter(|url| matches!(url.scheme(), "http" | "https"));
        let state = State {
            view: Media {
                enabled: address.is_some(),
                ..Media::default()
            },
            ..State::default()
        };
        Arc::new(MediaSync {
            client,
            address,
            dir,
            also,
            log,
            journal,
            wake,
            timing,
            state: Mutex::new(state),
            stop: watch::Sender::new(0),
        })
    }

    pub fn view(&self) -> Media {
        lock(&self.state).view.clone()
    }

    fn set(&self, change: impl FnOnce(&mut State)) {
        change(&mut lock(&self.state));
        (self.wake)();
    }

    fn is_here(&self, file: &Recording) -> bool {
        let Some(inside) = inside(&file.path) else {
            return false;
        };
        std::iter::once(&self.dir).chain(&self.also).any(|place| {
            std::fs::metadata(place.join(&inside)).is_ok_and(|meta| meta.is_file() && meta.len() == file.size)
        })
    }

    /// Получить список и сверить его с диском. Список уже есть и свежий — только сверить.
    pub async fn check(&self) {
        let Some(address) = self.address.clone() else {
            return;
        };
        let fresh = {
            let mut state = lock(&self.state);
            let view = &mut state.view;
            if view.phase != Phase::Idle {
                return;
            }
            view.phase = Phase::Checking;
            view.known
                && view
                    .checked_at
                    .is_some_and(|at| (0..LIST_FRESH_MS).contains(&(files::now_ms() - at)))
        };
        (self.wake)();
        let list = if fresh {
            Ok(self.view().files)
        } else {
            self.ask(&address).await
        };
        match list {
            Ok(mut list) => {
                for file in &mut list {
                    file.here = self.is_here(file);
                }
                let first = !fresh;
                self.set(|state| {
                    let view = &mut state.view;
                    view.phase = Phase::Idle;
                    view.known = true;
                    view.check_error.clear();
                    if first {
                        view.checked_at = Some(files::now_ms());
                    }
                    view.files = list;
                });
                if first {
                    let view = self.view();
                    let missing = view.missing(None);
                    self.log.say(&format!(
                        "записи: в хранилище файлов — {}, не хватает {} ({})",
                        view.files.len(),
                        missing.files,
                        text::size(missing.bytes)
                    ));
                    if missing.files > 0 {
                        self.journal.event(
                            "media.missing",
                            json!({ "files": missing.files, "bytes": missing.bytes }),
                        );
                    }
                }
            }
            Err(why) => {
                self.log.say(&format!("записи: список не получен — {why}"));
                self.journal
                    .event("media.check_failed", json!({ "message": why }));
                self.set(|state| {
                    state.view.phase = Phase::Idle;
                    state.view.check_error = format!("Не удалось проверить записи уроков: {why}");
                });
            }
        }
    }

    async fn ask(&self, address: &reqwest::Url) -> Result<Vec<Recording>, String> {
        let list = address
            .join("media.json")
            .map_err(|_| "неверный адрес хранилища".to_string())?;
        let work = async {
            let mut answer = self
                .client
                .get(list)
                .header("Cache-Control", "no-cache")
                .send()
                .await
                .map_err(|e| api::net_error(&e))?;
            if !answer.status().is_success() {
                return Err(format!("HTTP {}", answer.status().as_u16()));
            }
            let mut bytes = Vec::new();
            while let Some(chunk) = answer.chunk().await.map_err(|e| api::net_error(&e))? {
                bytes.extend_from_slice(&chunk);
                if bytes.len() > LIST_MAX {
                    return Err("список слишком велик".into());
                }
            }
            read_list(&bytes)
        };
        tokio::time::timeout(LIST_TIMEOUT, work)
            .await
            .unwrap_or_else(|_| Err("хранилище не ответило".into()))
    }

    /// Скачать недостающее из `wanted` — путей в хранилище; `None` — всё. Уже качается — нужное
    /// добавится к очереди. Звать внутри tokio.
    pub fn start(self: &Arc<Self>, wanted: Option<&[String]>) {
        let (added, bytes, workers) = {
            let mut state = lock(&self.state);
            if !matches!(state.view.phase, Phase::Idle | Phase::Downloading) || !state.view.known {
                return;
            }
            let fresh = state.view.phase == Phase::Idle;
            if fresh {
                state.got.clear();
                state.speed.clear();
                state.queue.clear();
                state.told_at = None;
                state.started_at = Some(Instant::now());
                state.view.need = 0;
                state.view.done = 0;
                state.view.speed = 0;
                state.view.retry.clear();
                state.view.error.clear();
            }
            let mut added = 0;
            let mut bytes = 0;
            for index in 0..state.view.files.len() {
                let file = &state.view.files[index];
                let needed = wanted.is_none_or(|wanted| wanted.contains(&file.path));
                if needed && !file.here && !state.got.contains_key(&index) && !state.queue.contains(&index) {
                    bytes += file.size;
                    added += 1;
                    state.queue.push_back(index);
                }
            }
            if added == 0 {
                return;
            }
            state.view.need += bytes;
            state.view.phase = Phase::Downloading;
            let workers = PARALLEL.min(state.workers + added) - state.workers.min(PARALLEL);
            state.workers += workers;
            (added, bytes, workers)
        };
        (self.wake)();
        self.log
            .say(&format!("записи: качаю файлов — {added} ({})", text::size(bytes)));
        self.journal
            .event("media.download_start", json!({ "files": added, "bytes": bytes }));
        for _ in 0..workers {
            tokio::spawn(self.clone().work());
        }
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

    /// Один из работников: берёт файлы из очереди, пока они есть.
    async fn work(self: Arc<Self>) {
        let mut stopped = self.stop.subscribe();
        loop {
            // взять файл или закончить — под одним замком: иначе файл, добавленный в этот миг,
            // остался бы без работника
            let next = {
                let mut state = lock(&self.state);
                let next = match state.view.phase {
                    Phase::Downloading => state.queue.pop_front(),
                    _ => None,
                };
                match next {
                    Some(index) => {
                        state.got.insert(index, 0);
                        Ok((index, state.view.files[index].clone()))
                    }
                    None => {
                        state.workers -= 1;
                        if state.workers > 0 {
                            return;
                        }
                        Err(End::of(&mut state))
                    }
                }
            };
            let (index, file) = match next {
                Ok(next) => next,
                Err(end) => return self.told(end),
            };
            match self.keep_trying(index, &file, &mut stopped).await {
                Ok(()) => self.set(|state| {
                    state.got.insert(index, file.size);
                    state.view.files[index].here = true;
                    self.count(state, true);
                }),
                Err(Trouble::Stopped) => {}
                Err(Trouble::Net(why) | Trouble::Fatal(why)) => {
                    let name = file.path.trim_start_matches(FOLDER).trim_start_matches('/');
                    let why = format!("Не скачалось «{name}»: {why}");
                    self.log.say(&format!("записи: {why}"));
                    let view = self.view();
                    self.journal.event(
                        "media.error",
                        json!({ "message": why, "doneBytes": view.done, "needBytes": view.need }),
                    );
                    self.set(|state| {
                        state.got.remove(&index);
                        state.view.need = state.view.need.saturating_sub(file.size);
                        if state.view.error.is_empty() {
                            state.view.error = why;
                        }
                        self.count(state, true);
                    });
                }
            }
        }
    }

    /// Последний работник закончил: сказать об этом.
    fn told(&self, end: End) {
        if end.stopped {
            self.log.say("записи: скачивание остановлено");
            self.journal.event(
                "media.download_stopped",
                json!({ "doneBytes": end.done, "needBytes": end.need, "filesLeft": end.left }),
            );
        } else if !end.failed {
            self.log.say(&format!("записи: скачано {}", text::size(end.done)));
            self.journal.event(
                "media.download_done",
                json!({ "bytes": end.done, "seconds": end.seconds }),
            );
        }
        (self.wake)();
    }

    /// Пересчитать скачанное и скорость. Чаще двух раз в секунду незачем.
    fn count(&self, state: &mut State, now: bool) -> bool {
        let at = Instant::now();
        if !now
            && state
                .told_at
                .is_some_and(|told| at.duration_since(told) < Duration::from_millis(500))
        {
            return false;
        }
        state.told_at = Some(at);
        let done: u64 = state.got.values().sum();
        state.view.done = done;
        state.view.speed = state.speed.count(at, done);
        true
    }

    /// Один файл: связь рвётся — ждать и продолжать с того же места.
    async fn keep_trying(
        &self,
        index: usize,
        file: &Recording,
        stopped: &mut watch::Receiver<u64>,
    ) -> Result<(), Trouble> {
        let mut attempt = 1;
        loop {
            let why = match self.fetch(index, file, stopped).await {
                Ok(()) => {
                    self.set(|state| state.view.retry.clear());
                    return Ok(());
                }
                Err(Trouble::Net(why)) if attempt < self.timing.tries => why,
                Err(trouble) => return Err(trouble),
            };
            let wait = (self.timing.pause * attempt).min(self.timing.pause_max);
            self.log.say(&format!(
                "записи: {} — {why}; повтор {attempt} через {}",
                file.path,
                text::wait(wait.as_millis() as i64)
            ));
            if attempt == 1 {
                let view = self.view();
                self.journal.event(
                    "media.retry",
                    json!({ "doneBytes": view.done, "needBytes": view.need }),
                );
            }
            self.set(|state| {
                state.view.retry = format!(
                    "Связь прервалась ({why}). Продолжу через {}",
                    text::wait(wait.as_millis() as i64)
                );
            });
            tokio::select! {
                _ = tokio::time::sleep(wait) => {}
                _ = stopped.changed() => return Err(Trouble::Stopped),
            }
            attempt += 1;
        }
    }

    async fn fetch(
        &self,
        index: usize,
        file: &Recording,
        stopped: &mut watch::Receiver<u64>,
    ) -> Result<(), Trouble> {
        let place = inside(&file.path).ok_or_else(|| Trouble::Fatal("путь не из папки записей".into()))?;
        let whole = self.dir.join(place);
        let mut partial = whole.as_os_str().to_owned();
        partial.push(".part");
        let partial = PathBuf::from(partial);
        let relative: Vec<String> = file.path.split('/').map(text::encode).collect();
        let address = self
            .address
            .as_ref()
            .and_then(|address| address.join(&relative.join("/")).ok())
            .ok_or_else(|| Trouble::Fatal("неверный адрес хранилища".into()))?;
        let remote = Remote {
            address,
            size: file.size,
            sha256: &file.sha256,
        };
        let mut got = |bytes: u64| {
            let told = {
                let mut state = lock(&self.state);
                state.got.insert(index, bytes);
                state.view.retry.clear();
                self.count(&mut state, false)
            };
            if told {
                (self.wake)();
            }
        };
        let result = fetch(
            &self.client,
            &remote,
            &partial,
            self.timing.stall,
            stopped,
            &mut got,
        )
        .await;
        self.set(|state| {
            self.count(state, true);
        });
        result?;
        files::rename(&partial, &whole).map_err(on_disk)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_paths_inside_the_folder_are_taken() {
        assert_eq!(
            inside("Материалы/Проповедь/raw.wav"),
            Some(PathBuf::from("Проповедь").join("raw.wav"))
        );
        for bad in [
            "Мультитреки/Песня/01.wav",
            "Материалы",
            "Материалы/",
            "Материалы//raw.wav",
            "Материалы/../account.json",
            "Материалы/./raw.wav",
            "Материалы/a:b",
            "Материалы/a\\..\\b",
            "Материалы/имя. ",
            "/Материалы/raw.wav",
            "",
        ] {
            assert_eq!(inside(bad), None, "{bad}");
        }
    }

    #[test]
    fn the_list_is_read_with_care() {
        let sum = "0".repeat(64);
        let list = read_list(
            serde_json::to_string(&json!({ "files": [
                { "path": "Материалы/А/raw.wav", "size": 10, "sha256": sum },
                { "path": "Материалы/А/raw.wav", "size": 11, "sha256": sum },
                { "path": "Мультитреки/Б/01.wav", "size": 20, "sha256": sum },
                { "path": "Материалы/В/raw.wav", "size": -1, "sha256": sum },
                { "path": "Материалы/Г/raw.wav", "size": 5 },
            ]}))
            .unwrap()
            .as_bytes(),
        )
        .unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!((list[0].path.as_str(), list[0].size), ("Материалы/А/raw.wav", 10));
        assert!(read_list(b"{}").is_err());
        assert!(read_list(b"<html>").is_err());
        let media = Media {
            files: list,
            ..Media::default()
        };
        assert_eq!(media.missing(None), Missing { files: 1, bytes: 10 });
        assert_eq!(media.missing(Some(&[])), Missing::default());
        assert_eq!(media.missing(Some(&["Материалы/А/raw.wav".into()])).files, 1);
        assert_eq!(media.progress(), 0.0);
    }
}
