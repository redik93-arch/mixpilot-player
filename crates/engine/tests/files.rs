//! Чтение файлов: свой разбор WAV сверяется с независимой библиотекой (hound), загрузка песни —
//! с тем, что записано в файлы.

use mixpilot_engine::wav::{self, WavError, WavWriter};
use mixpilot_engine::{ItemSpec, LoadError, Song, SongSpec, TrackSpec};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};

/// Папка для файлов одного теста; удаляется, когда тест закончился.
struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> TempDir {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "mixpilot-engine-{}-{}-{name}",
            std::process::id(),
            NEXT.fetch_add(1, SeqCst)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        TempDir(dir)
    }

    fn path(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn spec(channels: u16, rate: u32, bits: u16, float: bool) -> hound::WavSpec {
    hound::WavSpec {
        channels,
        sample_rate: rate,
        bits_per_sample: bits,
        sample_format: if float {
            hound::SampleFormat::Float
        } else {
            hound::SampleFormat::Int
        },
    }
}

/// Моно-файл 24 бита, как стемы на стенде: сэмпл с номером i равен `f(i)` (целое 24 бита).
fn write_pcm24(path: &Path, rate: u32, frames: usize, f: impl Fn(usize) -> i32) {
    let mut w = hound::WavWriter::create(path, spec(1, rate, 24, false)).unwrap();
    for i in 0..frames {
        w.write_sample(f(i)).unwrap();
    }
    w.finalize().unwrap();
}

#[test]
fn pcm_formats_decode_to_the_same_values_as_hound() {
    let dir = TempDir::new("formats");
    for (bits, scale) in [(16u16, 32_768.0f64), (24, 8_388_608.0), (32, 2_147_483_648.0)] {
        let path = dir.path(&format!("int{bits}.wav"));
        let max = (1i64 << (bits - 1)) - 1;
        let min = -(1i64 << (bits - 1));
        let values: Vec<i32> = [0, 1, -1, max, min, max / 3, min / 7, 12_345, -54_321]
            .iter()
            .map(|&v| v.clamp(min, max) as i32)
            .collect();
        let mut w = hound::WavWriter::create(&path, spec(2, 44_100, bits, false)).unwrap();
        for &v in &values {
            w.write_sample(v).unwrap(); // левый
            w.write_sample(-(v / 2)).unwrap(); // правый
        }
        w.finalize().unwrap();

        let (info, left) = wav::read_channel(&path, 0).unwrap();
        let (_, right) = wav::read_channel(&path, 1).unwrap();
        assert_eq!(info.sample_rate, 44_100);
        assert_eq!(info.channels, 2);
        assert_eq!(info.bytes_per_sample, bits / 8);
        assert!(!info.float);
        assert_eq!(info.frames, values.len() as u64);
        for (i, &v) in values.iter().enumerate() {
            assert_eq!(left[i], (v as f64 / scale) as f32, "{bits} бит, левый, сэмпл {i}");
            assert_eq!(
                right[i],
                (-(v / 2) as f64 / scale) as f32,
                "{bits} бит, правый, сэмпл {i}"
            );
        }
    }
}

#[test]
fn pcm24_survives_the_trip_through_f32_bit_for_bit() {
    // 24 бита целиком помещаются в мантиссу f32: при гейне 0 дБ плеер отдаёт драйверу те же биты
    let dir = TempDir::new("exact");
    let path = dir.path("ramp.wav");
    let value = |i: usize| ((i as i64 * 7_919) % 16_777_216 - 8_388_608) as i32;
    write_pcm24(&path, 48_000, 20_000, value);
    let (_, samples) = wav::read_channel(&path, 0).unwrap();
    for (i, &s) in samples.iter().enumerate() {
        assert_eq!((s as f64 * 8_388_608.0) as i32, value(i), "сэмпл {i}");
    }
}

#[test]
fn float_and_8_bit_files_are_read() {
    let dir = TempDir::new("float");
    let path = dir.path("float.wav");
    let values = [0.0f32, 0.25, -0.5, 1.0, -1.0, 1.0e-6];
    let mut w = hound::WavWriter::create(&path, spec(1, 96_000, 32, true)).unwrap();
    for &v in &values {
        w.write_sample(v).unwrap();
    }
    w.finalize().unwrap();
    let (info, samples) = wav::read_channel(&path, 0).unwrap();
    assert!(info.float);
    assert_eq!(info.sample_rate, 96_000);
    assert_eq!(samples, values);

    let path = dir.path("eight.wav");
    let mut w = hound::WavWriter::create(&path, spec(1, 8_000, 8, false)).unwrap();
    for v in [0i8, 127, -128, 64] {
        w.write_sample(v).unwrap();
    }
    w.finalize().unwrap();
    let (_, samples) = wav::read_channel(&path, 0).unwrap();
    assert_eq!(samples, [0.0, 127.0 / 128.0, -1.0, 0.5]);
}

#[test]
fn extra_chunks_and_unfinished_headers_do_not_confuse_the_reader() {
    let dir = TempDir::new("chunks");
    // руками: RIFF, блок LIST нечётной длины перед fmt, расширенный fmt, длина data не дописана
    let mut bytes: Vec<u8> = Vec::new();
    bytes.extend_from_slice(b"RIFF\0\0\0\0WAVE");
    bytes.extend_from_slice(b"LIST");
    bytes.extend_from_slice(&5u32.to_le_bytes());
    bytes.extend_from_slice(b"abcde\0"); // 5 байт и байт выравнивания
    bytes.extend_from_slice(b"fmt ");
    bytes.extend_from_slice(&40u32.to_le_bytes());
    bytes.extend_from_slice(&0xFFFEu16.to_le_bytes()); // WAVE_FORMAT_EXTENSIBLE
    bytes.extend_from_slice(&1u16.to_le_bytes()); // каналов
    bytes.extend_from_slice(&48_000u32.to_le_bytes());
    bytes.extend_from_slice(&(48_000u32 * 3).to_le_bytes());
    bytes.extend_from_slice(&3u16.to_le_bytes()); // байтов в кадре
    bytes.extend_from_slice(&24u16.to_le_bytes());
    bytes.extend_from_slice(&22u16.to_le_bytes()); // длина расширения
    bytes.extend_from_slice(&24u16.to_le_bytes()); // значащих бит
    bytes.extend_from_slice(&4u32.to_le_bytes()); // маска каналов
    bytes.extend_from_slice(&1u16.to_le_bytes()); // SubFormat: PCM
    bytes.extend_from_slice(&[0, 0, 0, 0, 0x10, 0, 0x80, 0, 0, 0xAA, 0, 0x38, 0x9B, 0x71]);
    bytes.extend_from_slice(b"data");
    bytes.extend_from_slice(&0u32.to_le_bytes()); // программа не дописала длину
    for v in [1i32, -1, 8_388_607, -8_388_608] {
        bytes.extend_from_slice(&v.to_le_bytes()[..3]);
    }
    let path = dir.path("ext.wav");
    std::fs::write(&path, &bytes).unwrap();

    let info = wav::read_info(&path).unwrap();
    assert_eq!(
        (info.sample_rate, info.channels, info.bytes_per_sample),
        (48_000, 1, 3)
    );
    assert_eq!(info.frames, 4);
    let (_, samples) = wav::read_channel(&path, 0).unwrap();
    assert_eq!(
        samples,
        [
            1.0 / 8_388_608.0,
            -1.0 / 8_388_608.0,
            8_388_607.0 / 8_388_608.0,
            -1.0
        ]
    );
}

#[test]
fn broken_files_give_clear_errors() {
    let dir = TempDir::new("broken");
    let missing = wav::read_channel(&dir.path("нет такого.wav"), 0).unwrap_err();
    assert!(matches!(missing, WavError::Io(_)));

    let path = dir.path("text.wav");
    std::fs::write(&path, b"this is not a wav file at all").unwrap();
    let err = wav::read_channel(&path, 0).unwrap_err();
    assert!(err.to_string().contains("не WAV"), "{err}");

    let path = dir.path("mono.wav");
    write_pcm24(&path, 48_000, 10, |i| i as i32);
    let err = wav::read_channel(&path, 1).unwrap_err();
    assert!(err.to_string().contains("нужен канал 2"), "{err}");

    let path = dir.path("rf64.wav");
    std::fs::write(&path, b"RF64\xff\xff\xff\xffWAVEds64").unwrap();
    let err = wav::read_channel(&path, 0).unwrap_err();
    assert!(err.to_string().contains("RF64"), "{err}");
}

#[test]
fn writer_output_is_read_back_exactly() {
    let dir = TempDir::new("writer");
    let path = dir.path("out.wav");
    let mut w = WavWriter::create(&path, 48_000, 3).unwrap();
    let frames: Vec<f32> = (0..300).map(|i| (i as f32 - 150.0) / 150.0).collect();
    w.write(&frames[..150]).unwrap();
    w.write(&frames[150..]).unwrap();
    assert_eq!(w.finish().unwrap(), 100);

    // и hound, и свой разбор видят то же самое
    let mut r = hound::WavReader::open(&path).unwrap();
    assert_eq!(r.spec(), spec(3, 48_000, 32, true));
    let all: Vec<f32> = r.samples::<f32>().map(|s| s.unwrap()).collect();
    assert_eq!(all, frames);
    let (info, third) = wav::read_channel(&path, 2).unwrap();
    assert_eq!(info.frames, 100);
    assert_eq!(
        third,
        frames.iter().skip(2).step_by(3).copied().collect::<Vec<_>>()
    );
}

fn item(file: &Path) -> ItemSpec {
    ItemSpec {
        file: file.to_path_buf(),
        channel: 0,
        position: 0.0,
        soffs: 0.0,
        length: None,
        gain_db: 0.0,
    }
}

fn track(name: &str, out: usize, items: Vec<ItemSpec>) -> TrackSpec {
    TrackSpec {
        name: name.into(),
        out,
        gain_db: 0.0,
        items,
    }
}

#[test]
fn song_is_laid_out_on_the_timeline_from_files() {
    let dir = TempDir::new("song");
    let rate = 48_000u32;
    let kick = dir.path("kick.wav");
    let bass = dir.path("bass.wav");
    write_pcm24(&kick, rate, 48_000, |i| i as i32 + 1);
    write_pcm24(&bass, rate, 24_000, |i| -(i as i32) - 1);

    let spec = SongSpec {
        tracks: vec![
            track("Бочка", 0, vec![item(&kick)]),
            // бас стоит на 0,5 с, начинается с 0,25 с файла и длится 0,1 с; тот же файл ещё раз на 2-й секунде
            TrackSpec {
                name: "Бас".into(),
                out: 3,
                gain_db: -6.0,
                items: vec![
                    ItemSpec {
                        position: 0.5,
                        soffs: 0.25,
                        length: Some(0.1),
                        ..item(&bass)
                    },
                    ItemSpec {
                        position: 2.0,
                        ..item(&bass)
                    },
                ],
            },
        ],
        ..Default::default()
    };
    let calls = AtomicUsize::new(0);
    let song = Song::load(&spec, rate, &|done, total| {
        assert_eq!(total, 2, "два разных файла, хотя элементов три");
        assert!(done >= 1 && done <= total);
        calls.fetch_add(1, SeqCst);
    })
    .unwrap();
    assert_eq!(calls.load(SeqCst), 2);

    assert_eq!(song.sample_rate, rate);
    assert_eq!(song.tracks.len(), 2);
    assert_eq!(
        song.frames,
        2 * 48_000 + 24_000,
        "песня кончается с последним куском"
    );
    assert_eq!(
        song.bytes(),
        (48_000 + 24_000) * 4,
        "общий файл в памяти один раз"
    );

    let kick_track = &song.tracks[0];
    assert_eq!(
        (kick_track.name.as_str(), kick_track.out, kick_track.gain),
        ("Бочка", 0, 1.0)
    );
    assert_eq!(kick_track.clips.len(), 1);
    assert_eq!(
        (
            kick_track.clips[0].start,
            kick_track.clips[0].offset,
            kick_track.clips[0].len
        ),
        (0, 0, 48_000)
    );
    assert_eq!(kick_track.clips[0].data[0], 1.0 / 8_388_608.0);

    let bass_track = &song.tracks[1];
    assert!((bass_track.gain - 0.501_187).abs() < 1e-5, "−6 дБ");
    assert_eq!(bass_track.clips.len(), 2);
    let cut = &bass_track.clips[0];
    assert_eq!((cut.start, cut.offset, cut.len), (24_000, 12_000, 4_800));
    assert_eq!(cut.data[cut.offset], -12_001.0 / 8_388_608.0);
    let whole = &bass_track.clips[1];
    assert_eq!((whole.start, whole.offset, whole.len), (96_000, 0, 24_000));
    assert!(std::sync::Arc::ptr_eq(&cut.data, &whole.data));
}

#[test]
fn item_gain_becomes_clip_gain() {
    let dir = TempDir::new("item-gain");
    let file = dir.path("a.wav");
    write_pcm24(&file, 48_000, 480, |i| i as i32);
    let spec = SongSpec {
        tracks: vec![track(
            "x",
            0,
            vec![
                item(&file),
                ItemSpec {
                    position: 1.0,
                    gain_db: -6.0,
                    ..item(&file)
                },
                ItemSpec {
                    position: 2.0,
                    gain_db: -200.0,
                    ..item(&file)
                },
            ],
        )],
        ..Default::default()
    };
    let song = Song::load(&spec, 48_000, &|_, _| {}).unwrap();
    let gains: Vec<f32> = song.tracks[0].clips.iter().map(|c| c.gain).collect();
    assert_eq!(gains[0], 1.0, "0 дБ — множитель ровно 1, сэмплы не меняются");
    assert!((gains[1] - 0.501_187).abs() < 1e-5);
    assert_eq!(gains[2], 0.0, "тише −150 дБ кусок молчит");
}

#[test]
fn item_longer_than_its_file_is_cut_to_the_file() {
    let dir = TempDir::new("long");
    let file = dir.path("short.wav");
    write_pcm24(&file, 48_000, 4_800, |i| i as i32);
    let spec = SongSpec {
        tracks: vec![track(
            "x",
            0,
            vec![
                ItemSpec {
                    length: Some(10.0),
                    ..item(&file)
                },
                // начало за концом файла: звука нет, куска тоже нет
                ItemSpec {
                    position: 1.0,
                    soffs: 5.0,
                    ..item(&file)
                },
            ],
        )],
        ..Default::default()
    };
    let song = Song::load(&spec, 48_000, &|_, _| {}).unwrap();
    assert_eq!(song.tracks[0].clips.len(), 1);
    assert_eq!(song.tracks[0].clips[0].len, 4_800);
    assert_eq!(song.frames, 4_800);
}

#[test]
fn load_reports_which_file_is_wrong() {
    let dir = TempDir::new("errors");
    let good = dir.path("good.wav");
    let slow = dir.path("44k.wav");
    write_pcm24(&good, 48_000, 100, |i| i as i32);
    write_pcm24(&slow, 44_100, 100, |i| i as i32);

    let missing = dir.path("missing.wav");
    let spec = SongSpec {
        tracks: vec![
            track("a", 0, vec![item(&good)]),
            track("b", 1, vec![item(&missing)]),
        ],
        ..Default::default()
    };
    match Song::load(&spec, 48_000, &|_, _| {}).unwrap_err() {
        LoadError::File { file, .. } => assert_eq!(file, missing),
        other => panic!("ждали ошибку файла, получили {other}"),
    }

    let spec = SongSpec {
        tracks: vec![track("a", 0, vec![item(&good)]), track("b", 1, vec![item(&slow)])],
        ..Default::default()
    };
    match Song::load(&spec, 48_000, &|_, _| {}).unwrap_err() {
        LoadError::SampleRate {
            file,
            file_rate,
            device_rate,
        } => {
            assert_eq!((file, file_rate, device_rate), (slow, 44_100, 48_000));
        }
        other => panic!("ждали ошибку частоты, получили {other}"),
    }

    let many = SongSpec {
        tracks: (0..65).map(|i| track("t", i, vec![])).collect(),
        ..Default::default()
    };
    assert!(matches!(
        Song::load(&many, 48_000, &|_, _| {}).unwrap_err(),
        LoadError::TooManyTracks(65)
    ));
}

#[test]
fn empty_song_loads() {
    let song = Song::load(&SongSpec::default(), 48_000, &|_, _| {}).unwrap();
    assert_eq!((song.tracks.len(), song.frames, song.bytes()), (0, 0, 0));
}

#[test]
fn song_can_last_longer_than_its_audio() {
    let dir = TempDir::new("length");
    let file = dir.path("a.wav");
    write_pcm24(&file, 48_000, 48_000, |i| i as i32 + 1);
    let with = |seconds| SongSpec {
        tracks: vec![track("a", 0, vec![item(&file)])],
        seconds,
    };

    // урок идёт дольше звука: после последнего куска тишина до конца песни
    let song = Song::load(&with(Some(2.5)), 48_000, &|_, _| {}).unwrap();
    assert_eq!(song.frames, 120_000);
    assert_eq!(song.tracks[0].clips[0].len, 48_000, "сам звук не растягивается");
    assert_eq!(song.bytes(), 48_000 * 4, "тишина памяти не занимает");

    // короче своих кусков песня не становится
    assert_eq!(
        Song::load(&with(Some(0.5)), 48_000, &|_, _| {}).unwrap().frames,
        48_000
    );
    assert_eq!(
        Song::load(&with(None), 48_000, &|_, _| {}).unwrap().frames,
        48_000
    );

    // песня без звука, но с длиной — просто тишина нужной длины
    let silent = SongSpec {
        tracks: vec![],
        seconds: Some(1.0),
    };
    assert_eq!(Song::load(&silent, 48_000, &|_, _| {}).unwrap().frames, 48_000);
}
