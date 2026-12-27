//! Записи, которые приходят на ленту: папки раскрываются, а длинная запись, разбитая рекордером на
//! несколько файлов, узнаётся и ложится подряд на одну дорожку.
//!
//! Рекордер начинает новый файл сам, когда прежний дорос до предела (1, 2 или 4 ГБ), или когда запись
//! остановили и включили снова. Имена таких файлов отличаются только номером. У мультитрека имена
//! тоже с номерами, но все файлы одной длины: они ложатся рядом, каждый на свою дорожку.

use mixpilot_editor_core::{Source, Time};
use mixpilot_ffmpeg::kinds;
use std::cmp::Ordering;
use std::path::{Path, PathBuf};

/// Самый длинный файл рекордера не короче этого, с. Короче — это дубли или инструменты песни: их
/// сравнивают и сводят, и каждому нужна своя дорожка.
const LONG: f64 = 600.0;
/// Длины, которые отличаются меньше, чем на столько секунд, — одинаковые.
const SAME: f64 = 1.0;
/// Пределы, на которых рекордеры начинают новый файл, байт.
const LIMITS: [u64; 2] = [1 << 31, 1 << 32];
/// Сколько файл может не дойти до предела, доля от него.
const SHORT_OF: f64 = 0.005;

/// Файл записи: что нужно знать, чтобы решить, куда он ляжет.
#[derive(Debug, Clone, PartialEq)]
pub struct Incoming {
    pub path: PathBuf,
    pub rate: u32,
    pub channels: u16,
    pub frames: u64,
    /// Размер файла, байт. Ноль — неизвестен.
    pub size: u64,
}

impl Incoming {
    /// Запись, которая уже лежит в проекте.
    pub fn laid(source: &Source) -> Incoming {
        let path = PathBuf::from(&source.path);
        Incoming {
            size: size(&path),
            path,
            rate: source.sample_rate,
            channels: source.channels,
            frames: source.frames,
        }
    }

    pub fn length(&self) -> Time {
        Time::from_frames(self.frames as i64, self.rate)
    }
}

/// Размер файла, байт. Ноль — файла нет.
pub fn size(path: &Path) -> u64 {
    std::fs::metadata(path).map_or(0, |file| file.len())
}

/// Вместо папок — записи, которые лежат прямо в них, по порядку имён. Второе — имена папок, в которых
/// записей нет.
pub fn unfold(paths: &[PathBuf]) -> (Vec<PathBuf>, Vec<String>) {
    let (mut files, mut empty) = (Vec::new(), Vec::new());
    for path in paths {
        if !path.is_dir() {
            files.push(path.clone());
            continue;
        }
        let mut inside: Vec<PathBuf> = std::fs::read_dir(path)
            .into_iter()
            .flatten()
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| is_recording(path))
            .collect();
        // рядом с WAV часто лежит он же, сжатый: второй раз на ленте он не нужен
        let whole: Vec<String> = inside
            .iter()
            .filter(|path| is_wav(path))
            .map(|path| stem(path))
            .collect();
        inside.retain(|path| is_wav(path) || !whole.contains(&stem(path)));
        if inside.is_empty() {
            empty.push(
                path.file_name()
                    .unwrap_or(path.as_os_str())
                    .to_string_lossy()
                    .into_owned(),
            );
        }
        inside.sort_by(|a, b| by_name(a, b));
        files.append(&mut inside);
    }
    (files, empty)
}

/// Файл со звуком. Файлы с точки macOS кладёт рядом с настоящими на флешках: звука в них нет.
fn is_recording(path: &Path) -> bool {
    kinds::is_sound(path) && !stem(path).starts_with('.') && path.is_file()
}

fn is_wav(path: &Path) -> bool {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("wav") || e.eq_ignore_ascii_case("wave"))
}

/// Одна запись, которую рекордер разбил на файлы: их формат одинаков, имена отличаются только
/// номером, а длины разные. Длины могут и совпасть, если все файлы доросли до предела рекордера.
pub fn is_one_recording(files: &[Incoming]) -> bool {
    let [first, rest @ ..] = files else {
        return false;
    };
    if rest.is_empty() {
        return false;
    }
    let name = without_numbers(&stem(&first.path));
    let alike = rest.iter().all(|file| {
        (file.rate, file.channels) == (first.rate, first.channels)
            && file.path != first.path
            && without_numbers(&stem(&file.path)) == name
    });
    let lengths = files.iter().map(|file| file.length().as_secs_f64());
    let longest = lengths.clone().fold(0.0, f64::max);
    let shortest = lengths.fold(f64::INFINITY, f64::min);
    let full = || files.iter().all(|file| is_full(file.size));
    alike && longest >= LONG && (longest - shortest > SAME || full())
}

/// Продолжают ли `files` запись, начало которой уже лежит на ленте файлами `laid`: имена новых идут
/// следом. Те и другие — по порядку.
pub fn goes_on(laid: &[Incoming], files: &[Incoming]) -> bool {
    let (Some(last), Some(first)) = (laid.last(), files.first()) else {
        return false;
    };
    let all: Vec<Incoming> = laid.iter().chain(files).cloned().collect();
    by_name(&last.path, &first.path).is_lt() && is_one_recording(&all)
}

/// Дорос ли файл до предела рекордера: тогда запись продолжается в следующем.
fn is_full(size: u64) -> bool {
    LIMITS.iter().any(|&limit| {
        let short = limit as f64 - size as f64;
        (0.0..=SHORT_OF * limit as f64).contains(&short)
    })
}

/// Порядок имён, как его видит человек: «запись 2» раньше, чем «запись 10».
pub fn by_name(a: &Path, b: &Path) -> Ordering {
    let (a, b) = (stem(a).to_lowercase(), stem(b).to_lowercase());
    pieces(&a).cmp(pieces(&b)).then_with(|| a.cmp(&b))
}

