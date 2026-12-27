//! Запись со входа на дорожку: команды редактора. Звук со входа подаёт сам тест, и он же решает,
//! когда какой звук записан и когда какое место музыки слышно.

mod common;

use common::mic::{device, Mic};
use common::{editor, happened, plugged, scratch, secs, steady_tone, tone, wait, Card, RATE};
use mixpilot_editor::editor::{Editor, Happened, InputChannels, InputChoice, InputState, NoticeKind, Saved};
use mixpilot_editor::media::Build;
use mixpilot_editor_audio::{Access, InputError, WavFile};
use mixpilot_editor_core::{Action, Item, Time, TrackId};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

/// Момент по общим часам звука, от которого тесты считают время.
const HEARD: u64 = 5_000_000_000;
const MS: u64 = 1_000_000;

/// Редактор, у которого записи проекта без файла идут в папку `dir/Музыка`, и его микрофон.
fn studio(name: &str, rate: u32, channels: u16) -> (Editor, Card, Arc<Mic>, PathBuf) {
    let dir = scratch(name);
    let (mut editor, card) = editor();
    let mic = Mic::new(rate, channels);
    editor.use_inputs(mic.clone(), Some(dir.join("Музыка")));
    editor.input_retry = Duration::from_millis(5);
    (editor, card, mic, dir)
}

fn add(editor: &mut Editor, name: &str) -> TrackId {
    let track = editor.add_track(true).unwrap();
    editor.rename_track(track, name);
    track
}

fn opened(editor: &Editor) -> bool {
    matches!(editor.input_state(), InputState::Open { .. })
}

/// Подготовить дорожку и дождаться входа.
fn arm(editor: &mut Editor, track: TrackId) {
    editor.arm(track);
    wait(editor, "вход открывается", opened);
}

fn said(editor: &Editor) -> (NoticeKind, String) {
    let notice = editor.notice().expect("сообщение");
    (notice.kind, notice.text.clone())
}

fn items(editor: &Editor, track: TrackId) -> Vec<Item> {
    editor.project().track(track).unwrap().items.clone()
}

/// Тишина на `ms` миллисекунд, а на кадре `click` — щелчок.
fn silence(rate: u32, channels: u16, ms: u64, click: Option<usize>) -> Vec<f32> {
    let frames = (u64::from(rate) * ms / 1000) as usize;
    let mut samples = vec![0.0; frames * usize::from(channels)];
    if let Some(frame) = click {
        samples[frame * usize::from(channels)..][..usize::from(channels)].fill(0.5);
    }
    samples
}

fn read(path: &str) -> (WavFile, Vec<f32>) {
    let file = WavFile::open(Path::new(path)).unwrap();
    let info = file.info();
    let mut samples = vec![0.0; info.frames as usize * usize::from(info.channels)];
    file.read(0, &mut samples, &mut Vec::new()).unwrap();
    (file, samples)
}

#[test]
fn arming_a_track_opens_the_input_and_shows_its_level() {
    let (mut editor, _card, mic, _) = studio("record-arm", RATE, 2);
    let (voice, guitar) = (add(&mut editor, "Вокал"), add(&mut editor, "Гитара"));
    assert_eq!(
        (editor.input_state(), editor.armed(voice)),
        (InputState::Closed, None)
    );
    assert!(!editor.busy(), "пока ничего не готово, микрофон никто не слушает");

    editor.arm(voice);
    assert_eq!(editor.input_state(), InputState::Opening);
    assert_eq!(editor.input_level(voice), None);
    let (kind, text) = said(&editor);
    assert_eq!(kind, NoticeKind::Info);
    assert!(text.contains("«Вокал»") && text.contains("Ctrl+R"), "{text}");
    wait(&mut editor, "вход открывается", opened);
    assert_eq!(
        editor.input_state(),
        InputState::Open {
            name: "Микрофон ноутбука".into(),
            rate: RATE,
            channels: 2
        }
    );
    assert!(editor.busy(), "уровень входа виден всё время");

    // вторая дорожка сама берёт следующий канал
    editor.arm(guitar);
    assert_eq!(editor.armed(voice), Some(InputChannels::Mono(0)));
    assert_eq!(editor.armed(guitar), Some(InputChannels::Mono(1)));
    mic.say(&[0.5, 0.25, -0.125, 0.0], HEARD);
    editor.tick();
    let peaks = |editor: &Editor, track| editor.input_level(track).unwrap().map(|channel| channel.peak);
    assert_eq!(peaks(&editor, voice), [0.5, 0.5]);
    assert_eq!(peaks(&editor, guitar), [0.25, 0.25]);
    editor.set_input_channels(voice, InputChannels::Stereo(0));
    assert_eq!(peaks(&editor, voice), [0.5, 0.25]);
    editor.reset_input_peak(voice);
    assert_eq!(peaks(&editor, voice), [0.0, 0.0]);
    // самый громкий сэмпл входа на 16 бит — это уже перегруз
    mic.say(&[32767.0 / 32768.0, 0.0], HEARD);
    editor.tick();
    let level = editor.input_level(voice).unwrap();
    assert!(level[0].clipped() && !level[1].clipped());
}

