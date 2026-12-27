//! Журнал работы: что происходило с программой, короткими событиями из заранее известного списка.
//!
//! Файлы `logs\events\editor-<день>.jsonl`, одна строка — одно событие. По ним видно, всё ли у
//! человека работает и быстро ли, и в них нет ничего о нём самом: имён, путей, содержимого проектов.
//! Одно исключение — поле [`WORDS`]: что человек попросил у ИИ-чата. Его пишут только о тех, у кого
//! сайт это разрешил ([`crate::cloud::Cloud::words_kept`]). Формат тот же, что у журнала MixPilot
//! (`docs/journal.md`), источник — `editor`.
//!
//! Журнал не мешает программе: папка недоступна — событие теряется, и только.

use crate::scrub::Scrubber;
use crate::{files, lock, text};
use serde_json::{json, Map, Value};
use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, TryLockError};
use std::time::Duration;

/// Кто пишет: так это поле называется в журнале MixPilot и в MChat.
pub const SOURCE: &str = "editor";
/// Поле со словами самого человека: названия и имена в них остаются.
pub const WORDS: &str = "text";
/// Больше стольких строк в списке события не бывает: номеров в служении меньше.
const LIST_MOST: usize = 40;
const EVENT_MAX: usize = 8 * 1024;
const DAY_MAX: u64 = 2 * 1024 * 1024;
const TOTAL_MAX: u64 = 20 * 1024 * 1024;
const KEEP_DAYS: i64 = 30;
const DAY_MS: i64 = 86_400_000;
/// Одинаковых событий подряд — не больше стольких, дальше по одному в минуту.
const BURST: f64 = 10.0;
const REFILL_MS: f64 = 60_000.0;

/// Все события программы и их важность. Чего здесь нет, записать нельзя.
pub const EVENTS: &[(&str, &str)] = &[
    ("app.start", "info"),
    ("app.shown", "info"),
    ("app.slow", "warn"),
    ("app.exit", "info"),
    ("app.fatal", "fatal"),
    ("app.no_exit_record", "warn"),
    ("app.version_changed", "info"),
    ("signin.failed", "warn"),
    ("lesson.start", "info"),
    ("lesson.start_failed", "error"),
    ("lesson.end", "info"),
    ("project.opened", "info"),
    ("project.open_failed", "error"),
    ("project.save_failed", "error"),
    ("project.autosave_failed", "error"),
    ("import.failed", "warn"),
    ("source.unpacked", "info"),
    ("source.drawn", "info"),
    ("collect.failed", "error"),
    ("action.failed", "warn"),
    ("export.done", "info"),
    ("export.failed", "error"),
    ("record.done", "info"),
    ("record.failed", "warn"),
    ("record.delay", "info"),
    ("audio.device", "info"),
    ("audio.problem", "warn"),
    ("update.available", "info"),
    ("update.check_failed", "warn"),
    ("update.download_start", "info"),
    ("update.install_start", "info"),
    ("update.installed", "info"),
    ("update.failed", "error"),
    ("media.missing", "info"),
    ("media.check_failed", "warn"),
    ("media.download_start", "info"),
    ("media.download_done", "info"),
    ("media.download_stopped", "info"),
    ("media.retry", "warn"),
    ("media.error", "error"),
    ("ears.download_start", "info"),
    ("ears.download_done", "info"),
    ("ears.download_stopped", "info"),
    ("ears.error", "error"),
    ("chat.heard", "info"),
    ("chat.hear_failed", "error"),
    ("chat.asked", "info"),
    ("chat.cut", "info"),
    ("chat.corrected", "info"),
    ("chat.files", "info"),
    ("chat.files_failed", "error"),
    ("chat.failed", "warn"),
    ("outbox.rejected", "error"),
    ("journal.suppressed", "warn"),
    ("journal.capped", "warn"),
];

