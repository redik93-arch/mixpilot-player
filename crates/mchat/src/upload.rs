//! Отправка журнала работы в MChat.
//!
//! Раз в несколько минут новые события уходят пачкой: `POST /api/mixpilot/v1/events`. Входа для
//! этого не нужно. Отметка «до какого места отправлено» двигается, только когда сайт принял
//! пачку: нет связи — те же события уйдут позже, повтор сайт узнаёт по номеру события.
//!
//! Отправка включена сразу, о ней говорят установщик и первый экран. Выключатель — в программе
//! (`journal-send.json`), он главнее галочки установщика (`config.json`, `sendJournal`). Выключено —
//! не уходит ничего, и записанное за это время не уйдёт и потом.

use crate::api::{Api, ReplyKind, Request};
use crate::journal::{file_day, Journal};
use crate::log::Log;
use crate::{files, lock, text, Wake, APP_NAME};
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;
use std::io::{Read, Seek, SeekFrom};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

const BATCH_EVENTS: usize = 500;
const BATCH_BYTES: usize = 900 * 1024;
/// Пачек за один проход.
const PASS_BATCHES: usize = 5;
/// Первая отправка с этого компьютера берёт события не старше недели.
const FIRST_DAYS: i64 = 7;
/// Сайт отказал: такую пачку он не возьмёт и через минуту.
const REJECT_HOLD_MS: i64 = 6 * 3_600_000;
/// Из одного файла за раз — не больше.
const READ_MAX: u64 = 4 * 1024 * 1024;
const DAY_MS: i64 = 86_400_000;

/// Что показывает экран.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sending {
    /// Отправлять есть куда.
    pub enabled: bool,
    /// Человек не против.
    pub on: bool,
    /// Предупреждение об отправке закрыто.
    pub notice_seen: bool,
    pub last_sent_at: Option<i64>,
    /// Почему сейчас не уходит. Пусто — всё хорошо.
    pub trouble: String,
}

#[derive(Default)]
struct Marks {
    /// Файл журнала → до какого байта отправлен.
    files: BTreeMap<String, u64>,
    last_sent_at: Option<i64>,
}

struct State {
    choice: Option<bool>,
    notice_at: Option<String>,
    changed_at: Option<String>,
    marks: Marks,
    /// Растёт при каждом щелчке выключателем: проход, начатый до щелчка, отметок не трогает.
    generation: u64,
    hold_until: i64,
    trouble: String,
}

pub struct Upload {
    dir: PathBuf,
    choice_file: PathBuf,
    configured: Option<bool>,
    api: Arc<Api>,
    log: Arc<Log>,
    os: String,
    wake: Wake,
    state: Mutex<State>,
}

/// Пачка: события и до какого места дочитан каждый файл.
struct Batch {
    events: Vec<Value>,
    ends: BTreeMap<String, u64>,
    full: bool,
}

impl Upload {
    /// `choice_file` — выбор человека, `configured` — галочка установщика.
    pub fn new(
        journal: &Journal,
        choice_file: PathBuf,
        configured: Option<bool>,
        api: Arc<Api>,
        log: Arc<Log>,
        os: String,
        wake: Wake,
    ) -> Upload {
        let dir = journal.dir().to_path_buf();
        let choice = files::read_json(&choice_file)
            .ok()
            .flatten()
            .unwrap_or(Value::Null);
        let word = |name: &str| choice.get(name).and_then(Value::as_str).map(String::from);
        let marks = files::read_json(&dir.join("upload.json"))
            .ok()
            .flatten()
            .map(|raw| Marks {
                files: raw
                    .get("files")
                    .and_then(Value::as_object)
                    .map(|files| {
                        files
                            .iter()
                            .filter_map(|(name, bytes)| Some((name.clone(), bytes.as_u64()?)))
                            .collect()
                    })
                    .unwrap_or_default(),
                last_sent_at: raw
                    .get("lastSentAt")
                    .and_then(Value::as_str)
                    .and_then(files::parse_iso),
            });
        let first = marks.is_none();
        let upload = Upload {
            choice_file,
            configured,
            api,
            log,
            os,
            wake,
            state: Mutex::new(State {
                choice: choice.get("send").and_then(Value::as_bool),
                notice_at: word("noticeAt"),
                changed_at: word("changedAt"),
                marks: marks.unwrap_or_default(),
                generation: 0,
                hold_until: 0,
                trouble: String::new(),
            }),
            dir,
        };
        if first {
            // события старше недели с этого компьютера не уйдут
            let oldest = files::utc_day(files::now_ms() - FIRST_DAYS * DAY_MS);
            upload.skip(|day| day < oldest.as_str());
        }
        if !upload.view().on {
            upload.skip(|_| true);
        }
        upload
    }

