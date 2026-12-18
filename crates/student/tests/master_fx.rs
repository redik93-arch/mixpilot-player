//! Панели мастера и эффектов дома: щелчок по «Мастер» на пульте урока открывает графический EQ на
//! 31 полосу и компрессор мастера, щелчок по имени эффекта — его вид, пресет, ручки и темп. Ручки
//! уходят программе положениями 0…1 (`mixer-set`), пресет, вид, доля такта и темп — своими
//! командами; подписи в единицах приходят от программы (`mixer-detail`).

mod common;

use common::{fx_detail, master_detail, mixer, session, status_with, window_sized, Test};
use egui::{Pos2, Vec2};
use egui_kittest::kittest::{NodeT, Queryable};
use mixpilot_ui::knob;
use serde_json::{json, Value};

/// Урок идёт дома; `fx` и `master` — программа умеет панели эффектов и мастера.
fn at_home(fx: bool, master: bool) -> Test {
    let mut test = window_sized(None, Vec2::new(1280.0, 800.0), 1.0);
    let status = status_with(json!({
        "lesson": "probe-1", "session": "running", "mixerSetDb": true, "mixerDetail": true,
        "mixerFx": fx, "mixerMaster": master,
    }));
    test.hello(status.clone(), common::lesson(), session("running", 1, 52.0));
    let mut mirror = mixer();
    mirror["master"]["eq"] = json!(true);
    mirror["master"]["comp"] = json!(true);
    mirror["master"]["gr"] = json!(0.25);
    mirror["master"]["pre"] = json!(-9);
    test.message(json!({
        "type": "state", "status": status, "session": session("running", 1, 52.0), "mirror": mirror,
    }));
    test
}

/// Команды пульта и панелей, которые ушли программе (и забыть остальные).
fn commands(test: &Test) -> Vec<Value> {
    test.sent()
        .into_iter()
        .filter(|c| c["type"].as_str().is_some_and(|t| t.starts_with("mixer-")))
        .collect()
}

fn last_of(sent: &[Value], key: &str) -> Option<f64> {
    sent.iter()
        .rev()
        .find(|c| c["type"] == "mixer-set" && c["key"] == key)
        .and_then(|c| c["value"].as_f64())
}

fn value(test: &Test, label: &str) -> String {
    test.window
        .get_by_label(label)
        .accesskit_node()
        .value()
        .unwrap_or_default()
}

fn center(test: &Test, label: &str) -> Pos2 {
    test.window.get_by_label(label).rect().center()
}

fn open_master(test: &mut Test, linked: bool) {
    test.click("Мастер: панель мастера");
    assert_eq!(
        commands(test),
        [json!({ "type": "mixer-detail", "master": true })]
    );
    assert!(test.shows("Жду панель мастера от программы…"));
    test.message(master_detail(linked));
    assert!(!test.shows("Жду панель мастера от программы…"));
}

#[test]
fn an_older_program_has_no_master_and_effect_panels() {
    let test = at_home(false, false);
    assert!(test.window.query_by_label("Мастер: панель мастера").is_none());
    assert!(test
        .window
        .query_by_label("FX1 · Plate: панель эффекта")
        .is_none());
    // панели эффектов есть у любой программы дома, а мастера — только со своей программой звука
    let test = at_home(true, false);
    assert!(test
        .window
        .query_by_label("FX1 · Plate: панель эффекта")
        .is_some());
    assert!(test.window.query_by_label("Мастер: панель мастера").is_none());
}

