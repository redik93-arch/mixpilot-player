//! Папка данных MixPilot: кто вошёл через MChat, номер установки, настройки, очередь отправки.
//!
//! Редактору сеть не нужна. Он читает то, что записало приложение MixPilot (кто вошёл, номер
//! установки, PIN преподавателя), и кладёт итог урока в общую очередь; отправляет её приложение.
//! Договор описан в репозитории MixPilot: `docs/mchat.md` («Редактор на Rust») и `docs/outbox.md`.
//! Файлы `*.token` редактор не читает.

use crate::report::write_whole;
use crate::session::safe_name;
use crate::stamp;
use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};

/// Метка UTF-8 в начале файла: её оставляет Блокнот старых Windows.
fn without_bom(text: &str) -> &str {
    text.strip_prefix('\u{feff}').unwrap_or(text)
}

/// Подставить переменные окружения вида `%ProgramData%`; неизвестные остаются как есть.
fn expand_env(text: &str, env: &dyn Fn(&str) -> Option<String>) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(open) = rest.find('%') {
        out.push_str(&rest[..open]);
        let after = &rest[open + 1..];
        match after.find('%') {
            Some(close) if close > 0 => {
                let name = &after[..close];
                match env(name).or_else(|| env(&name.to_uppercase())) {
                    Some(value) => out.push_str(&value),
                    None => {
                        out.push('%');
                        out.push_str(name);
                        out.push('%');
                    }
                }
                rest = &after[close + 1..];
            }
            _ => {
                out.push('%');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

/// Где лежит папка данных MixPilot.
///
/// По порядку: названная явно (ключ `--data`), переменная `MIXPILOT_DATA`, файл `MixPilot.data`
/// рядом с программой или выше (его кладёт установщик рядом с `MixPilot.cmd`; редактор лежит
/// в подпапке). `None` — редактор запущен сам по себе, без MixPilot.
pub fn find_data_root(
    explicit: Option<&Path>,
    env: &dyn Fn(&str) -> Option<String>,
    program_dir: Option<&Path>,
) -> Option<PathBuf> {
    if let Some(path) = explicit {
        return Some(path.to_path_buf());
    }
    if let Some(value) = env("MIXPILOT_DATA").filter(|value| !value.trim().is_empty()) {
        return Some(PathBuf::from(expand_env(value.trim(), env)));
    }
    let mut dir = program_dir;
    for _ in 0..4 {
        let here = dir?;
        if let Ok(text) = std::fs::read_to_string(here.join("MixPilot.data")) {
            let named = without_bom(&text).trim();
            if !named.is_empty() {
                return Some(PathBuf::from(expand_env(named, env)));
            }
        }
        dir = here.parent();
    }
    None
}

// ---------------------------------------------------------------- кто вошёл

/// Ученик, вошедший в MixPilot через MChat.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Student {
    pub user_id: String,
    /// Как человека называет MChat: имя для отчёта.
    pub display_name: String,
    /// Имя папки ученика в `students`.
    pub folder: String,
    /// Подтвердил код в этом запуске MixPilot, а не выбран из списка.
    pub fresh: bool,
}

impl Student {
    /// Пометка для итога урока: `fresh` или `remembered`.
    pub fn identity(&self) -> &'static str {
        if self.fresh {
            "fresh"
        } else {
            "remembered"
        }
    }
}

/// Номер человека или компьютера в MChat: только буквы, цифры, дефис и подчёркивание.
fn is_account_id(text: &str) -> bool {
    (1..=64).contains(&text.len())
        && text
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

/// Номер элемента очереди: от 8 до 64 латинских букв, цифр, `-` и `_`, первым идёт буква или цифра.
/// Он же имя файла элемента.
fn is_item_id(text: &str) -> bool {
    text.len() >= 8 && is_account_id(text) && text.as_bytes()[0].is_ascii_alphanumeric()
}

/// Строка из файла входа: управляющие знаки — пробелами, края обрезаны, не длиннее `max` знаков.
fn clean(value: Option<&Value>, max: usize) -> String {
    let Some(text) = value.and_then(Value::as_str) else {
        return String::new();
    };
    let mut out = String::new();
    let mut last_control = false;
    for c in text.chars() {
        let control = c < ' ' || c == '\u{7f}';
        if !control {
            out.push(c);
        } else if !last_control {
            out.push(' ');
        }
        last_control = control;
    }
    out.trim().chars().take(max).collect()
}

/// Имя папки из имени человека; пустое, если в имени нет ничего годного.
fn folder_name(text: &str) -> String {
    if text.trim_matches([' ', '.']).is_empty() {
        String::new()
    } else {
        safe_name(text)
    }
}

fn same_folder(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

/// Свободное имя папки: имя человека, а если оно занято другим — с хвостом из его номера.
fn free_folder(display_name: &str, user_id: &str, others: &[Student]) -> String {
    let base = safe_name(display_name);
    let taken = |name: &str| {
        others
            .iter()
            .any(|other| other.user_id != user_id && same_folder(&other.folder, name))
    };
    if !taken(&base) {
        return base;
    }
    let tail: String = user_id.chars().filter(char::is_ascii_alphanumeric).collect();
    for n in (6..=tail.len()).step_by(2) {
        let name = format!("{base} {}", &tail[..n]);
        if !taken(&name) {
            return name;
        }
    }
    format!("{base} {tail}")
}

/// Кто сейчас вошёл, по тексту `account.json`. `Ok(None)` — никто.
///
/// Файл читается так же, как его читает приложение: негодные и повторные профили пропускаются,
/// папка без имени или занятая другим подбирается тем же правилом, что при входе.
pub fn parse_account(text: &str) -> Result<Option<Student>, String> {
    let raw: Value =
        serde_json::from_str(without_bom(text)).map_err(|e| format!("файл входа не читается: {e}"))?;
    let Some(list) = raw.get("profiles").and_then(Value::as_array) else {
        return Err("файл входа не читается: в нём нет списка учеников".into());
    };
    let mut profiles: Vec<Student> = Vec::new();
    for profile in list {
        let Some(user_id) = profile.get("userId").and_then(Value::as_str) else {
            continue;
        };
        if !is_account_id(user_id) || profiles.iter().any(|known| known.user_id == user_id) {
            continue;
        }
        let display_name = match clean(profile.get("displayName"), 80) {
            name if name.is_empty() => "Без имени".to_string(),
            name => name,
        };
        let kept = folder_name(&clean(profile.get("folder"), 80));
        let folder = if !kept.is_empty() && !profiles.iter().any(|known| same_folder(&known.folder, &kept)) {
            kept
        } else {
            free_folder(&display_name, user_id, &profiles)
        };
        profiles.push(Student {
            user_id: user_id.to_string(),
            display_name,
            folder,
            fresh: false,
        });
    }
    let Some(active) = raw.get("active").and_then(Value::as_str) else {
        return Ok(None);
    };
    let fresh = raw.get("activeBy").and_then(Value::as_str) == Some("link");
    Ok(profiles
        .into_iter()
        .find(|profile| profile.user_id == active)
        .map(|profile| Student { fresh, ..profile }))
}

/// Кто сейчас вошёл в MixPilot. Файла нет — никто не входил.
pub fn read_account(data: &Path) -> Result<Option<Student>, String> {
    match std::fs::read_to_string(data.join("account").join("account.json")) {
        Ok(text) => parse_account(&text),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("файл входа не читается: {e}")),
    }
}

// ---------------------------------------------------------------- номер установки

fn is_uuid(text: &str) -> bool {
    text.len() == 36
        && text.bytes().enumerate().all(|(k, b)| match k {
            8 | 13 | 18 | 23 => b == b'-',
            _ => b.is_ascii_hexdigit(),
        })
}

/// Номер установки из текста `install.json`.
pub fn parse_install(text: &str) -> Option<String> {
    let raw: Value = serde_json::from_str(without_bom(text)).ok()?;
    let id = raw.get("id")?.as_str()?;
    is_uuid(id).then(|| id.to_lowercase())
}

/// Номер этой установки MixPilot. Создаёт его только приложение: редактор номер лишь читает.
pub fn read_install(data: &Path) -> Option<String> {
    parse_install(&std::fs::read_to_string(data.join("install.json")).ok()?)
}

// ---------------------------------------------------------------- настройки

/// Что редактору нужно из `config.json` MixPilot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DataConfig {
    /// PIN преподавателя: пропуск шага и запись решения. `None` — без PIN.
    pub teacher_pin: Option<String>,
    /// Папка с результатами учеников.
    pub students_dir: PathBuf,
}

/// Настройки по тексту `config.json` (`None` — файла нет). Переменные окружения
/// `MIXPILOT_TEACHER_PIN` и `MIXPILOT_STUDENTS` действуют поверх файла.
pub fn parse_config(
    data: &Path,
    text: Option<&str>,
    env: &dyn Fn(&str) -> Option<String>,
) -> Result<DataConfig, String> {
    let raw: Value = match text {
        Some(text) => {
            serde_json::from_str(without_bom(text)).map_err(|e| format!("config.json не читается: {e}"))?
        }
        None => Value::Null,
    };
    // PIN в файле может быть числом; пустой — без PIN. Что-то иное — ошибка, а не «PIN нет»:
    // опечатка в настройках не должна открывать действия преподавателя
    let mut teacher_pin = match raw.get("teacherPin") {
        None | Some(Value::Null) => None,
        Some(Value::String(pin)) => Some(pin.trim().to_string()),
        Some(Value::Number(pin)) => Some(match pin.as_f64() {
            Some(whole) if pin.as_i64().is_none() && pin.as_u64().is_none() && whole.fract() == 0.0 => {
                format!("{whole:.0}")
            }
            _ => pin.to_string(),
        }),
        Some(_) => return Err("config.json: teacherPin должен быть строкой или числом".into()),
    };
    if let Some(pin) = env("MIXPILOT_TEACHER_PIN") {
        teacher_pin = Some(pin.trim().to_string());
    }
    let mut students_dir = match raw.get("studentsDir").and_then(Value::as_str) {
        Some(dir) if !dir.is_empty() => data.join(dir),
        _ => data.join("students"),
    };
    if let Some(dir) = env("MIXPILOT_STUDENTS").filter(|dir| !dir.trim().is_empty()) {
        students_dir = std::path::absolute(dir.trim()).unwrap_or_else(|_| PathBuf::from(dir.trim()));
    }
    Ok(DataConfig {
        teacher_pin: teacher_pin.filter(|pin| !pin.is_empty()),
        students_dir,
    })
}

/// Настройки MixPilot из папки данных. Файла нет — всё по умолчанию. Файл есть, но не читается, —
/// ошибка: иначе испорченный файл молча снял бы PIN преподавателя.
pub fn read_config(data: &Path, env: &dyn Fn(&str) -> Option<String>) -> Result<DataConfig, String> {
    match std::fs::read_to_string(data.join("config.json")) {
        Ok(text) => parse_config(data, Some(&text), env),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => parse_config(data, None, env),
        Err(e) => Err(format!("config.json не читается: {e}")),
    }
}

// ---------------------------------------------------------------- итог урока

/// Адрес приёма итогов в MChat: `PUT <RESULTS_PATH>/<id>`.
pub const RESULTS_PATH: &str = "/api/mixpilot/v1/results";

/// Как редактор называет себя в итоге урока.
pub const APP_NAME: &str = "mixpilot-editor";

/// Что итог урока берёт не из сводки.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResultContext<'a> {
    /// UUID итога: один на занятие. Отчёт переписан (тест после урока) — итог уходит снова с ним же.
    pub id: &'a str,
    /// Номер записи этого итога: 1, 2, … MChat оставляет запись с большим номером.
    pub seq: u32,
    pub install_id: &'a str,
    pub app_version: &'a str,
    /// `fresh` или `remembered`: как ученик вошёл, когда урок начинался.
    pub identity: &'a str,
    /// Отпечаток файла урока.
    pub lesson_rev: &'a str,
    /// Когда урок закончился, миллисекунды от 1970 года.
    pub finished_ms: i64,
}

