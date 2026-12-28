//! Точные края: где у номера первый и последний звук и сколько тишины вокруг них под фейды.

mod common;

use common::{service, Service};
use mixpilot_assistant::edges::{find, Edges, Rough, FADE_IN, MUSIC_OUT, SPEECH_OUT};
use mixpilot_assistant::hearing::Word;
use mixpilot_assistant::map::Map;

fn rough(from: f64, to: f64, first: &str, last: &str) -> Rough {
    let said = |words: &str| (!words.is_empty()).then(|| words.to_string());
    Rough {
        from,
        to,
        first: said(first),
        last: said(last),
        no_amen: false,
    }
}

fn edges(map: &Map, from: f64, to: f64, first: &str, last: &str) -> Edges {
    find(map, &rough(from, to, first, last))
}

/// Первый и последний звук номера: между ними фейды громкость не трогают.
fn sound(edges: &Edges) -> (f64, f64) {
    (edges.from + edges.fade_in, edges.to - edges.fade_out)
}

/// Край стоит рядом с нужным местом.
fn near(got: f64, wanted: f64, within: f64) {
    assert!((got - wanted).abs() <= within, "{got:.2} вместо {wanted:.2}");
}

/// Проповедь на десять секунд между двумя тихими местами, за ней — `after`.
fn talk(after: impl Fn(Service) -> Service) -> Map {
    let talk = Service::new()
        .quiet(10.0)
        .speech(10.0, 0, "Сегодня поговорим о доброте, друзья.");
    after(talk).quiet(10.0).map()
}

/// Края этой проповеди: она звучит с 10 по 20 секунду.
fn of_talk(map: &Map) -> Edges {
    edges(map, 10.0, 20.0, "Сегодня поговорим", "о доброте друзья")
}

#[test]
fn a_song_starts_with_its_first_sound_and_ends_when_it_fades() {
    let map = service().map();
    // ИИ назвал место примерно: на две секунды мимо
    let found = edges(&map, 30.0, 66.0, "", "");
    let (first, last) = sound(&found);
    near(first, 28.0, 0.2);
    near(last, 68.3, 0.3);
    assert!(found.found, "слов не называли, искать нечего");
}

#[test]
fn a_rustle_after_the_song_is_not_its_end() {
    let song = |after: fn(Service) -> Service| {
        let song = Service::new().quiet(10.0).singing(40.0, "").quiet(0.6);
        let map = after(song).quiet(10.0).map();
        sound(&edges(&map, 11.0, 49.0, "", "")).1
    };
    // песня отзвучала, и полторы секунды убирают ноты
    near(song(|song| song.rustle(1.5)), 50.3, 0.3);
    // а последний аккорд, даже тихий, — ещё она
    near(song(|song| song.chord(1.5)), 52.3, 0.3);
    near(song(|song| song.music(1.5)), 52.4, 0.3);
    // и короткий, если он громкий
    near(song(|song| song.music(0.3)), 51.2, 0.3);
}

#[test]
fn a_microphone_after_the_song_is_not_its_end() {
    // песня отзвучала, ведущий прошуршал бумагами, громко взял микрофон и заговорил
    let map = Service::new()
        .quiet(10.0)
        .singing(40.0, "")
        .quiet(1.8)
        .rustle(1.0)
        .quiet(1.0)
        .speech(1.5, 0, "")
        .quiet(0.4)
        .speech(8.0, 0, "Спасибо, друзья, продолжим наше собрание.")
        .quiet(5.0)
        .map();
    let song = edges(&map, 11.0, 50.0, "", "");
    near(sound(&song).1, 50.3, 0.3);
    // и плавный уход кончается до шороха
    near(song.to, 51.8, 0.15);
}

#[test]
fn a_choir_starts_with_its_introduction() {
    let map = service().map();
    let (first, last) = sound(&edges(&map, 98.0, 144.0, "", ""));
    near(first, 95.0, 0.2);
    near(last, 145.3, 0.3);
}

