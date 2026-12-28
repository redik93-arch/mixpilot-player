//! Готовые mp3 из чата: имена, теги, обложка, длина и порядок в папке.

mod common;

use common::editor;
use common::site::{cut, planned, Step};
use id3::{Tag, TagLike};
use mixpilot_editor::chat::{Act, Entry};
use mixpilot_editor_core::{Action, Time};
use serde_json::json;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

/// Имена файлов папки по порядку.
fn names(folder: &Path) -> Vec<String> {
    let names = std::fs::read_dir(folder)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned());
    names.collect::<BTreeSet<String>>().into_iter().collect()
}

/// Что внутри mp3: сколько кадров звука и что сказано в первом, служебном.
struct Mp3 {
    /// Кадров по 1152 сэмпла после служебного.
    frames: u32,
    /// Столько кадров обещает служебный.
    promised: u32,
    /// Лишние сэмплы в начале и в конце.
    delay: u32,
    padding: u32,
}

impl Mp3 {
    fn read(path: &Path) -> Mp3 {
        let bytes = std::fs::read(path).unwrap();
        assert_eq!(&bytes[..3], b"ID3");
        let size = bytes[6..10]
            .iter()
            .fold(0usize, |size, byte| size << 7 | usize::from(*byte));
        let sound = &bytes[10 + size..];
        // MPEG-1 Layer III, 320 кбит/с, 48 кГц, стерео: кадр ровно 960 байтов
        assert_eq!(sound.len() % 960, 0, "{}", path.display());
        let frames: Vec<&[u8]> = sound.chunks(960).collect();
        for frame in &frames {
            assert_eq!(&frame[..3], &[0xFF, 0xFB, 0xE4], "{}", path.display());
        }
        let info = &frames[0][36..];
        assert_eq!(&info[..4], b"Info");
        let number = |at: usize| u32::from_be_bytes(info[at..at + 4].try_into().unwrap());
        assert_eq!(number(4) & 1, 1, "в служебном кадре нет числа кадров");
        // «Info», флаги, кадры, байты, оглавление, качество; дальше метка LAME
        let lame = &info[4 + 4 + 4 + 4 + 100 + 4..];
        assert_eq!(&lame[..4], b"LAME");
        let edges = u32::from_be_bytes([0, lame[21], lame[22], lame[23]]);
        Mp3 {
            frames: frames.len() as u32 - 1,
            promised: number(8),
            delay: edges >> 12,
            padding: edges & 0xFFF,
        }
    }

    /// Сколько сэмплов звука в файле.
    fn samples(&self) -> u32 {
        self.frames * 1152 - self.delay - self.padding
    }
}

fn folder(entries: &[Entry]) -> PathBuf {
    let made = entries.iter().rev().find_map(|entry| match entry {
        Entry::Step { folder, .. } => folder.clone(),
        _ => None,
    });
    made.expect("папка с файлами")
}

