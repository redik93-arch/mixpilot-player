//! «Сообщить о проблеме»: человек пишет, что случилось, программа собирает обращение и кладёт его
//! в общую очередь.
//!
//! Уходит `PUT issues/<номер>` с текстом и сведениями о программе, следом вложения: журнал работы
//! за неделю и текстовый лог. В логе бывают имена и пути, поэтому он уходит только так, вместе с
//! обращением, и окно об этом говорит. Обращение лежит в `issues\<номер>\`: оттуда вложения
//! читает очередь, оттуда же его можно сохранить папкой на рабочий стол, когда интернета нет.
//!
//! Вход для обращения не нужен: сломаться мог и он. Поэтому оно уходит без токена, с номером
//! установки. MChat отвечает номером обращения — его и показывает окно.

use crate::outbox::{self, Attachment, Item, Status};
use crate::{api, files, journal, log, text, update, APP_NAME};
use reqwest::Method;
use serde_json::{json, Map, Value};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Сайт берёт текст до 4000 знаков и контакт до 200.
pub const TEXT_MAX: usize = 4000;
pub const CONTACT_MAX: usize = 200;
/// Вид обращения в очереди.
pub const KIND: &str = "issue";
const SCHEMA: &str = "mixpilot.issue";
const DAY_MS: i64 = 86_400_000;
/// Журнал за столько дней, самое свежее, всё вместе не больше стольких байтов.
const JOURNAL_DAYS: i64 = 7;
const JOURNAL_MAX: u64 = 8 * 1024 * 1024;
/// Последние текстовые логи, от каждого — конец.
const LOGS: usize = 2;
const LOG_MAX: u64 = 3 * 1024 * 1024;
/// Лог установки — если обновлялись за последний месяц.
const INSTALL_LOG_DAYS: i64 = 30;
/// Папка обращения лежит на компьютере столько дней.
const KEEP_DAYS: i64 = 30;
/// Больше обращений в час человеку не нужно.
const PER_HOUR: usize = 10;

/// Что приложить.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part {
    /// Журнал работы: без имён и путей.
    Journal,
    /// Текстовый лог и лог установки: в них бывают имена и пути.
    Log,
}

/// Вложение, которое уйдёт: для списка в окне.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Attached {
    pub part: Part,
    pub name: String,
    pub bytes: u64,
}

/// Что написал человек.
#[derive(Debug, Clone, Default)]
pub struct Report {
    pub text: String,
    /// Как с ним связаться. Можно не писать.
    pub contact: String,
    pub journal: bool,
    pub log: bool,
}

/// Где обращение сейчас.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Sent {
    /// Ждёт связи или уходит. Номер известен, как только сайт принял текст.
    Queued {
        number: Option<u64>,
    },
    Sent {
        number: Option<u64>,
    },
    Failed(String),
    Unknown,
}

pub struct Issues {
    /// `issues` в папке данных.
    root: PathBuf,
    journal: PathBuf,
    logs: PathBuf,
    install_log: PathBuf,
    install_id: String,
    version: String,
    os: String,
}

fn bytes_in(file: &Path) -> u64 {
    std::fs::metadata(file)
        .ok()
        .filter(std::fs::Metadata::is_file)
        .map_or(0, |meta| meta.len())
}

/// Конец файла, не больше `max` байтов, с начала целой строки.
fn tail(file: &Path, max: u64) -> Vec<u8> {
    let size = bytes_in(file);
    let mut data = Vec::new();
    let read = std::fs::File::open(file).and_then(|mut file| {
        file.seek(SeekFrom::Start(size.saturating_sub(max)))?;
        file.take(max).read_to_end(&mut data)
    });
    if read.is_err() {
        return Vec::new();
    }
    if size > max {
        if let Some(end) = data.iter().position(|b| *b == b'\n') {
            data.drain(..=end);
        }
    }
    data
}

fn number(response: &Value) -> Option<u64> {
    response
        .get("issue")?
        .get("number")?
        .as_u64()
        .filter(|number| *number > 0)
}

