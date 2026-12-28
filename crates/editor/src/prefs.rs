//! Что редактор помнит между запусками: вид окна (масштаб, размер текста урока и высота дорожек),
//! вход, с которого человек пишет звук, и задержки записи.
//!
//! Это файлы `view.json` и `input.json` рядом с папкой автосохранений этого пользователя. Нет файла
//! или он испорчен — всё как в первый раз, а файл перепишется при первой перемене.

use crate::autosave;
use crate::editor::{Correction, InputChoice, Route, TRACK_HEIGHT, TRACK_HEIGHT_LEAST, TRACK_HEIGHT_MOST};
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};

/// Масштабы окна в меню «Вид»: во сколько раз всё в окне крупнее обычного.
pub const ZOOMS: [f32; 6] = [1.0, 1.1, 1.25, 1.5, 1.75, 2.0];
/// Самый мелкий и самый крупный масштаб окна. Ctrl+плюс и Ctrl+минус ходят шагом 0,1.
pub const ZOOM_MIN: f32 = 0.8;
pub const ZOOM_MAX: f32 = 2.5;

/// Размеры текста урока: во сколько раз он крупнее текста остального окна. Кнопки «A−» и «A+»
/// на панели урока ходят по ним.
pub const LESSON_TEXT: [f32; 7] = [1.0, 1.15, 1.3, 1.5, 1.75, 2.0, 2.4];
/// Текст урока по умолчанию: заметно крупнее текста окна, его читают, а не пробегают глазами.
pub const LESSON_TEXT_DEFAULT: f32 = 1.3;

/// Имя файла с видом окна.
const FILE: &str = "view.json";
/// Имя файла со входом для записи.
const INPUT_FILE: &str = "input.json";

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Prefs {
    /// Масштаб окна.
    pub zoom: f32,
    /// Размер текста урока.
    pub lesson_text: f32,
    /// Открыт ли чат с ИИ: у кого он есть, тот видит его сразу, пока сам не уберёт.
    pub chat: bool,
    /// Высота дорожек на ленте, точек экрана: одна на все проекты.
    pub track_height: f32,
}

impl Default for Prefs {
    fn default() -> Prefs {
        Prefs {
            zoom: 1.0,
            lesson_text: LESSON_TEXT_DEFAULT,
            chat: true,
            track_height: TRACK_HEIGHT,
        }
    }
}

/// Где лежит файл с видом окна: рядом с папкой автосохранений. `None` — такой папки нет, и вид
/// окна не запоминается.
pub fn default_file(env: &dyn Fn(&str) -> Option<String>) -> Option<PathBuf> {
    Some(autosave::default_dir(env)?.parent()?.join(FILE))
}

/// Где лежит файл со входом для записи: рядом с видом окна.
pub fn input_file(env: &dyn Fn(&str) -> Option<String>) -> Option<PathBuf> {
    Some(default_file(env)?.with_file_name(INPUT_FILE))
}

/// Что помнится о записи со входа.
#[derive(Debug, Clone, PartialEq)]
pub struct InputPrefs {
    /// Вход, который выбрали. `None` — тот, который выбран в системе.
    pub choice: Option<InputChoice>,
    /// Задержки записи, которые применили.
    pub delays: Vec<Correction>,
    /// Напоминать о задержке записи, пока она не настроена.
    pub remind: bool,
}

impl Default for InputPrefs {
    fn default() -> InputPrefs {
        InputPrefs {
            choice: None,
            delays: Vec::new(),
            remind: true,
        }
    }
}

/// Вход, который выбрали в прошлый раз, задержки, которые применили, и просили ли о них не
/// напоминать.
pub fn load_input(file: &Path) -> InputPrefs {
    let saved = read(file).unwrap_or_default();
    let text = |from: &Value, key: &str| Some(from.get(key)?.as_str()?.to_string());
    let rate = |from: &Value, key: &str| u32::try_from(from.get(key)?.as_u64()?).ok();
    let choice = || {
        Some(InputChoice {
            id: text(&saved, "id")?,
            name: text(&saved, "name")?,
        })
    };
    let correction = |from: &Value| {
        Some(Correction {
            route: Route {
                output: text(from, "output")?,
                output_rate: rate(from, "outputRate")?,
                input: text(from, "input")?,
                input_rate: rate(from, "inputRate")?,
            },
            ms: from.get("ms")?.as_f64()?,
        })
    };
    let delays = saved.get("delays").and_then(Value::as_array);
    InputPrefs {
        choice: choice(),
        delays: delays.into_iter().flatten().filter_map(correction).collect(),
        remind: saved
            .get("delayReminder")
            .and_then(Value::as_bool)
            .unwrap_or(true),
    }
}

