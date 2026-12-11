//! Панель канала дома: щелчок по имени канала на пульте урока открывает EQ с кривой, гейт,
//! компрессор и посылы на эффекты; ручки уходят программе положениями 0…1 (`mixer-set`), подписи
//! в единицах приходят от программы (`mixer-detail`). Рядом с MUTE — SOLO.

mod common;

use common::{channel_detail as detail, in_lesson, mixer, session, status_with, window_sized, Test};
use egui::{Pos2, Vec2};
use egui_kittest::kittest::{NodeT, Queryable};
use mixpilot_student::link::Event;
use serde_json::{json, Value};

/// Урок идёт дома, программа прислала пульт. `panel` — программа умеет панель канала.
fn lesson_with(test: &mut Test, panel: bool) {
    let status = status_with(json!({
        "lesson": "probe-1", "session": "running", "mixerSetDb": true, "mixerDetail": panel,
    }));
    test.message(json!({
        "type": "state", "status": status, "session": session("running", 1, 52.0), "mirror": mixer(),
    }));
}

fn at_home(panel: bool) -> Test {
    let mut test = in_lesson(1, 52.0);
    lesson_with(&mut test, panel);
    test
}

/// Что окно говорит экранному диктору о ручке: её значение словами.
fn value(test: &Test, label: &str) -> String {
    test.window
        .get_by_label(label)
        .accesskit_node()
        .value()
        .unwrap_or_default()
}

/// Положение ручки, которое она показывает.
fn position(test: &Test, label: &str) -> f64 {
    test.window
        .get_by_label(label)
        .accesskit_node()
        .numeric_value()
        .unwrap()
}

fn selected(test: &Test, label: &str) -> bool {
    matches!(
        test.window.get_by_label(label).accesskit_node().toggled(),
        Some(egui::accesskit::Toggled::True)
    )
}

/// Команды `mixer-set` и `mixer-detail`, которые ушли программе (и забыть остальные).
fn commands(test: &Test) -> Vec<Value> {
    test.sent()
        .into_iter()
        .filter(|c| c["type"] == "mixer-set" || c["type"] == "mixer-detail")
        .collect()
}

/// Точка на дорожке ручки: `share` 0…1 от левого края до правого.
fn on_track(test: &Test, label: &str, share: f32) -> Pos2 {
    let rect = test.window.get_by_label(label).rect();
    Pos2::new(rect.left() + 6.0 + share * (rect.width() - 12.0), rect.center().y)
}

/// Открыть панель канала «Голос» и получить её от программы.
fn open_voice(test: &mut Test) {
    test.click("Голос: панель канала");
    assert_eq!(commands(test), [json!({ "type": "mixer-detail", "channel": 1 })]);
    assert!(test.shows("Жду панель канала от программы…"));
    test.message(detail(1));
    assert!(!test.shows("Жду панель канала от программы…"));
}

#[test]
fn an_older_program_keeps_eq_on_the_page() {
    let test = at_home(false);
    assert!(
        test.window.query_by_label("Голос: панель канала").is_none(),
        "имя канала не кнопка"
    );
    assert!(test.shows_part("EQ, компрессор и эффекты — на странице /mixer"));
    // SOLO дома есть и со старой программой: mixer-set она принимает
    assert!(test.shows("Голос: SOLO"));
}

#[test]
fn the_channel_name_opens_its_panel() {
    let mut test = at_home(true);
    // имя канала — кнопка со стрелкой, подсказка под пультом не нужна
    assert!(!test.shows_part("щелчок по имени канала"));
    assert!(!test.shows_part("на странице /mixer"));
    open_voice(&mut test);
    assert!(test.shows("Канал 1 · Голос"));
    assert!(
        selected(&test, "Голос: панель канала"),
        "имя открытого канала подсвечено"
    );
    assert!(test.shows("Кривая EQ"));
    assert_eq!(value(&test, "EQ: HPF"), "80 Гц");
    assert_eq!(value(&test, "EQ: LPF"), "выкл");
    assert_eq!(value(&test, "Полоса 1: частота"), "120 Гц");
    assert_eq!(value(&test, "Полоса 2: частота"), "1.00 кГц");
    assert_eq!(value(&test, "Полоса 3: усиление"), "−6.0 дБ");
    assert_eq!(value(&test, "Полоса 4: Q"), "0.62");
    assert!(selected(&test, "EQ"), "сначала — вкладка EQ");
    assert!(selected(&test, "EQ: вкл/выкл"));
    assert!(selected(&test, "срез HPF: 12 дБ/окт") && !selected(&test, "срез HPF: 24 дБ/окт"));
    // ручки стоят там, где их положения на пульте
    assert!((position(&test, "Полоса 3: усиление") - 0.35).abs() < 1e-9);
    assert!((position(&test, "EQ: HPF") - 0.2).abs() < 1e-9);
    // остальное — на вкладках, как на Ui24R
    assert!(test.window.query_by_label("Гейт: порог").is_none());
    test.click("Гейт");
    assert_eq!(value(&test, "Гейт: порог"), "−42.0 дБ");
    assert_eq!(value(&test, "Гейт: атака"), "2.6 мс");
    assert!(!selected(&test, "Гейт: вкл/выкл"));
    assert!(test.window.query_by_label("Кривая EQ").is_none());
    test.click("Компрессор");
    assert_eq!(value(&test, "Компрессор: ratio"), "4.0:1");
    assert_eq!(value(&test, "Компрессор: выход"), "+2.0 дБ");
    assert!(selected(&test, "Компрессор: вкл/выкл"));
    assert!(selected(&test, "колено: жёсткое"));
    test.click("Посылы");
    assert_eq!(value(&test, "FX1: уровень"), "−∞");
    assert_eq!(value(&test, "Канал: панорама"), "центр");
    assert!(selected(&test, "FX1: вкл/выкл") && selected(&test, "FX1: после фейдера"));
    assert!(!selected(&test, "Канал: фаза"));
    // вкладка запоминается: панель другого канала открывается на ней же
    test.click("Музыка: панель канала");
    test.message(detail(2));
    assert!(selected(&test, "Посылы"));
}