impl Issues {
    /// `data` — папка данных, `journal` — папка журнала, `logs` — текстовых логов, `updates` — куда
    /// качаются обновления.
    pub fn new(
        data: &Path,
        journal: &Path,
        logs: &Path,
        updates: &Path,
        install_id: &str,
        version: &str,
        os: &str,
    ) -> Issues {
        Issues {
            root: data.join("issues"),
            journal: journal.to_path_buf(),
            logs: logs.to_path_buf(),
            install_log: updates.join(update::INSTALL_LOG),
            install_id: install_id.to_string(),
            version: version.to_string(),
            os: os.to_string(),
        }
    }

    /// Файлы журнала за последние дни, старые первыми.
    fn journal_files(&self) -> Vec<PathBuf> {
        let from = files::utc_day(files::now_ms() - (JOURNAL_DAYS - 1) * DAY_MS);
        files::names(&self.journal)
            .into_iter()
            .filter(|name| journal::file_day(name).is_some_and(|day| day >= from.as_str()))
            .map(|name| self.journal.join(name))
            .filter(|file| bytes_in(file) > 0)
            .collect()
    }

    /// Последние текстовые логи и лог установки: файл и имя, под которым он уйдёт.
    fn log_files(&self) -> Vec<(PathBuf, String)> {
        let mut list: Vec<(PathBuf, String)> = files::names(&self.logs)
            .into_iter()
            .rev()
            .filter(|name| log::is_log(name))
            .take(LOGS)
            .map(|name| (self.logs.join(&name), name))
            .collect();
        if files::age_ms(&self.install_log).is_some_and(|age| age < INSTALL_LOG_DAYS * DAY_MS) {
            list.push((self.install_log.clone(), "update-install.log".into()));
        }
        list.retain(|(file, _)| bytes_in(file) > 0);
        list
    }

    /// Что можно приложить: имена и размеры, журнал — одним файлом.
    pub fn parts(&self) -> Vec<Attached> {
        let mut parts = Vec::new();
        let journal: u64 = self.journal_files().iter().map(|file| bytes_in(file)).sum();
        if journal > 0 {
            parts.push(Attached {
                part: Part::Journal,
                name: "journal.jsonl".into(),
                bytes: journal.min(JOURNAL_MAX),
            });
        }
        for (file, name) in self.log_files() {
            parts.push(Attached {
                part: Part::Log,
                name,
                bytes: bytes_in(&file).min(LOG_MAX),
            });
        }
        parts
    }

    /// Журнал за неделю одним файлом, без слов человека. Не влезает — остаются самые свежие события.
    fn journal_bytes(&self) -> Vec<u8> {
        let mut parts: Vec<Vec<u8>> = Vec::new();
        let mut left = JOURNAL_MAX;
        for file in self.journal_files().iter().rev() {
            if left == 0 {
                break;
            }
            let mut data = journal::without_words(&tail(file, left));
            if data.last().is_some_and(|last| *last != b'\n') {
                data.push(b'\n');
            }
            left = left.saturating_sub(data.len() as u64);
            parts.push(data);
        }
        parts.reverse();
        parts.concat()
    }

