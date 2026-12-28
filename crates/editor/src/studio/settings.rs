//! Настройки Studio: где папка данных, с каким сайтом говорить, где уроки и записи.
//!
//! Обычно настраивать нечего: адреса и папки известны. Поверх них действует `config.json` из папки
//! данных, а поверх файла — переменные окружения: с ними программу проверяют на подставном сайте.
//!
//! | в `config.json` | переменная | что это |
//! | --- | --- | --- |
//! | `mchatUrl` | `MIXPILOT_STUDIO_MCHAT_URL` | адрес MChat; пустая строка — без него |
//! | `updateUrl` | `MIXPILOT_STUDIO_UPDATE_URL` | адрес `latest.json`; пустая строка — не обновляться |
//! | `mediaUrl` | `MIXPILOT_STUDIO_MEDIA_URL` | хранилище записей; пустая строка — не качать |
//! | `lessonsDir` | `MIXPILOT_STUDIO_LESSONS` | папка уроков; обычно `lessons` рядом с программой |
//! | `materialsDir` | `MIXPILOT_STUDIO_MATERIALS` | папка записей; обычно `Материалы` в папке данных |
//! | `studentsDir` | `MIXPILOT_STUDENTS` | работы и отчёты; обычно `students` в папке данных |
//! | `teacherPin` | `MIXPILOT_TEACHER_PIN` | PIN преподавателя |
//! | `sendJournal` | | галочка установщика: отправлять ли журнал работы |
//!
//! Папку данных называет `MIXPILOT_STUDIO_DATA`, без неё это `%LOCALAPPDATA%\MixPilot Studio`, а на Mac
//! `~/Library/Application Support/MixPilot Studio`.
//!
//! Рядом с установленной программой лежит `release.json` с версией выпуска: выпуск бывает и без
//! новой сборки программы, когда поменялись только уроки. В нём же, в `source`, код, из которого
//! собран выпуск; у пробы его нет.

use super::results::Earlier;
use mixpilot_editor_lesson::data;
use mixpilot_mchat::cloud;
use mixpilot_mchat::scrub::{Folder, Keep};
use mixpilot_mchat::update::{self, Build};
use mixpilot_mchat::{files, media};
use mixpilot_ui::os::Os;
use serde_json::Value;
use std::path::{Path, PathBuf};

const SITE: &str = "https://mchat-ai.com";
/// Где написано, какая версия последняя. У Mac свой файл: выпуски могут выходить не в один день.
const UPDATES: &str = if cfg!(target_os = "macos") {
    "https://mchat-ai.com/downloads/mixpilot-studio/latest-mac.json"
} else {
    "https://mchat-ai.com/downloads/mixpilot-studio/latest.json"
};
const STORAGE: &str = "https://s3.regru.cloud/mixpilot-media/";
/// Как называется папка данных.
const FOLDER: &str = "MixPilot Studio";
/// Папка решений преподавателя в папке данных.
const SOLUTIONS: &str = "solutions";
/// Версия выпуска, рядом с программой. Файл кладёт установщик.
const RELEASE: &str = "release.json";

/// Переменные окружения: тесты дают свои.
pub type Env<'a> = &'a dyn Fn(&str) -> Option<String>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Settings {
    /// Папка данных: кто входил, очередь, журнал, отчёты, записи.
    pub data: PathBuf,
    /// Какой это выпуск или проба; без установщика — версия самой сборки.
    pub build: Build,
    /// Адрес MChat. `None` — выключен в настройках.
    pub site: Option<String>,
    pub updates: Option<String>,
    pub storage: Option<String>,
    /// Папка уроков курса.
    pub lessons: PathBuf,
    /// Своя папка записей: сюда они скачиваются.
    pub recordings: PathBuf,
    /// Где записи уже могут лежать: у MixPilot на этом же компьютере и рядом с уроками.
    pub recordings_also: Vec<PathBuf>,
    /// Занятия, пройденные в MixPilot на этом же компьютере: до отдельной Studio уроки
    /// «Звукоредактора» открывал он. Их папки только читаются.
    pub earlier: Option<Earlier>,
    /// Папка работ и отчётов.
    pub students: PathBuf,
    /// Решения преподавателя, записанные на этом компьютере. Не в папке уроков: её обновление
    /// заменяет целиком.
    pub solutions: PathBuf,
    /// PIN преподавателя: свой или тот, что задан в MixPilot на этом компьютере.
    pub teacher_pin: Option<String>,
    /// Галочка установщика об отправке журнала. `None` — установщик не спрашивал.
    pub send_journal: Option<bool>,
    /// Папка самой программы.
    pub program: Option<PathBuf>,
    /// Что в настройках не так, но работать не мешает: это видно в логе.
    pub notes: Vec<String>,
}