#[test]
fn the_input_is_closed_with_the_last_track() {
    let (mut editor, _card, mic, _) = studio("record-close", RATE, 1);
    mic.count();
    let (a, b) = (add(&mut editor, "А"), add(&mut editor, "Б"));
    arm(&mut editor, a);
    editor.toggle_arm(b);
    assert_eq!(mic.open_now(), 1);
    // у микрофона один канал: он достаётся обеим
    assert_eq!(editor.armed(b), Some(InputChannels::Mono(0)));
    editor.toggle_arm(a);
    editor.tick();
    assert!(opened(&editor));
    editor.disarm(b);
    assert_eq!(editor.input_state(), InputState::Closed);
    wait(&mut editor, "вход закрывается", |_| {
        mic.open_now() == 0
    });

    // дорожку удалили: вход тоже больше никому не нужен, и отмена его не открывает
    arm(&mut editor, a);
    editor.remove_track(a);
    assert_eq!(editor.input_state(), InputState::Closed);
    editor.undo();
    assert_eq!(editor.armed(a), None);
    wait(&mut editor, "вход закрывается", |_| {
        mic.open_now() == 0
    });
}

#[test]
fn a_recording_lies_under_the_music_it_was_played_to() {
    let (mut editor, mut card, mic, dir) = studio("record-place", RATE, 2);
    tone(&dir.join("музыка.wav"), RATE, 2, 3.0);
    editor.import_files(&[dir.join("музыка.wav")]);
    let voice = add(&mut editor, "Вокал");
    arm(&mut editor, voice);
    editor.set_cursor(secs(0.5));
    let steps = editor.session().serial();

    editor.toggle_record();
    assert!(editor.recording() && editor.playing());
    let (_, text) = said(&editor);
    assert!(
        text.starts_with("Идёт запись.") && text.contains("на дорожку «Вокал»"),
        "{text}"
    );
    // вход слушали ещё до музыки: 100 мс тишины
    let heard = mic.say(&silence(RATE, 2, 100, None), HEARD - 100 * MS);
    assert_eq!(heard, HEARD);
    // место 0,5 с стало слышно в момент HEARD, а щелчок сыгран через 250 мс, то есть под место
    // 0,75 с
    assert_eq!(card.play_heard_at(editor.player(), 48_000, HEARD), 48_000);
    mic.say(&silence(RATE, 2, 1000, Some(12_000)), HEARD);
    wait(&mut editor, "звук записан", |editor| {
        editor.live_take(voice).is_some_and(|take| take.len >= secs(1.0))
    });
    {
        // запись видно, пока она идёт
        let take = editor.live_take(voice).unwrap();
        assert_eq!(
            (take.pos, take.len, take.offset),
            (secs(0.5), secs(1.0), secs(0.1))
        );
        assert_eq!(take.wave().unwrap().range(0, 0, u64::MAX).max, 0.5);
    }
    assert!(editor.recorded_time().unwrap() >= secs(0.9));
    assert_eq!(editor.project().sources.len(), 1, "в проекте записи пока нет");

    editor.toggle_record();
    assert!(!editor.recording() && !editor.playing());
    let item = items(&editor, voice).pop().unwrap();
    assert_eq!(
        (item.pos, item.len, item.offset),
        (secs(0.5), secs(1.0), secs(0.1))
    );
    assert_eq!(item.name, "Вокал, запись 1");
    assert!(editor.is_selected(item.id));
    assert_eq!(
        editor.cursor(),
        secs(1.5),
        "курсор в конце записи: можно продолжать"
    );
    let source = editor.project().source(item.source).unwrap().clone();
    assert_eq!(
        Path::new(&source.path),
        dir.join("Музыка").join("Вокал, запись 1.wav")
    );
    let (file, samples) = read(&source.path);
    assert_eq!((file.info().channels, samples.len()), (1, 52_800));
    // щелчок лежит на 0,75 с ленты
    let click = samples.iter().position(|&s| s > 0.4).unwrap();
    let place = item.pos + Time::from_frames(click as i64, RATE) - item.offset;
    assert_eq!(place, secs(0.75));
    // волна построена на ходу, строить её по файлу не нужно
    assert!(matches!(editor.wave_of(item.source), Some(Build::Ready(_))));
    let (kind, text) = said(&editor);
    assert_eq!(kind, NoticeKind::Info, "{text}");
    assert!(
        text.starts_with("Записано на дорожку «Вокал»: 0:01.000, пик −6,0 дБ"),
        "{text}"
    );
    assert_eq!(
        happened(&mut editor),
        [Happened::Recorded {
            seconds: 1.0,
            tracks: 1,
            shift: 0.0,
        }]
    );

    // запись — один шаг отмены, а файл остаётся на диске
    assert_eq!(editor.session().serial(), steps + 1);
    editor.undo();
    assert!(items(&editor, voice).is_empty());
    assert!(Path::new(&source.path).exists());
    editor.redo();
    assert_eq!(items(&editor, voice).len(), 1);
    // дорожка по-прежнему готова к записи
    assert_eq!(editor.armed(voice), Some(InputChannels::Mono(0)));
}