fn text_of(value: Option<&Value>, max: usize) -> String {
    value
        .and_then(Value::as_str)
        .map(|text| text.trim().chars().take(max).collect())
        .unwrap_or_default()
}

fn text_or_null(text: String) -> Value {
    if text.is_empty() {
        Value::Null
    } else {
        Value::String(text)
    }
}

fn whole(value: Option<&Value>) -> u64 {
    match value.and_then(Value::as_f64) {
        Some(number) if number.is_finite() && number >= 0.0 => number.round() as u64,
        _ => 0,
    }
}

/// Запись `mixpilot.result` версии 1 из сводки урока (`report::summary`).
///
/// Итог — заявление программы, а не доказательство: зачёт считает MChat по своим правилам.
/// В запись сводка идёт без имени ученика (MChat знает его по токену) и без путей этого компьютера.
pub fn result_record(summary: &Value, ctx: &ResultContext) -> Result<Value, String> {
    let Some(fields) = summary.as_object() else {
        return Err("итог урока: сводка не читается".into());
    };
    let lesson_id = text_of(fields.get("lesson"), 120);
    if lesson_id.is_empty() {
        return Err("итог урока: в сводке нет урока".into());
    }
    let Some(counts) = fields.get("counts").and_then(Value::as_object) else {
        return Err("итог урока: в сводке нет счёта проверок".into());
    };
    if !is_uuid(ctx.id) {
        return Err("итог урока: номер итога должен быть UUID".into());
    }
    if ctx.seq < 1 {
        return Err("итог урока: записи нумеруются с единицы".into());
    }
    let install_id: String = ctx.install_id.trim().chars().take(64).collect();
    if install_id.is_empty() {
        return Err("итог урока: нет номера установки MixPilot".into());
    }
    let counts = json!({
        "ok": whole(counts.get("ok")),
        "fail": whole(counts.get("fail")),
        "warn": whole(counts.get("warn")),
        "skipped": whole(counts.get("skipped")),
        "total": whole(counts.get("total")),
    });
    let mode = match text_of(fields.get("mode"), 32) {
        mode if mode.is_empty() => "editor".to_string(),
        mode => mode,
    };
    let title = match text_of(fields.get("title"), 200) {
        title if title.is_empty() => lesson_id.clone(),
        title => title,
    };
    let version: String = ctx.app_version.trim().chars().take(40).collect();

    let mut public: Map<String, Value> = fields.clone();
    public.remove("student");
    if let Some(Value::Object(result)) = public.get_mut("result") {
        if let Some(Value::String(file)) = result.get_mut("file") {
            *file = file.rsplit(['/', '\\']).next().unwrap_or_default().to_string();
        }
    }

    Ok(json!({
        "schema": "mixpilot.result",
        "v": 1,
        "id": ctx.id.to_lowercase(),
        "seq": ctx.seq,
        "installId": install_id,
        "app": { "name": APP_NAME, "version": if version.is_empty() { "?".to_string() } else { version } },
        "identity": if ctx.identity == "fresh" { "fresh" } else { "remembered" },
        "course": "editor",
        "setup": "editor",
        "lesson": {
            "id": lesson_id,
            "title": title,
            "module": text_or_null(text_of(fields.get("module"), 200)),
            "rev": text_or_null(ctx.lesson_rev.trim().to_string()),
        },
        "mode": mode,
        "regime": text_or_null(text_of(fields.get("regime"), 32)),
        "startedAt": fields.get("startedAt").and_then(Value::as_str),
        "finishedAt": stamp::iso(ctx.finished_ms),
        "finished": fields.get("completed").and_then(Value::as_bool).unwrap_or(false),
        "counts": counts,
        "summary": public,
    }))
}

