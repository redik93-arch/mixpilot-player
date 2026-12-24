//! Что слышно в записи: слова со временем, речь это, пение или музыка, громкость и голоса.
//!
//! Слушает запись отдельная программа `mixpilot-listen` и кладёт услышанное в файл. Здесь — сами
//! данные и этот файл. Звука в нём нет, но слова людей есть: файл лежит только на этом компьютере.

use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::fmt;
use std::fs;
use std::io;
use std::path::Path;

/// Номер вида файла: другой вид — запись слушают заново.
pub const VERSION: u64 = 1;
/// Через сколько секунд стоят значения громкости.
pub const LEVEL_STEP: f64 = 0.1;
/// Окно, в котором слух решает, что звучит, и шаг между окнами, с.
pub const SOUND_WINDOW: f64 = 5.0;
pub const SOUND_STEP: f64 = 2.5;
/// Окно, по которому узнаётся голос, и шаг между окнами, с.
pub const VOICE_WINDOW: f64 = 4.0;
pub const VOICE_STEP: f64 = 2.0;
/// Тише этого, дБFS, громкость не записывается: ниже только тишина.
pub const LEVEL_FLOOR: f32 = -100.0;

/// Слово записи.
#[derive(Debug, Clone, PartialEq)]
pub struct Word {
    /// Начало и конец, секунды от начала записи.
    pub from: f64,
    pub to: f64,
    pub text: String,
}

/// Что звучит в одном окне: уверенность слуха от 0 до 1.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Sounds {
    pub speech: f32,
    pub music: f32,
    pub singing: f32,
    pub clapping: f32,
}

/// Голос в одном окне: направление в пространстве голосов. У одного человека направления близки.
pub type Voice = Vec<f32>;

/// Всё, что услышано в одной записи.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Hearing {
    /// Длина записи, с.
    pub seconds: f64,
    /// Громкость каждые [`LEVEL_STEP`] секунд, дБFS.
    pub levels: Vec<f32>,
    /// Окна по [`SOUND_WINDOW`] секунд через [`SOUND_STEP`].
    pub sounds: Vec<Sounds>,
    /// Слова по порядку.
    pub words: Vec<Word>,
    /// Окна по [`VOICE_WINDOW`] секунд через [`VOICE_STEP`]. Где не говорят, голоса нет.
    pub voices: Vec<Option<Voice>>,
}

/// Почему услышанное не прочиталось.
#[derive(Debug)]
pub enum HearingError {
    Io(io::Error),
    /// Файл другого вида или испорчен.
    Format(String),
}

impl fmt::Display for HearingError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            HearingError::Io(e) => write!(f, "{e}"),
            HearingError::Format(why) => f.write_str(why),
        }
    }
}

impl std::error::Error for HearingError {}

/// Как услышанное лежит в файле: числа целые, голоса байтами — так двухчасовая запись занимает
/// около двух мегабайт.
#[derive(Serialize, Deserialize)]
struct Stored {
    v: u64,
    seconds: f64,
    /// Десятые доли децибела.
    levels: Vec<i16>,
    /// Сотые доли: речь, музыка, пение, хлопки.
    sounds: Vec<[u8; 4]>,
    /// От и до в сотых долях секунды и слово.
    words: Vec<(u64, u64, String)>,
    voices: StoredVoices,
}

#[derive(Serialize, Deserialize)]
struct StoredVoices {
    /// Сколько чисел в одном голосе.
    size: usize,
    /// Числа всех окон подряд, по байту на число. Где голоса нет, одни нули.
    data: String,
}