    pub fn view(&self) -> Sending {
        let state = lock(&self.state);
        Sending {
            enabled: self.api.site().is_some(),
            on: state.choice.or(self.configured).unwrap_or(true),
            notice_seen: state.notice_at.is_some(),
            last_sent_at: state.marks.last_sent_at,
            trouble: state.trouble.clone(),
        }
    }

    /// Включить или выключить отправку.
    pub fn set_on(&self, on: bool) {
        if self.view().on == on {
            return;
        }
        // записанное, пока отправка была выключена, не уйдёт; выключили — не уйдёт и неотправленное
        self.skip(|_| true);
        {
            let mut state = lock(&self.state);
            state.choice = Some(on);
            state.changed_at = Some(files::iso(files::now_ms()));
            state.generation += 1;
            state.hold_until = 0;
            state.trouble.clear();
        }
        self.save_choice();
        let word = if on {
            "включена"
        } else {
            "выключена"
        };
        self.log.say(&format!("журнал: отправка в MChat {word}"));
        (self.wake)();
    }

    /// Предупреждение об отправке прочитано.
    pub fn notice_seen(&self) {
        lock(&self.state)
            .notice_at
            .get_or_insert_with(|| files::iso(files::now_ms()));
        self.save_choice();
        (self.wake)();
    }

    fn save_choice(&self) {
        let mut choice = Map::new();
        choice.insert("v".into(), json!(1));
        {
            let state = lock(&self.state);
            let fields = [
                ("send", state.choice.map(Value::Bool)),
                ("changedAt", state.changed_at.clone().map(Value::String)),
                ("noticeAt", state.notice_at.clone().map(Value::String)),
            ];
            for (name, value) in fields {
                if let Some(value) = value {
                    choice.insert(name.into(), value);
                }
            }
        }
        if let Err(why) = files::write_json(&self.choice_file, &Value::Object(choice)) {
            self.log.say(&format!("журнал: выбор не записан ({why})"));
        }
    }

    fn save_marks(&self) {
        let raw = {
            let state = lock(&self.state);
            json!({
                "v": 1,
                "files": state.marks.files,
                "lastSentAt": state.marks.last_sent_at.map(files::iso),
            })
        };
        if let Err(why) = files::write_json(&self.dir.join("upload.json"), &raw) {
            self.log
                .say(&format!("журнал: отметка отправленного не записана ({why})"));
        }
    }

    /// Файлы журнала, старые первыми: имя, день, размер.
    fn journal_files(&self) -> Vec<(String, u64)> {
        files::names(&self.dir)
            .into_iter()
            .filter(|name| file_day(name).is_some())
            .filter_map(|name| {
                let size = std::fs::metadata(self.dir.join(&name)).ok()?.len();
                Some((name, size))
            })
            .collect()
    }

    /// Поставить отметку в конец файлов этих дней: то, что в них есть, не уйдёт.
    fn skip(&self, days: impl Fn(&str) -> bool) {
        let ends: Vec<(String, u64)> = self
            .journal_files()
            .into_iter()
            .filter(|(name, _)| file_day(name).is_some_and(&days))
            .collect();
        lock(&self.state).marks.files.extend(ends);
        self.save_marks();
    }

    /// Собрать следующую пачку.
    fn collect(&self) -> Batch {
        let marks = lock(&self.state).marks.files.clone();
        let today = files::utc_day(files::now_ms());
        let mut batch = Batch {
            events: Vec::new(),
            ends: BTreeMap::new(),
            full: false,
        };
        let mut bytes = 0;
        for (name, size) in self.journal_files() {
            let mut at = marks.get(&name).copied().unwrap_or(0);
            if at > size {
                // файл завели заново
                at = 0;
            }
            let Some(chunk) = self.read(&name, at, size) else {
                continue;
            };
            let over = file_day(&name) != Some(today.as_str());
            let mut start = 0;
            while start < chunk.len() {
                let end = match chunk[start..].iter().position(|b| *b == b'\n') {
                    Some(len) => start + len + 1,
                    // последнюю строку сегодняшнего файла ещё дописывают
                    None if over => chunk.len(),
                    None => break,
                };
                if batch.events.len() >= BATCH_EVENTS || bytes + (end - start) > BATCH_BYTES {
                    batch.full = true;
                    break;
                }
                if let Some(event) = parse(&chunk[start..end]) {
                    bytes += end - start;
                    batch.events.push(event);
                }
                start = end;
            }
            if start > 0 {
                batch.ends.insert(name, at + start as u64);
            }
            if batch.full {
                break;
            }
        }
        batch
    }

