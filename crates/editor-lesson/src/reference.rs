//! Решение преподавателя на диске: его проект, готовый файл и измерение этого файла.
//!
//! Готовый файл большой (минута звука — около шестнадцати мегабайт) и остаётся на компьютере
//! преподавателя. Проверкам «как у преподавателя» сам звук не нужен, им нужны числа: громкость, шум,
//! длина. Поэтому рядом с проектом лежит измерение, и с уроком к ученикам уходят только эти два
//! маленьких файла.

use crate::report::write_whole;
use mixpilot_editor_audio::Measure;
use mixpilot_editor_core::file::EXTENSION;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

/// Имя файлов решения, если урок не назвал своего.
const NAME: &str = "reference";
/// Что это за файл: по этому слову измерение узнаётся.
const FORMAT: &str = "mixpilot-studio-measure";
/// Номер способа измерения. Он растёт, когда Studio начинает мерить иначе: числа, посчитанные
/// по-старому, с новыми не сравниваются, и решение записывают заново.
const VERSION: u32 = 1;

/// Где лежит решение преподавателя. Пути названы всегда, записано решение или нет.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReferenceFiles {
    /// Проект преподавателя.
    pub project: PathBuf,
    /// Его готовый файл.
    pub wav: PathBuf,
    /// Измерение готового файла.
    pub measure: PathBuf,
}

#[derive(Serialize)]
struct Record<'a> {
    format: &'a str,
    version: u32,
    measure: &'a Measure,
}

#[derive(Deserialize)]
struct Stored {
    format: Option<String>,
    version: Option<u32>,
    #[serde(default)]
    measure: Value,
}

impl ReferenceFiles {
    /// Решение, у которого назван проект: остальные файлы лежат рядом и зовутся так же.
    pub fn beside(project: PathBuf) -> ReferenceFiles {
        ReferenceFiles {
            wav: project.with_extension("wav"),
            measure: project.with_extension("json"),
            project,
        }
    }

    /// Решение в папке `dir`.
    pub fn in_dir(dir: &Path) -> ReferenceFiles {
        ReferenceFiles::beside(dir.join(NAME).with_extension(EXTENSION))
    }

    /// Записано ли решение.
    pub fn recorded(&self) -> bool {
        self.project.exists()
    }

    /// Записать измерение готового файла.
    pub fn save_measure(&self, measure: &Measure) -> std::io::Result<()> {
        let record = Record {
            format: FORMAT,
            version: VERSION,
            measure,
        };
        let mut text = serde_json::to_string_pretty(&record).expect("измерение всегда записывается в JSON");
        text.push('\n');
        write_whole(&self.measure, text.as_bytes())
    }

    /// Прочитать измерение. `None` — его не записывали.
    pub fn load_measure(&self) -> Option<Result<Measure, String>> {
        match std::fs::read_to_string(&self.measure) {
            Ok(text) => Some(parse(&text)),
            Err(e) if e.kind() == ErrorKind::NotFound => None,
            Err(e) => Some(Err(e.to_string())),
        }
    }
}

fn parse(text: &str) -> Result<Measure, String> {
    let stored: Stored = serde_json::from_str(text).map_err(|e| format!("файл повреждён ({e})"))?;
    if stored.format.as_deref() != Some(FORMAT) {
        return Err("это не измерение MixPilot Studio".into());
    }
    if stored.version != Some(VERSION) {
        return Err("решение записала другая версия Studio, она мерила иначе".into());
    }
    serde_json::from_value(stored.measure).map_err(|e| format!("файл повреждён ({e})"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use mixpilot_editor_audio::Meter;
    use serde_json::json;

    fn files(name: &str) -> ReferenceFiles {
        let dir =
            std::env::temp_dir().join(format!("mixpilot-editor-reference-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        ReferenceFiles::in_dir(&dir)
    }

    /// Измерение двух секунд: громкость `peak`, потом тишина.
    fn measured(peak: f32) -> Measure {
        let mut meter = Meter::new(8_000, 2);
        let tone = |frame: usize| peak * (frame as f32 * 0.35).sin();
        meter.push(&(0..16_000).map(|n| tone(n / 2)).collect::<Vec<f32>>());
        meter.push(&[0.0; 16_000]);
        meter.finish()
    }

    #[test]
    fn a_measurement_is_read_as_it_was_written() {
        let files = files("round");
        assert!(files.load_measure().is_none(), "ещё не записано");
        for peak in [0.5, 0.0] {
            let measure = measured(peak);
            // в тихой секунде уровень — минус бесконечность, а в JSON такого числа нет
            assert!(measure.segment_rms_db.contains(&f64::NEG_INFINITY));
            files.save_measure(&measure).unwrap();
            let text = std::fs::read_to_string(&files.measure).unwrap();
            assert!(
                text.contains("\"lufsIntegrated\"") && text.contains("null"),
                "{text}"
            );
            let back = files.load_measure().unwrap().unwrap();
            // чтение числа из JSON может отличаться в последнем знаке
            assert_eq!(format!("{back:.9?}"), format!("{measure:.9?}"));
        }
        assert!(!files.recorded(), "проекта рядом нет");
        std::fs::remove_dir_all(files.measure.parent().unwrap()).unwrap();
    }

    #[test]
    fn a_measurement_that_cannot_be_compared_is_refused_with_the_reason() {
        let files = files("refused");
        let whole = serde_json::to_value(measured(0.5)).unwrap();
        let mut partial = whole.clone();
        partial.as_object_mut().unwrap().remove("lufsIntegrated");
        let record = |format: &str, version: u32, measure: &Value| {
            json!({ "format": format, "version": version, "measure": measure }).to_string()
        };
        for (text, why) in [
            (record(FORMAT, VERSION + 1, &whole), "другая версия Studio"),
            (record("mixpilot-editor", VERSION, &whole), "это не измерение"),
            (record(FORMAT, VERSION, &partial), "файл повреждён"),
            ("{}".to_string(), "это не измерение"),
            ("{ обрыв".to_string(), "файл повреждён"),
        ] {
            std::fs::write(&files.measure, &text).unwrap();
            let told = files.load_measure().unwrap().unwrap_err();
            assert!(told.contains(why), "{told}");
        }
        std::fs::remove_dir_all(files.measure.parent().unwrap()).unwrap();
    }

    #[test]
    fn the_files_of_a_solution_lie_side_by_side() {
        let named = ReferenceFiles::beside(PathBuf::from("/l/other.mixproj"));
        assert_eq!(named.wav, Path::new("/l/other.wav"));
        assert_eq!(named.measure, Path::new("/l/other.json"));
        let usual = ReferenceFiles::in_dir(Path::new("/s/edit-01"));
        assert_eq!(usual.project, Path::new("/s/edit-01/reference.mixproj"));
    }
}