#[test]
fn without_an_armed_track_a_new_one_is_recorded() {
    let (mut editor, mut card, mic, dir) = studio("record-hired", RATE, 1);
    mic.count();
    editor.toggle_record();
    assert!(
        editor.record_waits() && !editor.recording(),
        "вход ещё открывается"
    );
    wait(&mut editor, "запись началась", Editor::recording);
    let track = editor.selected_track().expect("новая дорожка выбрана");
    assert_eq!(editor.project().tracks.len(), 1);
    assert_eq!(editor.armed(track), Some(InputChannels::Mono(0)));
    card.play_heard_at(editor.player(), 4800, HEARD);
    mic.say(&silence(RATE, 1, 100, Some(100)), HEARD);
    // пробел тоже заканчивает запись. Вход в этом тесте настоящий, поэтому последнего звука она
    // ждёт: пусть он придёт
    mic.say(&silence(RATE, 1, 10, None), u64::MAX / 2);
    editor.toggle_play();
    assert!(!editor.recording());
    assert_eq!(items(&editor, track).len(), 1);
    assert_eq!(editor.armed(track), None, "дорожка снова обычная");
    assert_eq!(editor.input_state(), InputState::Closed);
    wait(&mut editor, "вход закрывается", |_| {
        mic.open_now() == 0
    });

    // правее курсора на выбранной дорожке пусто: запись продолжается на ней
    editor.toggle_record();
    wait(&mut editor, "запись началась", Editor::recording);
    mic.say(&silence(RATE, 1, 10, None), u64::MAX / 2);
    editor.stop_and_return();
    assert_eq!(editor.project().tracks.len(), 1);
    // а если там уже что-то лежит, программа берёт новую: прежний дубль цел
    let kept = items(&editor, track);
    editor.set_cursor(Time::ZERO);
    editor.toggle_record();
    wait(&mut editor, "запись началась", Editor::recording);
    assert_eq!(editor.project().tracks.len(), 2);
    let second = editor.selected_track().unwrap();
    assert!(second != track && editor.armed(second).is_some());
    mic.say(&silence(RATE, 1, 100, None), u64::MAX / 2);
    editor.toggle_record();
    assert_eq!(items(&editor, track), kept);
    assert!(dir.join("Музыка").is_dir());
}

#[test]
fn every_track_gets_its_own_channels() {
    let (mut editor, mut card, mic, dir) = studio("record-channels", RATE, 4);
    let (voice, keys) = (add(&mut editor, "Вокал"), add(&mut editor, "Клавиши"));
    arm(&mut editor, voice);
    editor.arm(keys);
    editor.set_input_channels(voice, InputChannels::Mono(1));
    editor.set_input_channels(keys, InputChannels::Stereo(2));
    editor.toggle_record();
    card.play_heard_at(editor.player(), 480, HEARD);
    let frame = [0.1f32, 0.2, 0.3, 0.4];
    mic.say(&frame.repeat(4800), HEARD);
    editor.toggle_record();
    let (_, text) = said(&editor);
    assert!(
        text.starts_with("Записано на дорожки «Вокал», «Клавиши»"),
        "{text}"
    );
    let folder = dir.join("Музыка");
    let near = |samples: &[f32], wanted: &[f32]| {
        samples.chunks(wanted.len()).all(|frame| {
            let close = |(a, b): (&f32, &f32)| (a - b).abs() < 1.0e-6;
            frame.iter().zip(wanted).all(close)
        })
    };
    let (_, voice_samples) = read(&folder.join("Вокал, запись 1.wav").to_string_lossy());
    assert!(voice_samples.len() == 4800 && near(&voice_samples, &[0.2]));
    let (_, keys_samples) = read(&folder.join("Клавиши, запись 1.wav").to_string_lossy());
    assert!(keys_samples.len() == 9600 && near(&keys_samples, &[0.3, 0.4]));
    // обе записи — один шаг отмены
    editor.undo();
    assert!(items(&editor, voice).is_empty() && items(&editor, keys).is_empty());
}

#[test]
fn the_first_recording_brings_its_rate_if_it_fits_music() {
    for (rate, expected) in [(44_100, 44_100), (16_000, RATE)] {
        let (mut editor, mut card, mic, _) = studio(&format!("record-rate-{rate}"), rate, 1);
        editor.toggle_record();
        wait(&mut editor, "запись началась", Editor::recording);
        card.play_heard_at(editor.player(), 480, HEARD);
        mic.say(&silence(rate, 1, 200, Some(1)), HEARD);
        editor.toggle_record();
        let project = editor.project();
        assert_eq!(project.sample_rate, expected);
        assert_eq!(project.sources[0].sample_rate, rate);
        assert_eq!(project.end(), secs(0.2));
    }
}