impl Hearing {
    /// Записать в файл `path`. Недописанный файл под этим именем не появится.
    pub fn save(&self, path: &Path) -> io::Result<()> {
        let mut part = path.as_os_str().to_owned();
        part.push(".part");
        let part = Path::new(&part);
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)?;
        }
        fs::write(part, self.to_json().to_string())?;
        fs::rename(part, path)
    }

    pub fn load(path: &Path) -> Result<Hearing, HearingError> {
        let bytes = fs::read(path).map_err(HearingError::Io)?;
        Hearing::from_json(&bytes)
    }

    pub fn to_json(&self) -> Value {
        let size = self.voices.iter().flatten().map(Vec::len).max().unwrap_or(0);
        let mut data = Vec::with_capacity(size * self.voices.len());
        for voice in &self.voices {
            match voice {
                Some(voice) => {
                    // важно только направление: самое большое число занимает весь байт
                    let most = voice.iter().fold(1e-9f32, |most, x| most.max(x.abs()));
                    data.extend(voice.iter().map(|x| (x / most * 127.0).round() as i8 as u8));
                }
                None => data.extend(std::iter::repeat_n(0u8, size)),
            }
        }
        let hundredths = |x: f32| (x.clamp(0.0, 1.0) * 100.0).round() as u8;
        json!(Stored {
            v: VERSION,
            seconds: self.seconds,
            levels: self
                .levels
                .iter()
                .map(|db| (db.max(LEVEL_FLOOR) * 10.0).round() as i16)
                .collect(),
            sounds: self
                .sounds
                .iter()
                .map(|s| [s.speech, s.music, s.singing, s.clapping].map(hundredths))
                .collect(),
            words: self
                .words
                .iter()
                .map(|w| {
                    let at = |t: f64| (t.max(0.0) * 100.0).round() as u64;
                    (at(w.from), at(w.to), w.text.clone())
                })
                .collect(),
            voices: StoredVoices {
                size,
                data: STANDARD.encode(data),
            },
        })
    }

    pub fn from_json(bytes: &[u8]) -> Result<Hearing, HearingError> {
        let bad = |why: &str| HearingError::Format(why.to_string());
        let raw: Value = serde_json::from_slice(bytes).map_err(|_| bad("файл услышанного испорчен"))?;
        if raw.get("v").and_then(Value::as_u64) != Some(VERSION) {
            return Err(bad("файл услышанного от другой версии"));
        }
        let stored: Stored = serde_json::from_value(raw).map_err(|_| bad("файл услышанного испорчен"))?;
        let data = STANDARD
            .decode(&stored.voices.data)
            .map_err(|_| bad("в файле услышанного испорчены голоса"))?;
        let voices = match stored.voices.size {
            0 => Vec::new(),
            size => data
                .chunks_exact(size)
                .map(|bytes| {
                    let silent = bytes.iter().all(|b| *b == 0);
                    (!silent).then(|| bytes.iter().map(|b| f32::from(*b as i8) / 127.0).collect())
                })
                .collect(),
        };
        Ok(Hearing {
            seconds: stored.seconds,
            levels: stored.levels.iter().map(|db| f32::from(*db) / 10.0).collect(),
            sounds: stored
                .sounds
                .iter()
                .map(|s| {
                    let [speech, music, singing, clapping] = s.map(|x| f32::from(x) / 100.0);
                    Sounds {
                        speech,
                        music,
                        singing,
                        clapping,
                    }
                })
                .collect(),
            words: stored
                .words
                .into_iter()
                .map(|(from, to, text)| Word {
                    from: from as f64 / 100.0,
                    to: to as f64 / 100.0,
                    text,
                })
                .collect(),
            voices,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn heard() -> Hearing {
        Hearing {
            seconds: 12.5,
            levels: vec![-30.0, -12.3, LEVEL_FLOOR],
            sounds: vec![Sounds {
                speech: 0.81,
                music: 0.02,
                singing: 0.0,
                clapping: 1.0,
            }],
            words: vec![Word {
                from: 1.25,
                to: 1.6,
                text: "Здравствуйте,".into(),
            }],
            voices: vec![None, Some(vec![1.0, -1.0, 0.0])],
        }
    }

    #[test]
    fn what_was_heard_comes_back_from_the_file() {
        let heard = heard();
        let back = Hearing::from_json(heard.to_json().to_string().as_bytes()).expect("читается");
        assert_eq!(back, heard);
    }

    #[test]
    fn a_file_of_another_version_is_not_taken() {
        let mut raw = heard().to_json();
        raw["v"] = json!(VERSION + 1);
        assert!(matches!(
            Hearing::from_json(raw.to_string().as_bytes()),
            Err(HearingError::Format(_))
        ));
        assert!(Hearing::from_json(b"{").is_err());
        assert!(Hearing::from_json(b"[]").is_err());
    }
}