/// Запомнить выбранный вход, задержки, которые применили, и просьбу о них не напоминать.
pub fn save_input(file: &Path, input: &InputPrefs) -> std::io::Result<()> {
    let mut saved = match &input.choice {
        Some(choice) => json!({ "id": choice.id, "name": choice.name }),
        None => json!({}),
    };
    if !input.delays.is_empty() {
        let delay = |Correction { route, ms }: &Correction| {
            json!({
                "output": route.output,
                "outputRate": route.output_rate,
                "input": route.input,
                "inputRate": route.input_rate,
                "ms": ms,
            })
        };
        saved["delays"] = input.delays.iter().map(delay).collect();
    }
    if !input.remind {
        saved["delayReminder"] = json!(false);
    }
    write(file, &saved)
}

fn read(file: &Path) -> Option<Value> {
    serde_json::from_str(&fs::read_to_string(file).ok()?).ok()
}

/// Записать файл. Сначала во временный рядом, потом на место: оборванная запись не оставит половину
/// файла.
fn write(file: &Path, value: &Value) -> std::io::Result<()> {
    if let Some(dir) = file.parent() {
        fs::create_dir_all(dir)?;
    }
    let partial = file.with_extension("json.part");
    fs::write(&partial, format!("{value:#}\n"))?;
    fs::rename(&partial, file)
}

/// Ближайший к `value` размер текста урока из [`LESSON_TEXT`].
pub fn nearest_lesson_text(value: f32) -> usize {
    LESSON_TEXT
        .iter()
        .enumerate()
        .min_by(|(_, a), (_, b)| (*a - value).abs().total_cmp(&(*b - value).abs()))
        .map_or(0, |(index, _)| index)
}

/// Число с двумя знаками после запятой: в файле `1.3`, а не `1.2999999523162842`.
fn rounded(value: f32) -> f64 {
    (f64::from(value) * 100.0).round() / 100.0
}

impl Prefs {
    /// Прочитать вид окна из файла. Чего в файле нет или что в нём не число, берётся как в первый
    /// раз; слишком большое или слишком малое число ставится на край допустимого.
    pub fn load(file: &Path) -> Prefs {
        let defaults = Prefs::default();
        let Some(value) = read(file) else {
            return defaults;
        };
        let number = |key: &str, low: f32, high: f32, default: f32| {
            value
                .get(key)
                .and_then(Value::as_f64)
                .map(|number| number as f32)
                .filter(|number| number.is_finite())
                .map_or(default, |number| number.clamp(low, high))
        };
        Prefs {
            zoom: number("zoom", ZOOM_MIN, ZOOM_MAX, defaults.zoom),
            lesson_text: number(
                "lessonText",
                LESSON_TEXT[0],
                LESSON_TEXT[LESSON_TEXT.len() - 1],
                defaults.lesson_text,
            ),
            chat: value
                .get("chat")
                .and_then(Value::as_bool)
                .unwrap_or(defaults.chat),
            track_height: number(
                "trackHeight",
                TRACK_HEIGHT_LEAST,
                TRACK_HEIGHT_MOST,
                defaults.track_height,
            ),
        }
    }