/// Папка данных Studio на этом компьютере.
fn data_dir(os: Os, env: Env) -> Result<PathBuf, String> {
    let named = |name: &str| env(name).filter(|value| !value.trim().is_empty());
    if let Some(dir) = named("MIXPILOT_STUDIO_DATA") {
        let dir = PathBuf::from(dir.trim());
        return Ok(std::path::absolute(&dir).unwrap_or(dir));
    }
    let no_home = || "Не названа домашняя папка пользователя (HOME).".to_string();
    match os {
        Os::Windows => os
            .user_data(env)
            .map(|dir| dir.join(FOLDER))
            .ok_or_else(|| "Windows не назвал папку данных пользователя (LOCALAPPDATA).".to_string()),
        Os::MacOs => os.user_data(env).map(|dir| dir.join(FOLDER)).ok_or_else(no_home),
        Os::Unix => named("XDG_DATA_HOME")
            .map(PathBuf::from)
            .or_else(|| named("HOME").map(|home| Path::new(&home).join(".local").join("share")))
            .map(|dir| dir.join("mixpilot-studio"))
            .ok_or_else(no_home),
    }
}

/// Папка данных MixPilot, если он стоит на этом компьютере: у него те же записи и тот же PIN.
fn neighbour(os: Os, env: Env) -> Option<PathBuf> {
    let usual = || match os {
        Os::MacOs => os.user_data(env),
        _ => env("ProgramData").map(PathBuf::from),
    };
    data::find_data_root(None, env, None)
        .or_else(|| Some(usual()?.join("MixPilot")))
        .filter(|dir| dir.is_dir())
}

/// Выпуск или проба, которая стоит в папке `program`. `None` — её ставил не установщик.
fn release(program: &Path) -> Option<Build> {
    let release = files::read_json(&program.join(RELEASE)).ok()??;
    let version = release.get("version")?.as_str()?.trim();
    update::is_version(version).then(|| Build {
        version: version.to_string(),
        trial: release.get("source").and_then(Value::as_str).is_none(),
    })
}

/// `config.json` из папки `dir`. Файла нет — пустой.
fn config(dir: &Path) -> Result<Value, String> {
    let text = match std::fs::read_to_string(dir.join("config.json")) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Value::Null),
        Err(e) => return Err(format!("config.json не читается: {e}")),
    };
    let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
    serde_json::from_str(text).map_err(|e| format!("config.json не читается: {e}"))
}

/// Строка из настроек. Не строка — ошибка: опечатка не должна тихо менять работу программы.
fn words(config: &Value, key: &str) -> Result<Option<String>, String> {
    match config.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(text)) => Ok(Some(text.trim().to_string())),
        Some(_) => Err(format!("config.json: {key} должен быть строкой")),
    }
}

