//! Что окно помнит между запусками: имя ученика, с чего начинать урок, калибровку видео и в каком
//! режиме занимались в прошлый раз. Страница в браузере помнит то же самое в своём хранилище; у окна
//! для этого маленький файл в папке программ пользователя.

use mixpilot_ui::os::Os;
use serde_json::{json, Value};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

const FILE: &str = "student.json";

/// С чего начинается урок.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum StartState {
    /// Стартовое состояние урока: всё закрыто и на нуле, обработка выключена.
    #[default]
    Preset,
    /// Оставить пульт как есть.
    Keep,
}

impl StartState {
    /// Слово, которое понимает программа MixPilot.
    pub fn word(self) -> &'static str {
        match self {
            StartState::Preset => "preset",
            StartState::Keep => "keep",
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Prefs {
    pub student: String,
    pub start_state: StartState,
    /// Калибровка видео, мс: на столько видео идёт позже звука (клавиши `[` и `]`).
    pub calib_ms: i32,
    /// В каком режиме занимались в прошлый раз: его карточка на первом экране подписана.
    pub last_mode: String,
}

impl Prefs {
    /// Прочитать файл. Нет файла или он испорчен — всё как в первый раз.
    pub fn load(file: &Path) -> Prefs {
        let Some(value) = fs::read_to_string(file)
            .ok()
            .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        else {
            return Prefs::default();
        };
        Prefs {
            student: value
                .get("student")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .to_string(),
            start_state: match value.get("startState").and_then(Value::as_str) {
                Some("keep") => StartState::Keep,
                _ => StartState::Preset,
            },
            calib_ms: value
                .get("calibMs")
                .and_then(Value::as_i64)
                .map(|ms| ms.clamp(-5000, 5000) as i32)
                .unwrap_or(0),
            last_mode: value
                .get("lastMode")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string(),
        }
    }

    pub fn save(&self, file: &Path) -> io::Result<()> {
        if let Some(dir) = file.parent() {
            fs::create_dir_all(dir)?;
        }
        let text = json!({
            "student": self.student,
            "startState": self.start_state.word(),
            "calibMs": self.calib_ms,
            "lastMode": self.last_mode,
        });
        fs::write(file, format!("{text:#}\n"))
    }
}

/// Где лежит файл: среди данных программ этого пользователя, рядом с папкой редактора. `None` —
/// такой папки нет, и окно ничего не запоминает.
pub fn default_file(env: &dyn Fn(&str) -> Option<String>) -> Option<PathBuf> {
    file_for(Os::HERE, env)
}

/// Папка, где WebView2 держит своё — кэш и настройки страницы пульта:
/// `%LOCALAPPDATA%\MixPilot\WebView2`. Рядом с программой нельзя: в Program Files писать нельзя.
/// На Mac место для них выбирает система.
pub fn web_folder(env: &dyn Fn(&str) -> Option<String>) -> PathBuf {
    env("LOCALAPPDATA")
        .filter(|dir| !dir.trim().is_empty())
        .map_or_else(std::env::temp_dir, PathBuf::from)
        .join("MixPilot")
        .join("WebView2")
}

/// Порт из настроек программы MixPilot. Окно спрашивает его там, где открывается раньше неё, — на Mac;
/// на остальных порт называет она сама. `None` — в настройках его нет.
pub fn program_port(env: &dyn Fn(&str) -> Option<String>) -> Option<u16> {
    if Os::HERE != Os::MacOs {
        return None;
    }
    port_in(&program_data(env)?.join("config.json"))
}

/// Папка данных программы MixPilot на Mac.
fn program_data(env: &dyn Fn(&str) -> Option<String>) -> Option<PathBuf> {
    match env("MIXPILOT_DATA").filter(|dir| !dir.trim().is_empty()) {
        Some(dir) => Some(PathBuf::from(dir)),
        None => Some(Os::MacOs.user_data(env)?.join("MixPilot")),
    }
}

fn port_in(config: &Path) -> Option<u16> {
    let config: Value = serde_json::from_str(&fs::read_to_string(config).ok()?).ok()?;
    let port = u16::try_from(config.get("httpPort")?.as_u64()?).ok()?;
    (port > 0).then_some(port)
}

fn file_for(os: Os, env: &dyn Fn(&str) -> Option<String>) -> Option<PathBuf> {
    let data = os.user_data(env)?;
    let folder = match os {
        Os::Windows => data.join("MixPilot").join("student"),
        // здесь же лежат данные самой программы, и папка учеников у неё — students
        Os::MacOs => data.join("MixPilot").join("window"),
        Os::Unix => data.join("mixpilot-student"),
    };
    Some(folder.join(FILE))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remembers_the_name_and_the_start() {
        let dir = std::env::temp_dir().join(format!("mixpilot-student-prefs-{}", std::process::id()));
        let file = dir.join("deep").join(FILE);
        assert_eq!(Prefs::load(&file), Prefs::default(), "файла ещё нет");
        let prefs = Prefs {
            student: "Аня Смирнова".into(),
            start_state: StartState::Keep,
            calib_ms: -40,
            last_mode: "home".into(),
        };
        prefs.save(&file).unwrap();
        assert_eq!(Prefs::load(&file), prefs);
        // файл прежней версии окна: калибровки в нём нет
        fs::write(&file, r#"{"student": "Аня", "startState": "keep"}"#).unwrap();
        assert_eq!(Prefs::load(&file).calib_ms, 0);
        fs::write(&file, "{ испорчен").unwrap();
        assert_eq!(Prefs::load(&file), Prefs::default());
        fs::write(&file, r#"{"student": 5, "startState": "что-то"}"#).unwrap();
        assert_eq!(Prefs::load(&file), Prefs::default());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_port_comes_from_the_settings_of_the_program() {
        let dir = std::env::temp_dir().join(format!("mixpilot-student-port-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let config = dir.join("config.json");
        assert_eq!(port_in(&config), None, "настроек ещё нет");
        for (text, port) in [
            (r#"{"httpPort": 3100, "modes": ["home"]}"#, Some(3100)),
            (r#"{"modes": ["home"]}"#, None),
            (r#"{"httpPort": 0}"#, None),
            (r#"{"httpPort": 70000}"#, None),
            ("{ испорчен", None),
        ] {
            fs::write(&config, text).unwrap();
            assert_eq!(port_in(&config), port, "{text}");
        }
        fs::remove_dir_all(&dir).unwrap();

        let home = |name: &str| (name == "HOME").then(|| "/Users/anya".to_string());
        assert_eq!(
            program_data(&home),
            Some(PathBuf::from("/Users/anya/Library/Application Support/MixPilot"))
        );
        let given = |name: &str| (name == "MIXPILOT_DATA").then(|| "/work/data".to_string());
        assert_eq!(program_data(&given), Some(PathBuf::from("/work/data")));
        assert_eq!(program_data(&|_| None), None);
    }

    #[test]
    fn the_file_lives_with_the_users_programs() {
        let env = |pairs: &'static [(&'static str, &'static str)]| {
            move |name: &str| {
                pairs
                    .iter()
                    .find(|(key, _)| *key == name)
                    .map(|(_, value)| value.to_string())
            }
        };
        assert_eq!(
            file_for(
                Os::Windows,
                &env(&[("LOCALAPPDATA", r"C:\Users\Аня\AppData\Local")])
            ),
            Some(
                PathBuf::from(r"C:\Users\Аня\AppData\Local")
                    .join("MixPilot")
                    .join("student")
                    .join(FILE)
            )
        );
        assert_eq!(file_for(Os::Windows, &env(&[("LOCALAPPDATA", " ")])), None);
        assert_eq!(
            file_for(Os::Unix, &env(&[("HOME", "/home/anya")])),
            Some(PathBuf::from("/home/anya/.local/state/mixpilot-student").join(FILE))
        );
        assert_eq!(
            file_for(Os::Unix, &env(&[("XDG_STATE_HOME", "/s"), ("HOME", "/h")])),
            Some(PathBuf::from("/s/mixpilot-student").join(FILE))
        );
        assert_eq!(file_for(Os::Unix, &env(&[])), None);
        assert_eq!(
            file_for(Os::MacOs, &env(&[("HOME", "/Users/anya")])),
            Some(PathBuf::from("/Users/anya/Library/Application Support/MixPilot/window").join(FILE))
        );
    }
}
