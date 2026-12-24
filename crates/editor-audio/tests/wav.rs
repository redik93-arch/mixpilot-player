//! Записи WAV: что читается, что пишется и что не открывается.

mod common;

use common::{noise, scratch, sine, write_wav};
use mixpilot_editor_audio::{SampleFormat, WavError, WavFile, WavWriter};
use std::fs;
use std::path::Path;

fn read_all(file: &WavFile) -> Vec<f32> {
    let info = file.info();
    let mut out = vec![0.0f32; info.frames as usize * info.channels as usize];
    let got = file.read(0, &mut out, &mut Vec::new()).unwrap();
    assert_eq!(got as u64, info.frames);
    out
}

/// Заголовок WAV, собранный руками: блоки `chunks` идут между «WAVE» и концом файла.
fn riff(signature: &[u8; 4], chunks: &[(&[u8; 4], Vec<u8>)]) -> Vec<u8> {
    let mut body = b"WAVE".to_vec();
    for (id, data) in chunks {
        body.extend_from_slice(*id);
        body.extend_from_slice(&(data.len() as u32).to_le_bytes());
        body.extend_from_slice(data);
        if data.len() % 2 == 1 {
            body.push(0);
        }
    }
    let mut file = signature.to_vec();
    file.extend_from_slice(&(body.len() as u32).to_le_bytes());
    file.extend_from_slice(&body);
    file
}

fn fmt_chunk(tag: u16, channels: u16, rate: u32, bytes_per_sample: u16) -> Vec<u8> {
    let block = channels * bytes_per_sample;
    let mut fmt = Vec::new();
    fmt.extend_from_slice(&tag.to_le_bytes());
    fmt.extend_from_slice(&channels.to_le_bytes());
    fmt.extend_from_slice(&rate.to_le_bytes());
    fmt.extend_from_slice(&(rate * block as u32).to_le_bytes());
    fmt.extend_from_slice(&block.to_le_bytes());
    fmt.extend_from_slice(&(bytes_per_sample * 8).to_le_bytes());
    fmt
}

fn open_bytes(dir: &Path, name: &str, bytes: &[u8]) -> Result<WavFile, WavError> {
    let path = dir.join(name);
    fs::write(&path, bytes).unwrap();
    WavFile::open(&path)
}

#[test]
fn pcm24_and_float_round_trip_exactly() {
    let dir = scratch("wav-round-trip");
    let samples = noise(7, 2 * 5000, 24);
    for (name, format, bits, float) in [
        ("a24.wav", SampleFormat::Pcm24, 24, false),
        ("a32f.wav", SampleFormat::Float32, 32, true),
    ] {
        let path = dir.join(name);
        write_wav(&path, 44_100, 2, format, &samples);
        let file = WavFile::open(&path).unwrap();
        let info = file.info();
        assert_eq!((info.sample_rate, info.channels, info.frames), (44_100, 2, 5000));
        assert_eq!((info.bits(), info.float), (bits, float));
        assert_eq!(read_all(&file), samples, "{name}");
    }
}

#[test]
fn pcm16_is_dithered_within_one_step_and_repeatable() {
    let dir = scratch("wav-pcm16");
    let samples = sine(48_000, 440.0, 48_000, 0.5);
    let (a, b) = (dir.join("a.wav"), dir.join("b.wav"));
    write_wav(&a, 48_000, 1, SampleFormat::Pcm16, &samples);
    write_wav(&b, 48_000, 1, SampleFormat::Pcm16, &samples);
    // тот же звук всегда даёт тот же файл, байт в байт
    assert_eq!(fs::read(&a).unwrap(), fs::read(&b).unwrap());
    let back = read_all(&WavFile::open(&a).unwrap());
    let step = 1.0 / 32_768.0;
    let mut differs = 0;
    for (got, want) in back.iter().zip(&samples) {
        assert!((got - want).abs() <= 1.5 * step, "{got} вместо {want}");
        if ((want * 32_768.0).round() / 32_768.0 - got).abs() > 1e-9 {
            differs += 1;
        }
    }
    // дизеринг есть: часть сэмплов отличается от простого округления
    assert!(differs > 1000, "отличается всего {differs}");
}