#[test]
fn fades_lie_in_the_silence_around_the_sound() {
    // до первого звука секунда, после последнего две у речи и три у музыки
    let map = Service::new()
        .quiet(10.0)
        .speech(10.0, 0, "Сегодня поговорим о доброте, друзья.")
        .quiet(10.0)
        .singing(40.0, "")
        .quiet(10.0)
        .map();
    let talk = of_talk(&map);
    near(talk.from, 10.0 - FADE_IN, 0.2);
    near(talk.to, 20.3 + SPEECH_OUT, 0.3);
    near(talk.fade_in, FADE_IN, 0.001);
    near(talk.fade_out, SPEECH_OUT, 0.001);
    let song = edges(&map, 31.0, 69.0, "", "");
    near(song.from, 30.0 - FADE_IN, 0.2);
    near(song.to, 70.3 + MUSIC_OUT, 0.3);
    near(song.fade_in, FADE_IN, 0.001);
    near(song.fade_out, MUSIC_OUT, 0.001);
}

#[test]
fn a_foreign_word_near_the_edge_makes_the_fade_shorter() {
    // ведущий заговорил через секунду после песни, а песня началась через полсекунды после него
    let map = Service::new()
        .quiet(5.0)
        .speech(10.0, 0, "Послушаем песню вместе.")
        .quiet(0.5)
        .singing(40.0, "")
        .quiet(1.0)
        .speech(10.0, 0, "Спасибо, друзья, продолжим наше собрание.")
        .quiet(5.0)
        .map();
    let song = edges(&map, 17.0, 54.0, "", "");
    let (first, last) = sound(&song);
    near(first, 15.5, 0.15);
    near(last, 55.8, 0.15);
    assert!(song.from >= 15.0 && song.to <= 56.4, "{song:?}");
    assert!(song.fade_in < 0.6 && song.fade_out < 0.8, "{song:?}");
}

#[test]
fn a_foreign_sound_without_words_makes_the_fade_shorter_too() {
    let found = of_talk(&talk(|talk| talk.quiet(1.0).music(20.0)));
    near(sound(&found).1, 20.3, 0.3);
    near(found.to, 21.0, 0.15);
    // а начинается номер там, где чужая музыка уже кончилась
    let map = Service::new()
        .music(20.0)
        .quiet(1.0)
        .speech(10.0, 0, "Сегодня поговорим о доброте, друзья.")
        .quiet(10.0)
        .map();
    let found = edges(&map, 21.0, 31.0, "Сегодня поговорим", "о доброте друзья");
    near(sound(&found).0, 21.0, 0.15);
    near(found.from, 20.3, 0.2);
}

#[test]
fn a_knock_after_the_number_is_left_out() {
    // договорили, а через 0,8 с микрофон поставили на место: номер кончается до стука
    let found = of_talk(&talk(|talk| talk.quiet(0.8).music(0.1)));
    near(sound(&found).1, 20.3, 0.15);
    near(found.to, 20.8, 0.1);
    // то же после песни
    let map = Service::new()
        .quiet(10.0)
        .singing(40.0, "")
        .quiet(1.5)
        .music(0.1)
        .quiet(10.0)
        .map();
    let song = edges(&map, 11.0, 49.0, "", "");
    near(sound(&song).1, 50.3, 0.3);
    near(song.to, 51.5, 0.1);
    // а сразу за словом не стук, а его отзвук: по нему номер не обрывается
    let found = of_talk(&talk(|talk| talk.quiet(0.4).music(0.1)));
    near(found.to, sound(&found).1 + SPEECH_OUT, 0.001);
}

#[test]
fn the_hum_of_the_hall_and_a_knock_before_the_number_are_not_foreign() {
    let full = |found: Edges| {
        near(found.fade_in, FADE_IN, 0.001);
        near(found.fade_out, SPEECH_OUT, 0.001);
    };
    // зал шумит всего на 14 дБ тише речи
    let map = Service::new()
        .hum(10.0)
        .speech(10.0, 0, "Сегодня поговорим о доброте, друзья.")
        .hum(10.0)
        .map();
    full(of_talk(&map));
    // перед самым номером стукнули: в начале плавного входа этого почти не слышно
    let map = Service::new()
        .quiet(9.2)
        .music(0.1)
        .quiet(0.7)
        .speech(10.0, 0, "Сегодня поговорим о доброте, друзья.")
        .quiet(10.0)
        .map();
    full(of_talk(&map));
}