/// Элемент очереди отправки с итогом урока. У элемента свой номер: один итог может уйти дважды
/// (записи 1, 2, …), и второй не должен затереть первый, пока тот в пути.
pub fn outbox_item(record: &Value, user_id: &str, item_id: &str, created_ms: i64) -> Result<Value, String> {
    let Some(result_id) = record.get("id").and_then(Value::as_str).filter(|id| is_uuid(id)) else {
        return Err("очередь отправки: у итога нет номера".into());
    };
    if !is_account_id(user_id) {
        return Err("очередь отправки: номер ученика в MChat не годится".into());
    }
    if !is_item_id(item_id) {
        return Err("очередь отправки: номер элемента — от 8 до 64 латинских букв, цифр, «-» и «_»".into());
    }
    Ok(json!({
        "v": 1,
        "id": item_id,
        "kind": "result",
        "createdAt": stamp::iso(created_ms),
        "userId": user_id,
        "method": "PUT",
        "path": format!("{RESULTS_PATH}/{result_id}"),
        "body": record,
        "files": [],
    }))
}

/// Положить элемент в очередь отправки: файл появляется на месте сразу целиком, иначе приложение
/// могло бы прочитать половину. Возвращает путь файла.
pub fn enqueue(data: &Path, item: &Value) -> Result<PathBuf, String> {
    let Some(id) = item.get("id").and_then(Value::as_str) else {
        return Err("очередь отправки: у элемента нет номера".into());
    };
    if !is_item_id(id) {
        return Err("очередь отправки: номер элемента не годится для имени файла".into());
    }
    let dir = data.join("outbox");
    std::fs::create_dir_all(&dir)
        .map_err(|e| format!("очередь отправки: папка {} не создаётся: {e}", dir.display()))?;
    let file = dir.join(format!("{id}.json"));
    let text = serde_json::to_string_pretty(item).map_err(|e| format!("очередь отправки: {e}"))?;
    write_whole(&file, text.as_bytes())
        .map_err(|e| format!("очередь отправки: файл {} не записан: {e}", file.display()))?;
    Ok(file)
}

