//! По каким расширениям узнаются записи.
//!
//! Что внутри файла, решает не расширение, а он сам: файл с чужим именем тоже откроется. Списки нужны там,
//! где файлов много: окну выбора файла и папке, из которой берут все записи сразу.

use std::path::Path;

/// Звук.
pub const SOUND: [&str; 60] = [
    "wav", "wave", "bwf", "rf64", "w64", // без сжатия
    "mp3", "mp2", "mp1", "mpa", "mpga", // MPEG
    "m4a", "m4b", "m4r", "m4p", "aac", "adts", "caf", // Apple
    "flac", "fla", "ogg", "oga", "opus", "spx", "weba", "mka", // открытые
    "aif", "aiff", "aifc", "au", "snd", "iff", "8svx", // старые студии
    "wma", "xwma", "voc", // Windows
    "ac3", "ec3", "eac3", "dts", "dtshd", "mlp", "thd", // звук фильмов
    "ape", "wv", "tta", "tak", "mpc", "shn", "qoa", // сжатие без потерь и редкое
    "dsf", "dff", // DSD
    "amr", "awb", "3ga", "gsm", "qcp", "dss", // телефоны и диктофоны
    "ra", "oma", "aa3", // Real и Sony
];

/// Видео: из него берётся звук.
pub const VIDEO: [&str; 28] = [
    "mp4", "m4v", "mov", "qt", "mkv", "webm", "avi", "divx", "wmv", "asf", "mpg", "mpeg", "vob", "ts", "mts",
    "m2ts", "m2t", "3gp", "3g2", "flv", "f4v", "ogv", "ogm", "mxf", "dv", "wtv", "rm", "rmvb",
];

/// Расширение файла маленькими буквами.
fn extension(path: &Path) -> Option<String> {
    Some(path.extension()?.to_str()?.to_lowercase())
}

/// Файл называется как запись звука.
pub fn is_sound(path: &Path) -> bool {
    extension(path).is_some_and(|name| SOUND.contains(&name.as_str()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sound_is_known_by_its_name() {
        for name in ["песня.mp3", "Песня.MP3", "запись.WAV", "a.b.flac", "голос.m4a"] {
            assert!(is_sound(Path::new(name)), "{name}");
        }
        for name in [
            "песня",
            "mp3",
            "обложка.jpg",
            "видео.mp4",
            "проект.mixproj",
            ".mp3",
        ] {
            assert!(!is_sound(Path::new(name)), "{name}");
        }
    }

    #[test]
    fn the_lists_name_every_kind_once() {
        let mut all: Vec<&str> = SOUND.iter().chain(&VIDEO).copied().collect();
        let count = all.len();
        all.sort_unstable();
        all.dedup();
        assert_eq!(all.len(), count);
        assert!(all.iter().all(|name| *name == name.to_lowercase()));
    }
}