    /// Собрать обращение и положить в очередь. Возвращает его номер на этом компьютере. `about` —
    /// сведения о программе, уже без личного.
    pub fn create(
        &self,
        report: &Report,
        mut about: Map<String, Value>,
        enqueue: impl Fn(&Item) -> std::io::Result<()>,
    ) -> Result<String, String> {
        let words = report.text.replace("\r\n", "\n").replace('\r', "\n");
        let words = text::cut(words.trim(), TEXT_MAX).trim_end().to_string();
        if words.is_empty() {
            return Err("Напишите, что случилось: без этого обращение не отправить.".into());
        }
        if self.in_last_hour() >= PER_HOUR {
            return Err("За последний час обращений уже много. Попробуйте позже.".into());
        }
        let contact = text::one_line(&report.contact, CONTACT_MAX);
        let id = files::uuid();
        let dir = self.root.join(&id);
        let made = self.fill(&dir, report).and_then(|attached| {
            let now = files::now_ms();
            about.insert(
                "files".into(),
                json!(attached.iter().map(|file| &file.name).collect::<Vec<_>>()),
            );
            let body = json!({
                "schema": SCHEMA,
                "v": 1,
                "id": id,
                "installId": self.install_id,
                "app": { "name": APP_NAME, "version": self.version },
                "os": self.os,
                "mode": "editor",
                "text": words,
                "contact": (!contact.is_empty()).then_some(contact),
                "sentAt": files::iso(now),
                "context": about,
            });
            files::write_json(&dir.join("issue.json"), &body)?;
            let mut item = Item::new(KIND, Method::PUT, format!("{}issues/{id}", api::API_PREFIX), body);
            item.id.clone_from(&id);
            item.created_ms = now;
            item.files = attached;
            enqueue(&item)
        });
        if let Err(why) = made {
            let _ = std::fs::remove_dir_all(&dir);
            return Err(format!("Обращение не сохраняется на диск: {why}"));
        }
        Ok(id)
    }

    /// Положить вложения в папку обращения.
    fn fill(&self, dir: &Path, report: &Report) -> std::io::Result<Vec<Attachment>> {
        std::fs::create_dir_all(dir)?;
        let mut attached = Vec::new();
        let mut put = |name: &str, data: &[u8], content_type: &str| {
            if data.is_empty() {
                return Ok(());
            }
            let path = dir.join(name);
            std::fs::write(&path, data)?;
            attached.push(Attachment {
                name: name.to_string(),
                path,
                content_type: content_type.to_string(),
            });
            Ok::<(), std::io::Error>(())
        };
        if report.journal {
            put("journal.jsonl", &self.journal_bytes(), "application/x-ndjson")?;
        }
        if report.log {
            for (file, name) in self.log_files() {
                put(&name, &tail(&file, LOG_MAX), "text/plain; charset=utf-8")?;
            }
        }
        Ok(attached)
    }

    /// Папки обращений: номер и сколько миллисекунд назад её тронули.
    fn folders(&self) -> Vec<(String, i64)> {
        files::names(&self.root)
            .into_iter()
            .filter(|name| files::is_uuid(name))
            .filter_map(|name| {
                let age = files::age_ms(&self.root.join(&name).join("issue.json"))?;
                Some((name, age))
            })
            .collect()
    }

    fn in_last_hour(&self) -> usize {
        let hour = Duration::from_secs(3600).as_millis() as i64;
        self.folders().iter().filter(|(_, age)| *age < hour).count()
    }

    /// Чем кончилось обращение. Это видно по очереди: в ней и номер, как только сайт принял текст.
    pub fn sent(&self, outbox: &Path, id: &str) -> Sent {
        match outbox::status(outbox, id) {
            Some(Status::Pending { response }) => Sent::Queued {
                number: number(&response),
            },
            Some(Status::Sent { response, .. }) => Sent::Sent {
                number: number(&response),
            },
            Some(Status::Failed { error }) if error.is_empty() => {
                Sent::Failed("MChat не принял обращение".into())
            }
            Some(Status::Failed { error }) => Sent::Failed(error),
            None => Sent::Unknown,
        }
    }

    /// Убрать старые папки обращений. Те, что ещё ждут отправки, остаются.
    pub fn prune(&self, outbox: &Path) {
        for (id, age) in self.folders() {
            let waiting = matches!(outbox::status(outbox, &id), Some(Status::Pending { .. }));
            if age > KEEP_DAYS * DAY_MS && !waiting {
                let _ = std::fs::remove_dir_all(self.root.join(id));
            }
        }
    }