    fn read(&self, name: &str, at: u64, size: u64) -> Option<Vec<u8>> {
        if at >= size {
            return None;
        }
        let mut file = std::fs::File::open(self.dir.join(name)).ok()?;
        file.seek(SeekFrom::Start(at)).ok()?;
        let mut chunk = Vec::new();
        file.take(READ_MAX).read_to_end(&mut chunk).ok()?;
        Some(chunk)
    }

    /// Отправить то, что накопилось.
    pub async fn pass(&self) {
        for turn in 0..PASS_BATCHES {
            let view = self.view();
            let (generation, hold_until) = {
                let state = lock(&self.state);
                (state.generation, state.hold_until)
            };
            if !view.enabled || !view.on || files::now_ms() < hold_until {
                return;
            }
            if turn > 0 {
                tokio::time::sleep(Duration::from_secs(1)).await;
            }
            let batch = self.collect();
            if batch.events.is_empty() {
                if !batch.ends.is_empty() {
                    self.accept(generation, batch.ends, false);
                }
                return;
            }
            let reply = self
                .api
                .send(Request::post("events").json(json!({
                    "schema": "mixpilot.events",
                    "v": 1,
                    "installId": self.api.install_id(),
                    "app": { "name": APP_NAME, "version": self.api.version() },
                    "os": self.os,
                    "mode": "editor",
                    "events": batch.events,
                })))
                .await;
            match reply.kind {
                ReplyKind::Ok => {
                    let rejected = reply.data.get("rejected").and_then(Value::as_u64).unwrap_or(0);
                    if rejected > 0 {
                        self.log.say(&format!(
                            "журнал: MChat не взял событий: {rejected} ({})",
                            text::line(reply.data.get("why"), 200)
                        ));
                    }
                    self.accept(generation, batch.ends, true);
                    if !batch.full {
                        return;
                    }
                }
                ReplyKind::Auth | ReplyKind::Reject => {
                    self.log
                        .say(&format!("журнал: MChat не принял пачку — {}", reply.error));
                    self.trouble(files::now_ms() + REJECT_HOLD_MS, reply.error);
                    return;
                }
                ReplyKind::Later | ReplyKind::Offline => {
                    self.trouble(0, reply.error);
                    return;
                }
            }
        }
    }

    fn trouble(&self, hold_until: i64, why: String) {
        {
            let mut state = lock(&self.state);
            state.hold_until = hold_until;
            state.trouble = why;
        }
        (self.wake)();
    }

    /// Сайт взял пачку: передвинуть отметки, если за это время не щёлкнули выключателем.
    fn accept(&self, generation: u64, ends: BTreeMap<String, u64>, sent: bool) {
        {
            let existing: Vec<String> = self.journal_files().into_iter().map(|(name, _)| name).collect();
            let mut state = lock(&self.state);
            if state.generation != generation {
                return;
            }
            state.marks.files.extend(ends);
            // отметки удалённых файлов больше не нужны
            state.marks.files.retain(|name, _| existing.contains(name));
            if sent {
                state.marks.last_sent_at = Some(files::now_ms());
            }
            state.trouble.clear();
        }
        self.save_marks();
        (self.wake)();
    }
}

/// Событие из строки файла: годится то, что похоже на событие этого журнала.
fn parse(line: &[u8]) -> Option<Value> {
    let event: Value = serde_json::from_slice(line).ok()?;
    let known = |name: &str| event.get(name).and_then(Value::as_str).is_some();
    let code = event.get("code")?.as_str()?;
    let ok = event.get("v") == Some(&json!(1))
        && ["id", "t", "src", "ver", "run", "lvl"].into_iter().all(known)
        && crate::journal::EVENTS.iter().any(|(known, _)| *known == code);
    ok.then_some(event)
}