#[test]
fn every_number_becomes_a_file_with_tags() {
    let (mut editor, _card) = editor();
    let mut talks = cut("chat-mp3", &mut editor);
    let cover = talks.dir.join("обложка.png");
    image::RgbImage::from_pixel(1600, 1200, image::Rgb([200, 120, 40]))
        .save(&cover)
        .unwrap();
    talks.act(&mut editor, Act::Cover(Some(cover)));
    talks.act(&mut editor, Act::Files);
    let shown = talks.shown();
    assert_eq!(
        shown.last().unwrap(),
        "· Готово: 4 файла mp3 в папке «Служение 1 января 2026»"
    );
    let folder = folder(talks.chat.entries());
    assert_eq!(folder, talks.dir.join("Служение 1 января 2026"));
    assert_eq!(
        names(&folder),
        [
            "01. Ведущий.mp3",
            "02. Общее пение - Тихо падает на землю.mp3",
            "03. Хор - Утро наступает.mp3",
            "04. Слово - О доброте.mp3",
        ]
    );
    let project = editor.project();
    for (track, name) in project.tracks.iter().zip(names(&folder)) {
        let file = Mp3::read(&folder.join(&name));
        assert_eq!(file.frames, file.promised, "{name}");
        // длина файла — длина номера до сэмпла
        let from = track.items.iter().map(|item| item.pos).min().unwrap();
        let to = track.items.iter().map(|item| item.end()).max().unwrap();
        let samples = to.to_frames_ceil(48_000) - from.to_frames_ceil(48_000);
        assert_eq!(i64::from(file.samples()), samples, "{name}");
    }
    let tag = Tag::read_from_path(folder.join("04. Слово - О доброте.mp3")).unwrap();
    assert_eq!(tag.version(), id3::Version::Id3v23);
    let said = (tag.title(), tag.artist(), tag.album(), tag.year(), tag.track());
    assert_eq!(
        said,
        (
            Some("О доброте"),
            Some("Проповедник"),
            Some("Служение 1 января 2026"),
            Some(2026),
            Some(4)
        )
    );
    let picture = tag.pictures().next().expect("обложка");
    assert_eq!(picture.mime_type, "image/jpeg");
    let picture = image::load_from_memory(&picture.data).unwrap();
    assert_eq!((picture.width(), picture.height()), (1000, 750));
    // у номера без названия и исполнителя вместо них вид
    let tag = Tag::read_from_path(folder.join("01. Ведущий.mp3")).unwrap();
    assert_eq!((tag.title(), tag.artist()), (Some("Ведущий"), Some("Ведущий")));
    assert_eq!(talks.site.noted("chat.files").len(), 1);

    // второй раз делать нечего
    talks.act(&mut editor, Act::Files);
    assert!(talks
        .shown()
        .last()
        .unwrap()
        .starts_with("! Все файлы уже готовы"));
}

#[test]
fn a_file_begins_where_the_delayed_number_sounds() {
    let (mut editor, _card) = editor();
    let mut talks = cut("chat-mp3-delay", &mut editor);
    talks.act(&mut editor, Act::Files);
    let folder = folder(talks.chat.entries());
    let last = "04. Слово - О доброте.mp3";
    let before = Mp3::read(&folder.join(last)).samples();
    let track = editor.project().tracks[3].id;
    for ms in [-250, 250] {
        editor.apply(Action::SetTrackDelay {
            track,
            delay: Time::from_millis(ms),
        });
        talks.act(&mut editor, Act::Files);
        let made = talks.shown().pop().unwrap();
        assert!(made.starts_with("· Готово: 1 файл mp3"), "{made}");
        // весь номер сдвинулся вместе со своими краями: длина файла прежняя
        assert_eq!(Mp3::read(&folder.join(last)).samples(), before, "{ms} мс");
    }
}

#[test]
fn only_what_changed_is_made_again() {
    let (mut editor, _card) = editor();
    let mut talks = cut("chat-mp3-again", &mut editor);
    talks.act(&mut editor, Act::Files);
    let folder = folder(talks.chat.entries());
    let first = std::fs::metadata(folder.join("01. Ведущий.mp3"))
        .unwrap()
        .modified()
        .unwrap();
    std::fs::write(folder.join("мои заметки.txt"), "не трогать").unwrap();

    // переименован хор, у проповеди подвинут конец, ведущий прежний
    talks.site.will([
        Step::Ask(
            "",
            vec![(
                "edit_plan",
                json!({ "changes": [{ "do": "set", "number": 3, "title": "Рассвет" }] }),
            )],
        ),
        Step::Ask("", vec![("make_files", json!({ "numbers": [3] }))]),
        Step::Say("Готово."),
    ]);
    let item = editor.project().tracks[3].items[0].clone();
    let to = item.end() - Time::from_secs_f64(5.0);
    assert!(editor.apply(Action::TrimEnd { item: item.id, to }).is_some());
    talks.say(&mut editor, "Хор называется «Рассвет», переделай его");
    assert_eq!(
        names(&folder),
        [
            "01. Ведущий.mp3",
            "02. Общее пение - Тихо падает на землю.mp3",
            "03. Хор - Рассвет.mp3",
            "04. Слово - О доброте.mp3",
            "мои заметки.txt",
        ]
    );
    let result = &talks.results()[0];
    assert_eq!(
        result,
        "Готово: 2 файла mp3 в папке «Служение 1 января 2026». Ещё 2 номера не изменились, их файлы прежние."
    );
    let again = std::fs::metadata(folder.join("01. Ведущий.mp3"))
        .unwrap()
        .modified()
        .unwrap();
    assert_eq!(first, again);
}

