//! Одна и та же секунда звука в разных форматах: распакованная, она та же, той же длины и на том же
//! месте. Записи посчитаны, см. `fixtures/make.py`.

use mixpilot_ffmpeg::{unpack, Error, Progress, Unpacked};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

const RATE: u32 = 44_100;

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name)
}

/// Своя папка проверки.
fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("mixpilot-ffmpeg-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// Готовый WAV: какие в нём числа и сами сэмплы от −1 до 1.
struct Wav {
    /// 1 — целые числа, 3 — с плавающей точкой.
    tag: u16,
    channels: usize,
    rate: u32,
    bits: u16,
    samples: Vec<f64>,
}

impl Wav {
    fn read(path: &Path) -> Wav {
        let bytes = std::fs::read(path).unwrap();
        let short = |at: usize| u16::from_le_bytes([bytes[at], bytes[at + 1]]);
        let long = |at: usize| u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap());
        assert_eq!((&bytes[..4], &bytes[8..16]), (&b"RIFF"[..], &b"WAVEfmt "[..]));
        assert_eq!(&bytes[36..40], b"data");
        // длины в заголовке — настоящие
        assert_eq!(long(4) as usize, bytes.len() - 8);
        assert_eq!(long(40) as usize, bytes.len() - 44);
        let bits = short(34);
        let width = usize::from(bits / 8);
        let sample = |b: &[u8]| match width {
            2 => f64::from(i16::from_le_bytes([b[0], b[1]])) / 32_768.0,
            3 => f64::from(i32::from_le_bytes([0, b[0], b[1], b[2]])) / 2_147_483_648.0,
            _ => f64::from(f32::from_le_bytes(b.try_into().unwrap())),
        };
        Wav {
            tag: short(20),
            channels: usize::from(short(22)),
            rate: long(24),
            bits,
            samples: bytes[44..].chunks_exact(width).map(sample).collect(),
        }
    }

    fn frames(&self) -> usize {
        self.samples.len() / self.channels
    }

    fn channel(&self, channel: usize) -> Vec<f64> {
        let samples = self.samples.iter().skip(channel);
        samples.step_by(self.channels).copied().collect()
    }
}

fn original() -> Wav {
    Wav::read(&fixture("original.wav"))
}

fn unpacked(from: &Path, name: &str) -> (Unpacked, Wav) {
    let to = scratch(name).join("копия.wav");
    let ready = unpack(from, &to, &AtomicBool::new(false), &mut |_| {}).unwrap();
    let wav = Wav::read(&to);
    assert_eq!(ready.frames, wav.frames() as u64);
    assert_eq!((ready.info.rate, ready.info.bits), (wav.rate, wav.bits));
    assert_eq!(usize::from(ready.info.channels), wav.channels);
    (ready, wav)
}

/// На сколько сэмплов `ours` отстаёт от `right` и во сколько раз, в децибелах, звук громче разницы.
fn compare(ours: &[f64], right: &[f64]) -> (i32, f64) {
    let off = |shift: i32, from: usize, to: usize| -> f64 {
        let pairs = (from..to).map(|n| (ours[(n as i32 + shift) as usize], right[n]));
        pairs.map(|(a, b)| (a - b).powi(2)).sum()
    };
    // двух щелчков хватает, чтобы узнать место
    let far = |shift: &i32| off(*shift, 2_000, 15_000);
    let shift = (-300..=300).min_by(|a, b| far(a).total_cmp(&far(b))).unwrap();
    let (from, to) = (2_000, right.len() - 4_000);
    let loud: f64 = right[from..to].iter().map(|sample| sample.powi(2)).sum();
    (shift, 10.0 * (loud / off(shift, from, to).max(1e-30)).log10())
}

