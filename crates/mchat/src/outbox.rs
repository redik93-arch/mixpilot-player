//! Очередь отправки в MChat.
//!
//! Итоги уроков и обращения уходят через папку `outbox`: положить туда файл `<id>.json` может
//! любая часть программы (итог урока кладёт сам урок), а отправляет их только эта очередь. Нет
//! связи — элементы ждут; программу закрыли — уйдут при следующем запуске. Старое уходит первым,
//! по одному запросу за раз.
//!
//! * `outbox\<id>.json` — ждёт отправки; `<id>.progress` — что из него уже ушло;
//! * `outbox\sent\<id>.json` — доставлено, хранится 30 дней;
//! * `outbox\failed\<id>.json` — сайт не принял, хранится 90 дней.
//!
//! Каждый запрос несёт номер элемента: повторённое после обрыва сайт не запишет дважды. Элемент
//! уходит с токеном своего человека, а не того, кто выбран сейчас. Договор — `docs/outbox.md`
//! программы MixPilot.

use crate::account::Store;
use crate::api::{is_api_path, Api, ReplyKind, Request, API_PREFIX, TIMEOUT};
use crate::log::Log;
use crate::{files, lock, text, Event, Events, Wake};
use reqwest::Method;
use serde_json::{json, Map, Value};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// Вложение крупнее сайт не примет.
pub const FILE_MAX: u64 = 45 * 1024 * 1024;
/// Сам элемент — небольшой JSON; большое уходит вложениями.
const ITEM_MAX: u64 = 4 * 1024 * 1024;
const FILES_MAX: usize = 20;
const SENT_DAYS: i64 = 30;
const FAILED_DAYS: i64 = 90;
const DAY_MS: i64 = 86_400_000;
/// Свежий файл, который не читается, возможно, ещё пишут.
const STILL_WRITING_MS: i64 = 5000;
/// Сколько раз пробовать занятое вложение, прежде чем отправить без него.
const FILE_TRIES: u32 = 5;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Attachment {
    /// Имя для сайта, без пути.
    pub name: String,
    pub path: PathBuf,
    pub content_type: String,
}

/// Элемент очереди.
#[derive(Debug, Clone, PartialEq)]
pub struct Item {
    pub id: String,
    /// Что это: `result`, `issue`.
    pub kind: String,
    pub created_ms: i64,
    /// Чьим токеном отправлять. `None` — без входа.
    pub user_id: Option<String>,
    pub method: Method,
    pub path: String,
    pub body: Value,
    pub files: Vec<Attachment>,
    /// Куда слать вложения, если не в `<path>/files`.
    pub files_path: Option<String>,
}

/// Чем кончилась отправка элемента.
#[derive(Debug, Clone, PartialEq)]
pub struct Outcome {
    pub sent: bool,
    pub status: Option<u16>,
    /// Что ответил сайт на тело.
    pub response: Value,
    /// Почему не принято.
    pub error: String,
    /// Вложения, которые не ушли, и почему.
    pub skipped: Vec<(String, String)>,
}

fn is_item_id(id: &str) -> bool {
    (8..=64).contains(&id.len())
        && id.as_bytes()[0].is_ascii_alphanumeric()
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

fn is_file_name(name: &str) -> bool {
    !name.is_empty()
        && name.chars().count() <= 150
        && name.trim() == name
        && !name.chars().any(|c| c == '\\' || c == '/' || c.is_control())
        && name != "."
        && name != ".."
}

fn is_content_type(text: &str) -> bool {
    let (kind, _) = text.split_once(';').unwrap_or((text, ""));
    let word = |part: &str| {
        !part.is_empty()
            && part
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"_.+-".contains(&b))
    };
    text.bytes().all(|b| (0x20..=0x7e).contains(&b))
        && kind
            .trim_end()
            .split_once('/')
            .is_some_and(|(a, b)| word(a) && word(b))
}

impl Item {
    /// Новый элемент: номер и время подставляются.
    pub fn new(kind: &str, method: Method, path: String, body: Value) -> Item {
        Item {
            id: files::uuid(),
            kind: kind.to_string(),
            created_ms: files::now_ms(),
            user_id: None,
            method,
            path,
            body,
            files: Vec::new(),
            files_path: None,
        }
    }