#[test]
fn a_number_taken_out_takes_its_file_with_it() {
    let (mut editor, _card) = editor();
    let mut talks = cut("chat-mp3-out", &mut editor);
    talks.act(&mut editor, Act::Files);
    talks.site.will([
        Step::Ask(
            "",
            vec![(
                "edit_plan",
                json!({ "changes": [{ "do": "remove", "number": 1 }] }),
            )],
        ),
        Step::Ask("", vec![("make_files", json!({}))]),
        Step::Say("Готово."),
    ]);
    talks.say(&mut editor, "Ведущего убери и переделай файлы");
    assert_eq!(
        names(&folder(talks.chat.entries())),
        [
            "01. Общее пение - Тихо падает на землю.mp3",
            "02. Хор - Утро наступает.mp3",
            "03. Слово - О доброте.mp3",
        ]
    );
}

#[test]
fn a_folder_that_is_not_ours_stays_as_it_is() {
    let (mut editor, _card) = editor();
    let mut talks = cut("chat-mp3-theirs", &mut editor);
    let theirs = talks.dir.join("Служение 1 января 2026");
    std::fs::create_dir_all(&theirs).unwrap();
    std::fs::write(theirs.join("01. Ведущий.mp3"), "мой файл").unwrap();
    talks.act(&mut editor, Act::Files);
    assert_eq!(
        std::fs::read_to_string(theirs.join("01. Ведущий.mp3")).unwrap(),
        "мой файл"
    );
    let ours = folder(talks.chat.entries());
    assert_eq!(ours, talks.dir.join("Служение 1 января 2026 (2)"));
    assert_eq!(names(&ours).len(), 4);
}

#[test]
fn files_need_a_cut_and_a_cover_that_opens() {
    let (mut editor, _card) = editor();
    let mut talks = planned("chat-mp3-early", &mut editor);
    talks.act(&mut editor, Act::Files);
    assert!(talks
        .shown()
        .last()
        .unwrap()
        .starts_with("! Запись ещё не нарезана"));

    talks.act(&mut editor, Act::Cut);
    let cover = talks.dir.join("обложка.jpg");
    std::fs::write(&cover, "это не картинка").unwrap();
    talks.act(&mut editor, Act::Cover(Some(cover)));
    talks.act(&mut editor, Act::Files);
    let trouble = talks.shown().last().unwrap().clone();
    assert!(
        trouble.contains("обложка «обложка.jpg» не открылась"),
        "{trouble}"
    );
    talks.act(&mut editor, Act::Cover(None));
    talks.act(&mut editor, Act::Files);
    assert!(talks.shown().last().unwrap().starts_with("· Готово: 4 файла"));
}

#[test]
fn a_loud_number_is_named() {
    let (mut editor, _card) = editor();
    let mut talks = cut("chat-mp3-loud", &mut editor);
    let track = editor.project().tracks[1].id;
    assert!(editor
        .apply(Action::SetTrackGain { track, gain_db: 12.0 })
        .is_some());
    talks.act(&mut editor, Act::Files);
    let step = talks.shown().last().unwrap().clone();
    assert!(step.contains("Номер 2 громче полной шкалы на "), "{step}");
    assert!(step.ends_with("убавьте его дорожку"), "{step}");

    // подняли мастер: громкими стали все, и называется он, а не каждый номер отдельно
    assert!(editor.apply(Action::SetMasterGain { gain_db: 24.0 }).is_some());
    talks.act(&mut editor, Act::Files);
    let step = talks.shown().last().unwrap().clone();
    assert!(step.contains("сильнее всех номер 2: на "), "{step}");
    assert!(
        step.contains("мастер поднят на 24,0 дБ, а он входит в файлы"),
        "{step}"
    );
    assert_eq!(step.matches("полной шкалы").count(), 1, "{step}");
}