#[test]
fn a_chord_before_the_choir_belongs_to_it_only_when_it_is_loud() {
    let before = || {
        let announced = "Теперь для нас споёт хор нашей церкви, послушаем внимательно.";
        Service::new().quiet(6.0).speech(20.0, 0, announced).quiet(8.0)
    };
    let choir = |service: Service| service.quiet(2.0).singing(40.0, "").quiet(8.0).map();
    // вступление одним аккордом, громким, как сама песня
    let map = choir(before().music(1.5));
    near(sound(&edges(&map, 37.5, 77.0, "", "")).0, 34.0, 0.2);
    // а тихим аккордом певцам дали тон: песня начинается после него, где бы её ни назвал ИИ
    let map = choir(before().chord(0.4).quiet(0.2).chord(0.9));
    for named in [33.0, 35.0, 38.0] {
        let found = edges(&map, named, 77.0, "", "");
        near(sound(&found).0, 37.5, 0.2);
        assert!(found.from > 35.5, "аккорд в плавный вход не попал: {found:?}");
    }
}

#[test]
fn music_that_starts_right_after_the_words_keeps_its_first_chord() {
    // ведущий договорил, через 0,4 с первый аккорд, он тише и успевает почти затихнуть
    let mut song = Service::new()
        .quiet(5.0)
        .speech(10.0, 0, "Послушаем песню вместе.")
        .quiet(1.1)
        .singing(40.0, "")
        .quiet(10.0)
        .hearing();
    let joint = [
        -50.0, -54.0, -57.0, -55.0, -33.0, -30.0, -36.0, -36.0, -41.0, -45.0, -41.0,
    ];
    song.levels[150..161].copy_from_slice(&joint);
    let found = edges(&common::map_of(&song), 16.0, 55.0, "", "");
    near(sound(&found).0, 15.4, 0.15);
    assert!(
        found.from > 15.0,
        "слово ведущего в плавный вход не попало: {found:?}"
    );
}

#[test]
fn speech_starts_and_ends_at_the_named_words() {
    let map = service().map();
    let found = edges(
        &map,
        150.0,
        210.0,
        "Сегодня поговорим о доброте",
        "всё, что я хотел сказать",
    );
    let (first, last) = sound(&found);
    near(first, 149.9, 0.2);
    near(last, 210.3, 0.4);
    assert!(found.found);
    // молитва внутри строки с другими словами: край стоит у своих слов, а не у края строки
    let found = edges(&map, 60.0, 100.0, "давайте помолимся", "аминь");
    let (first, last) = sound(&found);
    near(first, 70.9, 0.2);
    near(last, 91.3, 0.4);
}

#[test]
fn a_last_word_heard_late_ends_where_it_was_said() {
    let mut service = service().hearing();
    let last = service
        .words
        .iter()
        .rposition(|word| word.text.starts_with("сказать"));
    // после проповеди слух поставил конец последнего слова на полторы секунды позже
    let word = &mut service.words[last.unwrap()];
    word.to += 1.5;
    let found = edges(
        &common::map_of(&service),
        150.0,
        210.0,
        "",
        "всё, что я хотел сказать",
    );
    near(sound(&found).1, 210.3, 0.4);
}

#[test]
fn words_heard_with_mistakes_are_still_found() {
    let map = service().map();
    let found = edges(
        &map,
        145.0,
        212.0,
        "сегодня поговорили о доброте",
        "вот и все что хотел сказать",
    );
    assert!(found.found);
    let (first, last) = sound(&found);
    near(first, 149.9, 0.2);
    near(last, 210.3, 0.4);
}

#[test]
fn a_dash_in_the_transcript_is_not_a_word() {
    // «верное решение — любить»: тире стоит в расшифровке отдельно, а ИИ его не называет
    let mut talk = Service::new()
        .quiet(10.0)
        .speech(10.0, 0, "Верное решение это любить.")
        .quiet(10.0)
        .hearing();
    talk.words[2].text = "—".into();
    let found = edges(&common::map_of(&talk), 10.0, 20.0, "", "верное решение любить");
    assert!(found.found);
    near(sound(&found).1, 20.3, 0.3);
}