#[test]
fn full_scale_is_clipped_not_wrapped() {
    let dir = scratch("wav-clip");
    let samples = [1.5f32, -1.5, 1.0, -1.0, 0.0];
    for (name, format) in [("c16.wav", SampleFormat::Pcm16), ("c24.wav", SampleFormat::Pcm24)] {
        let path = dir.join(name);
        write_wav(&path, 48_000, 1, format, &samples);
        let back = read_all(&WavFile::open(&path).unwrap());
        assert!(back[0] > 0.999 && back[2] > 0.999, "{name}: {back:?}");
        assert!(back[1] <= -0.999 && back[3] <= -0.999, "{name}: {back:?}");
        assert!(back[4].abs() < 1e-4, "{name}: {back:?}");
    }
    // во float ничего не срезается
    let path = dir.join("c32.wav");
    write_wav(&path, 48_000, 1, SampleFormat::Float32, &samples);
    assert_eq!(read_all(&WavFile::open(&path).unwrap()), samples);
}

#[test]
fn reading_from_any_place_and_past_the_end() {
    let dir = scratch("wav-seek");
    let samples = noise(11, 2 * 1000, 24);
    let path = dir.join("a.wav");
    write_wav(&path, 48_000, 2, SampleFormat::Pcm24, &samples);
    let file = WavFile::open(&path).unwrap();
    let mut scratch = Vec::new();

    let mut mid = vec![9.0f32; 2 * 10];
    assert_eq!(file.read(500, &mut mid, &mut scratch).unwrap(), 10);
    assert_eq!(mid, samples[1000..1020]);

    // хвост: три кадра есть, остальное тишина
    let mut tail = vec![9.0f32; 2 * 8];
    assert_eq!(file.read(997, &mut tail, &mut scratch).unwrap(), 3);
    assert_eq!(tail[..6], samples[1994..2000]);
    assert!(tail[6..].iter().all(|&s| s == 0.0));

    // целиком за концом: тишина, не ошибка
    let mut beyond = vec![9.0f32; 2 * 4];
    assert_eq!(file.read(5000, &mut beyond, &mut scratch).unwrap(), 0);
    assert!(beyond.iter().all(|&s| s == 0.0));
}

#[test]
fn reads_from_several_threads_at_once() {
    let dir = scratch("wav-threads");
    let samples = noise(3, 20_000, 24);
    let path = dir.join("a.wav");
    write_wav(&path, 48_000, 1, SampleFormat::Pcm24, &samples);
    let file = std::sync::Arc::new(WavFile::open(&path).unwrap());
    let samples = std::sync::Arc::new(samples);
    let threads: Vec<_> = (0..4usize)
        .map(|t| {
            let (file, samples) = (file.clone(), samples.clone());
            std::thread::spawn(move || {
                let mut scratch = Vec::new();
                let mut out = vec![0.0f32; 64];
                for round in 0..500usize {
                    let at = (t * 4999 + round * 37) % (samples.len() - 64);
                    file.read(at as u64, &mut out, &mut scratch).unwrap();
                    assert_eq!(out[..], samples[at..at + 64]);
                }
            })
        })
        .collect();
    for thread in threads {
        thread.join().unwrap();
    }
}