#[test]
fn master_bands_move_on_the_screen() {
    let mut test = at_home(true, true);
    open_master(&mut test, true);
    assert_eq!(value(&test, "EQ мастера: 1 кГц"), "+6.0 дБ");
    assert_eq!(value(&test, "EQ мастера: 63 Гц"), "0.0 дБ");
    assert_eq!(value(&test, "EQ мастера: HPF"), "40 Гц");
    assert_eq!(value(&test, "EQ мастера: LPF"), "выкл");
    // полосу тянут вниз на четверть экрана: весь ход ручки (0…1) — высота поля ±15 дБ
    let column = test.window.get_by_label("EQ мастера: 1 кГц").rect();
    let travel = column.height() - 8.0;
    let from = column.center();
    test.drag(from, from + Vec2::new(0.0, 0.25 * travel));
    let sent = commands(&test);
    assert!(sent.iter().all(|c| c["key"] == "m.eq.peak.l.17"), "{sent:?}");
    let last = last_of(&sent, "m.eq.peak.l.17").unwrap();
    let want = 0.7 - 0.25;
    assert!((last - want).abs() < 0.01, "{last} вместо {want}");
    // пока программа не прислала новое, полоса стоит, где её отпустили
    assert_eq!(
        value(&test, "EQ мастера: 1 кГц"),
        "+6.0 дБ",
        "число — от программы"
    );
    // двойной щелчок — в нуль
    test.double_click(from);
    assert_eq!(last_of(&commands(&test), "m.eq.peak.l.17"), Some(0.5));
    // колесо: полдецибела на щелчок
    test.wheel(from, 2.0);
    let last = last_of(&commands(&test), "m.eq.peak.l.17").unwrap();
    assert!((last - (0.7 + 2.0 * 0.5 / 30.0)).abs() < 1e-6, "{last}");
    // все полосы стороны — в нуль
    test.click("Все полосы в 0");
    let sent = commands(&test);
    assert_eq!(sent.len(), 31, "{sent:?}");
    assert!(sent.iter().all(|c| c["value"] == 0.5));
    assert_eq!(sent[17]["key"], "m.eq.peak.l.17");
    // выключатель и связка сторон
    test.click("EQ мастера: вкл/выкл");
    assert_eq!(
        commands(&test),
        [json!({ "type": "mixer-set", "key": "m.eq.bypass", "value": 1.0 })]
    );
    test.click("EQ мастера: стороны L и R связаны");
    assert_eq!(
        commands(&test),
        [json!({ "type": "mixer-set", "key": "m.eq.linked", "value": 0.0 })]
    );
}

#[test]
fn separate_sides_have_their_own_knobs() {
    let mut test = at_home(true, true);
    open_master(&mut test, false);
    // на экране левая сторона; правая — своей кнопкой
    assert_eq!(value(&test, "EQ мастера: 63 Гц"), "0.0 дБ");
    assert_eq!(value(&test, "EQ мастера L: HPF"), "40 Гц");
    test.click("R");
    assert_eq!(value(&test, "EQ мастера: 63 Гц"), "−6.0 дБ");
    assert_eq!(value(&test, "EQ мастера R: HPF"), "выкл");
    let from = center(&test, "EQ мастера: 63 Гц");
    test.drag(from, from + Vec2::new(0.0, -40.0));
    let sent = commands(&test);
    assert!(sent.iter().all(|c| c["key"] == "m.eq.peak.r.5"), "{sent:?}");
    // и у компрессора — правая сторона, пока её не сменят
    test.click("Компрессор");
    assert_eq!(value(&test, "Компрессор: порог"), "−12.0 дБ");
    let from = center(&test, "Компрессор: порог");
    test.drag(from, from + Vec2::new(0.0, -0.1 * knob::TRAVEL));
    let sent = commands(&test);
    assert!(sent.iter().all(|c| c["key"] == "m.dyn.r.threshold"), "{sent:?}");
    test.click("L");
    assert_eq!(value(&test, "Компрессор: порог"), "−6.0 дБ");
}

#[test]
fn the_master_compressor_is_the_channel_one() {
    let mut test = at_home(true, true);
    open_master(&mut test, true);
    test.click("Компрессор");
    assert_eq!(value(&test, "Компрессор: порог"), "−6.0 дБ");
    assert_eq!(value(&test, "Компрессор: ratio"), "4.0:1");
    // метр сжатия — сжатие мастера (0.25 × 20 дБ)
    assert_eq!(value(&test, "Компрессор: сжатие"), "5 дБ");
    let from = center(&test, "Компрессор: ratio");
    test.drag(from, from + Vec2::new(0.0, -0.1 * knob::TRAVEL));
    let sent = commands(&test);
    assert!(sent.iter().all(|c| c["key"] == "m.dyn.l.ratio"), "{sent:?}");
    test.click("Компрессор: вкл/выкл");
    assert_eq!(
        commands(&test),
        [json!({ "type": "mixer-set", "key": "m.dyn.bypass", "value": 1.0 })]
    );
    test.click("Компрессор мастера: стороны L и R связаны");
    assert_eq!(
        commands(&test),
        [json!({ "type": "mixer-set", "key": "m.dyn.linked", "value": 0.0 })]
    );
}

