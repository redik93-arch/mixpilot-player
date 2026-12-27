//! Запись со входа: тест играет роль звуковой карты и сам присылает звук.

mod common;

use common::{noise, scratch};
use mixpilot_editor_audio::clock;
use mixpilot_editor_audio::{Input, InputCallback, InputError, Peaks, Take, WavFile};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::sync::Arc;
use std::time::{Duration, Instant};

const RATE: u32 = 48_000;
/// Блок карты: 10 мс.
const BLOCK: usize = 480;
const BLOCK_NANOS: u64 = 10_000_000;
/// Когда карта записала первый кадр теста.
const START: u64 = 1_000_000_000;

fn take(dir: &Path, name: &str, channels: &[u16]) -> Take {
    Take {
        path: dir.join(name),
        channels: channels.to_vec(),
    }
}

/// Прислать `samples` блоками по 10 мс, первый кадр записан в момент `from`.
fn feed(callback: &mut InputCallback, channels: usize, samples: &[f32], from: u64) {
    for (n, block) in samples.chunks(BLOCK * channels).enumerate() {
        callback.feed(block, from + n as u64 * BLOCK_NANOS);
    }
}

/// Все сэмплы файла.
fn read(path: &Path) -> Vec<f32> {
    let file = WavFile::open(path).unwrap();
    let info = file.info();
    let mut samples = vec![0.0f32; info.frames as usize * usize::from(info.channels)];
    file.read(0, &mut samples, &mut Vec::new()).unwrap();
    samples
}

/// Каналы `wanted` из кадров по `channels` сэмплов.
fn pick(samples: &[f32], channels: usize, wanted: &[usize]) -> Vec<f32> {
    samples
        .chunks_exact(channels)
        .flat_map(|frame| wanted.iter().map(|&c| frame[c]))
        .collect()
}

fn files_in(dir: &Path) -> Vec<PathBuf> {
    fs::read_dir(dir).unwrap().map(|e| e.unwrap().path()).collect()
}

#[test]
fn every_file_gets_its_own_channels_sample_for_sample() {
    let dir = scratch("record-channels");
    let (mut input, mut callback) = Input::new("Пульт", RATE, 3);
    // 1,2 секунды и ещё неполный блок
    let samples = noise(7, 57_777 * 3, 24);
    let takes = vec![take(&dir, "вокал.wav", &[1]), take(&dir, "клавиши.wav", &[2, 0])];
    input.record(takes.clone()).unwrap();
    feed(&mut callback, 3, &samples, START);
    let recorded = input.finish().unwrap();
    assert_eq!((recorded.rate, recorded.started, recorded.lost), (RATE, START, 0));
    assert_eq!(recorded.problem, None);
    let expected = [pick(&samples, 3, &[1]), pick(&samples, 3, &[2, 0])];
    assert_eq!(recorded.files.len(), 2);
    for ((file, take), expected) in recorded.files.iter().zip(&takes).zip(&expected) {
        assert_eq!(file.path, take.path);
        assert_eq!(usize::from(file.channels), take.channels.len());
        assert_eq!(file.frames, 57_777);
        let info = WavFile::open(&file.path).unwrap().info();
        assert_eq!((info.sample_rate, info.bits(), info.float), (RATE, 24, false));
        assert!(read(&file.path) == *expected, "{}", file.path.display());
        // волна, построенная на ходу, такая же, как построенная по файлу
        let wave = file.wave.as_ref().unwrap();
        let whole = Peaks::from_samples(take.channels.len(), expected);
        assert_eq!((wave.frames(), wave.memory()), (57_777, whole.memory()));
        for (from, to) in [(0, 57_777), (1000, 1100), (57_000, 57_777)] {
            assert_eq!(wave.range(0, from, to), whole.range(0, from, to));
        }
    }
}

#[test]
fn sound_outside_the_recording_stays_out_of_it() {
    let dir = scratch("record-outside");
    let (mut input, mut callback) = Input::new("Микрофон", RATE, 1);
    assert!(input.recording().is_none());
    assert!(input.finish().is_none(), "останавливать нечего");
    feed(&mut callback, 1, &[0.9; BLOCK * 3], START);
    for (n, level) in [(1u64, 0.25f32), (2, 0.5)] {
        let one = take(&dir, &format!("{n}.wav"), &[0]);
        input.record(vec![one.clone()]).unwrap();
        feed(&mut callback, 1, &[level; BLOCK * 2], START * n);
        let recorded = input.finish().unwrap();
        assert_eq!(recorded.started, START * n);
        assert!(input.recording().is_none());
        // после остановки звук идёт, но уже никуда не пишется
        feed(&mut callback, 1, &[0.9; BLOCK * 3], START * n + 20_000_000);
        assert_eq!(read(&one.path), [level; BLOCK * 2]);
    }
}