/// Эти события пишутся и сверх дневного предела.
const ALWAYS: [&str; 4] = ["app.start", "app.exit", "app.fatal", "journal.capped"];
/// Эти бывают не чаще, чем человек о чём-то попросит, и важны все до одного: за потоком одинаковых
/// их не считают.
const EACH: [&str; 3] = ["chat.asked", "chat.cut", "chat.corrected"];

/// Число для события: до сотых.
pub fn hundredths(number: f64) -> f64 {
    (number * 100.0).round() / 100.0
}

/// Сколько прошло, в секундах.
pub fn seconds(time: Duration) -> f64 {
    hundredths(time.as_secs_f64())
}

/// Журнал без слов человека: обращение с ним можно переслать кому угодно.
pub fn without_words(journal: &[u8]) -> Vec<u8> {
    let named = format!("\"{WORDS}\":");
    let mut kept = Vec::with_capacity(journal.len());
    for line in journal.split_inclusive(|byte| *byte == b'\n') {
        if !String::from_utf8_lossy(line).contains(&named) {
            kept.extend_from_slice(line);
        } else if let Ok(mut event) = serde_json::from_slice::<Value>(line) {
            if let Some(data) = event.get_mut("data").and_then(Value::as_object_mut) {
                data.remove(WORDS);
            }
            kept.extend(format!("{event}\n").into_bytes());
        }
    }
    kept
}

struct Bucket {
    tokens: f64,
    at: i64,
    skipped: u64,
}

struct DayFile {
    day: String,
    file: PathBuf,
    bytes: u64,
    capped: bool,
}

struct State {
    user: Option<String>,
    buckets: HashMap<String, Bucket>,
    today: Option<DayFile>,
    mark: Mark,
}

/// Отметка о запуске рядом с журналом: кто запущен, когда его видели живым, записал ли он выход.
#[derive(Clone)]
struct Mark {
    run: String,
    version: String,
    started_at: String,
    seen_at: String,
    exited: bool,
}

pub struct Journal {
    dir: PathBuf,
    version: String,
    run: String,
    scrubber: Scrubber,
    state: Mutex<State>,
}

fn mark_file(dir: &Path) -> PathBuf {
    dir.join(format!("{SOURCE}.state.json"))
}

/// День из имени файла журнала.
pub fn file_day(name: &str) -> Option<&str> {
    let day = name
        .strip_prefix(SOURCE)?
        .strip_prefix('-')?
        .strip_suffix(".jsonl")?;
    let digits = |range: std::ops::Range<usize>| {
        day.get(range)
            .is_some_and(|part| part.bytes().all(|b| b.is_ascii_digit()))
    };
    (day.len() == 10 && digits(0..4) && digits(5..7) && digits(8..10)).then_some(day)
}

impl Mark {
    fn read(dir: &Path) -> Option<Mark> {
        let raw = files::read_json(&mark_file(dir)).ok()??;
        let word = |name: &str, max: usize| text::line(raw.get(name), max);
        Some(Mark {
            run: word("run", 32),
            version: word("ver", 32),
            started_at: word("startedAt", 30),
            seen_at: word("seenAt", 30),
            exited: raw.get("exit").is_some_and(|exit| !exit.is_null()),
        })
    }

    fn write(&self, dir: &Path, exit: Option<i32>) {
        let exit = exit.map(|code| json!({ "at": self.seen_at, "code": code }));
        let _ = files::write_json(
            &mark_file(dir),
            &json!({
                "v": 1,
                "run": self.run,
                "ver": self.version,
                "pid": std::process::id(),
                "startedAt": self.started_at,
                "seenAt": self.seen_at,
                "exit": exit,
            }),
        );
    }
}

