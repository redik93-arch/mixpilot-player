//! Чем кончались занятия человека: по сводкам, которые урок кладёт рядом с отчётом.
//!
//! Своего хранилища у начального экрана нет. Папка ученика и есть то, что было: отчёт удалили —
//! занятия нет и на экране. Правило «пройдено» — то же, что у сайта: урок доведён до конца, и ни
//! одна проверка не провалена.
//!
//! До отдельной Studio уроки «Звукоредактора» открывал MixPilot, и занятия оставались в его папках.
//! Они не пропали: Studio читает и их, а меняет и пишет только своё ([`Earlier`]).

use mixpilot_mchat::files;
use serde_json::Value;
use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};

/// Конец имени файла сводки.
const SUMMARY: &str = ".summary.json";

/// Одно занятие.
#[derive(Debug, Clone, PartialEq)]
pub struct Attempt {
    /// Когда началось, миллисекунды от 1970 года.
    pub started_ms: i64,
    /// Урок доведён до конца.
    pub completed: bool,
    /// Доведён до конца, и проваленных проверок нет.
    pub passed: bool,
    /// Режим словом программы: `learn`, `practice`, `exam`.
    pub regime: String,
    pub ok: u64,
    pub total: u64,
    /// Страница отчёта, если она на месте.
    pub report: Option<PathBuf>,
}

/// Занятия человека по урокам, новые первыми.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Results {
    lessons: HashMap<String, Vec<Attempt>>,
}

fn attempt(file: &Path) -> Option<(String, Attempt)> {
    let summary = files::read_json(file).ok()??;
    let lesson = summary.get("lesson")?.as_str()?.to_string();
    let count = |key: &str| {
        summary
            .pointer(&format!("/counts/{key}"))
            .and_then(Value::as_u64)
            .unwrap_or(0)
    };
    let completed = summary.get("completed").and_then(Value::as_bool)?;
    let name = file.file_name()?.to_str()?.strip_suffix(SUMMARY)?;
    let report = file.with_file_name(format!("{name}.html"));
    let text = |key: &str| summary.get(key).and_then(Value::as_str).unwrap_or_default();
    Some((
        lesson,
        Attempt {
            started_ms: files::parse_iso(text("startedAt")).unwrap_or(0),
            completed,
            passed: completed && count("fail") == 0,
            regime: text("regime").to_string(),
            ok: count("ok"),
            total: count("total"),
            report: report.is_file().then_some(report),
        },
    ))
}

/// Где MixPilot на этом же компьютере хранит занятия учеников.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Earlier {
    /// Папка данных MixPilot: в ней список тех, кто в него входил.
    pub data: PathBuf,
    /// Папка работ и отчётов.
    pub students: PathBuf,
}

impl Earlier {
    /// Папка этого человека у MixPilot. Как она называется, знает только его список вошедших: с
    /// именем в MChat она может не совпадать.
    pub fn of(&self, user_id: &str) -> Option<PathBuf> {
        let people = files::read_json(&self.data.join("account").join("account.json")).ok()??;
        let person = people
            .get("profiles")?
            .as_array()?
            .iter()
            .find(|person| person.get("userId").and_then(Value::as_str) == Some(user_id))?;
        let folder = person.get("folder")?.as_str()?;
        // одно имя папки, а не путь наружу
        let mut parts = Path::new(folder).components();
        let plain = matches!(parts.next(), Some(Component::Normal(_))) && parts.next().is_none();
        plain.then(|| self.students.join(folder))
    }
}

impl Results {
    /// Прочитать занятия из папок ученика. Папки нет — человек в ней не занимался.
    pub fn read(dirs: &[PathBuf]) -> Results {
        let mut lessons: HashMap<String, Vec<Attempt>> = HashMap::new();
        for dir in dirs {
            for name in files::names(dir) {
                // сводки уроков MixPilot лежат так же, но кончаются иначе: у уроков редактора — «_editor»
                if !name.ends_with(&format!("_editor{SUMMARY}")) {
                    continue;
                }
                if let Some((lesson, attempt)) = attempt(&dir.join(name)) {
                    lessons.entry(lesson).or_default().push(attempt);
                }
            }
        }
        for attempts in lessons.values_mut() {
            attempts.sort_by_key(|attempt| std::cmp::Reverse(attempt.started_ms));
        }
        Results { lessons }
    }