#[test]
fn cutting_waits_for_the_end_of_a_recording_and_mixing_goes_on() {
    let (mut editor, _card, _mic, dir) = studio("record-held", RATE, 1);
    tone(&dir.join("музыка.wav"), RATE, 2, 2.0);
    editor.import_files(&[dir.join("музыка.wav")]);
    let music = editor.project().tracks[0].id;
    let item = editor.project().tracks[0].items[0].id;
    let voice = add(&mut editor, "Вокал");
    arm(&mut editor, voice);
    editor.set_cursor(secs(0.5));
    editor.select_all();
    editor.toggle_record();

    let before = editor.session().serial();
    let mut refused = |what: &str, act: &mut dyn FnMut(&mut Editor)| {
        editor.notify(NoticeKind::Info, "");
        act(&mut editor);
        let (kind, text) = said(&editor);
        assert!(
            kind == NoticeKind::Warning && text.starts_with("Идёт запись"),
            "{what}: {text}"
        );
    };
    refused("разрез", &mut |editor| editor.split());
    refused("удаление дорожек с галочками", &mut |editor| editor.delete(false));
    refused("удаление элементов", &mut |editor| {
        editor.delete(true)
    });
    refused("отмена", &mut |editor| editor.undo());
    refused("возврат", &mut |editor| editor.redo());
    refused("курсор", &mut |editor| editor.set_cursor(secs(1.0)));
    refused("начало", &mut |editor| editor.go_start());
    refused("конец", &mut |editor| editor.go_end());
    refused("набранное время", &mut |editor| {
        assert!(editor.go_to_typed("0:01"))
    });
    refused("новая дорожка", &mut |editor| {
        assert!(editor.add_track(true).is_none())
    });
    refused("удаление дорожки", &mut |editor| {
        assert!(!editor.remove_track(voice))
    });
    refused("частота", &mut |editor| editor.set_project_rate(44_100));
    refused("импорт", &mut |editor| {
        assert_eq!(editor.import_files(&[dir.join("музыка.wav")]), 0)
    });
    refused("экспорт", &mut |editor| {
        assert!(!editor.export_wav(&dir.join("готово.wav")))
    });
    refused("жест", &mut |editor| {
        assert!(!editor.begin_drag(item, mixpilot_editor::drag::Grip::Body, secs(0.1)))
    });
    refused("вход", &mut |editor| {
        editor.choose_input(Some(InputChoice {
            id: "card".into(),
            name: "Звуковая карта".into(),
        }))
    });
    refused("кнопка записи", &mut |editor| {
        editor.toggle_arm(voice)
    });
    refused("каналы", &mut |editor| {
        editor.set_input_channels(voice, InputChannels::Stereo(0))
    });
    assert_eq!(editor.session().serial(), before);
    let trim = Action::TrimEnd { item, to: secs(1.0) };
    assert!(!editor.preview(&trim) && !editor.previewing());

    // громкость, маркеры и эффекты записи не мешают
    let gain = Action::SetTrackGain {
        track: music,
        gain_db: -6.0,
    };
    assert!(editor.preview(&gain) && editor.previewing());
    assert!(editor.apply(gain).is_some());
    editor.set_track_mute(music, true);
    assert!(editor.add_marker().is_some());
    assert!(editor
        .add_effect(music, mixpilot_editor_core::EffectType::Equalizer)
        .is_some());
    assert!(editor.recording() && editor.playing());
    assert!(editor.session().serial() > before);
}

#[test]
fn the_recorded_track_is_silent_and_the_old_sound_gives_way() {
    let (mut editor, mut card, mic, dir) = studio("record-over", RATE, 1);
    steady_tone(&dir.join("старое.wav"), RATE, 2.0, 220.0, -6.0);
    editor.import_files(&[dir.join("старое.wav")]);
    let track = editor.project().tracks[0].id;
    editor.set_auto_crossfade(false);
    arm(&mut editor, track);
    editor.set_cursor(secs(0.5));
    editor.toggle_play();
    card.play(editor.player(), 4800);
    assert!(card.peak > 0.4, "до записи прежний звук слышен");
    editor.stop_and_return();
    editor.toggle_record();
    card.play_heard_at(editor.player(), 24_000, HEARD);
    assert_eq!(card.peak, 0.0, "во время записи прежний звук на дорожке молчит");
    mic.say(&silence(RATE, 1, 1000, Some(5)), HEARD);
    editor.toggle_record();
    // запись встала на место прежнего звука, а по краям он цел
    let spans: Vec<(Time, Time)> = items(&editor, track).iter().map(|i| (i.pos, i.end())).collect();
    assert_eq!(
        spans,
        [
            (Time::ZERO, secs(0.5)),
            (secs(0.5), secs(1.5)),
            (secs(1.5), secs(2.0))
        ]
    );
    editor.set_cursor(Time::ZERO);
    editor.toggle_play();
    card.play(editor.player(), 4800);
    assert!(card.peak > 0.4, "после записи прежний звук снова слышен");
}