#[test]
fn the_effect_panel_sets_preset_kind_and_knobs() {
    let mut test = at_home(true, true);
    test.click("FX1 · Plate: панель эффекта");
    assert_eq!(commands(&test), [json!({ "type": "mixer-detail", "fx": 1 })]);
    assert!(test.shows("Жду панель эффекта от программы…"));
    test.message(fx_detail(1, false));
    assert!(test.shows("FX1 · реверб · Зал"));
    assert_eq!(value(&test, "FX1: время"), "2,20 с");
    assert!(test.window.query_by_label("График ревербератора").is_some());
    // ручка уходит положением; пресет программа отметит изменённым сама
    let from = center(&test, "FX1: время");
    test.drag(from, from + Vec2::new(0.0, -0.1 * knob::TRAVEL));
    let sent = commands(&test);
    assert!(sent.iter().all(|c| c["key"] == "f.0.par1"), "{sent:?}");
    let last = last_of(&sent, "f.0.par1").unwrap();
    assert!((last - 0.7).abs() < 1e-6, "{last}");
    // двойной щелчок — как после сброса, от программы
    test.double_click(from);
    assert_eq!(last_of(&commands(&test), "f.0.par1"), Some(0.5));
    // пресет из списка
    test.click("FX1: пресет");
    test.click("Комната");
    assert_eq!(
        commands(&test),
        [json!({ "type": "mixer-fx-preset", "fx": 1, "name": "Комната" })]
    );
    // другой вид эффекта
    test.click("дилей");
    assert_eq!(
        commands(&test),
        [json!({ "type": "mixer-fx-type", "fx": 1, "kind": 1 })]
    );
}

#[test]
fn the_delay_follows_the_tempo() {
    let mut test = at_home(true, true);
    test.click("FX1 · Plate: панель эффекта");
    test.message(fx_detail(1, true));
    commands(&test);
    assert!(test.shows("FX1 · дилей · Шлепок (изменён)"));
    assert!(test.shows("120 BPM"));
    assert!(test.window.query_by_label("График дилея").is_some());
    test.click("FX1: доля такта 3/4");
    assert_eq!(
        commands(&test),
        [json!({ "type": "mixer-fx-ratio", "fx": 1, "ratio": "3/4" })]
    );
    // выбранная доля — не команда
    test.click("FX1: доля такта 1/1");
    assert!(commands(&test).is_empty());
    // TAP: от трёх ударов — темп
    test.click("FX1: TAP");
    test.click("FX1: TAP");
    assert!(commands(&test).is_empty());
    assert!(test.shows("стучите дальше"));
    test.click("FX1: TAP");
    let sent = commands(&test);
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert_eq!(sent[0]["type"], "mixer-fx-tempo");
    let bpm = sent[0]["bpm"].as_f64().unwrap();
    assert!((10.0..=300.0).contains(&bpm), "{bpm}");
}

#[test]
fn panels_switch_and_close() {
    let mut test = at_home(true, true);
    open_master(&mut test, true);
    // щелчок по эффекту — его панель на месте мастера
    test.click("FX1 · Plate: панель эффекта");
    assert_eq!(commands(&test), [json!({ "type": "mixer-detail", "fx": 1 })]);
    // панель мастера, пришедшая с опозданием, эффект не заменяет
    test.message(master_detail(true));
    assert!(test.shows("Жду панель эффекта от программы…"));
    test.message(fx_detail(1, false));
    // и обратно к каналу
    test.click("Голос: панель канала");
    assert_eq!(commands(&test), [json!({ "type": "mixer-detail", "channel": 1 })]);
    test.message(common::channel_detail(1));
    test.click("Голос: панель канала");
    assert_eq!(
        commands(&test),
        [json!({ "type": "mixer-detail", "channel": null })]
    );
    // программа говорит, что панели нет (уже не дома): панель закрывается
    test.click("Мастер: панель мастера");
    commands(&test);
    test.message(json!({ "type": "mixer-detail", "master": null }));
    assert!(!test.shows("Жду панель мастера от программы…"));
    assert!(
        !test.shows("← К шагам урока"),
        "на месте панели — снова шаг урока"
    );
}