    /// Занятия по уроку, новые первыми.
    pub fn of(&self, lesson: &str) -> &[Attempt] {
        self.lessons.get(lesson).map(Vec::as_slice).unwrap_or_default()
    }

    pub fn last(&self, lesson: &str) -> Option<&Attempt> {
        self.of(lesson).first()
    }

    /// Хотя бы одно занятие по уроку пройдено.
    pub fn passed(&self, lesson: &str) -> bool {
        self.of(lesson).iter().any(|attempt| attempt.passed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_folder_of_a_person_tells_what_was_done() {
        let dir = std::env::temp_dir().join(format!("mixpilot-studio-results-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(Results::read(&[dir.join("нет")]), Results::default());

        let write = |name: &str, started: &str, completed: bool, fail: u32| {
            let text = format!(
                r#"{{"lesson":"trim-01","startedAt":"{started}","completed":{completed},"regime":"learn",
                    "counts":{{"ok":5,"fail":{fail},"warn":1,"skipped":0,"total":7}}}}"#
            );
            std::fs::write(dir.join(format!("{name}.summary.json")), text).unwrap();
        };
        write(
            "2026-12-01T10-00_trim-01_editor",
            "2026-12-01T03:00:00.000Z",
            true,
            0,
        );
        write(
            "2026-12-03T10-00_trim-01_editor",
            "2026-12-03T03:00:00.000Z",
            false,
            0,
        );
        write(
            "2026-12-02T10-00_trim-01_editor",
            "2026-12-02T03:00:00.000Z",
            true,
            2,
        );
        std::fs::write(dir.join("2026-12-02T10-00_trim-01_editor.html"), "отчёт").unwrap();
        // чужое и испорченное не мешает
        write(
            "2026-12-04T10-00_trim-01_home",
            "2026-12-04T03:00:00.000Z",
            true,
            0,
        );
        std::fs::write(dir.join("2026-12-05T10-00_x_editor.summary.json"), "{").unwrap();

        let results = Results::read(std::slice::from_ref(&dir));
        let passed: Vec<(bool, bool)> = results
            .of("trim-01")
            .iter()
            .map(|attempt| (attempt.completed, attempt.passed))
            .collect();
        assert_eq!(passed, [(false, false), (true, false), (true, true)]);
        assert!(results.passed("trim-01"));
        let last = results.last("trim-01").unwrap();
        assert_eq!((last.ok, last.total, &last.report), (5, 7, &None));
        assert_eq!(
            results.of("trim-01")[1].report,
            Some(dir.join("2026-12-02T10-00_trim-01_editor.html"))
        );
        assert!(!results.passed("x") && results.last("x").is_none());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn mixpilot_knows_the_folder_of_a_person_by_the_account() {
        let dir = std::env::temp_dir().join(format!("mixpilot-studio-earlier-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let earlier = Earlier {
            data: dir.clone(),
            students: dir.join("students"),
        };
        // в MixPilot никто не входил
        assert_eq!(earlier.of("u1"), None);
        let account = dir.join("account");
        std::fs::create_dir_all(&account).unwrap();
        let people = |text: &str| std::fs::write(account.join("account.json"), text).unwrap();
        people(
            r#"{"v":1,"active":"u2","activeBy":"link","profiles":[
                {"userId":"u1","displayName":"Анна Петрова","folder":"Аня П"},
                {"userId":"u2","displayName":"Борис","folder":"../чужое"},
                {"userId":"u3","displayName":"Вера"},
                {"userId":"u4","displayName":"Глеб","folder":""}]}"#,
        );
        assert_eq!(earlier.of("u1"), Some(dir.join("students").join("Аня П")));
        for user in ["u2", "u3", "u4", "u5"] {
            assert_eq!(earlier.of(user), None, "{user}");
        }
        people("{");
        assert_eq!(earlier.of("u1"), None);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