#[test]
fn stop_goes_back_and_the_record_button_stays_at_the_end() {
    let (mut editor, mut card, mic, _) = studio("record-stop", RATE, 1);
    let track = add(&mut editor, "Вокал");
    arm(&mut editor, track);
    editor.set_cursor(secs(2.0));
    let take = |editor: &mut Editor, card: &mut Card| {
        editor.toggle_record();
        card.play_heard_at(editor.player(), 480, HEARD);
        mic.say(&silence(RATE, 1, 500, None), HEARD);
    };
    take(&mut editor, &mut card);
    editor.stop_and_return();
    assert_eq!(editor.cursor(), secs(2.0), "«Стоп» возвращает к началу");
    assert_eq!(items(&editor, track).len(), 1);
    take(&mut editor, &mut card);
    editor.toggle_record();
    assert_eq!(editor.cursor(), secs(2.5));
    // второй дубль лёг поверх первого: дорожку для него подготовил сам человек
    assert_eq!(items(&editor, track).len(), 1);
    assert_eq!(items(&editor, track)[0].name, "Вокал, запись 2");
}

#[test]
fn a_recording_begins_on_the_go() {
    let (mut editor, mut card, mic, dir) = studio("record-on-the-go", RATE, 1);
    tone(&dir.join("музыка.wav"), RATE, 2, 3.0);
    editor.import_files(&[dir.join("музыка.wav")]);
    let voice = add(&mut editor, "Вокал");
    arm(&mut editor, voice);
    editor.set_cursor(secs(0.5));
    editor.toggle_play();
    // музыка играет ровно секунду: место 1,5 с слышно в момент HEARD + 1 с
    card.play_heard_at(editor.player(), 48_000, HEARD);
    editor.toggle_record();
    assert!(editor.player().settled(), "музыка не прерывалась");
    let begin = HEARD + 1000 * MS;
    // щелчок сыгран под место 2,0 с
    mic.say(&silence(RATE, 1, 1000, Some(28_800)), begin - 100 * MS);
    assert!(card.play_heard_at(editor.player(), 43_200, begin) == 43_200);
    editor.stop_and_return();
    assert_eq!(editor.cursor(), secs(0.5), "к месту, откуда начали слушать");
    let item = items(&editor, voice).pop().unwrap();
    // карта теста между блоками стоит, поэтому начало известно с точностью до блока
    assert!((item.pos - secs(1.5)).0.abs() <= secs(0.0101).0, "{:?}", item.pos);
    let (_, samples) = read(&editor.project().source(item.source).unwrap().path);
    let click = samples.iter().position(|&s| s > 0.4).unwrap();
    let place = item.pos + Time::from_frames(click as i64, RATE) - item.offset;
    assert!((place - secs(2.0)).0.abs() <= secs(0.001).0, "{place:?}");
}

#[test]
fn repeat_waits_until_the_recording_is_over() {
    let (mut editor, mut card, mic, dir) = studio("record-repeat", RATE, 1);
    tone(&dir.join("музыка.wav"), RATE, 2, 1.0);
    editor.import_files(&[dir.join("музыка.wav")]);
    editor.select_time(secs(0.0), secs(0.2));
    editor.set_repeat(true);
    editor.tick();
    let voice = add(&mut editor, "Вокал");
    arm(&mut editor, voice);
    editor.toggle_record();
    assert_eq!((editor.loop_range(), editor.player().loop_range()), (None, None));
    // музыка кончилась, а запись идёт дальше
    assert_eq!(card.play_heard_at(editor.player(), 72_000, HEARD), 72_000);
    editor.tick();
    assert!(
        editor.recording() && editor.now() >= secs(1.49),
        "{:?}",
        editor.now()
    );
    mic.say(&silence(RATE, 1, 1500, None), HEARD);
    editor.toggle_record();
    editor.tick();
    assert_eq!(items(&editor, voice)[0].len, secs(1.5));
    assert!(
        editor.player().loop_range().is_some(),
        "после записи повтор снова включён"
    );
}

#[test]
fn an_unplugged_input_ends_the_recording_and_what_was_recorded_stays() {
    let (mut editor, mut card, mic, _) = studio("record-unplugged", RATE, 1);
    let voice = add(&mut editor, "Вокал");
    arm(&mut editor, voice);
    editor.toggle_record();
    card.play_heard_at(editor.player(), 480, HEARD);
    mic.say(&silence(RATE, 1, 300, Some(7)), HEARD);
    mic.refuse(Some(InputError::Gone));
    mic.unplug();
    editor.tick();
    assert!(!editor.recording());
    assert_eq!(items(&editor, voice)[0].len, secs(0.3));
    let (kind, text) = said(&editor);
    assert_eq!(kind, NoticeKind::Error);
    assert!(
        text.starts_with("Вход отключился. Записано на дорожку «Вокал»"),
        "{text}"
    );
    let done = Happened::Recorded {
        seconds: 0.3,
        tracks: 1,
        shift: 0.0,
    };
    let broken = Happened::RecordFailed("Вход отключился".into());
    assert_eq!(happened(&mut editor), [done, broken]);
    assert_eq!(editor.input_state(), InputState::Failed(InputError::Gone));
    // пока входа нет, программа пробует снова и больше об этом не говорит
    editor.notify(NoticeKind::Info, "");
    let tries = mic.opened().len();
    wait(&mut editor, "новая попытка", |_| {
        mic.opened().len() > tries + 2
    });
    assert_eq!(editor.input_state(), InputState::Failed(InputError::Gone));
    assert_eq!(said(&editor), (NoticeKind::Info, String::new()));
    assert_eq!(happened(&mut editor), []);
    mic.refuse(None);
    wait(&mut editor, "вход вернулся", opened);
    assert_eq!(said(&editor).1, "Вход «Микрофон ноутбука» снова работает");
}