#[test]
fn knobs_go_to_the_program_as_positions() {
    let mut test = at_home(true);
    open_voice(&mut test);
    // щелчок по дорожке ставит ручку в точку: HPF ходит до 0.5 (предел от программы)
    let pos = on_track(&test, "EQ: HPF", 0.5);
    test.press(pos);
    let sent = commands(&test);
    let last = sent.last().unwrap();
    assert_eq!(last["key"], "i.0.eq.hpf.freq");
    assert!((last["value"].as_f64().unwrap() - 0.25).abs() < 0.01, "{last}");
    // протяжка ведёт ручку, последнее положение уходит обязательно
    let from = on_track(&test, "Полоса 2: усиление", 0.5);
    let to = on_track(&test, "Полоса 2: усиление", 0.9);
    test.drag(from, to);
    let sent = commands(&test);
    assert!(sent.iter().all(|c| c["key"] == "i.0.eq.b2.gain"), "{sent:?}");
    let last = sent.last().unwrap()["value"].as_f64().unwrap();
    assert!((last - 0.9).abs() < 0.01, "{last}");
    // пока программа не прислала новое, ручка стоит, где её отпустили
    assert!((position(&test, "Полоса 2: усиление") - 0.9).abs() < 0.01);
    // двойной щелчок по усилению — в середину (0 дБ)
    let pos = on_track(&test, "Полоса 1: усиление", 0.8);
    test.double_click(pos);
    let sent = commands(&test);
    assert_eq!(sent.last().unwrap()["key"], "i.0.eq.b1.gain");
    assert_eq!(sent.last().unwrap()["value"], 0.5);
}

#[test]
fn switches_choices_and_sends() {
    let mut test = at_home(true);
    open_voice(&mut test);
    let set = |key: &str, value: f64| json!({ "type": "mixer-set", "key": key, "value": value });
    test.click("EQ: вкл/выкл");
    assert_eq!(commands(&test), [set("i.0.eq.bypass", 1.0)]);
    test.click("срез HPF: 24 дБ/окт");
    assert_eq!(commands(&test), [set("i.0.eq.hpf.slope", 1.0)]);
    test.click("срез HPF: 12 дБ/окт");
    assert!(commands(&test).is_empty(), "уже стоит — ничего не шлём");
    test.click("Гейт");
    assert!(commands(&test).is_empty(), "вкладка — не ручка");
    test.click("Гейт: вкл/выкл");
    assert_eq!(
        commands(&test),
        [set("i.0.gate.bypass", 0.0), set("i.0.gate.enabled", 1.0)]
    );
    test.click("Компрессор");
    test.click("колено: мягкое");
    assert_eq!(commands(&test), [set("i.0.dyn.softknee", 1.0)]);
    test.click("Посылы");
    test.click("FX1: вкл/выкл");
    assert_eq!(commands(&test), [set("i.0.fx.0.mute", 1.0)]);
    test.click("FX1: до фейдера");
    assert_eq!(commands(&test), [set("i.0.fx.0.post", 0.0)]);
    test.click("Канал: фаза");
    assert_eq!(commands(&test), [set("i.0.invert", 1.0)]);
}