    /// Прочитать элемент из файла `<id>.json`.
    fn parse(raw: &Value, id: &str) -> Result<Item, String> {
        if !raw.is_object() {
            return Err("это не объект JSON".into());
        }
        if raw.get("v").and_then(Value::as_f64) != Some(1.0) {
            return Err("неизвестная версия записи".into());
        }
        if raw.get("id").and_then(Value::as_str) != Some(id) || !is_item_id(id) {
            return Err("номер не совпадает с именем файла".into());
        }
        let kind = text::line(raw.get("kind"), 40);
        if kind.is_empty() {
            return Err("не сказано, что это (kind)".into());
        }
        let created_ms = raw
            .get("createdAt")
            .and_then(Value::as_str)
            .and_then(files::parse_iso)
            .ok_or("createdAt — не время")?;
        let user_id = match raw.get("userId") {
            None | Some(Value::Null) => None,
            Some(Value::String(id)) if crate::account::is_account_id(id) => Some(id.clone()),
            _ => return Err("userId — не номер человека".into()),
        };
        let method = match raw.get("method").and_then(Value::as_str) {
            Some("POST") => Method::POST,
            Some("PUT") => Method::PUT,
            Some("PATCH") => Method::PATCH,
            Some("DELETE") => Method::DELETE,
            _ => return Err("method — не POST, PUT, PATCH или DELETE".into()),
        };
        let address = |name: &str| match raw.get(name) {
            None | Some(Value::Null) => Ok(None),
            Some(Value::String(path)) if is_api_path(path) => Ok(Some(path.clone())),
            _ => Err(format!("{name} — адрес не под {API_PREFIX}")),
        };
        let path = address("path")?.ok_or("нет адреса (path)")?;
        let files_path = address("filesPath")?;
        let list = match raw.get("files") {
            None | Some(Value::Null) => &[][..],
            Some(Value::Array(list)) if list.len() <= FILES_MAX => list.as_slice(),
            _ => return Err(format!("files — не список до {FILES_MAX} вложений")),
        };
        let mut attached: Vec<Attachment> = Vec::new();
        for file in list {
            let word = |name: &str| file.get(name).and_then(Value::as_str);
            let name = word("name")
                .filter(|name| is_file_name(name))
                .ok_or("вложение без имени")?;
            if attached.iter().any(|known| known.name == name) {
                return Err(format!("вложение «{name}» названо дважды"));
            }
            let path = PathBuf::from(word("path").unwrap_or_default());
            if !path.is_absolute() {
                return Err(format!("у вложения «{name}» нет полного пути"));
            }
            let content_type = word("contentType").unwrap_or("application/octet-stream");
            if !is_content_type(content_type) {
                return Err(format!("у вложения «{name}» странный вид содержимого"));
            }
            attached.push(Attachment {
                name: name.to_string(),
                path,
                content_type: content_type.to_string(),
            });
        }
        Ok(Item {
            id: id.to_string(),
            kind,
            created_ms,
            user_id,
            method,
            path,
            body: raw.get("body").cloned().unwrap_or(Value::Null),
            files: attached,
            files_path,
        })
    }

    fn to_json(&self) -> Value {
        let files: Vec<Value> = self
            .files
            .iter()
            .map(|file| {
                json!({
                    "name": file.name,
                    "path": file.path.to_string_lossy(),
                    "contentType": file.content_type,
                })
            })
            .collect();
        let mut raw = json!({
            "v": 1,
            "id": self.id,
            "kind": self.kind,
            "createdAt": files::iso(self.created_ms),
            "userId": self.user_id,
            "method": self.method.as_str(),
            "path": self.path,
            "body": self.body,
            "files": files,
        });
        if let Some(path) = &self.files_path {
            raw["filesPath"] = json!(path);
        }
        raw
    }

    /// Как элемент назвать в логе: вид и начало номера, без содержимого.
    fn label(&self) -> String {
        format!("{} {}", self.kind, &self.id[..8])
    }
}

/// Что с элементом: для того, кто его положил.
#[derive(Debug, Clone, PartialEq)]
pub enum Status {
    /// Ждёт или отправляется. Ответ сайта на тело уже может быть известен.
    Pending {
        response: Value,
    },
    Sent {
        at: String,
        response: Value,
    },
    Failed {
        error: String,
    },
}