impl Settings {
    /// Прочитать настройки. `program` — папка программы, `version` — версия её сборки.
    pub fn read(env: Env, program: Option<&Path>, version: &str) -> Result<Settings, String> {
        let data = data_dir(Os::HERE, env)?;
        let raw = config(&data)?;
        let address = |key: &str, name: &str, usual: &str| -> Result<Option<String>, String> {
            let from_file = words(&raw, key)?;
            let address = env(name).or(from_file).unwrap_or_else(|| usual.to_string());
            Ok(Some(address.trim().to_string()).filter(|address| !address.is_empty()))
        };
        // папка из файла считается от папки данных, из переменной — от той, где запустили
        let folder = |key: &str, name: &str, usual: PathBuf| -> Result<PathBuf, String> {
            if let Some(dir) = env(name).filter(|dir| !dir.trim().is_empty()) {
                let dir = PathBuf::from(dir.trim());
                return Ok(std::path::absolute(&dir).unwrap_or(dir));
            }
            Ok(words(&raw, key)?
                .filter(|dir| !dir.is_empty())
                .map_or(usual, |dir| data.join(dir)))
        };
        let near = program.map_or_else(|| PathBuf::from("lessons"), |dir| dir.join("lessons"));
        let lessons = folder("lessonsDir", "MIXPILOT_STUDIO_LESSONS", near)?;
        let recordings = folder(
            "materialsDir",
            "MIXPILOT_STUDIO_MATERIALS",
            data.join(media::FOLDER),
        )?;
        let send_journal = match raw.get("sendJournal") {
            None | Some(Value::Null) => None,
            Some(Value::Bool(on)) => Some(*on),
            Some(_) => return Err("config.json: sendJournal должен быть true или false".into()),
        };
        let own = data::read_config(&data, env)?;
        let mut notes = Vec::new();
        let mut recordings_also = Vec::new();
        let mut teacher_pin = own.teacher_pin;
        let mut earlier = None;
        if let Some(mixpilot) = neighbour(Os::HERE, env) {
            let students = match config(&mixpilot).and_then(|raw| {
                let config = data::read_config(&mixpilot, env)?;
                Ok((words(&raw, "materialsDir")?, config))
            }) {
                Ok((materials, config)) => {
                    let materials = materials.filter(|dir| !dir.is_empty());
                    recordings_also.push(mixpilot.join(materials.as_deref().unwrap_or(media::FOLDER)));
                    teacher_pin = teacher_pin.or(config.teacher_pin);
                    config.students_dir
                }
                Err(why) => {
                    recordings_also.push(mixpilot.join(media::FOLDER));
                    notes.push(format!("настройки MixPilot не прочитаны: {why}"));
                    mixpilot.join("students")
                }
            };
            // папка работ названа переменной — она одна на обе программы и уже прочитана
            if students != own.students_dir {
                earlier = Some(Earlier {
                    data: mixpilot,
                    students,
                });
            }
        }
        // уроки прямо из папки проекта: записи лежат рядом с ними
        if let Some(near) = lessons.parent().map(|dir| dir.join(media::FOLDER)) {
            if near.is_dir() {
                recordings_also.push(near);
            }
        }
        recordings_also.retain(|dir| *dir != recordings);
        Ok(Settings {
            site: address("mchatUrl", "MIXPILOT_STUDIO_MCHAT_URL", SITE)?,
            updates: address("updateUrl", "MIXPILOT_STUDIO_UPDATE_URL", UPDATES)?,
            storage: address("mediaUrl", "MIXPILOT_STUDIO_MEDIA_URL", STORAGE)?,
            build: program.and_then(release).unwrap_or_else(|| Build {
                version: version.to_string(),
                trial: false,
            }),
            lessons,
            recordings,
            recordings_also,
            earlier,
            students: own.students_dir,
            solutions: data.join(SOLUTIONS),
            teacher_pin,
            send_journal,
            program: program.map(Path::to_path_buf),
            notes,
            data,
        })
    }

    /// Папки записей по порядку: своя, потом те, где записи уже могут лежать.
    pub fn places(&self) -> Vec<PathBuf> {
        let mut places = vec![self.recordings.clone()];
        places.extend(self.recordings_also.iter().cloned());
        places
    }

