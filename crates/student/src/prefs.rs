//! Что окно помнит между запусками: имя ученика, с чего начинать урок, калибровку видео и режим
//! урока курса «Звукоредактор».
//! Страница в браузере помнит то же самое в своём хранилище; у окна для этого маленький файл в
//! папке программ пользователя.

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

/// Режим урока курса «Звукоредактор», как на странице ученика.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Regime {
    /// «Обучение»: «Дальше» — когда жёсткие проверки шага зелёные; подсказки и решение.
    #[default]
    Learn,
    /// «Практика»: без остановок, разбор в конце; подсказки есть.
    Practice,
    /// «Экзамен»: без остановок, без подсказок, теории и решения.
    Exam,
}

impl Regime {
    pub const ALL: [Regime; 3] = [Regime::Learn, Regime::Practice, Regime::Exam];

    /// Слово, которое понимает программа MixPilot.
    pub fn word(self) -> &'static str {
        match self {
            Regime::Learn => "learn",
            Regime::Practice => "practice",
            Regime::Exam => "exam",
        }
    }

    /// Режим по слову программы; незнакомое слово — «Обучение».
    pub fn from_word(word: &str) -> Regime {
        match word {
            "practice" => Regime::Practice,
            "exam" => Regime::Exam,
            _ => Regime::Learn,
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Regime::Learn => "Обучение",
            Regime::Practice => "Практика",
            Regime::Exam => "Экзамен",
        }
    }

    /// Что это за режим, под его названием.
    pub fn about(self) -> &'static str {
        match self {
            Regime::Learn => "«Дальше» — когда жёсткие проверки шага зелёные; подсказки и решение",
            Regime::Practice => "без остановок — разбор в конце; подсказки есть",
            Regime::Exam => "без остановок, без подсказок, теории и решения",
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Prefs {
    pub student: String,
    pub start_state: StartState,
    /// Калибровка видео, мс: на столько видео идёт позже звука (клавиши `[` и `]`).
    pub calib_ms: i32,
    /// Режим урока курса «Звукоредактор».
    pub regime: Regime,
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
            regime: Regime::from_word(value.get("regime").and_then(Value::as_str).unwrap_or("")),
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
            "regime": self.regime.word(),
            "lastMode": self.last_mode,
        });
        fs::write(file, format!("{text:#}\n"))
    }
}

/// Где лежит файл: среди данных программ этого пользователя, рядом с папкой редактора. `None` —
/// такой папки нет, и окно ничего не запоминает.
pub fn default_file(env: &dyn Fn(&str) -> Option<String>) -> Option<PathBuf> {
    file_for(cfg!(windows), env)
}

/// Папка, где WebView2 держит своё — кэш и настройки страницы пульта:
/// `%LOCALAPPDATA%\MixPilot\WebView2`. Рядом с программой нельзя: в Program Files писать нельзя.
pub fn web_folder(env: &dyn Fn(&str) -> Option<String>) -> PathBuf {
    env("LOCALAPPDATA")
        .filter(|dir| !dir.trim().is_empty())
        .map_or_else(std::env::temp_dir, PathBuf::from)
        .join("MixPilot")
        .join("WebView2")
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
            calib_ms: -40,
            regime: Regime::Exam,
            last_mode: "home".into(),
        };
        prefs.save(&file).unwrap();
        assert_eq!(Prefs::load(&file), prefs);
        // файл прежней версии окна: калибровки и режима курса «Звукоредактор» в нём нет
        fs::write(&file, r#"{"student": "Аня", "startState": "keep"}"#).unwrap();
        assert_eq!(Prefs::load(&file).calib_ms, 0);
        assert_eq!(Prefs::load(&file).regime, Regime::Learn);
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