/// Звук без потерь — те же самые числа.
#[test]
fn lossless_sound_is_the_same_to_the_last_bit() {
    let right = original();
    for name in ["exact.flac", "exact.m4a"] {
        let (ready, wav) = unpacked(&fixture(name), name);
        assert_eq!(
            (wav.tag, wav.bits, wav.rate, wav.channels),
            (1, 16, RATE, 2),
            "{name}"
        );
        assert_eq!(ready.damaged, 0, "{name}");
        assert!(wav.samples == right.samples, "{name}");
    }
    // 24 бита остаются 24 битами: в 16 такой звук бы не поместился
    let (_, wav) = unpacked(&fixture("exact24.flac"), "exact24");
    assert_eq!((wav.tag, wav.bits, wav.frames()), (1, 24, right.frames()));
    let step = 1.0 / 8_388_608.0;
    for (ours, right) in wav.samples.iter().zip(&right.samples) {
        assert!((ours - right * 0.7).abs() <= step, "{ours} {right}");
    }
    let fine = |sample: &f64| (sample * 32_768.0).fract() != 0.0;
    assert!(wav.samples.iter().filter(|sample| fine(sample)).count() > 50_000);
}

/// Сжатый с потерями звук стоит на том же месте и не длиннее: ни тишины в начале, ни хвоста, которые
/// добавил кодировщик.
#[test]
fn lossy_sound_keeps_its_place_and_length() {
    let right = original();
    for name in ["tone.mp3", "tone.m4a", "tone.ogg", "video.mp4"] {
        let (ready, wav) = unpacked(&fixture(name), name);
        assert_eq!(
            (wav.tag, wav.bits, wav.rate, wav.channels),
            (3, 32, RATE, 2),
            "{name}"
        );
        assert_eq!((wav.frames(), ready.damaged), (right.frames(), 0), "{name}");
        for channel in 0..2 {
            let (shift, clean) = compare(&wav.channel(channel), &right.channel(channel));
            assert_eq!(shift, 0, "{name}");
            assert!(clean > 18.0, "{name}, канал {channel}: {clean:.1} дБ");
        }
    }
}

/// Opus всегда 48 кГц, а wma начинает со второго куска.
#[test]
fn other_kinds_are_read_too() {
    let (ready, wav) = unpacked(&fixture("tone.opus"), "opus");
    assert_eq!((wav.rate, wav.channels, wav.frames()), (48_000, 2, 48_000));
    assert_eq!(ready.info.codec, "opus");
    let (ready, wav) = unpacked(&fixture("tone.wma"), "wma");
    assert_eq!((wav.rate, wav.channels, ready.damaged), (RATE, 2, 0));
    assert!(wav.frames().abs_diff(RATE as usize) < 4_096, "{}", wav.frames());
    assert_eq!(
        (ready.info.container.as_str(), ready.info.codec.as_str()),
        ("asf", "wmav2")
    );
}

/// Шесть каналов фильма сводятся в стерео: левое остаётся слева, правое справа.
#[test]
fn a_film_becomes_stereo() {
    let right = original();
    let (ready, wav) = unpacked(&fixture("film.ac3"), "film");
    assert_eq!((ready.info.file_channels, wav.channels), (6, 2));
    for channel in 0..2 {
        // ac3 сам отстаёт на 256 сэмплов, и в файле об этом ничего не сказано
        let (shift, clean) = compare(&wav.channel(channel), &right.channel(channel));
        assert_eq!(shift, 256);
        assert!(clean > 18.0, "канал {channel}: {clean:.1} дБ");
    }
}

/// AIFF и WAV с числами задом наперёд, которых обычное чтение WAV не знает.
#[test]
fn an_aiff_is_read_exactly() {
    let right = std::fs::read(fixture("original.wav")).unwrap()[44..].to_vec();
    let mut sound = right.clone();
    sound.chunks_exact_mut(2).for_each(|pair| pair.swap(0, 1));
    let mut file = b"FORM".to_vec();
    file.extend((sound.len() as u32 + 46).to_be_bytes());
    file.extend(b"AIFFCOMM\0\0\0\x12\0\x02");
    file.extend((sound.len() as u32 / 4).to_be_bytes());
    // 16 бит и 44 100 в 80-битном числе с плавающей точкой
    file.extend(b"\0\x10\x40\x0e\xac\x44\0\0\0\0\0\0SSND");
    file.extend((sound.len() as u32 + 8).to_be_bytes());
    file.extend([0; 8]);
    file.extend(&sound);
    let path = scratch("aiff").join("Запись диктора.aif");
    std::fs::write(&path, file).unwrap();
    let (_, wav) = unpacked(&path, "aiff-copy");
    assert_eq!((wav.tag, wav.bits, wav.rate), (1, 16, RATE));
    assert!(wav.samples == original().samples);
}