/// Найти элемент в папке очереди. `None` — такого нет (или его уже убрали по сроку).
pub fn status(dir: &Path, id: &str) -> Option<Status> {
    if !is_item_id(id) {
        return None;
    }
    let read = |file: PathBuf| files::read_json(&file).ok().flatten();
    if dir.join(format!("{id}.json")).exists() {
        let progress = read(dir.join(format!("{id}.progress"))).unwrap_or(Value::Null);
        return Some(Status::Pending {
            response: progress.get("response").cloned().unwrap_or(Value::Null),
        });
    }
    let outcome = |state: &str| {
        read(dir.join(state).join(format!("{id}.json")))
            .and_then(|done| done.get("outcome").cloned())
            .filter(|outcome| outcome.get("state").and_then(Value::as_str) == Some(state))
    };
    if let Some(sent) = outcome("sent") {
        return Some(Status::Sent {
            at: text::line(sent.get("at"), 40),
            response: sent.get("response").cloned().unwrap_or(Value::Null),
        });
    }
    outcome("failed").map(|failed| Status::Failed {
        error: text::line(failed.get("error"), 400),
    })
}

/// Что показывает экран об очереди.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Queue {
    /// Сколько ждёт отправки.
    pub pending: usize,
    /// Из них ждут, пока их человек войдёт заново.
    pub waiting: usize,
    pub sending: bool,
    /// Почему очередь на паузе. Пусто — связь есть.
    pub offline: String,
    pub last_sent_at: Option<i64>,
}

/// Сроки очереди: в проверках они короче.
#[derive(Debug, Clone)]
pub struct Timing {
    /// Как часто заглядывать в папку.
    pub scan: Duration,
    /// Паузы всей очереди, когда нет связи: каждая следующая длиннее.
    pub pauses: Vec<Duration>,
    /// Через сколько повторять один элемент, на котором сломался сайт.
    pub delays: Vec<Duration>,
}

impl Default for Timing {
    fn default() -> Timing {
        let minutes = |list: &[u64]| {
            list.iter()
                .map(|m| Duration::from_secs(m * 60))
                .collect::<Vec<_>>()
        };
        let mut pauses = vec![Duration::from_secs(30)];
        pauses.extend(minutes(&[1, 2, 5, 10, 20, 30]));
        Timing {
            scan: Duration::from_secs(20),
            pauses,
            delays: minutes(&[1, 5, 15, 30, 60]),
        }
    }
}

/// Разброс ±15 %: компьютеры, потерявшие сайт вместе, не вернутся к нему все в одну секунду.
pub(crate) fn jitter(wait: Duration) -> Duration {
    let mut byte = [0u8; 1];
    let _ = getrandom::fill(&mut byte);
    wait.mul_f64(0.85 + 0.3 * f64::from(byte[0]) / 255.0)
}

/// Что очередь помнит об элементе между проходами.
#[derive(Default)]
struct Memory {
    sum: String,
    tries: usize,
    next_at: i64,
    /// Токен, который сайт не принял: ждём другого.
    refused: Option<String>,
    file_tries: HashMap<String, u32>,
    told_waiting: bool,
}

#[derive(Default)]
struct State {
    queue: Queue,
    pause_until: i64,
    pause_step: usize,
    pruned_at: i64,
    memory: HashMap<String, Memory>,
}

/// Файл элемента, прочитанный целиком.
struct Entry {
    id: String,
    file: PathBuf,
    sum: String,
    raw: Value,
    item: Result<Item, String>,
}

/// Что уже ушло из элемента: переживает перезапуск программы.
#[derive(Default)]
struct Progress {
    body: bool,
    attempts: u64,
    status: Option<u16>,
    response: Value,
    files: Vec<String>,
    skipped: Vec<(String, String)>,
}

impl Progress {
    fn read(file: &Path, sum: &str) -> Progress {
        let Ok(Some(raw)) = files::read_json(file) else {
            return Progress::default();
        };
        // под тем же номером могли положить другой элемент
        if raw.get("sum").and_then(Value::as_str) != Some(sum) {
            return Progress::default();
        }
        let list = |name: &str| {
            raw.get(name)
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default()
        };
        Progress {
            body: raw.get("body") == Some(&Value::Bool(true)),
            attempts: raw.get("attempts").and_then(Value::as_u64).unwrap_or(0),
            status: raw
                .get("status")
                .and_then(Value::as_u64)
                .map(|status| status as u16),
            response: raw.get("response").cloned().unwrap_or(Value::Null),
            files: list("files")
                .iter()
                .filter_map(|name| name.as_str().map(String::from))
                .collect(),
            skipped: list("skipped")
                .iter()
                .map(|skipped| {
                    (
                        text::line(skipped.get("name"), 150),
                        text::line(skipped.get("why"), 400),
                    )
                })
                .collect(),
        }
    }