    /// С чем запустить связь с сайтом.
    pub fn cloud(&self) -> cloud::Config {
        let mut folders = vec![Folder::new(&self.lessons, "<уроки>", Keep::Inside)];
        if let Some(program) = &self.program {
            folders.push(Folder::new(program, "<программа>", Keep::Inside));
        }
        for place in &self.recordings_also {
            folders.push(Folder::new(place, "<материалы>", Keep::Extension));
        }
        if let Some(earlier) = &self.earlier {
            folders.push(Folder::new(&earlier.students, "<ученики>", Keep::Students));
        }
        cloud::Config {
            data: self.data.clone(),
            build: self.build.clone(),
            site: self.site.clone(),
            updates: self.updates.clone(),
            storage: self.storage.clone(),
            recordings: self.recordings.clone(),
            recordings_also: self.recordings_also.clone(),
            ears: mixpilot_mchat::ears::parts(),
            students: self.students.clone(),
            folders,
            send_journal: self.send_journal,
            timing: cloud::Timing::default(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    /// Пустая папка проверки и переменные окружения, которые в неё ведут.
    fn place(name: &str) -> (PathBuf, HashMap<String, String>) {
        let dir =
            std::env::temp_dir().join(format!("mixpilot-studio-settings-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("data")).unwrap();
        let data = dir.join("data").to_string_lossy().into_owned();
        (dir, HashMap::from([("MIXPILOT_STUDIO_DATA".to_string(), data)]))
    }

    fn read(vars: &HashMap<String, String>, program: &Path) -> Result<Settings, String> {
        Settings::read(&|name| vars.get(name).cloned(), Some(program), "0.2.0")
    }

    #[test]
    fn without_a_file_the_usual_places_are_used() {
        let (dir, vars) = place("usual");
        let program = dir.join("program");
        let settings = read(&vars, &program).unwrap();
        assert_eq!(settings.data, dir.join("data"));
        assert_eq!(settings.site.as_deref(), Some("https://mchat-ai.com"));
        let latest = if cfg!(target_os = "macos") {
            "https://mchat-ai.com/downloads/mixpilot-studio/latest-mac.json"
        } else {
            "https://mchat-ai.com/downloads/mixpilot-studio/latest.json"
        };
        assert_eq!(settings.updates.as_deref(), Some(latest));
        assert_eq!(
            settings.storage.as_deref(),
            Some("https://s3.regru.cloud/mixpilot-media/")
        );
        assert_eq!(settings.lessons, program.join("lessons"));
        assert_eq!(settings.recordings, dir.join("data").join("Материалы"));
        assert_eq!(settings.students, dir.join("data").join("students"));
        assert_eq!(settings.recordings_also, Vec::<PathBuf>::new());
        assert_eq!((settings.teacher_pin, settings.send_journal), (None, None));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn every_system_has_its_own_data_folder() {
        let env = |name: &str| match name {
            "LOCALAPPDATA" => Some("L".to_string()),
            "HOME" => Some("/h".to_string()),
            _ => None,
        };
        let dir = |os| data_dir(os, &env).unwrap();
        assert_eq!(dir(Os::Windows), Path::new("L").join("MixPilot Studio"));
        assert_eq!(
            dir(Os::MacOs),
            Path::new("/h/Library/Application Support/MixPilot Studio")
        );
        assert_eq!(dir(Os::Unix), Path::new("/h/.local/share/mixpilot-studio"));
        for (os, name) in [
            (Os::Windows, "LOCALAPPDATA"),
            (Os::MacOs, "HOME"),
            (Os::Unix, "HOME"),
        ] {
            let why = data_dir(os, &|_| None).unwrap_err();
            assert!(why.contains(name), "{why}");
        }
    }

    #[test]
    fn mixpilot_on_a_mac_is_found_next_door() {
        let (home, _) = place("neighbour-mac");
        let env = |name: &str| (name == "HOME").then(|| home.to_string_lossy().into_owned());
        assert_eq!(neighbour(Os::MacOs, &env), None, "MixPilot не стоит");
        let mixpilot = home.join("Library/Application Support/MixPilot");
        std::fs::create_dir_all(&mixpilot).unwrap();
        assert_eq!(neighbour(Os::MacOs, &env), Some(mixpilot));
        assert_eq!(neighbour(Os::Windows, &env), None);
        std::fs::remove_dir_all(home).unwrap();
    }

    #[test]
    fn an_installed_release_has_its_own_version() {
        let (dir, vars) = place("release");
        let program = dir.join("program");
        std::fs::create_dir_all(&program).unwrap();
        let build = || read(&vars, &program).unwrap().build.to_string();
        assert_eq!(build(), "0.2.0", "версия сборки");
        let put = |release: &str| std::fs::write(program.join("release.json"), release).unwrap();
        put("\u{feff}{ \"version\": \"0.2.3\", \"source\": \"2d18d14\" }");
        assert_eq!(build(), "0.2.3");
        put("{ \"version\": \"0.2.3\", \"program\": \"своя сборка\" }");
        assert_eq!(build(), "0.2.3 (проба)", "код не назван");
        for broken in ["{", "{}", "{\"version\":\"скоро\"}"] {
            put(broken);
            assert_eq!(build(), "0.2.0", "{broken}");
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn the_file_changes_places_and_the_environment_beats_the_file() {
        let (dir, mut vars) = place("file");
        std::fs::write(
            dir.join("data").join("config.json"),
            "\u{feff}{\"mchatUrl\":\"http://127.0.0.1:3100\",\"updateUrl\":\"\",\"materialsDir\":\"записи\",\
             \"teacherPin\":4321,\"sendJournal\":false}",
        )
        .unwrap();
        let program = dir.join("program");
        let settings = read(&vars, &program).unwrap();
        assert_eq!(settings.site.as_deref(), Some("http://127.0.0.1:3100"));
        assert_eq!(settings.updates, None, "пустой адрес выключает обновления");
        assert_eq!(settings.recordings, dir.join("data").join("записи"));
        assert_eq!(settings.teacher_pin.as_deref(), Some("4321"));
        assert_eq!(settings.send_journal, Some(false));

        vars.insert("MIXPILOT_STUDIO_MCHAT_URL".into(), "http://127.0.0.1:9".into());
        vars.insert(
            "MIXPILOT_STUDIO_LESSONS".into(),
            dir.join("курс").to_string_lossy().into_owned(),
        );
        let settings = read(&vars, &program).unwrap();
        assert_eq!(settings.site.as_deref(), Some("http://127.0.0.1:9"));
        assert_eq!(settings.lessons, dir.join("курс"));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_broken_file_is_an_error_and_not_silent_defaults() {
        let (dir, vars) = place("broken");
        let file = dir.join("data").join("config.json");
        for text in ["{", "{\"mchatUrl\":5}", "{\"sendJournal\":\"да\"}"] {
            std::fs::write(&file, text).unwrap();
            let why = read(&vars, &dir).unwrap_err();
            assert!(why.starts_with("config.json"), "{why}");
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_neighbouring_mixpilot_shares_its_recordings_and_pin() {
        let (dir, mut vars) = place("neighbour");
        // где MixPilot держит свои данные в этой системе
        let (variable, folder, programs) = match Os::HERE {
            Os::MacOs => (
                "HOME",
                dir.clone(),
                dir.join("Library").join("Application Support"),
            ),
            _ => ("ProgramData", dir.join("ProgramData"), dir.join("ProgramData")),
        };
        let mixpilot = programs.join("MixPilot");
        std::fs::create_dir_all(&mixpilot).unwrap();
        vars.insert(variable.into(), folder.to_string_lossy().into_owned());
        // настроек у MixPilot нет: записи в его обычной папке, PIN не задан
        let settings = read(&vars, &dir).unwrap();
        assert_eq!(settings.recordings_also, vec![mixpilot.join("Материалы")]);
        assert_eq!(settings.teacher_pin, None);
        // и прежние занятия
        let earlier = |students: &str| {
            Some(Earlier {
                data: mixpilot.clone(),
                students: mixpilot.join(students),
            })
        };
        assert_eq!(settings.earlier, earlier("students"));

        std::fs::write(
            mixpilot.join("config.json"),
            r#"{"teacherPin":"0007","materialsDir":"Записи"}"#,
        )
        .unwrap();
        let settings = read(&vars, &dir).unwrap();
        assert_eq!(settings.recordings_also, vec![mixpilot.join("Записи")]);
        assert_eq!(settings.teacher_pin.as_deref(), Some("0007"));
        assert_eq!(settings.earlier, earlier("students"));
        assert_eq!(
            settings.places(),
            vec![settings.recordings.clone(), mixpilot.join("Записи")]
        );

        // свой PIN главнее соседского
        std::fs::write(dir.join("data").join("config.json"), r#"{"teacherPin":"1111"}"#).unwrap();
        assert_eq!(read(&vars, &dir).unwrap().teacher_pin.as_deref(), Some("1111"));

        // чужой испорченный файл Studio не останавливает, но в логе он виден
        std::fs::write(mixpilot.join("config.json"), "{").unwrap();
        let settings = read(&vars, &dir).unwrap();
        assert_eq!(settings.recordings_also, vec![mixpilot.join("Материалы")]);
        assert_eq!(settings.notes.len(), 1);
        assert_eq!(settings.earlier, earlier("students"));

        // папка учеников переехала — и прежние занятия берутся оттуда
        std::fs::write(mixpilot.join("config.json"), r#"{"studentsDir":"Ученики"}"#).unwrap();
        assert_eq!(read(&vars, &dir).unwrap().earlier, earlier("Ученики"));
        // одна папка на обе программы: второй раз её не читают
        let common = dir.join("общая");
        vars.insert("MIXPILOT_STUDENTS".into(), common.to_string_lossy().into_owned());
        let settings = read(&vars, &dir).unwrap();
        assert_eq!((settings.students, settings.earlier), (common, None));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