#[test]
fn an_input_that_does_not_open_says_why_and_creates_nothing() {
    let (mut editor, _card, mic, dir) = studio("record-refused", RATE, 1);
    mic.refuse(Some(InputError::Busy));
    editor.toggle_record();
    wait(&mut editor, "ответ входа", |editor| {
        !editor.record_waits()
    });
    assert_eq!(
        said(&editor),
        (NoticeKind::Error, "Вход занят другой программой".into())
    );
    assert_eq!(
        happened(&mut editor),
        [Happened::RecordFailed("вход занят другой программой".into())]
    );
    assert!(!editor.recording() && editor.project().tracks.is_empty());
    assert_eq!(editor.input_state(), InputState::Closed);
    assert!(!dir.join("Музыка").exists());

    // без входов вообще: редактор, которому их не дали
    let (mut bare, _card) = common::editor();
    bare.toggle_record();
    assert!(
        said(&bare).1.starts_with("Сначала сохраните проект"),
        "{:?}",
        said(&bare)
    );
    assert!(bare.save_as(&dir.join("проект.mixproj")));
    bare.toggle_record();
    wait(&mut bare, "ответ входа", |editor| {
        !editor.record_waits()
    });
    assert!(said(&bare).1.starts_with("Вход не найден"), "{:?}", said(&bare));
}

#[test]
fn a_remembered_input_is_called_by_its_name_while_it_is_away() {
    let (mut editor, _card, mic, _) = studio("record-choice", RATE, 1);
    let card = InputChoice {
        id: "card".into(),
        name: "Звуковая карта".into(),
    };
    editor.choose_input(Some(card.clone()));
    assert_eq!(
        editor.input_state(),
        InputState::Closed,
        "сам по себе выбор вход не открывает"
    );
    let voice = add(&mut editor, "Вокал");
    arm(&mut editor, voice);
    assert_eq!(mic.opened(), [Some("card".to_string())]);

    // другой вход открывается сразу
    editor.choose_input(None);
    wait(
        &mut editor,
        "вход открывается",
        |editor| matches!(editor.input_state(), InputState::Open { name, .. } if name == "Микрофон ноутбука"),
    );
    mic.plug_in(vec![device("laptop", "Микрофон ноутбука", 1, true)]);
    editor.choose_input(Some(card));
    wait(&mut editor, "ответ входа", |editor| {
        matches!(editor.input_state(), InputState::Failed(_))
    });
    assert_eq!(
        said(&editor),
        (
            NoticeKind::Error,
            "Вход «Звуковая карта» не подключён: подключите его или выберите другой".into()
        )
    );
    // список входов пришёл, когда дорожку подготовили, а новый приходит по просьбе
    assert_eq!(editor.input_devices().len(), 2);
    editor.refresh_inputs();
    wait(&mut editor, "список входов", |editor| {
        editor.input_devices().len() == 1
    });
}

#[test]
fn the_system_asks_about_the_microphone_first() {
    let (mut editor, _card, mic, _) = studio("record-permission", RATE, 1);
    mic.permit(Access::NotAsked);
    editor.toggle_record();
    assert_eq!((mic.asked(), editor.input_state()), (1, InputState::Asking));
    assert!(
        !editor.record_waits(),
        "музыка не начнётся сама, пока человек читает вопрос"
    );
    assert!(said(&editor).1.contains("разрешите"), "{:?}", said(&editor));
    editor.toggle_record();
    assert_eq!((mic.asked(), editor.record_waits()), (1, false), "вопрос один");
    mic.permit(Access::Granted);
    wait(&mut editor, "ответ человека", |editor| {
        editor.input_state() == InputState::Closed
    });
    assert!(
        said(&editor).1.starts_with("Микрофон разрешён"),
        "{:?}",
        said(&editor)
    );
    assert!(mic.opened().is_empty() && editor.project().tracks.is_empty());

    // дорожка, которая ждала разрешения, получает вход сама
    let voice = add(&mut editor, "Вокал");
    mic.permit(Access::NotAsked);
    editor.arm(voice);
    assert_eq!(mic.asked(), 2);
    mic.permit(Access::Granted);
    wait(&mut editor, "вход открывается", opened);
    editor.disarm(voice);

    mic.permit(Access::Denied);
    editor.arm(voice);
    assert_eq!(editor.input_state(), InputState::Failed(InputError::Denied));
    let (kind, text) = said(&editor);
    assert!(kind == NoticeKind::Error && text.contains("Микрофон"), "{text}");
    // разрешили в настройках: вход открывается без новых щелчков
    mic.permit(Access::Granted);
    wait(&mut editor, "вход открывается", opened);
}