/// Итог одного занятия на пути в MChat: его номер и сколько записей уже ушло.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResultTrack {
    pub id: String,
    pub seq: u32,
}

impl ResultTrack {
    /// Новый итог: номер выдаётся в начале занятия и больше не меняется.
    pub fn new() -> ResultTrack {
        ResultTrack {
            id: stamp::new_id(),
            seq: 0,
        }
    }
}

impl Default for ResultTrack {
    fn default() -> ResultTrack {
        ResultTrack::new()
    }
}

/// Кто занимается и откуда: всё, что нужно, чтобы итог урока встал в очередь.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sender {
    /// Папка данных MixPilot.
    pub data: PathBuf,
    pub user_id: String,
    pub identity: &'static str,
    pub install_id: String,
    pub app_version: String,
}

impl Sender {
    /// Поставить итог урока в очередь: следующая запись того же итога. Возвращает файл элемента.
    pub fn send(
        &self,
        summary: &Value,
        lesson_rev: &str,
        finished_ms: i64,
        track: &mut ResultTrack,
        now_ms: i64,
    ) -> Result<PathBuf, String> {
        let ctx = ResultContext {
            id: &track.id,
            seq: track.seq + 1,
            install_id: &self.install_id,
            app_version: &self.app_version,
            identity: self.identity,
            lesson_rev,
            finished_ms,
        };
        let record = result_record(summary, &ctx)?;
        let item = outbox_item(&record, &self.user_id, &stamp::new_id(), now_ms)?;
        let file = enqueue(&self.data, &item)?;
        track.seq += 1;
        Ok(file)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn variables_of_windows_are_filled_in() {
        let env = |name: &str| match name {
            "ProgramData" => Some(r"C:\ProgramData".to_string()),
            "APPDATA" => Some(r"C:\Users\ivan\AppData\Roaming".to_string()),
            _ => None,
        };
        assert_eq!(
            expand_env(r"%ProgramData%\MixPilot", &env),
            r"C:\ProgramData\MixPilot"
        );
        assert_eq!(
            expand_env(r"%AppData%\x", &env),
            r"C:\Users\ivan\AppData\Roaming\x"
        );
        assert_eq!(
            expand_env(r"%Nope%\x и 100% верно", &env),
            r"%Nope%\x и 100% верно"
        );
        assert_eq!(expand_env("%%", &env), "%%");
        assert_eq!(expand_env("без переменных", &env), "без переменных");
    }

    #[test]
    fn ids_are_told_from_other_text() {
        assert!(is_uuid("3f2a6c1e-8f0b-4d57-9a3e-0c1d2e3f4a5b"));
        assert!(is_uuid("3F2A6C1E-8F0B-4D57-9A3E-0C1D2E3F4A5B"));
        assert!(!is_uuid("3f2a6c1e8f0b4d579a3e0c1d2e3f4a5b"));
        assert!(!is_uuid("3f2a6c1e-8f0b-4d57-9a3e-0c1d2e3f4a5g"));
        assert!(!is_uuid("3f2a6c1e-8f0b-4d57-9a3e-0c1d2e3f4a5b0"));
        assert!(is_account_id("cm4x1a2b3c"));
        assert!(is_account_id("a-b_C9"));
        assert!(!is_account_id(""));
        assert!(!is_account_id("../x"));
        assert!(!is_account_id("имя"));
        assert!(!is_account_id(&"a".repeat(65)));
        assert!(is_item_id("0b7c1f0e-6a54-4c0e-9d0a-2f3b8a1c9e77"));
        assert!(is_item_id("abcdefgh"));
        assert!(!is_item_id("abcdefg"));
        assert!(!is_item_id("-bcdefgh"));
        assert!(!is_item_id("abc/efgh"));
    }
}
