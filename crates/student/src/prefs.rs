//! Что окно помнит между запусками: имя ученика и с чего начинать урок. Страница в браузере
//! помнит то же самое в своём хранилище; у окна для этого маленький файл в папке программ
//! пользователя.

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
        }
    }

    pub fn save(&self, file: &Path) -> io::Result<()> {
        if let Some(dir) = file.parent() {
            fs::create_dir_all(dir)?;
        }
        let text = json!({ "student": self.student, "startState": self.start_state.word() });
        fs::write(file, format!("{text:#}\n"))
    }
}

/// Где лежит файл: среди данных программ этого пользователя, рядом с папкой редактора. `None` —
/// такой папки нет, и окно ничего не запоминает.
pub fn default_file(env: &dyn Fn(&str) -> Option<String>) -> Option<PathBuf> {
    file_for(cfg!(windows), env)
}

fn file_for(windows: bool, env: &dyn Fn(&str) -> Option<String>) -> Option<PathBuf> {
    let named = |name: &str| {
        env(name)
            .filter(|value| !value.trim().is_empty())
            .map(PathBuf::from)
    };
    if windows {
        Some(named("LOCALAPPDATA")?.join("MixPilot").join("student").join(FILE))
    } else {
        let state = named("XDG_STATE_HOME").or_else(|| Some(named("HOME")?.join(".local").join("state")))?;
        Some(state.join("mixpilot-student").join(FILE))
    }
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
        };
        prefs.save(&file).unwrap();
        assert_eq!(Prefs::load(&file), prefs);
        fs::write(&file, "{ испорчен").unwrap();
        assert_eq!(Prefs::load(&file), Prefs::default());
        fs::write(&file, r#"{"student": 5, "startState": "что-то"}"#).unwrap();
        assert_eq!(Prefs::load(&file), Prefs::default());
        let _ = fs::remove_dir_all(&dir);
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
            file_for(true, &env(&[("LOCALAPPDATA", r"C:\Users\Аня\AppData\Local")])),
            Some(
                PathBuf::from(r"C:\Users\Аня\AppData\Local")
                    .join("MixPilot")
                    .join("student")
                    .join(FILE)
            )
        );
        assert_eq!(file_for(true, &env(&[("LOCALAPPDATA", " ")])), None);
        assert_eq!(
            file_for(false, &env(&[("HOME", "/home/anya")])),
            Some(PathBuf::from("/home/anya/.local/state/mixpilot-student").join(FILE))
        );
        assert_eq!(
            file_for(false, &env(&[("XDG_STATE_HOME", "/s"), ("HOME", "/h")])),
            Some(PathBuf::from("/s/mixpilot-student").join(FILE))
        );
        assert_eq!(file_for(false, &env(&[])), None);
    }
}
