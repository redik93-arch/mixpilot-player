//! Точные края: где номер начинается и где кончается.

mod common;

use common::{service, Service};
use mixpilot_assistant::edges::{find, Edges, Rough};
use mixpilot_assistant::map::Map;

fn edges(map: &Map, from: f64, to: f64, first: &str, last: &str) -> Edges {
    let said = |words: &str| (!words.is_empty()).then(|| words.to_string());
    find(
        map,
        &Rough {
            from,
            to,
            first: said(first),
            last: said(last),
        },
    )
}

/// Край стоит рядом с нужным местом.
fn near(got: f64, wanted: f64, within: f64) {
    assert!((got - wanted).abs() <= within, "{got:.2} вместо {wanted:.2}");
}

#[test]
fn a_song_starts_just_before_its_first_sound_and_ends_when_it_fades() {
    let map = service().map();
    // ИИ назвал место примерно: на две секунды мимо
    let found = edges(&map, 30.0, 66.0, "", "");
    near(found.from, 28.0 - 0.45, 0.2);
    near(found.to, 68.3, 0.4);
    assert!(found.found, "слов не называли, искать нечего");
}

#[test]
fn a_choir_starts_with_its_introduction() {
    let map = service().map();
    let found = edges(&map, 98.0, 144.0, "", "");
    near(found.from, 95.0 - 0.45, 0.2);
    near(found.to, 145.3, 0.4);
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
    near(edges(&map, 37.5, 77.0, "", "").from, 34.0 - 0.45, 0.2);
    // а тихим аккордом певцам дали тон: песня начинается после него, где бы её ни назвал ИИ
    let map = choir(before().chord(0.4).quiet(0.2).chord(0.9));
    for named in [33.0, 35.0, 38.0] {
        near(edges(&map, named, 77.0, "", "").from, 37.5 - 0.45, 0.2);
    }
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
    near(found.from, 149.8, 0.35);
    near(found.to, 210.3, 0.4);
    assert!(found.found);
    // молитва внутри строки с другими словами: край стоит у своих слов, а не у края строки
    let found = edges(&map, 60.0, 100.0, "давайте помолимся", "аминь");
    near(found.from, 70.8, 0.35);
    near(found.to, 91.3, 0.4);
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
    near(found.to, 210.3, 0.4);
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
    near(found.from, 149.8, 0.35);
    assert!(found.found);
    near(found.to, 210.3, 0.4);
}

#[test]
fn words_that_are_nowhere_near_are_reported() {
    let map = service().map();
    let found = edges(&map, 150.0, 210.0, "квантовая электродинамика", "");
    assert!(!found.found);
    near(found.from, 149.6, 0.5);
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
    near(found.to, 29.3, 0.5);
}

#[test]
fn a_recording_too_short_to_judge_keeps_the_named_edges() {
    let map = Service::new().quiet(1.0).map();
    assert_eq!(
        edges(&map, 0.2, 0.9, "", ""),
        Edges {
            from: 0.2,
            to: 0.9,
            found: true
        }
    );
}