    fn write(&self, file: &Path, sum: &str) {
        let _ = files::write_json(
            file,
            &json!({
                "sum": sum,
                "body": self.body,
                "attempts": self.attempts,
                "status": self.status,
                "response": self.response,
                "files": self.files,
                "skipped": skipped_json(&self.skipped),
            }),
        );
    }
}

fn skipped_json(skipped: &[(String, String)]) -> Vec<Value> {
    skipped
        .iter()
        .map(|(name, why)| json!({ "name": name, "why": why }))
        .collect()
}

/// Чем кончилась попытка с одним элементом.
#[derive(PartialEq, Eq)]
enum Step {
    /// Закончен или отложен: идём к следующему.
    Next,
    /// Связи нет: остальные тоже не уйдут.
    Pause,
}

pub struct Outbox {
    dir: PathBuf,
    /// Папки программы: вложения берутся только отсюда.
    roots: Vec<PathBuf>,
    api: Arc<Api>,
    store: Arc<Mutex<Store>>,
    log: Arc<Log>,
    timing: Timing,
    state: Mutex<State>,
    kick: tokio::sync::Notify,
    wake: Wake,
    events: Events,
}

impl Outbox {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        dir: PathBuf,
        roots: &[PathBuf],
        api: Arc<Api>,
        store: Arc<Mutex<Store>>,
        log: Arc<Log>,
        timing: Timing,
        wake: Wake,
        events: Events,
    ) -> Arc<Outbox> {
        Arc::new(Outbox {
            dir,
            roots: roots.iter().map(|root| real(root)).collect(),
            api,
            store,
            log,
            timing,
            state: Mutex::new(State::default()),
            kick: tokio::sync::Notify::new(),
            wake,
            events,
        })
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub fn queue(&self) -> Queue {
        lock(&self.state).queue.clone()
    }

    /// Очередь ждёт связи: другим частям программы тоже не стоит стучаться.
    pub fn paused(&self) -> bool {
        files::now_ms() < lock(&self.state).pause_until
    }

    /// Положить элемент в очередь и разбудить её.
    pub fn enqueue(&self, item: &Item) -> std::io::Result<()> {
        files::write_json(&self.dir.join(format!("{}.json", item.id)), &item.to_json())?;
        self.kick();
        Ok(())
    }

    /// Заглянуть в папку сейчас.
    pub fn kick(&self) {
        self.kick.notify_one();
    }

    /// Попробовать сейчас, забыв паузы: человек вошёл или вернулась связь.
    pub fn retry_now(&self) {
        {
            let mut state = lock(&self.state);
            state.pause_until = 0;
            for memory in state.memory.values_mut() {
                memory.next_at = 0;
                memory.refused = None;
            }
        }
        self.kick();
    }

    /// Работать, пока живёт программа.
    pub async fn run(self: Arc<Self>) {
        loop {
            self.pass().await;
            tokio::select! {
                () = self.kick.notified() => {}
                () = tokio::time::sleep(self.timing.scan) => {}
            }
        }
    }

    fn update(&self, change: impl FnOnce(&mut Queue)) {
        let changed = {
            let mut state = lock(&self.state);
            let before = state.queue.clone();
            change(&mut state.queue);
            before != state.queue
        };
        if changed {
            (self.wake)();
        }
    }

    fn progress_file(&self, id: &str) -> PathBuf {
        self.dir.join(format!("{id}.progress"))
    }

    /// Прочитать файл элемента. `None` — его, возможно, ещё пишут.
    fn read(&self, id: &str) -> Option<Entry> {
        let file = self.dir.join(format!("{id}.json"));
        let size = std::fs::metadata(&file).ok()?.len();
        let named = |why: &str| (json!({ "v": 1, "id": id }), Err(why.to_string()));
        let (sum, (raw, item)) = if size > ITEM_MAX {
            (
                format!("большой {size}"),
                named("файл слишком велик: большое уходит вложениями"),
            )
        } else {
            let bytes = std::fs::read(&file).ok()?;
            let sum = files::sha256_of(&bytes);
            let text = String::from_utf8_lossy(&bytes);
            match serde_json::from_str::<Value>(files::without_bom(&text)) {
                Ok(raw) => {
                    let item = Item::parse(&raw, id);
                    (sum, (raw, item))
                }
                Err(_) if files::age_ms(&file).is_some_and(|age| age < STILL_WRITING_MS) => return None,
                Err(why) => (sum, named(&format!("не читается как JSON ({why})"))),
            }
        };
        Some(Entry {
            id: id.to_string(),
            file,
            sum,
            raw,
            item,
        })
    }

    /// Что лежит в очереди, старое первым. Второе — появилось ли новое с прошлого раза.
    fn scan(&self) -> (Vec<Entry>, bool) {
        let mut entries: Vec<Entry> = files::names(&self.dir)
            .iter()
            .filter_map(|name| self.read(name.strip_suffix(".json")?))
            .collect();
        entries.sort_by_key(|entry| {
            let at = entry.item.as_ref().map_or(0, |item| item.created_ms);
            (at, entry.id.clone())
        });
        let mut fresh = false;
        let mut state = lock(&self.state);
        let seen: HashSet<&String> = entries.iter().map(|entry| &entry.id).collect();
        state.memory.retain(|id, _| seen.contains(id));
        for entry in &entries {
            let memory = state.memory.entry(entry.id.clone()).or_default();
            if memory.sum != entry.sum {
                *memory = Memory {
                    sum: entry.sum.clone(),
                    ..Memory::default()
                };
                fresh = true;
            }
        }
        (entries, fresh)
    }

    fn with_memory<R>(&self, id: &str, change: impl FnOnce(&mut Memory) -> R) -> R {
        change(lock(&self.state).memory.entry(id.to_string()).or_default())
    }

    /// Токен для элемента. `Err` — человеку нужно войти заново.
    fn token_for(&self, item: &Item) -> Result<Option<String>, ()> {
        let Some(user_id) = &item.user_id else {
            return Ok(None);
        };
        let token = lock(&self.store).token(user_id).ok_or(())?;
        let refused = self.with_memory(&item.id, |memory| {
            memory.refused.as_deref() == Some(token.as_str())
        });
        if refused {
            Err(())
        } else {
            Ok(Some(token))
        }
    }

    async fn pass(&self) {
        self.prune();
        let (entries, fresh) = self.scan();
        if fresh {
            // новый элемент — повод попробовать сразу
            lock(&self.state).pause_until = 0;
        }
        self.count(&entries);
        if self.api.site().is_none() {
            return;
        }
        for entry in &entries {
            if self.paused() {
                break;
            }
            if files::now_ms() < self.with_memory(&entry.id, |memory| memory.next_at) {
                continue;
            }
            let item = match &entry.item {
                Ok(item) => item,
                Err(why) => {
                    self.settle(
                        entry,
                        None,
                        0,
                        Outcome {
                            sent: false,
                            status: None,
                            response: Value::Null,
                            error: format!("элемент очереди: {why}"),
                            skipped: Vec::new(),
                        },
                    );
                    continue;
                }
            };
            let Ok(token) = self.token_for(item) else {
                if !self.with_memory(&entry.id, |memory| {
                    std::mem::replace(&mut memory.told_waiting, true)
                }) {
                    self.log
                        .say(&format!("очередь: {} ждёт входа в MChat", item.label()));
                }
                continue;
            };
            self.update(|queue| queue.sending = true);
            if self.deliver(entry, item, token).await == Step::Pause {
                break;
            }
        }
        let (left, _) = self.scan();
        self.count(&left);
        self.update(|queue| queue.sending = false);
    }

    fn count(&self, entries: &[Entry]) {
        let items: Vec<&Item> = entries
            .iter()
            .filter_map(|entry| entry.item.as_ref().ok())
            .collect();
        let waiting = items.iter().filter(|item| self.token_for(item).is_err()).count();
        self.update(|queue| {
            queue.pending = items.len();
            queue.waiting = waiting;
        });
    }

    /// Отправить элемент: тело, потом вложения по одному.
    async fn deliver(&self, entry: &Entry, item: &Item, token: Option<String>) -> Step {
        let progress_file = self.progress_file(&item.id);
        let mut progress = Progress::read(&progress_file, &entry.sum);
        if !progress.body {
            progress.attempts += 1;
            let reply = self
                .api
                .send(
                    Request::new(item.method.clone(), item.path.clone())
                        .token(token.clone())
                        .key(item.id.clone())
                        .json(item.body.clone()),
                )
                .await;
            match reply.kind {
                ReplyKind::Offline => return self.pause(&reply.error, reply.retry_after),
                ReplyKind::Auth if token.is_some() => {
                    self.reached();
                    progress.write(&progress_file, &entry.sum);
                    return self.refused(item, token);
                }
                ReplyKind::Later => {
                    self.reached();
                    progress.write(&progress_file, &entry.sum);
                    return self.delay(item, &reply.error);
                }
                ReplyKind::Ok => self.reached(),
                ReplyKind::Auth | ReplyKind::Reject => {
                    self.reached();
                    self.settle(
                        entry,
                        Some(item),
                        progress.attempts,
                        Outcome {
                            sent: false,
                            status: reply.status,
                            response: Value::Null,
                            error: reply.error,
                            skipped: Vec::new(),
                        },
                    );
                    return Step::Next;
                }
            }
            progress.body = true;
            progress.status = reply.status;
            progress.response = reply.data;
            progress.write(&progress_file, &entry.sum);
        }
        let files_path = item
            .files_path
            .clone()
            .unwrap_or_else(|| format!("{}/files", item.path));
        for file in &item.files {
            let done = progress.files.contains(&file.name)
                || progress.skipped.iter().any(|(name, _)| *name == file.name);
            if done {
                continue;
            }
            let bytes = match self.attachment(file).await {
                Ok(bytes) => bytes,
                Err(Trouble::Never(why)) => {
                    progress.skipped.push((file.name.clone(), why));
                    progress.write(&progress_file, &entry.sum);
                    continue;
                }
                Err(Trouble::Busy(why)) => {
                    let tries = self.with_memory(&item.id, |memory| {
                        let tries = memory.file_tries.entry(file.name.clone()).or_default();
                        *tries += 1;
                        *tries
                    });
                    if tries < FILE_TRIES {
                        return self.delay(item, &why);
                    }
                    progress.skipped.push((file.name.clone(), why));
                    progress.write(&progress_file, &entry.sum);
                    continue;
                }
            };
            // большое вложение на медленном интернете идёт долго: ещё секунда на каждые 16 КБ
            let slow = Duration::from_millis(60_000 + bytes.len() as u64 / 16);
            let name = text::encode(&file.name);
            let reply = self
                .api
                .send(
                    Request::new(Method::POST, files_path.clone())
                        .query(format!("name={name}"))
                        .token(token.clone())
                        .key(format!("{}/files/{name}", item.id))
                        .timeout(slow.max(TIMEOUT).min(Duration::from_secs(1800)))
                        .bytes(bytes, &file.content_type),
                )
                .await;
            match reply.kind {
                ReplyKind::Offline => return self.pause(&reply.error, reply.retry_after),
                ReplyKind::Auth if token.is_some() => {
                    self.reached();
                    return self.refused(item, token);
                }
                ReplyKind::Later => {
                    self.reached();
                    return self.delay(item, &reply.error);
                }
                ReplyKind::Ok => {
                    self.reached();
                    progress.files.push(file.name.clone());
                }
                ReplyKind::Auth | ReplyKind::Reject => {
                    self.reached();
                    progress.skipped.push((file.name.clone(), reply.error));
                }
            }
            progress.write(&progress_file, &entry.sum);
        }
        self.settle(
            entry,
            Some(item),
            progress.attempts,
            Outcome {
                sent: true,
                status: progress.status,
                response: progress.response,
                error: String::new(),
                skipped: progress.skipped,
            },
        );
        Step::Next
    }

    /// Связи нет: пауза всей очереди, каждая следующая длиннее.
    fn pause(&self, why: &str, asked: Option<Duration>) -> Step {
        let (wait, told) = {
            let mut state = lock(&self.state);
            let last = self.timing.pauses.len().saturating_sub(1);
            let step = self
                .timing
                .pauses
                .get(state.pause_step.min(last))
                .copied()
                .unwrap_or(Duration::from_secs(60));
            state.pause_step += 1;
            let wait = jitter(step).max(asked.unwrap_or_default());
            state.pause_until = files::now_ms() + wait.as_millis() as i64;
            (wait, state.queue.offline == why)
        };
        if !told {
            self.log.say(&format!(
                "очередь: {why}; повторю через {}, дальше реже",
                text::wait(wait.as_millis() as i64)
            ));
        }
        self.update(|queue| queue.offline = why.to_string());
        Step::Pause
    }

    /// Сайт ответил: связь есть.
    fn reached(&self) {
        let was_offline = {
            let mut state = lock(&self.state);
            state.pause_step = 0;
            state.pause_until = 0;
            !state.queue.offline.is_empty()
        };
        if was_offline {
            self.log.say("очередь: связь с MChat есть");
            self.update(|queue| queue.offline.clear());
        }
    }

    /// Сайт не принял токен: элемент ждёт нового входа, остальные идут.
    fn refused(&self, item: &Item, token: Option<String>) -> Step {
        self.with_memory(&item.id, |memory| {
            memory.refused = token;
            memory.told_waiting = true;
        });
        self.log.say(&format!(
            "очередь: {} — MChat не принял вход, ждёт нового",
            item.label()
        ));
        if let Some(user_id) = &item.user_id {
            let _ = self.events.send(Event::Refused {
                user_id: user_id.clone(),
            });
        }
        Step::Next
    }

    /// Отложить один элемент, остальные идут своим чередом.
    fn delay(&self, item: &Item, why: &str) -> Step {
        let last = self.timing.delays.len().saturating_sub(1);
        let wait = self.with_memory(&item.id, |memory| {
            let step = self.timing.delays.get(memory.tries.min(last)).copied();
            let wait = jitter(step.unwrap_or(Duration::from_secs(60)));
            memory.tries += 1;
            memory.next_at = files::now_ms() + wait.as_millis() as i64;
            wait
        });
        self.log.say(&format!(
            "очередь: {} — {why}; повторю через {}",
            item.label(),
            text::wait(wait.as_millis() as i64)
        ));
        Step::Next
    }

    /// Элемент закончен: итог — в `sent` или `failed`, сам элемент из очереди убирается.
    fn settle(&self, entry: &Entry, item: Option<&Item>, attempts: u64, outcome: Outcome) {
        let state = if outcome.sent { "sent" } else { "failed" };
        let mut record: Map<String, Value> = entry.raw.as_object().cloned().unwrap_or_default();
        let mut said = json!({
            "state": state,
            "at": files::iso(files::now_ms()),
            "attempts": attempts,
            "status": outcome.status,
        });
        if outcome.sent {
            said["response"] = outcome.response.clone();
            if !outcome.skipped.is_empty() {
                said["skipped"] = json!(skipped_json(&outcome.skipped));
            }
        } else {
            said["error"] = json!(outcome.error);
        }
        record.insert("outcome".into(), said);
        let label = item.map_or_else(|| entry.id.clone(), Item::label);
        let written = files::write_json(
            &self.dir.join(state).join(format!("{}.json", entry.id)),
            &Value::Object(record),
        );
        if let Err(why) = written {
            self.log
                .say(&format!("очередь: {label} — итог не записан ({why})"));
            self.with_memory(&entry.id, |memory| {
                memory.next_at = files::now_ms() + 60_000;
            });
            return;
        }
        // пока шла отправка, под этим номером могли положить новое: оно остаётся
        let same = std::fs::read(&entry.file).is_ok_and(|bytes| files::sha256_of(&bytes) == entry.sum)
            || entry.sum.starts_with("большой");
        if same {
            let _ = std::fs::remove_file(&entry.file);
            let _ = std::fs::remove_file(self.progress_file(&entry.id));
        }
        lock(&self.state).memory.remove(&entry.id);
        if outcome.sent {
            let _ = std::fs::remove_file(self.dir.join("failed").join(format!("{}.json", entry.id)));
            let missed: Vec<String> = outcome
                .skipped
                .iter()
                .map(|(name, why)| format!("{name}: {why}"))
                .collect();
            let tail = if missed.is_empty() {
                String::new()
            } else {
                format!("; без вложений: {}", missed.join("; "))
            };
            self.log.say(&format!("очередь: {label} доставлен{tail}"));
            self.update(|queue| queue.last_sent_at = Some(files::now_ms()));
        } else {
            self.log
                .say(&format!("очередь: {label} не принят — {}", outcome.error));
        }
        if let Some(item) = item {
            let _ = self.events.send(Event::Settled {
                item: Box::new(item.clone()),
                outcome,
            });
        }
    }

    /// Раз в шесть часов: старое доставленное и отвергнутое, брошенные временные файлы.
    fn prune(&self) {
        {
            let mut state = lock(&self.state);
            if files::now_ms() - state.pruned_at < DAY_MS / 4 {
                return;
            }
            state.pruned_at = files::now_ms();
        }
        let sweep = |dir: &Path, days: i64, old: &dyn Fn(&str) -> bool| {
            for name in files::names(dir) {
                let file = dir.join(&name);
                if old(&name) && files::age_ms(&file).is_some_and(|age| age > days * DAY_MS) {
                    let _ = std::fs::remove_file(file);
                }
            }
        };
        let (sent, failed) = (self.dir.join("sent"), self.dir.join("failed"));
        sweep(&sent, SENT_DAYS, &|name| name.ends_with(".json"));
        sweep(&failed, FAILED_DAYS, &|name| name.ends_with(".json"));
        for dir in [&self.dir, &sent, &failed] {
            sweep(dir, 1, &|name| name.ends_with(".tmp"));
        }
        sweep(&self.dir, 1, &|name| {
            name.strip_suffix(".progress")
                .is_some_and(|id| !self.dir.join(format!("{id}.json")).exists())
        });
    }

    /// Прочитать вложение: только из папок программы и не крупнее, чем примет сайт.
    async fn attachment(&self, file: &Attachment) -> Result<Vec<u8>, Trouble> {
        let path = real(&file.path);
        if !self.roots.iter().any(|root| inside(&path, root)) {
            return Err(Trouble::Never("лежит вне папок программы".into()));
        }
        let trouble = |why: std::io::Error| match why.kind() {
            std::io::ErrorKind::NotFound => Trouble::Never("файла нет".into()),
            _ => Trouble::Busy(format!("вложение {} не читается ({why})", file.name)),
        };
        let meta = tokio::fs::metadata(&path).await.map_err(trouble)?;
        if !meta.is_file() {
            return Err(Trouble::Never("это не файл".into()));
        }
        if meta.len() > FILE_MAX {
            return Err(Trouble::Never(format!("больше {} МБ", FILE_MAX >> 20)));
        }
        tokio::fs::read(&path).await.map_err(trouble)
    }
}