#[test]
fn the_panel_follows_the_program() {
    let mut test = at_home(true);
    open_voice(&mut test);
    let mut moved = detail(1);
    moved["units"]["eq"]["hpf"] = json!(120);
    moved["units"]["comp"]["ratio"] = Value::Null;
    moved["units"]["gate"]["on"] = json!(true);
    moved["raw"]["i.0.eq.hpf.freq"] = json!(0.3);
    test.message(moved);
    assert_eq!(value(&test, "EQ: HPF"), "120 Гц");
    assert!((position(&test, "EQ: HPF") - 0.3).abs() < 1e-9);
    test.click("Компрессор");
    assert_eq!(value(&test, "Компрессор: ratio"), "∞:1");
    test.click("Гейт");
    assert!(selected(&test, "Гейт: вкл/выкл"));
    test.click("EQ");
    // панель другого канала — не наша
    let mut other = detail(2);
    other["units"]["eq"]["hpf"] = json!(300);
    test.message(other);
    assert_eq!(value(&test, "EQ: HPF"), "120 Гц");
    // программа говорит, что панели нет (уже не дома) — панель закрывается
    test.message(json!({ "type": "mixer-detail", "channel": null }));
    assert!(!test.shows("Канал 1 · Голос"));
}

#[test]
fn closing_switching_and_reconnecting() {
    let mut test = at_home(true);
    open_voice(&mut test);
    test.click("← К шагам урока");
    assert_eq!(
        commands(&test),
        [json!({ "type": "mixer-detail", "channel": null })]
    );
    assert!(!test.shows("Канал 1 · Голос"));
    assert!(test.shows("Баланс"), "шаг урока вернулся на место");
    // имя канала открывает и закрывает
    open_voice(&mut test);
    test.click("Голос: панель канала");
    assert_eq!(
        commands(&test),
        [json!({ "type": "mixer-detail", "channel": null })]
    );
    // открыт один канал, щёлкнули по другому — панель другого
    open_voice(&mut test);
    test.click("Музыка: панель канала");
    assert_eq!(commands(&test), [json!({ "type": "mixer-detail", "channel": 2 })]);
    assert!(test.shows("Канал 2 · Музыка"));
    // связь пропала и вернулась — программа панель не помнит, подписываемся заново
    test.arrive(vec![Event::Link(false)]);
    test.arrive(vec![Event::Link(true)]);
    assert!(commands(&test).contains(&json!({ "type": "mixer-detail", "channel": 2 })));
}

#[test]
fn the_step_stays_in_sight_while_the_panel_is_open() {
    let mut test = at_home(true);
    assert!(test.shows("Баланс"));
    open_voice(&mut test);
    // шаг — одной строкой над панелью, его текст и проверки — после «К шагам урока»
    assert!(test.shows("Шаг 2 из 3 · Баланс"));
    assert!(!test.shows_part("Сведи музыку под голос"));
    // шаг сменился — строка за ним
    let status = status_with(
        json!({ "lesson": "probe-1", "session": "running", "mixerSetDb": true, "mixerDetail": true }),
    );
    test.message(json!({
        "type": "state", "status": status, "session": session("running", 2, 120.0), "mirror": mixer(),
    }));
    assert!(test.shows("Шаг 3 из 3 · Пространство"));
    assert!(test.shows("Канал 1 · Голос"), "панель осталась открытой");
}

#[test]
fn the_panel_closes_with_the_lesson() {
    let mut test = at_home(true);
    open_voice(&mut test);
    let status = status_with(
        json!({ "lesson": "probe-1", "session": "finished", "mixerSetDb": true, "mixerDetail": true }),
    );
    test.message(json!({
        "type": "state", "status": status, "session": session("finished", 2, 150.0), "mirror": mixer(),
    }));
    assert!(commands(&test).contains(&json!({ "type": "mixer-detail", "channel": null })));
    assert!(!test.shows("Канал 1 · Голос"));
}

#[test]
fn solo_next_to_mute_at_home() {
    let mut test = at_home(true);
    test.click("Голос: SOLO");
    assert_eq!(
        commands(&test),
        [json!({ "type": "mixer-set", "key": "i.0.solo", "value": 1 })]
    );
    test.click("Голос: MUTE");
    assert_eq!(
        test.sent()
            .into_iter()
            .filter(|c| c["type"] == "mixer-set")
            .collect::<Vec<_>>(),
        [json!({ "type": "mixer-set", "key": "i.0.mute", "value": 1 })]
    );
}