fn stem(path: &Path) -> String {
    path.file_stem()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}

/// Имя кусками: числа сравниваются как числа, остальное — как слова. Число раньше слова.
fn pieces(name: &str) -> impl Iterator<Item = (u128, &str)> {
    let mut rest = name;
    std::iter::from_fn(move || {
        let digits = rest.chars().next()?.is_ascii_digit();
        let end = rest
            .find(|c: char| c.is_ascii_digit() != digits)
            .unwrap_or(rest.len());
        let (piece, tail) = rest.split_at(end);
        rest = tail;
        Some(match piece.parse() {
            Ok(number) if digits => (number, ""),
            _ => (u128::MAX, piece),
        })
    })
}

/// Имя без номеров: «ZOOM0001» и «ZOOM0002» — «ZOOM#». Номер, который рекордер дописал в конец
/// («260517» и «260517_001»), отбрасывается вместе с чёрточкой.
fn without_numbers(name: &str) -> String {
    let mut plain = String::new();
    for (number, word) in pieces(name) {
        plain.push_str(if number == u128::MAX { word } else { "#" });
    }
    let mut plain = plain.as_str();
    while let Some(shorter) = plain.trim_end_matches(')').strip_suffix('#') {
        plain = shorter.trim_end_matches([' ', '_', '-', '.', '(']);
    }
    plain.to_lowercase()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn files(all: &[(&str, f64)]) -> Vec<Incoming> {
        all.iter()
            .map(|(name, minutes)| Incoming {
                path: PathBuf::from(format!("/записи/{name}.wav")),
                rate: 48_000,
                channels: 2,
                frames: (minutes * 60.0 * 48_000.0) as u64,
                size: (minutes * 60.0 * 48_000.0) as u64 * 6,
            })
            .collect()
    }

    #[test]
    fn pieces_of_a_recorder_are_one_recording() {
        for names in [
            ["ZOOM0001", "ZOOM0002", "ZOOM0003"],
            ["STE-000", "STE-000_001", "STE-000_002"],
            ["260517_101500", "260517_113015", "260517_124530"],
            ["00000001", "00000002", "00000003"],
            ["Служение", "Служение (2)", "Служение (3)"],
            [
                "00016 - 04-Jan-26-Recording-at-10-50-01",
                "00017 - 04-Jan-26-Recording-at-10-50-02",
                "00018 - 04-Jan-26-Recording-at-10-50-03",
            ],
        ] {
            let split = files(&[(names[0], 62.1), (names[1], 62.1), (names[2], 17.0)]);
            assert!(is_one_recording(&split), "{names:?}");
        }
    }

    #[test]
    fn tracks_takes_and_strangers_are_not() {
        let not = |all: &[(&str, f64)], why: &str| assert!(!is_one_recording(&files(all)), "{why}");
        not(
            &[("Track01", 95.0), ("Track02", 95.0), ("Track03", 95.0)],
            "мультитрек: длины равны",
        );
        not(&[("Дубль 1", 3.5), ("Дубль 2", 4.1)], "дубли песни");
        not(&[("Голос", 60.0), ("Музыка", 40.0)], "разные имена");
        not(&[("ZOOM0001", 62.0)], "файл один");
        let mut other = files(&[("ZOOM0001", 62.0), ("ZOOM0002", 17.0)]);
        other[1].rate = 44_100;
        assert!(!is_one_recording(&other), "разные частоты");
    }

    #[test]
    fn full_pieces_are_told_from_tracks_by_their_size() {
        // оба файла доросли до 2 ГБ, а третий ещё не принесли
        let mut two = files(&[("Recording-at-10-50-01", 62.13), ("Recording-at-10-50-02", 62.13)]);
        assert!(!is_one_recording(&two), "мультитрек: длины равны");
        for full in [2_147_328_044, 1 << 31, (1 << 32) - 1] {
            two.iter_mut().for_each(|file| file.size = full);
            assert!(is_one_recording(&two), "{full}");
        }
        for less in [0, 2_100_000_000, (1 << 31) + 1, 5_000_000_000] {
            two[1].size = less;
            assert!(!is_one_recording(&two), "{less}");
        }
    }

    #[test]
    fn the_rest_of_a_recording_goes_after_its_beginning() {
        let all = files(&[("ZOOM0001", 62.1), ("ZOOM0002", 62.1), ("ZOOM0003", 17.0)]);
        assert!(goes_on(&all[..2], &all[2..]));
        assert!(goes_on(&all[..1], &all[1..]));
        assert!(!goes_on(&all[2..], &all[..2]), "начало после продолжения");
        assert!(
            !goes_on(&all[..1], &all[1..2]),
            "два файла одной длины — может быть, мультитрек"
        );
        assert!(!goes_on(&[], &all) && !goes_on(&all, &[]));
        let other = files(&[("Хор", 17.0)]);
        assert!(!goes_on(&all[..1], &other), "другая запись");
    }

    #[test]
    fn numbers_in_names_are_numbers() {
        let mut names = [
            "Запись 10",
            "запись 9",
            "Запись 1",
            "ZOOM0002",
            "ZOOM0001",
            "STE-000_001",
            "STE-000",
        ]
        .map(|name| PathBuf::from(format!("{name}.wav")));
        names.sort_by(|a, b| by_name(a, b));
        let names = names.map(|path| stem(&path));
        assert_eq!(
            names,
            [
                "STE-000",
                "STE-000_001",
                "ZOOM0001",
                "ZOOM0002",
                "Запись 1",
                "запись 9",
                "Запись 10"
            ]
        );
    }
}