#[test]
fn integer_and_float_widths_decode_to_the_same_level() {
    let dir = scratch("wav-widths");
    // 8 бит без знака
    let data = vec![128u8, 255, 0, 192];
    let file = open_bytes(
        &dir,
        "u8.wav",
        &riff(b"RIFF", &[(b"fmt ", fmt_chunk(1, 1, 8000, 1)), (b"data", data)]),
    )
    .unwrap();
    let got = read_all(&file);
    assert_eq!(got, [0.0, 127.0 / 128.0, -1.0, 0.5]);

    // 16 бит
    let data: Vec<u8> = [0i16, 16_384, -32_768, 32_767]
        .iter()
        .flat_map(|v| v.to_le_bytes())
        .collect();
    let file = open_bytes(
        &dir,
        "s16.wav",
        &riff(b"RIFF", &[(b"fmt ", fmt_chunk(1, 2, 44_100, 2)), (b"data", data)]),
    )
    .unwrap();
    assert_eq!(file.info().frames, 2);
    assert_eq!(read_all(&file), [0.0, 0.5, -1.0, 32_767.0 / 32_768.0]);

    // 24 бита, в том числе отрицательные
    let data: Vec<u8> = [4_194_304i32, -4_194_304, -1, 8_388_607]
        .iter()
        .flat_map(|v| v.to_le_bytes()[..3].to_vec())
        .collect();
    let file = open_bytes(
        &dir,
        "s24.wav",
        &riff(b"RIFF", &[(b"fmt ", fmt_chunk(1, 1, 48_000, 3)), (b"data", data)]),
    )
    .unwrap();
    assert_eq!(
        read_all(&file),
        [0.5, -0.5, -1.0 / 8_388_608.0, 8_388_607.0 / 8_388_608.0]
    );

    // 32 бита целые
    let data: Vec<u8> = [1_073_741_824i32, i32::MIN]
        .iter()
        .flat_map(|v| v.to_le_bytes())
        .collect();
    let file = open_bytes(
        &dir,
        "s32.wav",
        &riff(b"RIFF", &[(b"fmt ", fmt_chunk(1, 1, 96_000, 4)), (b"data", data)]),
    )
    .unwrap();
    assert_eq!(read_all(&file), [0.5, -1.0]);

    // 64 бита с плавающей точкой
    let data: Vec<u8> = [0.25f64, -0.75].iter().flat_map(|v| v.to_le_bytes()).collect();
    let file = open_bytes(
        &dir,
        "f64.wav",
        &riff(b"RIFF", &[(b"fmt ", fmt_chunk(3, 1, 48_000, 8)), (b"data", data)]),
    )
    .unwrap();
    assert!(file.info().float);
    assert_eq!(read_all(&file), [0.25, -0.75]);
}

#[test]
fn extensible_header_and_extra_chunks_are_understood() {
    let dir = scratch("wav-extensible");
    // WAVE_FORMAT_EXTENSIBLE: настоящий формат (float) записан в SubFormat
    let mut fmt = fmt_chunk(0xFFFE, 2, 48_000, 4);
    fmt.extend_from_slice(&22u16.to_le_bytes()); // cbSize
    fmt.extend_from_slice(&32u16.to_le_bytes()); // значащих бит
    fmt.extend_from_slice(&3u32.to_le_bytes()); // раскладка каналов
    fmt.extend_from_slice(&[3, 0, 0, 0, 0, 0, 0x10, 0, 0x80, 0, 0, 0xAA, 0, 0x38, 0x9B, 0x71]);
    let data: Vec<u8> = [0.5f32, -0.5, 0.125, 1.0]
        .iter()
        .flat_map(|v| v.to_le_bytes())
        .collect();
    // блок с нечётной длиной перед звуком: за ним идёт байт выравнивания
    let chunks = [
        (b"LIST", b"INFOx".to_vec()),
        (b"fmt ", fmt),
        (b"bext", vec![0u8; 7]),
        (b"data", data),
    ];
    let file = open_bytes(&dir, "ext.wav", &riff(b"RIFF", &chunks)).unwrap();
    let info = file.info();
    assert_eq!((info.channels, info.frames, info.float), (2, 2, true));
    assert_eq!(read_all(&file), [0.5, -0.5, 0.125, 1.0]);
}

