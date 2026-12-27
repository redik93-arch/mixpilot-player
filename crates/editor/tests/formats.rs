//! Записи в любых форматах: сжатый файл распаковывается в фоне и ложится туда, куда его просили.
//! Пробные записи — одна и та же секунда звука, см. `crates/ffmpeg/tests/fixtures/make.py`.

mod common;

use common::window::{click, window};
use common::{editor, fixture, scratch, secs, tone, wait, RATE};
use egui_kittest::kittest::Queryable;
use mixpilot_editor::editor::{Editor, Happened, NoticeKind, Saved, DEFAULT_RATE};
use mixpilot_editor::media::Wave;
use mixpilot_editor::unpack::Unpacker;
use mixpilot_editor_core::{file, Action, Project, Session, Time};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

/// Частота пробных записей.
const SOURCE: u32 = 44_100;

/// Пробная запись под своим именем в папке теста.
fn put(dir: &Path, fixture_name: &str, name: &str) -> PathBuf {
    let to = dir.join(name);
    fs::copy(fixture(fixture_name), &to).unwrap();
    to
}

/// Файл Sun AU: заголовок и сэмплы, 16 бит. Лента его не читает, а проверке он прост. Недописанное место
/// файла — тишина.
fn au(path: &Path, rate: u32, channels: u32, frames: u64, samples: &[i16]) {
    let bytes = frames * u64::from(channels) * 2;
    let mut file = fs::File::create(path).unwrap();
    file.write_all(b".snd").unwrap();
    for number in [24, bytes as u32, 3, rate, channels] {
        file.write_all(&number.to_be_bytes()).unwrap();
    }
    for sample in samples {
        file.write_all(&sample.to_be_bytes()).unwrap();
    }
    file.set_len(24 + bytes).unwrap();
}

/// Запись, которую за время теста не распаковать.
fn endless(dir: &Path) -> PathBuf {
    let path = dir.join("Служение целиком.au");
    au(&path, RATE, 2, 3000 * u64::from(RATE), &[]);
    path
}

fn notice(editor: &Editor) -> (NoticeKind, String) {
    let notice = editor.notice().expect("редактор что-то сообщил");
    (notice.kind, notice.text.clone())
}

/// Положить записи на ленту и дождаться, пока они лягут.
fn import(editor: &mut Editor, paths: &[PathBuf]) {
    editor.import_files(paths);
    wait(editor, "импорт", |editor| !editor.importing());
}