#[test]
fn a_second_recording_does_not_start_over_the_first() {
    let dir = scratch("record-twice");
    let (mut input, mut callback) = Input::new("Микрофон", RATE, 1);
    input.record(vec![take(&dir, "a.wav", &[0])]).unwrap();
    let refused = input.record(vec![take(&dir, "b.wav", &[0])]).unwrap_err();
    assert!(refused.to_string().contains("уже идёт"), "{refused}");
    feed(&mut callback, 1, &[0.5; BLOCK], START);
    assert_eq!(input.finish().unwrap().files[0].frames, BLOCK as u64);
    assert_eq!(files_in(&dir), [dir.join("a.wav")]);
}

#[test]
fn the_wave_is_seen_while_the_recording_goes() {
    let dir = scratch("record-live");
    let (mut input, mut callback) = Input::new("Микрофон", RATE, 2);
    input
        .record(vec![take(&dir, "a.wav", &[0]), take(&dir, "b.wav", &[0, 1])])
        .unwrap();
    {
        let recording = input.recording().unwrap();
        assert_eq!((recording.started(), recording.frames()), (None, 0));
        assert!(!recording.failed());
    }
    let samples = noise(9, BLOCK * 2 * 20, 24);
    feed(&mut callback, 2, &samples, START);
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let recording = input.recording().unwrap();
        // второй файл отстаёт от первого не больше чем на блок
        if recording.wave(1).unwrap().frames() == 20 * BLOCK as u64 {
            assert_eq!(recording.started(), Some(START));
            assert_eq!(recording.frames(), 20 * BLOCK as u64);
            let whole = Peaks::from_samples(2, &samples);
            assert_eq!(
                recording.wave(1).unwrap().range(1, 0, 9600),
                whole.range(1, 0, 9600)
            );
            assert!(recording.wave(2).is_none());
            break;
        }
        drop(recording);
        assert!(Instant::now() < deadline, "волна не появилась за 10 секунд");
        std::thread::sleep(Duration::from_millis(1));
    }
    input.finish().unwrap();
}

#[test]
fn sound_lost_on_the_way_becomes_silence_of_the_same_length() {
    let dir = scratch("record-gap");
    let (mut input, mut callback) = Input::new("Микрофон", RATE, 1);
    let troubles = callback.troubles();
    input.record(vec![take(&dir, "a.wav", &[0])]).unwrap();
    // время блоков гуляет на доли миллисекунды: это не пропуск, даже если карта пожаловалась
    let jitter = [0u64, 400_000, 0, 900_000, 100_000, 300_000];
    for (n, late) in jitter.into_iter().enumerate() {
        if n == 3 {
            troubles.gap();
        }
        callback.feed(&[0.5; BLOCK], START + n as u64 * BLOCK_NANOS + late);
    }
    // а здесь карта потеряла пять блоков: 50 мс
    troubles.gap();
    callback.feed(&[0.25; BLOCK], START + 11 * BLOCK_NANOS);
    let recorded = input.finish().unwrap();
    let samples = read(&dir.join("a.wav"));
    assert_eq!(samples.len(), recorded.files[0].frames as usize);
    // лишнего — не больше, чем разброс времени первого блока
    let lost = recorded.lost as usize;
    assert!((5 * BLOCK..=5 * BLOCK + 20).contains(&lost), "{lost}");
    assert!(samples[..6 * BLOCK].iter().all(|&s| s == 0.5));
    assert!(samples[6 * BLOCK..6 * BLOCK + lost].iter().all(|&s| s == 0.0));
    assert!(samples[6 * BLOCK + lost..].iter().all(|&s| s == 0.25));
    assert_eq!(samples.len(), 7 * BLOCK + lost);
}

#[test]
fn a_gap_that_the_card_did_not_report_changes_nothing() {
    let dir = scratch("record-no-gap");
    let (mut input, mut callback) = Input::new("Микрофон", RATE, 1);
    input.record(vec![take(&dir, "a.wav", &[0])]).unwrap();
    // у некоторых драйверов время блоков неточное: без жалобы карты ему не верят
    callback.feed(&[0.5; BLOCK], START);
    callback.feed(&[0.5; BLOCK], START + 9 * BLOCK_NANOS);
    let recorded = input.finish().unwrap();
    assert_eq!((recorded.lost, recorded.files[0].frames), (0, 2 * BLOCK as u64));
}

#[test]
fn one_wrong_time_does_not_move_the_recording() {
    let dir = scratch("record-opening");
    let (mut input, mut callback) = Input::new("Микрофон", RATE, 1);
    input.record(vec![take(&dir, "a.wav", &[0])]).unwrap();
    // первые блоки после открытия входа называют время неверно, дальше оно дрожит вокруг верного
    let wrong = [-34_000_000i64, 21_000_000];
    for n in 0..150usize {
        let trembles = (n * 7 % 11) as i64 * 100_000 - 500_000;
        let off = wrong.get(n).copied().unwrap_or(trembles);
        let at = (START + n as u64 * BLOCK_NANOS) as i64 + off;
        callback.feed(&[0.5; BLOCK], at as u64);
    }
    let recorded = input.finish().unwrap();
    assert!(
        recorded.started.abs_diff(START) <= 100_000,
        "{}",
        recorded.started
    );
    assert_eq!((recorded.lost, recorded.files[0].frames), (0, 150 * BLOCK as u64));
}