#[test]
fn rf64_takes_the_length_from_ds64() {
    let dir = scratch("wav-rf64");
    let data: Vec<u8> = [1000i16, -1000, 2000, -2000, 3000, -3000]
        .iter()
        .flat_map(|v| v.to_le_bytes())
        .collect();
    let mut ds64 = Vec::new();
    ds64.extend_from_slice(&0u64.to_le_bytes()); // размер RIFF
    ds64.extend_from_slice(&8u64.to_le_bytes()); // размер data: только первые два кадра
    ds64.extend_from_slice(&2u64.to_le_bytes()); // число кадров
    ds64.extend_from_slice(&0u32.to_le_bytes()); // таблица пуста
    let mut bytes = riff(b"RF64", &[(b"ds64", ds64), (b"fmt ", fmt_chunk(1, 2, 48_000, 2))]);
    bytes.extend_from_slice(b"data");
    bytes.extend_from_slice(&0xFFFF_FFFFu32.to_le_bytes());
    bytes.extend_from_slice(&data);
    let file = open_bytes(&dir, "big.wav", &bytes).unwrap();
    assert_eq!(file.info().frames, 2);
    assert_eq!(
        read_all(&file),
        [
            1000.0 / 32_768.0,
            -1000.0 / 32_768.0,
            2000.0 / 32_768.0,
            -2000.0 / 32_768.0
        ]
    );
}

#[test]
fn unfinished_and_truncated_files_play_what_is_there() {
    let dir = scratch("wav-unfinished");
    let data: Vec<u8> = (0..10i16).flat_map(|v| (v * 100).to_le_bytes()).collect();
    // программа записи упала, не дописав заголовок: длина звука ноль
    let mut bytes = riff(b"RIFF", &[(b"fmt ", fmt_chunk(1, 1, 48_000, 2))]);
    bytes.extend_from_slice(b"data");
    bytes.extend_from_slice(&0u32.to_le_bytes());
    bytes.extend_from_slice(&data);
    assert_eq!(open_bytes(&dir, "zero.wav", &bytes).unwrap().info().frames, 10);

    // файл обрезан при копировании: в заголовке больше, чем есть
    let mut bytes = riff(b"RIFF", &[(b"fmt ", fmt_chunk(1, 1, 48_000, 2))]);
    bytes.extend_from_slice(b"data");
    bytes.extend_from_slice(&4000u32.to_le_bytes());
    bytes.extend_from_slice(&data[..15]); // семь кадров и половина восьмого
    let file = open_bytes(&dir, "cut.wav", &bytes).unwrap();
    assert_eq!(file.info().frames, 7);
    assert_eq!(read_all(&file)[6], 600.0 / 32_768.0);
}

#[test]
fn what_is_not_a_supported_wav_says_why() {
    let dir = scratch("wav-bad");
    let message = |name: &str, bytes: &[u8]| match open_bytes(&dir, name, bytes) {
        Err(WavError::Format(m)) => m,
        other => panic!("{name}: {:?}", other.map(|f| f.info())),
    };
    assert!(message("empty.wav", b"").contains("короче заголовка"));
    assert!(message("mp3.wav", b"ID3\x04\0\0\0\0\0\0\0\0\0\0\0\0").contains("не WAV"));
    let no_data = riff(b"RIFF", &[(b"fmt ", fmt_chunk(1, 1, 48_000, 2))]);
    assert!(message("nodata.wav", &no_data).contains("нет блока data"));
    let data_first = riff(
        b"RIFF",
        &[(b"data", vec![0; 4]), (b"fmt ", fmt_chunk(1, 1, 48_000, 2))],
    );
    assert!(message("order.wav", &data_first).contains("раньше блока fmt"));
    // сжатый звук внутри WAV (ADPCM, MP3) редактор не читает
    let adpcm = riff(
        b"RIFF",
        &[(b"fmt ", fmt_chunk(2, 1, 48_000, 2)), (b"data", vec![0; 4])],
    );
    assert!(message("adpcm.wav", &adpcm).contains("формат не поддержан"));
    let zero = riff(
        b"RIFF",
        &[(b"fmt ", fmt_chunk(1, 0, 48_000, 2)), (b"data", vec![0; 4])],
    );
    assert!(message("zero.wav", &zero).contains("нулевое"));

    assert!(matches!(
        WavFile::open(&dir.join("нет такого.wav")),
        Err(WavError::Io(_))
    ));
}