/// Почему вложение не прочиталось.
enum Trouble {
    /// И не прочитается: отправляем без него.
    Never(String),
    /// Занято: попробуем позже.
    Busy(String),
}

/// Настоящий путь: ссылки и `..` раскрыты. Файла нет — путь как есть, но полный.
fn real(path: &Path) -> PathBuf {
    std::fs::canonicalize(path)
        .or_else(|_| std::path::absolute(path))
        .unwrap_or_else(|_| path.to_path_buf())
}

/// Лежит ли файл внутри папки. На Windows имена не различают больших и малых букв.
fn inside(path: &Path, root: &Path) -> bool {
    let lower = |path: &Path| PathBuf::from(path.to_string_lossy().to_lowercase());
    let (path, root) = if cfg!(windows) {
        (lower(path), lower(root))
    } else {
        (path.to_path_buf(), root.to_path_buf())
    };
    path != root && path.starts_with(&root) && !path.components().any(|c| c.as_os_str() == "..")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item() -> Value {
        json!({
            "v": 1, "id": "0b7c1f0e-6a54", "kind": "result", "createdAt": "2026-12-23T10:00:00.000Z",
            "userId": "u-1", "method": "PUT", "path": "/api/mixpilot/v1/results/a", "body": { "a": 1 },
            "files": [],
        })
    }

    fn with(name: &str, value: Value) -> Result<Item, String> {
        let mut raw = item();
        raw[name] = value;
        Item::parse(&raw, "0b7c1f0e-6a54")
    }

    #[test]
    fn items_are_checked_before_they_leave() {
        let good = Item::parse(&item(), "0b7c1f0e-6a54").unwrap();
        assert_eq!(
            (good.kind.as_str(), good.user_id.as_deref()),
            ("result", Some("u-1"))
        );
        assert_eq!(Item::parse(&good.to_json(), &good.id).unwrap(), good);
        assert!(Item::parse(&item(), "другой").is_err());
        for (name, value) in [
            ("v", json!(2)),
            ("kind", json!("")),
            ("createdAt", json!("вчера")),
            ("userId", json!("два слова")),
            ("method", json!("GET")),
            ("path", json!("/api/mixpilot/v1/../x")),
            ("path", json!("https://a.b/")),
            ("filesPath", json!("/x")),
            ("files", json!("нет")),
            ("files", json!([{ "name": "a/b", "path": "/x" }])),
            ("files", json!([{ "name": "a.txt", "path": "рядом.txt" }])),
        ] {
            assert!(with(name, value.clone()).is_err(), "{name}: {value}");
        }
        assert!(is_content_type("text/html; charset=utf-8"));
        assert!(!is_content_type("html"));
        assert!(!is_content_type("text/html\r\nX: 1"));
    }

    #[test]
    fn attachments_stay_inside_the_folders() {
        let dir = files::scratch("outbox-inside");
        let root = real(&dir.join("students"));
        assert!(inside(&root.join("Анна").join("a.html"), &root));
        assert!(!inside(&root, &root));
        assert!(!inside(&dir.join("другое").join("a.html"), &root));
        assert!(!inside(&root.join("..").join("a.html"), &root));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