#[test]
fn the_panel_fits_a_laptop_and_a_narrow_window() {
    for size in [
        Vec2::new(1280.0, 800.0),
        Vec2::new(1280.0, 720.0),
        Vec2::new(900.0, 800.0),
    ] {
        let mut test = window_sized(None, size, 1.0);
        let status = status_with(
            json!({ "lesson": "probe-1", "session": "running", "mixerSetDb": true, "mixerDetail": true }),
        );
        test.hello(status, common::lesson(), session("running", 1, 52.0));
        lesson_with(&mut test, true);
        open_voice(&mut test);
        let screen = egui::Rect::from_min_size(Pos2::ZERO, size);
        // панель — на месте шага, над пультом урока, и пульт не закрывает
        let strip = test.window.get_by_label("Голос: панель канала").rect();
        let curve = test.window.get_by_label("Кривая EQ").rect();
        assert!(
            curve.bottom() < strip.top(),
            "{size:?}: кривая {curve:?}, полоса {strip:?}"
        );
        let wide = size.x >= 1280.0;
        let labels: &[&str] = if wide {
            // широкая панель: вкладка EQ целиком, без прокрутки
            &[
                "← К шагам урока",
                "Кривая EQ",
                "EQ: HPF",
                "EQ: LPF",
                "Полоса 4: Q",
                "Голос: панель канала",
            ]
        } else {
            &["← К шагам урока", "Кривая EQ", "EQ: HPF", "Голос: панель канала"]
        };
        for label in labels {
            let rect = test.window.get_by_label(label).rect();
            assert!(screen.contains_rect(rect), "{size:?}: {label} {rect:?}");
            assert!(
                *label == "Голос: панель канала" || rect.bottom() < strip.top(),
                "{size:?}: {label} над пультом {rect:?}"
            );
        }
        let track = test.window.get_by_label("EQ: HPF").rect();
        assert!(track.width() >= 80.0, "{size:?}: дорожка ручки {track:?}");
        // панорама — на вкладке «Посылы»
        test.click("Посылы");
        test.window.get_by_label("Канал: панорама").scroll_to_me();
        test.window.run_steps(4);
        let rect = test.window.get_by_label("Канал: панорама").rect();
        assert!(screen.contains_rect(rect), "{size:?}: панорама {rect:?}");
    }
}

#[test]
fn in_a_low_window_the_panel_head_is_one_line() {
    // 1280×800 при 150 %: шапка панели — одной строкой, кривая EQ видна целиком
    let size = Vec2::new(853.0, 533.0);
    let mut test = window_sized(None, size, 1.5);
    let status = status_with(
        json!({ "lesson": "probe-1", "session": "running", "mixerSetDb": true, "mixerDetail": true }),
    );
    test.hello(status, common::lesson(), session("running", 1, 52.0));
    lesson_with(&mut test, true);
    open_voice(&mut test);
    let back = test.window.get_by_label("← К шагам урока").rect();
    let tab = test.window.query_all_by_label("EQ").next().unwrap().rect();
    assert!(
        (back.center().y - tab.center().y).abs() < 4.0,
        "назад {back:?} и вкладки {tab:?} — в одной строке"
    );
    // шаг урока — в подсказке у кнопки, не отдельной строкой
    assert!(!test.shows("Шаг 2 из 3 · Баланс"));
    let screen = egui::Rect::from_min_size(Pos2::ZERO, size);
    let strip = test.window.get_by_label("Голос: панель канала").rect();
    let curve = test.window.get_by_label("Кривая EQ").rect();
    assert!(screen.contains_rect(curve), "{curve:?}");
    assert!(curve.bottom() < strip.top(), "кривая {curve:?}, полоса {strip:?}");
    test.click("← К шагам урока");
    assert!(!test.shows("Кривая EQ"), "панель закрылась");
}

/// Символы строк в кавычках (без комментариев и тестов модуля) — то, что окно рисует.
fn drawn(text: &str) -> Vec<(usize, char)> {
    let mut out = Vec::new();
    for (n, line) in text.split("#[cfg(test)]").next().unwrap().lines().enumerate() {
        let code = line.split("//").next().unwrap_or("");
        let (mut inside, mut escaped) = (false, false);
        for c in code.chars() {
            if inside && !escaped && c == '"' {
                inside = false;
                continue;
            }
            if !inside {
                inside = c == '"';
                continue;
            }
            escaped = !escaped && c == '\\';
            if !c.is_ascii() && !c.is_whitespace() {
                out.push((n + 1, c));
            }
        }
    }
    out
}

#[test]
fn every_symbol_of_the_panel_is_in_the_fonts() {
    let test = at_home(true);
    let crate_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let fonts = [
        egui::FontId::proportional(12.0),
        mixpilot_ui::theme::strong(12.0),
        egui::FontId::monospace(12.0),
    ];
    let mut missing = Vec::new();
    for file in ["src/channel.rs", "src/mirror.rs", "src/report.rs", "src/steps.rs"] {
        let text = std::fs::read_to_string(crate_dir.join(file)).unwrap();
        for (line, c) in drawn(&text) {
            for font in &fonts {
                if !test.window.ctx.fonts_mut(|f| f.has_glyph(font, c)) {
                    missing.push(format!(
                        "{file}:{line} «{c}» U+{:04X} ({:?})",
                        c as u32, font.family
                    ));
                }
            }
        }
    }
    assert!(missing.is_empty(), "нет в шрифтах окна:\n{}", missing.join("\n"));
}