#[test]
fn writer_header_matches_the_data() {
    let dir = scratch("wav-header");
    let path = dir.join("h.wav");
    let mut writer = WavWriter::create(&path, 96_000, 2, SampleFormat::Pcm24).unwrap();
    // запись частями даёт тот же файл, что и одним куском
    let samples = noise(5, 2 * 300, 24);
    writer.write(&samples[..100]).unwrap();
    writer.write(&samples[100..]).unwrap();
    assert_eq!(writer.finish().unwrap(), 300);
    let bytes = fs::read(&path).unwrap();
    assert_eq!(bytes.len(), 44 + 300 * 6);
    assert_eq!(&bytes[0..4], b"RIFF");
    assert_eq!(
        u32::from_le_bytes(bytes[4..8].try_into().unwrap()) as usize,
        bytes.len() - 8
    );
    assert_eq!(u16::from_le_bytes(bytes[20..22].try_into().unwrap()), 1); // PCM
    assert_eq!(u16::from_le_bytes(bytes[22..24].try_into().unwrap()), 2); // каналов
    assert_eq!(u32::from_le_bytes(bytes[24..28].try_into().unwrap()), 96_000);
    assert_eq!(u32::from_le_bytes(bytes[28..32].try_into().unwrap()), 96_000 * 6); // байт в секунду
    assert_eq!(u16::from_le_bytes(bytes[32..34].try_into().unwrap()), 6); // байт в кадре
    assert_eq!(u16::from_le_bytes(bytes[34..36].try_into().unwrap()), 24);
    assert_eq!(u32::from_le_bytes(bytes[40..44].try_into().unwrap()), 300 * 6);

    let other = dir.join("one.wav");
    write_wav(&other, 96_000, 2, SampleFormat::Pcm24, &samples);
    assert_eq!(fs::read(&other).unwrap(), bytes);
}

#[test]
fn a_file_is_whole_after_every_checkpoint() {
    let dir = scratch("wav-checkpoint");
    let path = dir.join("a.wav");
    let samples = noise(3, 2 * 9000, 24);
    let mut writer = WavWriter::create_new(&path, 48_000, 2, SampleFormat::Pcm24).unwrap();
    // второй такой же файл поверх первого не создать
    assert!(WavWriter::create_new(&path, 48_000, 2, SampleFormat::Pcm24).is_err());
    for (part, frames) in samples.chunks(2 * 3000).zip([3000u64, 6000, 9000]) {
        writer.write(part).unwrap();
        writer.checkpoint().unwrap();
        let file = WavFile::open(&path).unwrap();
        assert_eq!(file.info().frames, frames);
        assert_eq!(read_all(&file), samples[..frames as usize * 2]);
        let bytes = fs::read(&path).unwrap();
        let data = u32::from_le_bytes(bytes[40..44].try_into().unwrap());
        assert_eq!(u64::from(data), frames * 6, "длина в заголовке");
    }
    let (frames, _) = writer.close().unwrap();
    assert_eq!(frames, 9000);
    assert_eq!(read_all(&WavFile::open(&path).unwrap()), samples);
}

#[test]
fn a_file_that_was_cut_short_keeps_its_whole_frames() {
    let dir = scratch("wav-salvage");
    let path = dir.join("a.wav");
    let samples = noise(4, 2 * 9000, 24);
    let mut writer = WavWriter::create(&path, 48_000, 2, SampleFormat::Pcm24).unwrap();
    writer.write(&samples).unwrap();
    // то, что ждало в памяти, на диск не попало: туда ушли только полные куски по 8 КБ
    let frames = writer.salvage().unwrap();
    assert!((1000..9000).contains(&frames), "{frames}");
    let file = WavFile::open(&path).unwrap();
    assert_eq!(file.info().frames, frames);
    assert_eq!(read_all(&file), samples[..frames as usize * 2]);
    assert_eq!(
        fs::metadata(&path).unwrap().len(),
        44 + frames * 6,
        "обрывка кадра в конце нет"
    );
}