    /// Записать вид окна.
    pub fn save(&self, file: &Path) -> std::io::Result<()> {
        write(
            file,
            &json!({
                "zoom": rounded(self.zoom),
                "lessonText": rounded(self.lesson_text),
                "chat": self.chat,
                "trackHeight": rounded(self.track_height),
            }),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("mixpilot-prefs-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn the_view_lives_next_to_the_autosave_folder() {
        let env = |name: &str| match name {
            "LOCALAPPDATA" => Some(r"C:\L".to_string()),
            "HOME" => Some("/h".to_string()),
            _ => None,
        };
        let autosave = autosave::default_dir(&env).unwrap();
        assert_eq!(default_file(&env), Some(autosave.with_file_name("view.json")));
        assert_eq!(default_file(&|_| None), None);
    }

    #[test]
    fn the_view_is_saved_and_read_back() {
        let dir = scratch("roundtrip");
        let file = dir.join("editor").join("view.json");
        // файла ещё нет: окно как в первый раз
        assert_eq!(Prefs::load(&file), Prefs::default());
        let prefs = Prefs {
            zoom: 1.25,
            lesson_text: 1.75,
            chat: false,
            track_height: 61.5,
        };
        prefs.save(&file).unwrap();
        assert_eq!(Prefs::load(&file), prefs);
        let text = fs::read_to_string(&file).unwrap();
        assert!(text.contains("\"lessonText\": 1.75"), "{text}");
        // временного файла не осталось
        assert_eq!(fs::read_dir(file.parent().unwrap()).unwrap().count(), 1);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_input_is_remembered_next_to_the_view() {
        let env = |name: &str| (name == "HOME" || name == "LOCALAPPDATA").then(|| "/h".to_string());
        let view = default_file(&env).unwrap();
        assert_eq!(input_file(&env), Some(view.with_file_name("input.json")));

        let dir = scratch("input");
        let file = dir.join("input.json");
        assert_eq!(load_input(&file), InputPrefs::default());
        let mut input = InputPrefs {
            choice: Some(InputChoice {
                id: "{0.0.1.00000000}.{a1}".into(),
                name: "Линейный вход (Звуковая карта)".into(),
            }),
            ..InputPrefs::default()
        };
        save_input(&file, &input).unwrap();
        assert_eq!(load_input(&file), input);
        // выбран снова тот, который выбран в системе, а задержки измерены
        let measured = |output: &str, ms: f64| Correction {
            route: Route {
                output: output.into(),
                output_rate: 48_000,
                input: "Линейный вход (Звуковая карта)".into(),
                input_rate: 44_100,
            },
            ms,
        };
        input = InputPrefs {
            choice: None,
            delays: vec![measured("Колонки", 41.95), measured("Наушники", -2.5)],
            remind: true,
        };
        save_input(&file, &input).unwrap();
        assert_eq!(load_input(&file), input);
        assert!(!fs::read_to_string(&file).unwrap().contains("delayReminder"));
        // просили больше не напоминать
        input.remind = false;
        save_input(&file, &input).unwrap();
        assert_eq!(load_input(&file), input);
        fs::write(
            &file,
            r#"{"id": 5, "name": "Вход", "delays": 7, "delayReminder": "нет"}"#,
        )
        .unwrap();
        assert_eq!(load_input(&file), InputPrefs::default());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn odd_delays_are_skipped() {
        let dir = scratch("odd-delays");
        fs::create_dir_all(&dir).unwrap();
        let file = dir.join("input.json");
        fs::write(
            &file,
            r#"{"delays": [
                {"output": "Колонки", "outputRate": 48000, "input": "Вход", "inputRate": 48000, "ms": 12},
                {"output": "Колонки", "outputRate": -1, "input": "Вход", "inputRate": 48000, "ms": 12},
                {"output": "Колонки", "outputRate": 48000, "input": "Вход", "inputRate": 48000, "ms": "12"},
                {"outputRate": 48000, "input": "Вход", "inputRate": 48000, "ms": 12},
                5
            ]}"#,
        )
        .unwrap();
        let input = load_input(&file);
        assert_eq!(input.delays.len(), 1);
        assert_eq!(input.delays[0].ms, 12.0);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_broken_or_odd_file_gives_sensible_numbers() {
        let dir = scratch("odd");
        fs::create_dir_all(&dir).unwrap();
        let file = dir.join("view.json");
        for (text, expected) in [
            ("не json", Prefs::default()),
            ("[]", Prefs::default()),
            (
                r#"{"zoom": "два", "lessonText": 1.5}"#,
                Prefs {
                    lesson_text: 1.5,
                    ..Prefs::default()
                },
            ),
            (
                r#"{"zoom": 9, "lessonText": 0.1}"#,
                Prefs {
                    zoom: ZOOM_MAX,
                    lesson_text: LESSON_TEXT[0],
                    ..Prefs::default()
                },
            ),
            (
                r#"{"trackHeight": 5, "chat": "да"}"#,
                Prefs {
                    track_height: TRACK_HEIGHT_LEAST,
                    ..Prefs::default()
                },
            ),
            (r#"{"trackHeight": "высоко"}"#, Prefs::default()),
            (
                r#"{"zoom": 1.1}"#,
                Prefs {
                    zoom: 1.1,
                    ..Prefs::default()
                },
            ),
        ] {
            fs::write(&file, text).unwrap();
            assert_eq!(Prefs::load(&file), expected, "{text}");
        }
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_nearest_lesson_text_size_is_found() {
        assert_eq!(nearest_lesson_text(1.3), 2);
        assert_eq!(nearest_lesson_text(1.31), 2);
        assert_eq!(nearest_lesson_text(0.5), 0);
        assert_eq!(nearest_lesson_text(9.0), LESSON_TEXT.len() - 1);
        assert_eq!(
            LESSON_TEXT[nearest_lesson_text(LESSON_TEXT_DEFAULT)],
            LESSON_TEXT_DEFAULT
        );
    }
}