#[test]
fn a_recording_on_a_delayed_track_says_so() {
    let (mut editor, mut card, mic, dir) = studio("record-delayed", RATE, 1);
    tone(&dir.join("музыка.wav"), RATE, 2, 3.0);
    editor.import_files(&[dir.join("музыка.wav")]);
    let music = editor.project().tracks[0].id;
    let voice = add(&mut editor, "Вокал");
    let delay = |track, ms| Action::SetTrackDelay {
        track,
        delay: Time::from_millis_f64(ms),
    };
    editor.apply(delay(voice, -42.05));
    arm(&mut editor, voice);
    let take = |editor: &mut Editor, card: &mut Card| {
        editor.set_cursor(Time::ZERO);
        editor.toggle_record();
        card.play_heard_at(editor.player(), 48_000, HEARD);
        mic.say(&silence(RATE, 1, 1000, Some(100)), HEARD);
    };
    take(&mut editor, &mut card);
    // задержку дорожек меняют и во время записи, как громкость
    editor.apply(delay(music, 5.0));
    assert_eq!(editor.project().tracks[0].delay, Time::from_millis(5));
    assert!(editor.recording());
    editor.toggle_record();
    // лежит она там, где музыку слышали: сдвинут только звук
    assert_eq!(items(&editor, voice).pop().unwrap().pos, Time::ZERO);
    let (kind, text) = said(&editor);
    let about = "У дорожки «Вокал» своя задержка −42,05 мс, и запись звучит с ней";
    assert!(kind == NoticeKind::Info && text.ends_with(about), "{text}");

    editor.apply(delay(voice, 0.0));
    take(&mut editor, &mut card);
    editor.toggle_record();
    assert!(!said(&editor).1.contains("задержка"), "{}", said(&editor).1);
}

#[test]
fn another_sound_card_does_not_end_the_recording() {
    let dir = scratch("record-card");
    let (player, mut first, fault) = plugged("Колонки");
    let mut editor = Editor::new(player);
    editor.remind_of_delay(false);
    let mic = Mic::new(RATE, 1);
    editor.use_inputs(mic.clone(), Some(dir.join("Музыка")));
    let fresh = std::rc::Rc::new(std::cell::RefCell::new(None));
    let slot = fresh.clone();
    editor.follow_output(move || {
        let (player, card, _) = plugged("Наушники");
        *slot.borrow_mut() = Some(card);
        player
    });
    tone(&dir.join("музыка.wav"), RATE, 2, 3.0);
    editor.import_files(&[dir.join("музыка.wav")]);
    let voice = add(&mut editor, "Вокал");
    arm(&mut editor, voice);
    editor.toggle_record();
    first.play_heard_at(editor.player(), 24_000, HEARD);
    editor.tick();
    mic.say(&silence(RATE, 1, 500, Some(100)), HEARD);
    *fault.lock().unwrap() = Some("карта пропала".into());
    editor.tick();
    assert!(editor.recording() && editor.playing());
    let mut second = fresh.borrow_mut().take().expect("новая карта");
    let from = editor.now();
    assert!(from >= secs(0.49), "музыка идёт с того же места: {from:?}");
    second.play_heard_at(editor.player(), 24_000, HEARD + 700 * MS);
    mic.say(&silence(RATE, 1, 500, None), HEARD + 500 * MS);
    editor.toggle_record();
    let item = items(&editor, voice).pop().unwrap();
    assert_eq!(
        (item.pos, item.len),
        (Time::ZERO, secs(1.0)),
        "начало — по первой карте"
    );
    let (kind, text) = said(&editor);
    assert!(
        kind == NoticeKind::Warning && text.contains("прерывалась"),
        "{text}"
    );
}

#[test]
fn a_recording_shorter_than_a_blink_leaves_nothing() {
    let (mut editor, mut card, mic, dir) = studio("record-short", RATE, 1);
    let voice = add(&mut editor, "Вокал");
    arm(&mut editor, voice);
    let steps = editor.session().serial();
    let empty = |dir: &Path| std::fs::read_dir(dir.join("Музыка")).unwrap().count() == 0;
    // со входа не пришло ничего
    editor.toggle_record();
    editor.toggle_record();
    assert_eq!(said(&editor).0, NoticeKind::Error);
    assert!(
        said(&editor).1.starts_with("Со входа не пришло ни одного звука"),
        "{:?}",
        said(&editor)
    );
    assert!(empty(&dir));
    // записано только то, что было до музыки
    editor.toggle_record();
    mic.say(&silence(RATE, 1, 50, None), HEARD - 50 * MS);
    card.play_heard_at(editor.player(), 480, HEARD);
    editor.toggle_record();
    assert_eq!(
        said(&editor),
        (
            NoticeKind::Info,
            "Запись слишком короткая: на дорожку ничего не легло".into()
        )
    );
    // Windows убирает файл, когда его допишет диск
    wait(&mut editor, "файла не осталось", |_| empty(&dir));
    assert_eq!(editor.session().serial(), steps);
    assert_eq!(editor.cursor(), Time::ZERO);
}

