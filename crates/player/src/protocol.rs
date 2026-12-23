//! Протокол плеера: строка JSON на команду в stdin, строка JSON на ответ или событие в stdout.
//!
//! Подробное описание с примерами — в `docs/protocol.md`. Здесь только разбор команд.
//! Секунды — числа с дробной частью, выходы звуковой карты и дорожки считаются с единицы,
//! как их видит человек на пульте.

use serde::{Deserialize, Deserializer};
use serde_json::Value;
use std::path::PathBuf;

/// Версия протокола: растёт, когда старый клиент перестаёт понимать ответы.
pub const PROTOCOL: u32 = 1;

/// Тише этого гейна дорожка молчит совсем.
pub const SILENCE_DB: f32 = -150.0;

#[derive(Debug, Deserialize)]
#[serde(tag = "cmd", rename_all = "lowercase")]
pub enum Request {
    Hello,
    Devices,
    Open(OpenRequest),
    Close,
    Load(LoadRequest),
    Use {
        song: String,
    },
    Unload {
        song: String,
    },
    Play,
    Stop,
    Seek {
        pos: f64,
    },
    Loop {
        start: f64,
        end: f64,
    },
    Repeat {
        on: bool,
    },
    Gain {
        track: u32,
        #[serde(deserialize_with = "db_or_silence")]
        db: f32,
    },
    Mute {
        track: u32,
        on: bool,
    },
    Tone(ToneRequest),
    /// Изменения на пульте домашнего режима, по порядку.
    Console {
        set: Vec<Value>,
    },
    /// Метры пульта и кадр спектра.
    Meters,
    Status,
    Render {
        frames: u64,
    },
    Quit,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpenRequest {
    /// `asio`, `wasapi` (Windows), `coreaudio` (macOS) или `null` (звуковая карта без звука: для
    /// проверок и разработки).
    #[serde(default = "default_host")]
    pub host: String,
    /// Часть имени звуковой карты, регистр не важен. Нет — первая карта хоста.
    #[serde(default)]
    pub device: Option<String>,
    /// Сколько выходов нужно.
    #[serde(default = "default_outs")]
    pub outs: usize,
    #[serde(default = "default_rate")]
    pub rate: u32,
    /// Размер буфера в кадрах. Нет — как предлагает драйвер.
    #[serde(default)]
    pub buffer: Option<u32>,
    /// Только `null`: без часов, звук считается по команде `render`.
    #[serde(default)]
    pub manual: bool,
    /// Только `null` с `manual`: записать посчитанный звук в WAV.
    #[serde(default)]
    pub record: Option<PathBuf>,
    /// Домашний режим: дорожки идут на 24 канала пульта, в карту — его стерео-мастер.
    #[serde(default)]
    pub console: bool,
}

fn default_host() -> String {
    if cfg!(target_os = "macos") {
        "coreaudio".into()
    } else {
        "asio".into()
    }
}

fn default_outs() -> usize {
    14
}

fn default_rate() -> u32 {
    48_000
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LoadRequest {
    /// Имя песни: по нему её потом включают (`use`) и выгружают (`unload`).
    pub song: String,
    pub tracks: Vec<TrackRequest>,
    /// Сразу сделать песню текущей.
    #[serde(default)]
    pub activate: bool,
    /// Читать файлы заново, даже если такая песня уже в памяти.
    #[serde(default)]
    pub reload: bool,
    /// Длина песни, секунды: после последнего куска играет тишина. Нет — до конца последнего куска.
    #[serde(default)]
    pub seconds: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TrackRequest {
    /// Номер дорожки для команд `gain` и `mute`. Нет — порядковый номер в списке, с единицы.
    #[serde(default)]
    pub id: Option<u32>,
    #[serde(default)]
    pub name: String,
    /// Выход звуковой карты, с единицы.
    pub out: usize,
    #[serde(default, deserialize_with = "db_or_silence")]
    pub gain_db: f32,
    #[serde(default)]
    pub mute: bool,
    #[serde(default)]
    pub items: Vec<ItemRequest>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ItemRequest {
    pub file: PathBuf,
    /// Канал файла, с нуля.
    #[serde(default)]
    pub channel: usize,
    /// Место на шкале песни, секунды.
    #[serde(default)]
    pub position: f64,
    /// С какого места файла начинать, секунды.
    #[serde(default)]
    pub soffs: f64,
    /// Длина, секунды. Нет — до конца файла.
    #[serde(default)]
    pub length: Option<f64>,
    /// Громкость куска, дБ. Нет — 0, как в файле.
    #[serde(default, deserialize_with = "db_or_silence")]
    pub gain_db: f32,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToneRequest {
    /// Выход, с единицы. `null` или нет поля — выключить тон.
    #[serde(default)]
    pub out: Option<usize>,
    #[serde(default = "default_tone_freq")]
    pub freq: f32,
    /// Уровень, дБ от полной шкалы.
    #[serde(default = "default_tone_db")]
    pub db: f32,
}

fn default_tone_freq() -> f32 {
    1000.0
}

fn default_tone_db() -> f32 {
    -30.0
}

/// Гейн в дБ. JSON не умеет записать «минус бесконечность»: JavaScript пишет вместо неё `null`,
/// поэтому `null` здесь значит «тишина».
fn db_or_silence<'de, D: Deserializer<'de>>(deserializer: D) -> Result<f32, D::Error> {
    let value = Option::<f64>::deserialize(deserializer)?;
    Ok(match value {
        Some(db) if db.is_finite() => (db as f32).max(SILENCE_DB),
        _ => SILENCE_DB,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(text: &str) -> Request {
        serde_json::from_str(text).unwrap()
    }

    #[test]
    fn commands_are_parsed_and_extra_fields_ignored() {
        assert!(matches!(parse(r#"{"id":7,"cmd":"play"}"#), Request::Play));
        assert!(matches!(parse(r#"{"cmd":"seek","pos":12.5}"#), Request::Seek { pos } if pos == 12.5));
        assert!(
            matches!(parse(r#"{"cmd":"gain","track":3,"db":-12}"#), Request::Gain { track: 3, db } if db == -12.0)
        );
        assert!(
            matches!(parse(r#"{"cmd":"gain","track":3,"db":null}"#), Request::Gain { db, .. } if db == SILENCE_DB)
        );
        assert!(matches!(parse(r#"{"cmd":"tone"}"#), Request::Tone(t) if t.out.is_none()));
        assert!(matches!(
            parse(r#"{"cmd":"tone","out":5}"#),
            Request::Tone(t) if t.out == Some(5) && t.freq == 1000.0 && t.db == -30.0
        ));
    }

    #[test]
    fn open_has_stand_defaults() {
        let Request::Open(open) = parse(r#"{"cmd":"open"}"#) else {
            panic!()
        };
        assert_eq!((open.host, open.outs, open.rate), (default_host(), 14, 48_000));
        assert!(open.device.is_none() && open.buffer.is_none() && !open.manual && !open.console);
    }

    #[test]
    fn console_changes_come_as_a_list() {
        let Request::Console { set } =
            parse(r#"{"cmd":"console","set":[{"ch":0,"fader":1},{"master":0.5}]}"#)
        else {
            panic!()
        };
        assert_eq!(set.len(), 2);
        assert!(matches!(parse(r#"{"cmd":"meters"}"#), Request::Meters));
        let Request::Open(open) = parse(r#"{"cmd":"open","host":"wasapi","console":true}"#) else {
            panic!()
        };
        assert!(open.console);
    }

    #[test]
    fn load_reads_tracks_and_items() {
        let text = r#"{"cmd":"load","song":"урок 1","activate":true,"tracks":[
            {"id":4,"name":"Бас","out":3,"gainDb":-6,"items":[{"file":"C:\\Уроки\\bass.wav","position":0.5,"soffs":0.25,"length":10}]},
            {"out":1,"gainDb":null}
        ]}"#;
        let Request::Load(load) = parse(text) else {
            panic!()
        };
        assert_eq!(load.song, "урок 1");
        assert!(load.activate && !load.reload);
        let bass = &load.tracks[0];
        assert_eq!(
            (bass.id, bass.name.as_str(), bass.out, bass.gain_db),
            (Some(4), "Бас", 3, -6.0)
        );
        let item = &bass.items[0];
        assert_eq!(item.file, PathBuf::from("C:\\Уроки\\bass.wav"));
        assert_eq!(
            (item.channel, item.position, item.soffs, item.length, item.gain_db),
            (0, 0.5, 0.25, Some(10.0), 0.0)
        );
        let silent = &load.tracks[1];
        assert_eq!(
            (silent.id, silent.gain_db, silent.items.len()),
            (None, SILENCE_DB, 0)
        );
    }

    #[test]
    fn unknown_commands_are_errors() {
        assert!(serde_json::from_str::<Request>(r#"{"cmd":"dance"}"#).is_err());
        assert!(serde_json::from_str::<Request>(r#"{"cmd":"seek"}"#).is_err());
        assert!(serde_json::from_str::<Request>(r#"{"pos":1}"#).is_err());
    }
}
