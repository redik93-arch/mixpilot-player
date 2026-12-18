//! Вид окна, который редактор помнит между запусками: масштаб окна и размер текста урока.
//!
//! Он лежит в файле `view.json` рядом с папкой автосохранений этого пользователя. Нет файла или
//! он испорчен — окно открывается как в первый раз, а файл перепишется при первой перемене.

use crate::autosave;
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

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Prefs {
    /// Масштаб окна.
    pub zoom: f32,
    /// Размер текста урока.
    pub lesson_text: f32,
}

impl Default for Prefs {
    fn default() -> Prefs {
        Prefs {
            zoom: 1.0,
            lesson_text: LESSON_TEXT_DEFAULT,
        }
    }
}

/// Где лежит файл с видом окна: рядом с папкой автосохранений. `None` — такой папки нет, и вид
/// окна не запоминается.
pub fn default_file(env: &dyn Fn(&str) -> Option<String>) -> Option<PathBuf> {
    Some(autosave::default_dir(env)?.parent()?.join(FILE))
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
        let Some(value) = fs::read_to_string(file)
            .ok()
            .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        else {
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
        }
    }

    /// Записать вид окна. Сначала во временный файл рядом, потом на место: оборванная запись не
    /// оставит половину файла.
    pub fn save(&self, file: &Path) -> std::io::Result<()> {
        if let Some(dir) = file.parent() {
            fs::create_dir_all(dir)?;
        }
        let text = json!({
            "zoom": rounded(self.zoom),
            "lessonText": rounded(self.lesson_text),
        });
        let partial = file.with_extension("json.part");
        fs::write(&partial, format!("{text:#}\n"))?;
        fs::rename(&partial, file)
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
        let expected = if cfg!(windows) {
            PathBuf::from(r"C:\L")
                .join("MixPilot")
                .join("editor")
                .join("view.json")
        } else {
            PathBuf::from("/h/.local/state/mixpilot-editor/view.json")
        };
        assert_eq!(default_file(&env), Some(expected));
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
                    zoom: 1.0,
                    lesson_text: 1.5,
                },
            ),
            (
                r#"{"zoom": 9, "lessonText": 0.1}"#,
                Prefs {
                    zoom: ZOOM_MAX,
                    lesson_text: LESSON_TEXT[0],
                },
            ),
            (
                r#"{"zoom": 1.1}"#,
                Prefs {
                    zoom: 1.1,
                    lesson_text: LESSON_TEXT_DEFAULT,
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