#[test]
fn silence_and_overload_are_called_out() {
    let (mut editor, mut card, mic, _) = studio("record-remarks", RATE, 1);
    let voice = add(&mut editor, "Вокал");
    arm(&mut editor, voice);
    let mut take = |samples: &[f32]| {
        editor.toggle_record();
        card.play_heard_at(editor.player(), 480, HEARD);
        mic.say(samples, HEARD);
        editor.toggle_record();
        said(&editor)
    };
    // со входа идут одни нули: пика у такой записи нет
    let (kind, text) = take(&vec![0.0; 4800]);
    assert_eq!(kind, NoticeKind::Warning);
    assert!(
        text.starts_with("Записано на дорожку «Вокал»: 0:00.100. На записи тишина"),
        "{text}"
    );
    let (kind, text) = take(&vec![0.0001; 4800]);
    assert!(
        kind == NoticeKind::Warning && text.contains("пик −80,0 дБ. На записи тишина"),
        "{text}"
    );
    let (kind, text) = take(&vec![1.0; 4800]);
    assert!(
        kind == NoticeKind::Warning && text.contains("перегружен"),
        "{text}"
    );
    let (kind, text) = take(&vec![0.5; 4800]);
    assert!(kind == NoticeKind::Info, "{text}");
}

#[test]
fn recordings_of_a_saved_project_lie_next_to_it() {
    let (mut editor, mut card, mic, dir) = studio("record-folder", RATE, 1);
    let mut take = |editor: &mut Editor| {
        editor.toggle_record();
        wait(editor, "запись началась", Editor::recording);
        card.play_heard_at(editor.player(), 480, HEARD);
        mic.say(&silence(RATE, 1, 100, Some(3)), HEARD);
        editor.toggle_record();
        PathBuf::from(&editor.project().sources.last().unwrap().path)
    };
    assert_eq!(take(&mut editor).parent().unwrap(), dir.join("Музыка"));
    // проект сохранили: где лежат прежние записи и как их собрать, сказано один раз
    let file = dir.join("Песня").join("песня.mixproj");
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    assert!(editor.save_as(&file));
    assert!(said(&editor).1.contains("Собрать записи"), "{:?}", said(&editor));
    assert_eq!(editor.save(), Saved::Done);
    assert_eq!(said(&editor).1, "Сохранено: песня.mixproj");
    assert_eq!(
        take(&mut editor).parent().unwrap(),
        dir.join("Песня").join("Записи")
    );
    // проект лёг туда, где общая папка записей внутри: собирать нечего
    assert!(editor.save_as(&dir.join("всё вместе.mixproj")));
    assert_eq!(said(&editor).1, "Сохранено: всё вместе.mixproj");
}

#[test]
fn the_place_of_the_recording_comes_into_view() {
    let (mut editor, _card, _mic, _) = studio("record-view", RATE, 1);
    let voice = add(&mut editor, "Вокал");
    arm(&mut editor, voice);
    editor.lane_width = 1000.0;
    editor.set_cursor(secs(2.0));
    // ленту прокрутили далеко от курсора
    editor.view.left = 60.0;
    editor.toggle_record();
    let x = editor.view.x_of(secs(2.0));
    assert!((0.0..editor.lane_width).contains(&x), "{x}");
}

#[test]
fn a_second_press_while_the_input_opens_calls_the_recording_off() {
    let (mut editor, _card, mic, _) = studio("record-cancel", RATE, 1);
    mic.count();
    mic.stall(true);
    editor.toggle_record();
    assert!(editor.record_waits());
    editor.tick();
    editor.toggle_record();
    assert!(!editor.record_waits() && editor.input_state() == InputState::Closed);
    mic.stall(false);
    // вход всё-таки открылся: он никому не нужен и закрывается
    wait(
        &mut editor,
        "вход открылся и закрылся",
        |_| mic.opened().len() == 1 && mic.open_now() == 0,
    );
    std::thread::sleep(Duration::from_millis(20));
    editor.tick();
    assert!(!editor.recording() && editor.project().tracks.is_empty());
    wait(&mut editor, "вход закрывается", |_| {
        mic.open_now() == 0
    });
}

#[test]
fn another_project_forgets_the_recording_and_lets_the_input_go() {
    let (mut editor, mut card, mic, dir) = studio("record-other-project", RATE, 1);
    let voice = add(&mut editor, "Вокал");
    arm(&mut editor, voice);
    editor.toggle_record();
    card.play_heard_at(editor.player(), 480, HEARD);
    mic.say(&silence(RATE, 1, 100, Some(3)), HEARD);
    editor.new_project();
    assert!(!editor.recording() && editor.input_state() == InputState::Closed);
    assert!(editor.project().tracks.is_empty());
    // записанное с диска не пропадает
    let (_, samples) = read(&dir.join("Музыка").join("Вокал, запись 1.wav").to_string_lossy());
    assert_eq!(samples.len(), 4800);
    // дорожка с тем же номером в новом проекте к записи не готова
    let first = editor.add_track(true).unwrap();
    assert_eq!((first, editor.armed(first)), (voice, None));
}
