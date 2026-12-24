//! Карта записи: что звучит и какие строки читает ИИ.

mod common;

use common::{map_of, service, tenth, Service, ROOM};
use mixpilot_assistant::hearing::Hearing;
use mixpilot_assistant::map::{clock, Map, Part, Sound};

fn kinds(map: &Map) -> Vec<(Sound, f64, f64)> {
    map.runs()
        .iter()
        .map(|run| (run.sound, run.from, run.to))
        .collect()
}

#[test]
fn the_map_shows_what_sounds_and_when() {
    let map = Service::new()
        .quiet(20.0)
        .speech(30.0, 0, "раз два три четыре пять шесть семь восемь девять десять")
        .quiet(10.0)
        .music(20.0)
        .singing(30.0, "первая строка песни вторая строка песни")
        .quiet(10.0)
        .map();
    let kinds = kinds(&map);
    let sounds: Vec<Sound> = kinds.iter().map(|run| run.0).collect();
    use Sound::{Music, Silence, Singing, Speech};
    assert_eq!(
        sounds,
        [Silence, Speech, Silence, Music, Singing, Silence],
        "{kinds:?}"
    );
    // слух смотрит на окна по пять секунд, поэтому между музыкой и пением граница плавает
    for ((_, from, _), wanted) in kinds.iter().zip([0.0, 20.0, 50.0, 60.0, 80.0, 110.0]) {
        assert!((from - wanted).abs() <= 2.5, "{from} вместо {wanted}: {kinds:?}");
    }
    assert_eq!(tenth(map.seconds()), 120.0);
}

#[test]
fn a_line_ends_at_a_pause_and_carries_its_words() {
    let (hello, song) = (
        "Добрый день, друзья. Начнём наше собрание с песни.",
        "Откройте, пожалуйста, песню номер двенадцать и встаньте все вместе.",
    );
    let map = Service::new()
        .quiet(4.0)
        .speech(9.0, 0, hello)
        .quiet(3.0)
        .speech(10.0, 1, song)
        .quiet(4.0)
        .map();
    let spoken: Vec<_> = map.lines().iter().filter(|line| !line.words.is_empty()).collect();
    assert_eq!(spoken.len(), 2, "{}", map.read(0..99));
    assert_eq!(map.text(spoken[0]), hello);
    assert_eq!((spoken[0].voice, spoken[1].voice), (Some(1), Some(2)));
    let text = map.read(0..99);
    let line = text
        .lines()
        .find(|line| line.contains("Откройте"))
        .expect("строка есть");
    let (head, words) = line.split_once(": ").expect("после двоеточия слова");
    assert_eq!(words, song);
    assert!(head.ends_with("00:16 речь -28 г2"), "{head}");
    assert_eq!(text.lines().count(), map.lines().len());
    assert!(map.read(500..600).is_empty());
}

#[test]
fn a_long_speech_is_split_into_lines_by_sentences() {
    let text = ["Это одно предложение из восьми слов подряд сейчас."; 20].join(" ");
    let map = Service::new().quiet(3.0).speech(120.0, 0, &text).quiet(3.0).map();
    let lines: Vec<_> = map.lines().iter().filter(|line| !line.words.is_empty()).collect();
    assert!((5..=10).contains(&lines.len()), "{}", map.read(0..99));
    for line in &lines {
        assert!(line.to - line.from <= 30.0, "{line:?}");
        assert!(map.text(line).ends_with('.'), "{}", map.text(line));
    }
    // слова не пропали и не повторились
    let all: Vec<String> = lines.iter().map(|line| map.text(line)).collect();
    assert_eq!(all.join(" "), text);
}

#[test]
fn a_lone_word_heard_in_music_is_not_a_word() {
    let mut hearing = Service::new().quiet(3.0).music(40.0).quiet(3.0).hearing();
    hearing.words.push(mixpilot_assistant::hearing::Word {
        from: 20.0,
        to: 20.4,
        text: "Угу.".into(),
    });
    let map = map_of(&hearing);
    assert!(map.words().is_empty(), "{:?}", map.words());
    // а сказанное в тишине остаётся
    let mut hearing = Service::new().quiet(3.0).speech(20.0, 0, "").quiet(3.0).hearing();
    hearing.words.push(mixpilot_assistant::hearing::Word {
        from: 10.0,
        to: 10.4,
        text: "Аминь.".into(),
    });
    assert_eq!(map_of(&hearing).words().len(), 1);
}

#[test]
fn several_files_of_a_recorder_make_one_map() {
    let first = Service::new()
        .quiet(5.0)
        .speech(25.0, 0, "первый файл кончился")
        .hearing();
    let second = Service::new()
        .speech(20.0, 0, "а второй начался")
        .quiet(10.0)
        .hearing();
    let whole = Map::new(&[
        Part {
            hearing: &second,
            at: 30.0,
            offset: 0.0,
            len: second.seconds,
        },
        Part {
            hearing: &first,
            at: 0.0,
            offset: 0.0,
            len: first.seconds,
        },
    ]);
    let words: Vec<&str> = whole.words().iter().map(|word| word.text.as_str()).collect();
    assert_eq!(words, ["первый", "файл", "кончился", "а", "второй", "начался"]);
    assert_eq!(whole.words()[3].from, 30.0);
    assert_eq!(whole.seconds(), 60.0);
    // кусок из середины записи: его время — время ленты
    let piece = Map::new(&[Part {
        hearing: &first,
        at: 100.0,
        offset: 20.0,
        len: 10.0,
    }]);
    let words: Vec<_> = piece
        .words()
        .iter()
        .map(|word| (word.text.as_str(), tenth(word.from)))
        .collect();
    assert_eq!(words, [("кончился", 109.2)]);
    assert_eq!(kinds(&piece)[0].0, Sound::Silence, "до куска на ленте ничего нет");
}

#[test]
fn one_voice_keeps_its_number_through_the_service() {
    let map = service().map();
    let voices: Vec<Option<usize>> = map
        .lines()
        .iter()
        .filter(|line| line.sound == Sound::Speech)
        .map(|line| line.voice)
        .collect();
    // ведущий, молитва, проповедь из нескольких строк, снова ведущий
    assert_eq!(
        (voices.first(), voices.last()),
        (Some(&Some(1)), Some(&Some(1))),
        "{}",
        map.read(0..99)
    );
    assert!(
        voices.contains(&Some(2)) && voices.contains(&Some(3)),
        "{voices:?}"
    );
    assert!(map
        .lines()
        .iter()
        .all(|line| line.sound != Sound::Singing || line.voice.is_none()));
}

#[test]
fn an_empty_recording_is_an_empty_map() {
    let map = Map::new(&[]);
    assert_eq!((map.seconds(), map.lines().len(), map.words().len()), (0.0, 0, 0));
    let silent = map_of(&Hearing {
        seconds: 10.0,
        levels: vec![ROOM; 100],
        ..Hearing::default()
    });
    assert_eq!(kinds(&silent), [(Sound::Silence, 0.0, 10.0)]);
}

#[test]
fn the_clock_reads_like_a_clock() {
    let read: Vec<String> = [0.0, 65.4, 3599.6, 7384.0].map(clock).into();
    assert_eq!(read, ["00:00", "01:05", "1:00:00", "2:03:04"]);
}