#[test]
fn a_word_heard_in_a_knock_is_not_a_word() {
    // за полсекунды до речи и через секунду после неё стукнули, и слух ответил «Угу.»
    let heard = |lasts: f64| {
        let mut talk = Service::new()
            .quiet(10.0)
            .speech(10.0, 0, "Сегодня поговорим о доброте, друзья.")
            .quiet(10.0)
            .hearing();
        let said = |from: f64| Word {
            from,
            to: from + lasts,
            text: "Угу.".into(),
        };
        talk.words.insert(0, said(9.3));
        talk.words.push(said(21.2));
        of_talk(&common::map_of(&talk))
    };
    let found = heard(0.0);
    near(found.fade_in, FADE_IN, 0.001);
    near(found.fade_out, SPEECH_OUT, 0.001);
    // у сказанного на самом деле длина есть, и такое слово чужое
    let found = heard(0.2);
    assert!(found.fade_in < 0.5 && found.fade_out < 1.0, "{found:?}");
}

#[test]
fn words_that_are_nowhere_near_are_reported() {
    let map = service().map();
    let found = edges(&map, 150.0, 210.0, "квантовая электродинамика", "");
    assert!(!found.found);
    near(sound(&found).0, 150.0, 0.2);
}

#[test]
fn words_over_music_end_together_with_the_music() {
    // ведущий прощается, а музыка под словами играет ещё четыре секунды
    let mut service = Service::new().quiet(5.0).music(24.0).quiet(10.0).hearing();
    let words = "До свидания, дорогие друзья, до новых встреч".split(' ');
    service.words = words
        .enumerate()
        .map(|(n, word)| mixpilot_assistant::hearing::Word {
            from: 20.0 + n as f64 * 0.7,
            to: 20.4 + n as f64 * 0.7,
            text: word.into(),
        })
        .collect();
    let map = common::map_of(&service);
    let found = edges(&map, 5.0, 25.0, "", "до новых встреч");
    near(sound(&found).1, 29.3, 0.3);
    near(found.fade_out, MUSIC_OUT, 0.001);
}

#[test]
fn amen_right_after_a_number_belongs_to_it() {
    // «аминь» сказал весь зал, и не один раз
    let answered = |after: f64| {
        talk(|talk| {
            let talk = talk.quiet(after).speech(0.7, 1, "Аминь.");
            talk.quiet(1.0).speech(0.7, 2, "Аминь!")
        })
    };
    let found = of_talk(&answered(1.5));
    assert!(found.amen);
    near(sound(&found).1, 23.9 + 0.3, 0.3);
    near(found.fade_out, SPEECH_OUT, 0.001);
    // человек попросил кончить номер до него
    let without = Rough {
        no_amen: true,
        ..rough(10.0, 20.0, "Сегодня поговорим", "о доброте друзья")
    };
    let found = find(&answered(1.5), &without);
    assert!(!found.amen);
    near(sound(&found).1, 20.3, 0.3);
    assert!(found.to < 21.5, "«аминь» в плавный уход не попало: {found:?}");
    // а сказанное много позже — уже другое
    let found = of_talk(&answered(6.0));
    assert!(!found.amen);
    near(found.to, 20.3 + SPEECH_OUT, 0.3);
}

#[test]
fn amen_after_a_song_belongs_to_it_too() {
    let song = Service::new()
        .quiet(10.0)
        .singing(40.0, &["Тихо падает белый снег"; 5].join(" "));
    let map = song
        .quiet(2.0)
        .speech(0.7, 1, "Аминь.")
        .quiet(1.0)
        .speech(5.0, 1, "Помолимся вместе, друзья.")
        .quiet(5.0)
        .map();
    let found = edges(&map, 10.0, 50.0, "", "");
    assert!(found.amen);
    near(sound(&found).1, 52.7 + 0.2, 0.3);
    assert!(found.to < 53.7, "до чужих слов: {found:?}");
    // а «аминь» после чужих слов к песне не относится
    let map = Service::new()
        .quiet(10.0)
        .singing(40.0, &["Тихо падает белый снег"; 5].join(" "))
        .quiet(2.0)
        .speech(3.0, 1, "Помолимся вместе. Аминь.")
        .quiet(5.0)
        .map();
    let found = edges(&map, 10.0, 50.0, "", "");
    assert!(!found.amen);
    assert!(found.to < 52.0, "{found:?}");
}

#[test]
fn a_recording_too_short_to_judge_keeps_the_named_edges() {
    let map = Service::new().quiet(1.0).map();
    assert_eq!(
        edges(&map, 0.2, 0.9, "", ""),
        Edges {
            from: 0.2,
            to: 0.9,
            fade_in: 0.05,
            fade_out: 0.05,
            spoken_to: None,
            found: true,
            amen: false,
        }
    );
}