    /// Сохранить обращение папкой в `target`: все файлы и «обращение.txt», который читается без
    /// программы. Возвращает путь к папке.
    pub fn save(&self, id: &str, target: &Path) -> Result<PathBuf, String> {
        use chrono::TimeZone;
        let from = self.root.join(id);
        let body = files::is_uuid(id)
            .then(|| files::read_json(&from.join("issue.json")).ok().flatten())
            .flatten()
            .ok_or("Обращения уже нет на компьютере. Напишите его ещё раз.")?;
        let on_disk = |e: std::io::Error| format!("Обращение не сохраняется: {e}");
        let stamp = chrono::Local::now().format("%Y-%m-%d %H-%M");
        let mut folder = target.join(format!("MixPilot Studio обращение {stamp}"));
        let mut copy = 2;
        while folder.exists() {
            folder = target.join(format!("MixPilot Studio обращение {stamp} ({copy})"));
            copy += 1;
        }
        std::fs::create_dir_all(&folder).map_err(on_disk)?;
        let names = files::names(&from);
        for name in &names {
            std::fs::copy(from.join(name), folder.join(name)).map_err(on_disk)?;
        }
        let word = |name: &str, max: usize| text::line(body.get(name), max);
        let when = files::parse_iso(&word("sentAt", 40))
            .and_then(|ms| chrono::Local.timestamp_millis_opt(ms).single())
            .map_or_else(String::new, |at| at.format("%d.%m.%Y %H:%M").to_string());
        let version = body.get("app").and_then(|app| app.get("version"));
        let mut lines = vec![
            "Обращение из MixPilot Studio («Сообщить о проблеме»)".to_string(),
            String::new(),
            format!("Когда: {when}"),
            format!("MixPilot Studio {} · {}", text::line(version, 40), word("os", 80)),
            format!("Номер установки: {}", word("installId", 40)),
            format!("Номер обращения: {id}"),
        ];
        let contact = word("contact", CONTACT_MAX);
        if !contact.is_empty() {
            lines.push(format!("Как связаться: {contact}"));
        }
        let words = body.get("text").and_then(Value::as_str).unwrap_or("");
        lines.extend(["".into(), "Что случилось:".into()]);
        lines.extend(words.lines().map(String::from));
        lines.extend(["".into(), "Файлы в этой папке:".into()]);
        for name in &names {
            lines.push(format!("  {name} — {}", about_file(name)));
        }
        lines.extend([
            "".into(),
            "Эту папку можно переслать любым удобным способом: с другого компьютера, с телефона или на флешке.".into(),
            "Если на этом компьютере появится интернет, MixPilot Studio отправит обращение и сама.".into(),
            "".into(),
        ]);
        // метка UTF-8 — для Блокнота старых Windows
        std::fs::write(
            folder.join("обращение.txt"),
            format!("\u{feff}{}", lines.join("\r\n")),
        )
        .map_err(on_disk)?;
        Ok(folder)
    }
}