#[test]
fn a_recording_without_sound_leaves_no_file() {
    let dir = scratch("record-empty");
    let (mut input, _callback) = Input::new("Микрофон", RATE, 1);
    input.record(vec![take(&dir, "a.wav", &[0])]).unwrap();
    assert_eq!(files_in(&dir).len(), 1, "файл создаётся сразу");
    let recorded = input.finish().unwrap();
    assert!(recorded.files.is_empty());
    assert_eq!(recorded.problem, None);
    assert!(files_in(&dir).is_empty());
}

#[test]
fn a_file_that_is_already_there_is_never_overwritten() {
    let dir = scratch("record-exists");
    fs::write(dir.join("b.wav"), "дубль с прошлого раза").unwrap();
    let (mut input, mut callback) = Input::new("Микрофон", RATE, 1);
    let refused = input
        .record(vec![take(&dir, "a.wav", &[0]), take(&dir, "b.wav", &[0])])
        .unwrap_err();
    assert_eq!(refused.path, dir.join("b.wav"));
    assert!(input.recording().is_none(), "запись не началась");
    feed(&mut callback, 1, &[0.5; BLOCK], START);
    assert_eq!(files_in(&dir), [dir.join("b.wav")], "пустой «a.wav» убран");
    assert_eq!(
        fs::read_to_string(dir.join("b.wav")).unwrap(),
        "дубль с прошлого раза"
    );
    // папки нет — та же история
    let nowhere = input.record(vec![take(&dir.join("нет"), "a.wav", &[0])]);
    assert!(nowhere.is_err());
}

#[test]
fn the_stop_waits_for_the_sound_that_is_still_on_its_way() {
    let dir = scratch("record-tail");
    let (mut input, mut callback) = Input::new("Микрофон", RATE, 1);
    input.attach(Box::new(()));
    input.record(vec![take(&dir, "a.wav", &[0])]).unwrap();
    // карта в своём потоке присылает звук, записанный 30 мс назад
    let enough = Arc::new(AtomicBool::new(false));
    let card = {
        let enough = enough.clone();
        std::thread::spawn(move || {
            let begun = clock::now();
            for n in 0u64.. {
                if enough.load(SeqCst) {
                    break;
                }
                while clock::now() < begun + n * BLOCK_NANOS + 30_000_000 {
                    std::thread::sleep(Duration::from_millis(1));
                }
                callback.feed(&[0.5; BLOCK], begun + n * BLOCK_NANOS);
            }
        })
    };
    std::thread::sleep(Duration::from_millis(150));
    let stopped = clock::now();
    let recorded = input.finish().unwrap();
    enough.store(true, SeqCst);
    card.join().unwrap();
    let end = recorded.started + recorded.files[0].frames * 1_000_000_000 / u64::from(RATE);
    assert!(end >= stopped, "записано до самой остановки: {end} и {stopped}");
}

#[test]
fn a_dead_input_does_not_hold_the_stop() {
    let dir = scratch("record-dead");
    let (mut input, mut callback) = Input::new("Микрофон", RATE, 1);
    input.attach(Box::new(()));
    input.record(vec![take(&dir, "a.wav", &[0])]).unwrap();
    feed(&mut callback, 1, &[0.5; BLOCK], START);
    callback.troubles().fail(InputError::Gone);
    callback.troubles().fail(InputError::Busy);
    assert_eq!(input.problem(), Some(InputError::Gone), "причина — первая");
    let asked = Instant::now();
    let recorded = input.finish().unwrap();
    assert!(
        asked.elapsed() < Duration::from_millis(400),
        "{:?}",
        asked.elapsed()
    );
    assert_eq!(recorded.files[0].frames, BLOCK as u64, "записанное осталось");
}

#[test]
fn closing_the_input_closes_the_recording_too() {
    let dir = scratch("record-drop");
    let (mut input, mut callback) = Input::new("Микрофон", RATE, 1);
    input.record(vec![take(&dir, "a.wav", &[0])]).unwrap();
    feed(&mut callback, 1, &[0.5; BLOCK * 4], START);
    drop(input);
    // обработчик карты пережил вход: звук ему девать некуда, и это не ошибка
    feed(&mut callback, 1, &[0.5; BLOCK * 4], START);
    let bytes = fs::read(dir.join("a.wav")).unwrap();
    assert_eq!(bytes.len(), 44 + 4 * BLOCK * 3);
    assert_eq!(
        bytes[40..44],
        (4 * BLOCK as u32 * 3).to_le_bytes(),
        "длина в заголовке"
    );
}

#[test]
fn broken_numbers_from_a_driver_become_silence() {
    let dir = scratch("record-nan");
    let (mut input, mut callback) = Input::new("Микрофон", RATE, 1);
    input.record(vec![take(&dir, "a.wav", &[0])]).unwrap();
    callback.feed(&[0.5, f32::NAN, f32::INFINITY, -0.5], START);
    let recorded = input.finish().unwrap();
    assert_eq!(read(&dir.join("a.wav")), [0.5, 0.0, 0.0, -0.5]);
    let wave = recorded.files[0].wave.as_ref().unwrap().range(0, 0, 4);
    assert_eq!((wave.min, wave.max), (-0.5, 0.5));
}