fn refused(from: &Path) -> Error {
    let to = scratch("refused").join("копия.wav");
    let stop = AtomicBool::new(false);
    unpack(from, &to, &stop, &mut |_| {}).expect_err("файл открылся")
}

/// Что не звук, то не открывается, и сказано почему.
#[test]
fn what_is_not_sound_is_told_in_words() {
    let dir = scratch("not-sound");
    let text = dir.join("слова песни.mp3");
    std::fs::write(&text, "Это просто текст, хоть и назван песней. ".repeat(200)).unwrap();
    assert!(matches!(refused(&text), Error::NotSound), "{:?}", refused(&text));
    let empty = dir.join("пусто.m4a");
    std::fs::write(&empty, "").unwrap();
    assert!(matches!(refused(&empty), Error::NotSound));
    assert!(matches!(refused(&dir), Error::NotSound | Error::Io(_)));
    assert!(matches!(refused(&fixture("silent.mp4")), Error::NoSound));
    let missing = refused(&dir.join("нет.mp3"));
    assert_eq!(missing.to_string(), "файла нет на месте");
}

/// Покупка с защитой называется своим именем.
#[test]
fn a_protected_file_is_named_so() {
    let mut bytes = std::fs::read(fixture("tone.m4a")).unwrap();
    let kind = bytes.windows(4).rposition(|word| word == b"mp4a").unwrap();
    bytes[kind..kind + 4].copy_from_slice(b"drms");
    let path = scratch("protected").join("покупка.m4p");
    std::fs::write(&path, bytes).unwrap();
    assert!(matches!(refused(&path), Error::Protected), "{:?}", refused(&path));
}

/// Испорченное место становится тишиной той же длины: всё после него остаётся там, где было.
#[test]
fn a_damaged_place_does_not_move_the_rest() {
    let right = original();
    let mut bytes = std::fs::read(fixture("exact.flac")).unwrap();
    let middle = bytes.len() / 2;
    bytes[middle..middle + 40].fill(0x55);
    let path = scratch("damaged").join("испорчен.flac");
    std::fs::write(&path, bytes).unwrap();
    let (ready, wav) = unpacked(&path, "damaged-copy");
    assert_eq!(wav.frames(), right.frames());
    assert!(ready.damaged > 0 && ready.damaged < 10_000, "{}", ready.damaged);
    let last = wav.samples.len() - 20_000;
    assert!(wav.samples[last..] == right.samples[last..]);
    assert!(wav.samples[..20_000] == right.samples[..20_000]);
}

/// Файл, который скачался не до конца, открывается до того места, которое есть.
#[test]
fn half_a_file_is_half_the_sound() {
    let bytes = std::fs::read(fixture("tone.mp3")).unwrap();
    let path = scratch("half").join("половина.mp3");
    std::fs::write(&path, &bytes[..bytes.len() / 2]).unwrap();
    let (_, wav) = unpacked(&path, "half-copy");
    assert!((15_000..30_000).contains(&wav.frames()), "{}", wav.frames());
}

#[test]
fn unpacking_stops_when_asked() {
    let to = scratch("stopped").join("копия.wav");
    let result = unpack(&fixture("tone.mp3"), &to, &AtomicBool::new(true), &mut |_| {});
    assert!(matches!(result, Err(Error::Stopped)));
}

/// Сначала известно, сколько места займёт копия, потом видно, сколько прочитано.
#[test]
fn the_size_of_the_copy_is_known_beforehand() {
    let to = scratch("size").join("копия.wav");
    let mut told = Vec::new();
    let stop = AtomicBool::new(false);
    unpack(&fixture("exact.flac"), &to, &stop, &mut |progress| {
        told.push(progress)
    })
    .unwrap();
    assert_eq!(told.first(), Some(&Progress::Size(u64::from(RATE) * 4)));
}