/// Что лежит в папке.
fn names(dir: &Path) -> Vec<String> {
    let inside = fs::read_dir(dir).into_iter().flatten().flatten();
    let mut names: Vec<String> = inside
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

/// Редактор, который распаковывает настоящей программой и держит копии в папке.
fn studio(copies: &Path) -> Editor {
    let (mut editor, _card) = editor();
    let program = PathBuf::from(env!("CARGO_BIN_EXE_mixpilot-editor"));
    editor.set_unpacker(Unpacker::new(program, Some(copies.to_path_buf())));
    editor
}

#[test]
fn an_mp3_lands_where_it_was_asked_when_it_is_unpacked() {
    let dir = scratch("formats-mp3");
    let song = put(&dir, "tone.mp3", "Песня.mp3");
    let (mut editor, mut card) = editor();
    let track = editor.add_track(true).unwrap();
    let other = editor.add_track(true).unwrap();
    editor.select_track(track);
    editor.set_cursor(secs(2.0));

    assert_eq!(editor.import_files(std::slice::from_ref(&song)), 0, "ляжет позже");
    assert!(editor.importing() && editor.busy());
    assert!(editor.unpack_progress().is_some());
    assert_eq!(
        notice(&editor),
        (NoticeKind::Info, "Распаковываю Песня.mp3".into())
    );
    // пока запись распаковывается, работа идёт дальше
    editor.set_cursor(secs(7.0));
    editor.select_track(other);
    wait(&mut editor, "импорт", |editor| !editor.importing());

    let project = editor.project();
    assert_eq!(project.sample_rate, SOURCE, "первая запись приносит свою частоту");
    let item = &project.track(track).unwrap().items[0];
    assert_eq!((item.pos, item.len), (secs(2.0), secs(1.0)), "длина точная");
    assert_eq!(item.name, "Песня");
    assert_eq!(
        project.sources[0].path,
        song.to_string_lossy(),
        "проект помнит сам mp3"
    );
    let (kind, text) = notice(&editor);
    assert_eq!(kind, NoticeKind::Info);
    assert!(
        text.starts_with("Импортировано на дорожку «")
            && text.ends_with("Песня.mp3 (44,1 кГц, стерео, 0:01.000)"),
        "{text}"
    );
    let source = project.sources[0].id;
    assert_eq!(editor.preparing(source), None);
    let copy = editor.file_of(source).unwrap().path().to_path_buf();
    assert_ne!(copy, song, "лента читает рабочую копию");
    assert_eq!(names(&dir), ["Песня.mp3"], "рядом с записью ничего не появилось");

    // дальше запись ничем не отличается от WAV: волна, звук, готовый файл
    wait(&mut editor, "волна", |editor| {
        matches!(editor.wave_of(source), Some(Wave::Ready(_)))
    });
    editor.set_cursor(secs(2.0));
    editor.toggle_play();
    card.play(editor.player(), RATE as usize / 2);
    assert!(card.peak > 0.3, "{}", card.peak);
    editor.toggle_play();
    let out = dir.join("готово.wav");
    assert!(editor.export_wav(&out), "{:?}", editor.notice());
    wait(&mut editor, "экспорт", |editor| {
        editor.export_progress().is_none()
    });
    assert_eq!(editor.last_export().unwrap().length, secs(3.0));

    // запись легла одним шагом истории, и «Вернуть» второй раз её не распаковывает
    editor.undo();
    assert_eq!(editor.project().item_count(), 0);
    editor.redo();
    assert_eq!(editor.project().item_count(), 1);
    assert!(!editor.importing() && editor.file_of(source).is_some());

    drop(editor);
    assert!(!copy.exists(), "копии без своей папки уходят вместе с редактором");
}

#[test]
fn every_common_format_lands_in_one_step() {
    let dir = scratch("formats-all");
    let all = [
        ("original.wav", "1.wav"),
        ("tone.mp3", "2.mp3"),
        ("tone.m4a", "3.m4a"),
        ("tone.ogg", "4.ogg"),
        ("tone.opus", "5.opus"),
        ("tone.wma", "6.wma"),
        ("exact.flac", "7.flac"),
        ("exact.m4a", "8.m4a"),
        ("video.mp4", "9.mp4"),
        // имя врёт, а внутри mp3
        ("tone.mp3", "10.wav"),
    ];
    let paths = all.map(|(fixture, name)| put(&dir, fixture, name));
    let (mut editor, _card) = editor();
    import(&mut editor, &paths);

    let project = editor.project();
    assert_eq!(
        notice(&editor),
        (NoticeKind::Info, "Импортировано записей: 10".into())
    );
    assert_eq!(project.sample_rate, SOURCE);
    let laid: Vec<&str> = project
        .tracks
        .iter()
        .map(|track| track.items[0].name.as_str())
        .collect();
    assert_eq!(laid, ["1", "2", "3", "4", "5", "6", "7", "8", "9", "10"]);
    for source in &project.sources {
        let name = Path::new(&source.path).file_name().unwrap().to_string_lossy();
        let file = editor
            .file_of(source.id)
            .unwrap_or_else(|| panic!("{name} не открылась"));
        assert_eq!(file.info().frames, source.frames, "{name}");
        let seconds = source.frames as f64 / f64::from(source.sample_rate);
        assert!((seconds - 1.0).abs() < 0.05, "{name}: {seconds} с");
        let mut samples = vec![0.0; source.frames as usize * usize::from(source.channels)];
        file.read(0, &mut samples, &mut Vec::new()).unwrap();
        let peak = samples.iter().fold(0.0f32, |peak, sample| peak.max(sample.abs()));
        assert!((0.5..1.1).contains(&peak), "{name}: пик {peak}");
    }
    editor.undo();
    assert!(editor.project().is_empty(), "один шаг истории");
}

#[test]
fn a_folder_gives_every_recording_once() {
    let dir = scratch("formats-folder");
    let folder = dir.join("Песни");
    fs::create_dir_all(&folder).unwrap();
    put(&folder, "tone.mp3", "02 Припев.MP3");
    put(&folder, "exact.flac", "01 Куплет.flac");
    // та же запись рядом, без сжатия и сжатая
    put(&folder, "original.wav", "03 Конец.wav");
    put(&folder, "tone.m4a", "03 Конец.m4a");
    fs::write(folder.join("обложка.jpg"), "картинка").unwrap();
    fs::write(folder.join("._02 Припев.MP3"), "macOS").unwrap();
    let (mut editor, _card) = editor();

    import(&mut editor, &[folder]);
    let items = editor.project().tracks.iter().map(|track| &track.items[0]);
    let laid: Vec<&str> = items.map(|item| item.name.as_str()).collect();
    assert_eq!(laid, ["01 Куплет", "02 Припев", "03 Конец"]);
    let last = &editor.project().sources[2].path;
    assert!(last.ends_with("03 Конец.wav"), "{last}");
    assert_eq!(notice(&editor).0, NoticeKind::Info);
}

#[test]
fn what_does_not_open_is_told_and_the_rest_lands() {
    let dir = scratch("formats-bad");
    let silent = put(&dir, "silent.mp4", "без звука.mp4");
    let noise: Vec<u8> = (0..20_000u32).map(|n| (n * 7919 % 251) as u8).collect();
    let broken = dir.join("битая.m4a");
    fs::write(&broken, noise).unwrap();
    let good = put(&dir, "exact.flac", "целая.flac");
    let lost = dir.join("пропала.mp3");
    let (mut editor, _card) = editor();

    import(&mut editor, &[silent, broken.clone(), good, lost]);
    assert_eq!(editor.project().item_count(), 1);
    let (kind, text) = notice(&editor);
    assert_eq!(kind, NoticeKind::Error);
    assert!(text.starts_with("Импортировано: целая.flac"), "{text}");
    for part in [
        "без звука.mp4: в файле нет звука",
        "битая.m4a: это не звук и не видео, или файл испорчен",
        "пропала.mp3: ",
    ] {
        assert!(text.contains(part), "{text}");
    }
    let happened = editor.take_happened();
    let mut told: Vec<&str> = happened
        .iter()
        .filter_map(|what| match what {
            Happened::ImportFailed { extension, why } => {
                assert!(!why.is_empty() && !why.contains("битая"), "{why}");
                Some(extension.as_str())
            }
            Happened::Unpacked(_) | Happened::Drawn(_) => None,
            other => panic!("{other:?}"),
        })
        .collect();
    told.sort_unstable();
    assert_eq!(told, ["m4a", "mp3", "mp4"], "в журнал идут расширение и причина");

    // файл поправили: он открывается без перезапуска
    fs::copy(fixture("tone.m4a"), &broken).unwrap();
    import(&mut editor, &[broken]);
    assert_eq!(notice(&editor).0, NoticeKind::Info, "{:?}", editor.notice());
    assert_eq!(editor.project().item_count(), 2);
}

#[test]
fn a_film_is_mixed_to_stereo_and_a_damaged_file_is_told_about() {
    let dir = scratch("formats-notes");
    let film = put(&dir, "film.ac3", "Фильм.ac3");
    let (mut editor, _card) = editor();
    import(&mut editor, &[film]);
    let (kind, text) = notice(&editor);
    assert_eq!(kind, NoticeKind::Info);
    assert!(
        text.ends_with("В Фильм.ac3 каналов 6, они сведены в стерео"),
        "{text}"
    );
    assert_eq!(editor.project().sources[0].channels, 2);

    // посреди файла пропал кусок: длина прежняя, на его месте тишина
    let mut bytes = fs::read(fixture("exact.flac")).unwrap();
    let middle = bytes.len() / 2;
    bytes[middle..middle + 2000].fill(0);
    let torn = dir.join("Рваная.flac");
    fs::write(&torn, bytes).unwrap();
    import(&mut editor, &[torn]);
    let (kind, text) = notice(&editor);
    assert_eq!(kind, NoticeKind::Warning, "{text}");
    assert!(
        text.contains("Рваная.flac испорчен: вместо нечитаемых мест тишина, 0,"),
        "{text}"
    );
    assert_eq!(editor.project().sources[1].frames, u64::from(SOURCE));
}

#[test]
fn a_voice_message_does_not_make_the_project_a_telephone() {
    let dir = scratch("formats-rate");
    let voice = dir.join("Голосовое.au");
    let samples: Vec<i16> = (0..8000).map(|n| ((n * 37 % 200) * 50) as i16).collect();
    au(&voice, 8000, 1, 8000, &samples);
    let (mut editor, _card) = editor();
    import(&mut editor, &[voice]);
    assert_eq!(editor.project().sample_rate, DEFAULT_RATE);
    assert_eq!(editor.project().sources[0].sample_rate, 8000);
    assert_eq!(editor.project().tracks[0].items[0].len, secs(1.0));
}

#[test]
fn pieces_of_a_recorder_in_any_format_are_one_recording() {
    let dir = scratch("formats-pieces");
    let paths = [("ZOOM0002.au", 30), ("ZOOM0001.au", 605)].map(|(name, seconds)| {
        let path = dir.join(name);
        au(&path, 8000, 1, seconds * 8000, &[]);
        path
    });
    let (mut editor, _card) = editor();
    import(&mut editor, &paths);
    let project = editor.project();
    assert_eq!(project.tracks.len(), 1, "оба файла на одной дорожке");
    let items = &project.tracks[0].items;
    assert_eq!((items[0].name.as_str(), items[1].pos), ("ZOOM0001", secs(605.0)));
    assert!(notice(&editor).1.starts_with("Запись из 2 файлов легла подряд"));

    // третий файл принесли позже: он ложится за концом, где бы ни стоял курсор
    let third = dir.join("ZOOM0003.au");
    au(&third, 8000, 1, 20 * 8000, &[]);
    editor.set_cursor(secs(100.0));
    import(&mut editor, &[third]);
    assert_eq!(editor.project().tracks[0].items[2].pos, secs(635.0));
    let said = notice(&editor).1;
    assert!(
        said.starts_with("Продолжение записи легло сразу за её началом"),
        "{said}"
    );
}

#[test]
fn an_import_can_be_stopped() {
    let dir = scratch("formats-stop");
    let long = endless(&dir);
    let short = put(&dir, "tone.mp3", "Песня.mp3");
    let (mut editor, _card) = editor();
    editor.import_files(&[long.clone(), short.clone()]);
    // вторая просьба ждёт своей очереди
    editor.import_files(std::slice::from_ref(&short));
    for _ in 0..20 {
        editor.tick();
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert!(editor.importing());
    assert!(
        editor.project().is_empty(),
        "записи ложатся вместе, когда готовы все"
    );

    editor.cancel_import();
    assert!(!editor.importing());
    assert_eq!(editor.unpack_progress(), None);
    assert_eq!(notice(&editor), (NoticeKind::Info, "Импорт остановлен".into()));
    wait(&mut editor, "покой", |editor| !editor.busy());
    assert!(editor.project().is_empty());

    import(&mut editor, &[short]);
    assert_eq!(editor.project().item_count(), 1);

    // другой проект тоже никого не ждёт
    editor.import_files(&[long]);
    editor.new_project();
    assert!(!editor.importing() && !editor.busy());
}

#[test]
fn a_gesture_and_a_recording_are_not_interrupted() {
    let dir = scratch("formats-gesture");
    let wav = dir.join("голос.wav");
    tone(&wav, RATE, 2, 1.0);
    let song = put(&dir, "tone.mp3", "Песня.mp3");
    let (mut editor, _card) = editor();
    assert_eq!(editor.import_files(&[wav]), 1);
    let track = editor.project().tracks[0].id;
    let quieter = Action::SetTrackGain { track, gain_db: -6.0 };
    editor.preview(&quieter);
    assert!(editor.previewing());
    editor.import_files(&[song]);
    wait(&mut editor, "распаковка", |editor| {
        editor.unpack_progress().is_none()
    });
    editor.tick();
    assert!(editor.previewing(), "жест продолжается");
    assert_eq!(editor.project().item_count(), 1);
    editor.apply(quieter);
    editor.tick();
    assert_eq!(editor.project().item_count(), 2, "запись легла после жеста");
}

#[test]
fn a_project_with_an_mp3_opens_and_becomes_heard() {
    let dir = scratch("formats-open");
    let song = put(&dir, "tone.mp3", "Песня.mp3");
    let copies = dir.join("копии");
    let path = dir.join("песня.mixproj");
    let mut first = studio(&copies);
    import(&mut first, std::slice::from_ref(&song));
    assert!(first.save_as(&path));
    drop(first);
    assert_eq!(names(&copies).len(), 1, "{:?}", names(&copies));
    // метка на копии: сделай её Studio заново, метка бы пропала
    let copy = copies.join(&names(&copies)[0]);
    let mut marked = fs::read(&copy).unwrap();
    let last = marked.len() - 4;
    marked[last] ^= 1;
    fs::write(&copy, &marked).unwrap();

    // копия ещё лежит: второй раз файл не распаковывают
    let mut second = studio(&copies);
    assert!(second.open_project(&path));
    let source = second.project().sources[0].id;
    assert!(second.preparing(source).is_some() && second.missing(source).is_none());
    assert_eq!(second.save(), Saved::Done);
    assert_eq!(
        (second.export_wav(&dir.join("рано.wav")), notice(&second)),
        (
            false,
            (
                NoticeKind::Warning,
                "Записи проекта ещё распаковываются: подождите и повторите экспорт".into()
            )
        )
    );
    wait(&mut second, "запись", |editor| {
        editor.file_of(source).is_some()
    });
    assert_eq!(second.preparing(source), None);
    assert!(!second.session().is_dirty() && !second.importing());
    assert_eq!(names(&copies).len(), 1);
    assert!(fs::read(&copy).unwrap() == marked, "копия прежняя");
    drop(second);

    // копии убрали: запись распаковывается снова
    fs::remove_dir_all(&copies).unwrap();
    let mut third = studio(&copies);
    assert!(third.open_project(&path));
    wait(&mut third, "запись", |editor| {
        editor.file_of(source).is_some()
    });
    assert_eq!(notice(&third).1, "Открыт проект «песня»");
    drop(third);

    // переименованная запись — та же самая
    let renamed = dir.join("Другое имя.mp3");
    fs::rename(&song, &renamed).unwrap();
    let mut fourth = studio(&copies);
    import(&mut fourth, &[renamed]);
    assert_eq!(names(&copies).len(), 1, "{:?}", names(&copies));

    // а проект без неё предупреждает, как и о пропавшем WAV
    assert!(fourth.open_project(&path));
    let (kind, text) = notice(&fourth);
    assert_eq!(kind, NoticeKind::Warning);
    assert!(text.starts_with("Не открылись записи: Песня.mp3"), "{text}");
}

#[test]
fn a_recording_that_stopped_opening_is_told_about_later() {
    let dir = scratch("formats-lost");
    let song = put(&dir, "tone.mp3", "Песня.mp3");
    let path = dir.join("песня.mixproj");
    let (mut first, _card) = editor();
    import(&mut first, std::slice::from_ref(&song));
    assert!(first.save_as(&path));
    fs::write(&song, "уже не песня").unwrap();

    let (mut second, _card) = editor();
    assert!(second.open_project(&path));
    assert_eq!(notice(&second).0, NoticeKind::Info);
    let source = second.project().sources[0].id;
    wait(&mut second, "ответ", |editor| {
        editor.missing(source).is_some()
    });
    let (kind, text) = notice(&second);
    assert_eq!(kind, NoticeKind::Warning);
    assert!(text.starts_with("Не открылись записи: Песня.mp3"), "{text}");
}

#[test]
fn the_program_that_unpacks_may_fall() {
    let dir = scratch("formats-fall");
    let song = put(&dir, "tone.mp3", "Песня.mp3");
    let (mut editor, _card) = editor();
    // эта программа ключа не знает и сразу закрывается
    let stranger = std::env::current_exe().unwrap();
    editor.set_unpacker(Unpacker::new(stranger, Some(dir.join("копии"))));
    import(&mut editor, std::slice::from_ref(&song));
    assert_eq!(
        notice(&editor),
        (
            NoticeKind::Error,
            "Не открылось: Песня.mp3: файл испорчен: распаковка на нём обрывается".into()
        )
    );
    assert_eq!(names(&dir.join("копии")), [""; 0], "после неё ничего не остаётся");

    editor.set_unpacker(Unpacker::new(dir.join("нет такой"), Some(dir.join("копии"))));
    import(&mut editor, &[song]);
    let (kind, text) = notice(&editor);
    assert_eq!(kind, NoticeKind::Error);
    assert!(text.contains("распаковка не запустилась"), "{text}");
}

#[test]
fn a_collected_mp3_is_not_unpacked_again() {
    let dir = scratch("formats-collect");
    let (outside, inside, copies) = (dir.join("флешка"), dir.join("урок"), dir.join("копии"));
    fs::create_dir_all(&outside).unwrap();
    fs::create_dir_all(&inside).unwrap();
    let song = put(&outside, "tone.mp3", "Песня.mp3");
    let path = inside.join("песня.mixproj");
    let mut editor = studio(&copies);
    import(&mut editor, std::slice::from_ref(&song));
    assert!(editor.save_as(&path));

    assert!(editor.collect_media(), "{:?}", editor.notice());
    wait(&mut editor, "сбор", |editor| {
        editor.collect_progress().is_none()
    });
    let source = &editor.project().sources[0];
    assert_eq!(Path::new(&source.path), inside.join("Песня.mp3"));
    assert!(editor.file_of(source.id).is_some(), "звук не прерывался");
    drop(editor);

    // и при следующем открытии копия та же
    fs::remove_dir_all(&outside).unwrap();
    let mut again = studio(&copies);
    assert!(again.open_project(&path));
    let source = again.project().sources[0].id;
    wait(&mut again, "запись", |editor| {
        editor.file_of(source).is_some()
    });
    assert_eq!(names(&copies).len(), 1, "{:?}", names(&copies));
}

#[test]
fn the_window_shows_the_unpacking_and_stops_it() {
    let dir = scratch("formats-window");
    let long = endless(&dir);
    let (mut harness, _) = window(vec![long]);
    click(&mut harness, "Импорт записи…");
    harness.get_by_label_contains("Распаковка: ");
    harness.check_accessibility();
    click(&mut harness, "Отмена");
    assert!(harness.query_by_label_contains("Распаковка: ").is_none());
    harness.get_by_label("Импорт остановлен");
    assert!(harness.state().editor.project().is_empty());
}

#[test]
fn the_window_opens_a_project_before_its_recordings_are_ready() {
    let dir = scratch("formats-window-open");
    let long = endless(&dir);
    let mut session = Session::new(Project::new(RATE));
    session
        .apply(Action::ImportFile {
            path: long.to_string_lossy().into_owned(),
            sample_rate: RATE,
            channels: 2,
            frames: 3000 * u64::from(RATE),
            track: None,
            pos: Time::ZERO,
        })
        .unwrap();
    let path = dir.join("служение.mixproj");
    file::save(&path, session.project()).unwrap();
    let (mut harness, _) = window(vec![path]);
    click(&mut harness, "Открыть проект…");
    harness.run_steps(2);
    let editor = &harness.state().editor;
    let source = editor.project().sources[0].id;
    assert!(editor.preparing(source).is_some());
    harness.get_by_label_contains("Распаковка: ");
    assert!(
        harness.query_by_label("Отмена").is_none(),
        "записи проекта отменить нельзя"
    );
}