impl Journal {
    /// Начать журнал этого запуска. Прошлый запуск не записал выход — об этом будет событие.
    pub fn open(dir: PathBuf, version: &str, scrubber: Scrubber) -> Journal {
        let now = files::iso(files::now_ms());
        let before = Mark::read(&dir);
        let run = files::random_hex(4);
        let mark = Mark {
            run: run.clone(),
            version: version.to_string(),
            started_at: now.clone(),
            seen_at: now,
            exited: false,
        };
        let journal = Journal {
            dir,
            version: version.to_string(),
            run,
            scrubber,
            state: Mutex::new(State {
                user: None,
                buckets: HashMap::new(),
                today: None,
                mark: mark.clone(),
            }),
        };
        journal.prune();
        mark.write(&journal.dir, None);
        if let Some(before) = before {
            if !before.exited && !before.run.is_empty() {
                journal.event(
                    "app.no_exit_record",
                    json!({
                        "run": before.run,
                        "ver": before.version,
                        "startedAt": before.started_at,
                        "seenAt": before.seen_at,
                    }),
                );
            }
            if !before.version.is_empty() && before.version != version {
                journal.event(
                    "app.version_changed",
                    json!({ "from": before.version, "to": version }),
                );
            }
        }
        journal
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Номер этого запуска.
    pub fn run(&self) -> &str {
        &self.run
    }

    /// Кто выбран на экране входа: номер в MChat, без имени.
    pub fn set_user(&self, user_id: Option<&str>) {
        lock(&self.state).user = user_id.map(String::from);
    }

    /// Имя человека с этого компьютера: в журнале его не будет.
    pub fn hide(&self, name: &str) {
        self.scrubber.hide(name);
    }

    /// Записать событие.
    pub fn event(&self, code: &str, data: Value) {
        self.write(&mut lock(&self.state), code, data);
    }

    /// Программа падает: записать, что случилось. Замок может держать этот же поток, поэтому
    /// ждать его нельзя.
    pub fn fatal(&self, data: Value) {
        for _ in 0..20 {
            match self.state.try_lock() {
                Ok(mut state) => return self.write(&mut state, "app.fatal", data),
                Err(TryLockError::Poisoned(broken)) => {
                    return self.write(&mut broken.into_inner(), "app.fatal", data)
                }
                Err(TryLockError::WouldBlock) => {
                    std::thread::sleep(std::time::Duration::from_millis(5));
                }
            }
        }
    }

    /// «Я жив»: по этой отметке следующий запуск узнает, когда программу убили.
    pub fn beat(&self) {
        let mut state = lock(&self.state);
        if state.mark.exited {
            return;
        }
        state.mark.seen_at = files::iso(files::now_ms());
        // под замком: иначе эта запись могла бы лечь поверх записи о выходе
        state.mark.write(&self.dir, None);
    }

    /// Программа выходит сама.
    pub fn close(&self, why: &str) {
        let mut state = lock(&self.state);
        if state.mark.exited {
            return;
        }
        // о пропущенных в потоке одинаковых — одним событием на каждое
        let skipped: Vec<(String, u64)> = state
            .buckets
            .iter_mut()
            .filter(|(_, bucket)| bucket.skipped > 0)
            .map(|(code, bucket)| (code.clone(), std::mem::take(&mut bucket.skipped)))
            .collect();
        for (code, count) in skipped {
            self.append(
                &mut state,
                "journal.suppressed",
                json!({ "code": code, "count": count }),
            );
        }
        let started = files::parse_iso(&state.mark.started_at).unwrap_or_default();
        let seconds = (files::now_ms() - started) / 1000;
        self.append(
            &mut state,
            "app.exit",
            json!({ "code": 0, "seconds": seconds, "why": why }),
        );
        state.mark.seen_at = files::iso(files::now_ms());
        state.mark.exited = true;
        state.mark.write(&self.dir, Some(0));
    }

    fn write(&self, state: &mut State, code: &str, data: Value) {
        if !EVENTS.iter().any(|(known, _)| *known == code) {
            debug_assert!(false, "события {code} нет в списке");
            return;
        }
        if EACH.contains(&code) {
            return self.append(state, code, data);
        }
        let now = files::now_ms();
        let bucket = state.buckets.entry(code.to_string()).or_insert(Bucket {
            tokens: BURST,
            at: now,
            skipped: 0,
        });
        bucket.tokens = BURST.min(bucket.tokens + (now - bucket.at).max(0) as f64 / REFILL_MS);
        bucket.at = now;
        if bucket.tokens < 1.0 {
            bucket.skipped += 1;
            return;
        }
        bucket.tokens -= 1.0;
        let skipped = std::mem::take(&mut bucket.skipped);
        if skipped > 0 {
            self.append(
                state,
                "journal.suppressed",
                json!({ "code": code, "count": skipped }),
            );
        }
        self.append(state, code, data);
    }

    fn append(&self, state: &mut State, code: &str, data: Value) {
        let level = EVENTS
            .iter()
            .find(|(known, _)| *known == code)
            .map_or("info", |(_, level)| level);
        let now = files::now_ms();
        let mut event = Map::new();
        event.insert("v".into(), json!(1));
        event.insert("id".into(), json!(files::uuid()));
        event.insert("t".into(), json!(files::iso(now)));
        event.insert("src".into(), json!(SOURCE));
        event.insert("ver".into(), json!(self.version));
        event.insert("run".into(), json!(self.run));
        event.insert("lvl".into(), json!(level));
        event.insert("code".into(), json!(code));
        if let Some(data @ Value::Object(_)) = self.clean(&data, "", 0) {
            if data.as_object().is_some_and(|data| !data.is_empty()) {
                event.insert("data".into(), data);
            }
        }
        if let Some(user) = &state.user {
            event.insert("user".into(), json!(user));
        }
        let mut line = Value::Object(event.clone()).to_string();
        if line.len() > EVENT_MAX {
            event.insert("data".into(), json!({ "truncated": true, "bytes": line.len() }));
            line = Value::Object(event).to_string();
        }
        line.push('\n');

        let day = files::utc_day(now);
        if state.today.as_ref().is_none_or(|today| today.day != day) {
            let file = self.dir.join(format!("{SOURCE}-{day}.jsonl"));
            let bytes = std::fs::metadata(&file).map_or(0, |meta| meta.len());
            state.today = Some(DayFile {
                day,
                file,
                bytes,
                capped: bytes >= DAY_MAX,
            });
        }
        let Some(today) = state.today.as_mut() else { return };
        let full = today.bytes + line.len() as u64 > DAY_MAX;
        if full && !ALWAYS.contains(&code) {
            if !today.capped {
                today.capped = true;
                let bytes = today.bytes;
                self.append(state, "journal.capped", json!({ "bytes": bytes }));
            }
            return;
        }
        let write = || {
            std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(&today.file)
                .and_then(|mut file| file.write_all(line.as_bytes()))
        };
        let written = write().or_else(|_| {
            std::fs::create_dir_all(&self.dir)?;
            write()
        });
        if written.is_ok() {
            today.bytes += line.len() as u64;
        }
    }

    /// Данные события: строки без личного и не длиннее положенного, списки до [`LIST_MOST`],
    /// вложенность до 3.
    fn clean(&self, value: &Value, key: &str, depth: usize) -> Option<Value> {
        match value {
            Value::Null => None,
            Value::Bool(_) | Value::Number(_) => Some(value.clone()),
            Value::String(text) => Some(Value::String(match key {
                WORDS => self.scrubber.words(text, 2000),
                "stack" => self.scrubber.clean(text, 2000),
                "message" | "detail" => self.scrubber.clean(text, 600),
                _ => self.scrubber.clean(text, 240),
            })),
            Value::Array(_) | Value::Object(_) if depth >= 3 => None,
            Value::Array(list) => Some(Value::Array(
                list.iter()
                    .take(LIST_MOST)
                    .filter_map(|item| self.clean(item, key, depth + 1))
                    .collect(),
            )),
            Value::Object(fields) => Some(Value::Object(
                fields
                    .iter()
                    .filter_map(|(key, value)| Some((key.clone(), self.clean(value, key, depth + 1)?)))
                    .collect(),
            )),
        }
    }

    /// Старше тридцати дней и сверх двадцати мегабайтов — самые старые файлы.
    fn prune(&self) {
        let oldest = files::utc_day(files::now_ms() - KEEP_DAYS * DAY_MS);
        let mut total = 0;
        for name in files::names(&self.dir).iter().rev() {
            let Some(day) = file_day(name) else { continue };
            let file = self.dir.join(name);
            total += std::fs::metadata(&file).map_or(0, |meta| meta.len());
            if day < oldest.as_str() || total > TOTAL_MAX {
                let _ = std::fs::remove_file(file);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scrub::{Folder, Keep};

    fn open(dir: &Path, version: &str) -> Journal {
        let folder = Folder::new(dir, "<данные>", Keep::Inside);
        Journal::open(dir.join("events"), version, Scrubber::new(&[folder], None, None))
    }

    fn events(dir: &Path) -> Vec<Value> {
        let dir = dir.join("events");
        files::names(&dir)
            .iter()
            .filter(|name| file_day(name).is_some())
            .flat_map(|name| {
                let text = std::fs::read_to_string(dir.join(name)).unwrap();
                text.lines()
                    .map(|line| serde_json::from_str(line).unwrap())
                    .collect::<Vec<Value>>()
            })
            .collect()
    }

    #[test]
    fn events_are_short_lines_without_personal_words() {
        let dir = files::scratch("journal");
        let journal = open(&dir, "0.2.0");
        journal.hide("Анна Петрова");
        journal.event("app.start", json!({ "cpus": 8, "none": null }));
        journal.set_user(Some("u-1"));
        journal.event(
            "project.save_failed",
            json!({
                "message": format!("{} занят, Анна Петрова", dir.join("a.mixproj").display()),
                "deep": { "a": { "b": { "c": 1 } } },
                "list": (0..60).collect::<Vec<_>>(),
                "long": "я".repeat(300),
            }),
        );
        // свои слова человека: названия в кавычках остаются, имена с этого компьютера — нет
        let said = "«Первый снег» — это номер 5, поёт Анна Петрова";
        journal.event("chat.asked", json!({ "text": said, "why": said }));
        let list = events(&dir);
        assert_eq!(list.len(), 3);
        assert_eq!(list[0]["code"], "app.start");
        assert_eq!(list[0]["data"], json!({ "cpus": 8 }));
        assert_eq!(list[0].get("user"), None);
        let second = &list[1];
        assert_eq!(
            (
                second["src"].as_str(),
                second["lvl"].as_str(),
                second["user"].as_str()
            ),
            (Some("editor"), Some("error"), Some("u-1"))
        );
        assert_eq!(second["run"], journal.run());
        assert!(files::is_uuid(second["id"].as_str().unwrap()));
        let message = second["data"]["message"].as_str().unwrap();
        assert!(message.starts_with("<данные>"), "{message}");
        assert!(message.ends_with("<ученик>"), "{message}");
        assert_eq!(second["data"]["deep"], json!({ "a": {} }));
        assert_eq!(second["data"]["list"].as_array().unwrap().len(), LIST_MOST);
        assert_eq!(second["data"]["long"].as_str().unwrap().chars().count(), 240);
        assert_eq!(
            list[2]["data"],
            json!({
                "text": "«Первый снег» — это номер 5, поёт <ученик>",
                "why": "«…» — это номер 5, поёт <ученик>",
            })
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn words_of_a_person_can_be_taken_out() {
        let asked = r#"{"code":"chat.asked","data":{"steps":2,"text":"Нарежь, поёт Мария"}}"#;
        let started = r#"{"code":"app.start","data":{"cpus":8}}"#;
        // оборванная строка со словами не остаётся, без слов — остаётся как есть
        let journal = format!("{started}\n{asked}\n{started}\n{{\"data\":{{\"text\":\"Мария\n{started}");
        assert_eq!(
            String::from_utf8(without_words(journal.as_bytes())).unwrap(),
            format!("{started}\n{{\"code\":\"chat.asked\",\"data\":{{\"steps\":2}}}}\n{started}\n{started}")
        );
    }

    #[test]
    fn a_flood_is_counted_not_written() {
        let dir = files::scratch("journal-flood");
        let journal = open(&dir, "0.2.0");
        for _ in 0..50 {
            journal.event("audio.problem", json!({ "code": "device_lost" }));
        }
        // просьбы человека потоком не бывают, и пишутся все
        for _ in 0..50 {
            journal.event(
                "chat.asked",
                json!({ "took": seconds(Duration::from_millis(1234)) }),
            );
        }
        journal.close("window_closed");
        let list = events(&dir);
        let count = |code: &str| list.iter().filter(|event| event["code"] == code).count();
        assert_eq!(count("audio.problem"), 10);
        assert_eq!(count("journal.suppressed"), 1);
        let asked = list.iter().filter(|event| event["data"]["took"] == 1.23);
        assert_eq!(asked.count(), 50);
        let suppressed = list
            .iter()
            .find(|event| event["code"] == "journal.suppressed")
            .unwrap();
        assert_eq!(
            suppressed["data"],
            json!({ "code": "audio.problem", "count": 40 })
        );
        assert_eq!(list.last().unwrap()["code"], "app.exit");
        assert_eq!(list.last().unwrap()["data"]["why"], "window_closed");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_sign_of_life_never_covers_the_exit() {
        let dir = files::scratch("journal-beat");
        for _ in 0..40 {
            let journal = open(&dir, "0.2.0");
            std::thread::scope(|threads| {
                for _ in 0..3 {
                    threads.spawn(|| (0..10).for_each(|_| journal.beat()));
                }
                threads.spawn(|| journal.close("window_closed"));
            });
        }
        open(&dir, "0.2.0");
        let codes: Vec<String> = events(&dir)
            .iter()
            .map(|event| event["code"].to_string())
            .collect();
        assert!(
            !codes.iter().any(|code| code.contains("no_exit_record")),
            "{codes:?}"
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_killed_run_is_noticed_by_the_next_one() {
        let dir = files::scratch("journal-run");
        let first = open(&dir, "0.2.0");
        let run = first.run().to_string();
        first.beat();
        drop(first);
        let second = open(&dir, "0.2.1");
        let list = events(&dir);
        assert_eq!(list.len(), 2);
        assert_eq!(list[0]["code"], "app.no_exit_record");
        assert_eq!(list[0]["data"]["run"], run.as_str());
        assert_eq!(
            list[1]["data"],
            json!({ "from": "0.2.0", "to": "0.2.1" }),
            "{list:?}"
        );
        // вышли как положено — следующему запуску сказать нечего
        second.close("window_closed");
        second.close("window_closed");
        open(&dir, "0.2.1");
        assert_eq!(events(&dir).len(), 3);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_crash_is_written_even_under_the_lock() {
        let dir = files::scratch("journal-fatal");
        let journal = open(&dir, "0.2.0");
        {
            let _held = lock(&journal.state);
            // ждать нельзя: программа всё равно закрывается
            journal.fatal(json!({ "message": "под замком" }));
        }
        journal.fatal(json!({ "message": "упало" }));
        let list = events(&dir);
        assert_eq!(list.len(), 1);
        assert_eq!(list[0]["lvl"], "fatal");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn old_files_go_away() {
        let dir = files::scratch("journal-old");
        let events_dir = dir.join("events");
        std::fs::create_dir_all(&events_dir).unwrap();
        for name in [
            "editor-2020-01-01.jsonl",
            "server-2020-01-01.jsonl",
            "editor-x.jsonl",
        ] {
            std::fs::write(events_dir.join(name), "{}\n").unwrap();
        }
        open(&dir, "0.2.0");
        let names = files::names(&events_dir);
        assert!(!names.contains(&"editor-2020-01-01.jsonl".to_string()));
        assert!(names.contains(&"server-2020-01-01.jsonl".to_string()));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