fn about_file(name: &str) -> &'static str {
    match name {
        "journal.jsonl" => "журнал работы программы за неделю, без имён и путей",
        "update-install.log" => "лог установки обновления",
        "issue.json" => "это же обращение в том виде, в каком его принимает MChat",
        name if log::is_log(name) => "текстовый лог программы, в нём бывают имена и пути к папкам",
        _ => "вложение",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn issues(dir: &Path) -> Issues {
        Issues::new(
            dir,
            &dir.join("logs/events"),
            &dir.join("logs"),
            &dir.join("update"),
            "3f2a6c1e-8f0b-4d57-9a3e-0c1d2e3f4a5b",
            "0.2.0",
            "Windows 11 Pro (10.0.26100)",
        )
    }

    fn write(file: PathBuf, text: &str) {
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, text).unwrap();
    }

    #[test]
    fn a_report_takes_the_journal_and_the_logs() {
        let dir = files::scratch("issue");
        let issues = issues(&dir);
        assert_eq!(issues.parts(), []);
        let day = |ago: i64| files::utc_day(files::now_ms() - ago * DAY_MS);
        write(
            dir.join(format!("logs/events/editor-{}.jsonl", day(1))),
            "{\"a\":1}",
        );
        write(
            dir.join(format!("logs/events/editor-{}.jsonl", day(0))),
            "{\"data\":{\"a\":2,\"text\":\"Поёт Мария\"}}\n",
        );
        write(
            dir.join(format!("logs/events/editor-{}.jsonl", day(9))),
            "старое\n",
        );
        for name in [
            "studio-2026-12-01.log",
            "studio-2026-12-02.log",
            "studio-2026-12-03.log",
        ] {
            write(dir.join("logs").join(name), name);
        }
        write(dir.join("update/install.log"), "установка");
        let names: Vec<String> = issues.parts().into_iter().map(|part| part.name).collect();
        assert_eq!(
            names,
            [
                "journal.jsonl",
                "studio-2026-12-03.log",
                "studio-2026-12-02.log",
                "update-install.log"
            ]
        );
        let queued = std::cell::RefCell::new(None);
        let report = Report {
            text: "  Нет звука\r\nв уроке  ".into(),
            contact: "почта".into(),
            journal: true,
            log: false,
        };
        let id = issues
            .create(&report, Map::new(), |item| {
                *queued.borrow_mut() = Some(item.clone());
                Ok(())
            })
            .unwrap();
        let item = queued.borrow_mut().take().unwrap();
        assert_eq!(item.id, id);
        assert_eq!(item.path, format!("/api/mixpilot/v1/issues/{id}"));
        assert_eq!(item.user_id, None);
        assert_eq!(item.body["text"], "Нет звука\nв уроке");
        assert_eq!(item.body["app"]["name"], "mixpilot-editor");
        assert_eq!(item.body["mode"], "editor");
        assert_eq!(item.body["context"]["files"], json!(["journal.jsonl"]));
        assert_eq!(item.files.len(), 1);
        // события всех дней подряд, каждое своей строкой и без слов человека
        assert_eq!(
            std::fs::read_to_string(&item.files[0].path).unwrap(),
            "{\"a\":1}\n{\"data\":{\"a\":2}}\n"
        );
        let folder = issues.save(&id, &dir.join("стол")).unwrap();
        let words = std::fs::read_to_string(folder.join("обращение.txt")).unwrap();
        assert!(words.contains("Как связаться: почта"), "{words}");
        assert!(words.contains("Нет звука\r\nв уроке"), "{words}");
        assert!(folder.join("journal.jsonl").exists());
        // вторая папка в ту же минуту ложится рядом
        assert_ne!(issues.save(&id, &dir.join("стол")).unwrap(), folder);
        assert!(issues.save("../../x", &dir).is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn an_empty_or_a_failed_report_leaves_nothing() {
        let dir = files::scratch("issue-empty");
        let issues = issues(&dir);
        let report = |text: &str| Report {
            text: text.into(),
            ..Report::default()
        };
        assert!(issues.create(&report("  \n "), Map::new(), |_| Ok(())).is_err());
        let full = || std::io::Error::new(std::io::ErrorKind::StorageFull, "диск полон");
        let refused = issues.create(&report("текст"), Map::new(), |_| Err(full()));
        assert!(refused.unwrap_err().contains("диск полон"));
        assert!(files::names(&dir.join("issues")).is_empty());
        for _ in 0..PER_HOUR {
            issues.create(&report("текст"), Map::new(), |_| Ok(())).unwrap();
        }
        assert!(issues.create(&report("текст"), Map::new(), |_| Ok(())).is_err());
        assert_eq!(issues.sent(&dir.join("outbox"), &files::uuid()), Sent::Unknown);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_long_log_keeps_its_end() {
        let dir = files::scratch("issue-tail");
        let file = dir.join("a.log");
        std::fs::write(&file, "первая\nвторая\nтретья\n").unwrap();
        assert_eq!(String::from_utf8(tail(&file, 30)).unwrap(), "вторая\nтретья\n");
        assert_eq!(
            String::from_utf8(tail(&file, 1000)).unwrap(),
            "первая\nвторая\nтретья\n"
        );
        assert!(tail(&dir.join("нет"), 10).is_empty());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
