//! Панель канала дома: щелчок по имени канала на пульте урока открывает EQ с кривой, гейт,
//! компрессор, де-эссер и посылы на эффекты; ручки уходят программе положениями 0…1 (`mixer-set`),
//! подписи в единицах приходят от программы (`mixer-detail`). Рядом с MUTE — SOLO.

mod common;

use common::{channel_detail as detail, in_lesson, mixer, session, status_with, window_sized, Test};
use egui::{Pos2, Vec2};
use egui_kittest::kittest::{NodeT, Queryable};
use mixpilot_student::link::Event;
use mixpilot_ui::graph::FreqPlot;
use mixpilot_ui::knob;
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

/// Окно размера `size` с идущим дома уроком и открытой панелью канала «Голос».
fn voice_in(size: Vec2, scale: f32) -> Test {
    let mut test = window_sized(None, size, scale);
    let status = status_with(
        json!({ "lesson": "probe-1", "session": "running", "mixerSetDb": true, "mixerDetail": true }),
    );
    test.hello(status, common::lesson(), session("running", 1, 52.0));
    lesson_with(&mut test, true);
    open_voice(&mut test);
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

/// Последнее положение ручки `key` среди команд `sent`.
fn last_of(sent: &[Value], key: &str) -> Option<f64> {
    sent.iter()
        .rev()
        .find(|c| c["type"] == "mixer-set" && c["key"] == key)
        .and_then(|c| c["value"].as_f64())
}

/// Середина ручки: крутилки под графиком или ручки на кривой.
fn center(test: &Test, label: &str) -> Pos2 {
    test.window.get_by_label(label).rect().center()
}

/// Точка на дорожке фейдера посыла: `share` 0…1 от левого края до правого.
fn on_track(test: &Test, label: &str, share: f32) -> Pos2 {
    let rect = test.window.get_by_label(label).rect();
    Pos2::new(rect.left() + 8.0 + share * (rect.width() - 16.0), rect.center().y)
}

/// Поле кривой EQ на экране: по нему ходят ручки полос.
fn eq_plot(test: &Test) -> FreqPlot {
    FreqPlot::inside(test.window.get_by_label("Кривая EQ").rect(), 20.0, 22_050.0, 20.0)
}

/// Поле экрана де-эссера: по ширине — частоты, как у EQ, по высоте — сколько звука осталось в полосе
/// (верх поля — весь, низ — ничего).
fn deesser_plot(test: &Test) -> (FreqPlot, impl Fn(f64) -> f32) {
    let screen = test.window.get_by_label("График де-эссера").rect();
    let plot = FreqPlot::inside(screen, 20.0, 22_050.0, 1.0);
    let top = screen.top() + (screen.height() * 0.12).clamp(14.0, 24.0);
    let bottom = screen.bottom() - 20.0;
    (plot, move |left: f64| top + (1.0 - left as f32) * (bottom - top))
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
    // под кривой — крутилки выбранной полосы; остальные полосы — кнопками с их числами
    assert!(selected(&test, "Полоса 1") && !selected(&test, "Полоса 3"));
    assert_eq!(value(&test, "Полоса 1: частота"), "120 Гц");
    assert_eq!(value(&test, "Полоса 1: Q"), "1.37");
    assert_eq!(value(&test, "Полоса 2"), "1.00 кГц · 0.0 дБ · Q 1.00");
    assert_eq!(value(&test, "Полоса 3 на кривой"), "4.00 кГц · −6.0 дБ · Q 1.00");
    assert!(test.window.query_by_label("Полоса 3: усиление").is_none());
    test.click("Полоса 3");
    assert!(selected(&test, "Полоса 3") && !selected(&test, "Полоса 1"));
    assert_eq!(value(&test, "Полоса 3: усиление"), "−6.0 дБ");
    assert!(test.window.query_by_label("Полоса 1: частота").is_none());
    test.click("Полоса 4");
    assert_eq!(value(&test, "Полоса 4: Q"), "0.62");
    test.click("Полоса 3");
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
    assert!(test.shows("График гейта"));
    test.click("Компрессор");
    assert!(test.shows("График компрессора"));
    assert_eq!(value(&test, "Компрессор: сжатие"), "0 дБ");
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
    // крутилку тянут вправо или вверх, весь её ход — knob::TRAVEL точек; HPF ходит до 0.5 (предел
    // от программы), так что его ход вдвое короче
    let from = center(&test, "EQ: HPF");
    test.drag(from, from + Vec2::new(40.0, 0.0));
    let sent = commands(&test);
    assert!(sent.iter().all(|c| c["key"] == "i.0.eq.hpf.freq"), "{sent:?}");
    let last = last_of(&sent, "i.0.eq.hpf.freq").unwrap();
    assert!(
        (last - (0.2 + 40.0 / f64::from(knob::TRAVEL) * 0.5)).abs() < 1e-6,
        "{last}"
    );
    // вверх — тоже больше; последнее положение уходит обязательно
    let from = center(&test, "Полоса 1: усиление");
    test.drag(from, from + Vec2::new(0.0, -0.2 * knob::TRAVEL));
    let sent = commands(&test);
    assert!(sent.iter().all(|c| c["key"] == "i.0.eq.b1.gain"), "{sent:?}");
    let last = last_of(&sent, "i.0.eq.b1.gain").unwrap();
    assert!((last - 0.7).abs() < 1e-6, "{last}");
    // пока программа не прислала новое, ручка стоит, где её отпустили
    assert!((position(&test, "Полоса 1: усиление") - 0.7).abs() < 1e-6);
    // двойной щелчок по усилению — в середину (0 дБ)
    test.double_click(from);
    let sent = commands(&test);
    assert_eq!(sent.last().unwrap()["key"], "i.0.eq.b1.gain");
    assert_eq!(sent.last().unwrap()["value"], 0.5);
    // дальше упора ручка не идёт
    let from = center(&test, "EQ: HPF");
    test.drag(from, from + Vec2::new(3.0 * knob::TRAVEL, 0.0));
    assert_eq!(last_of(&commands(&test), "i.0.eq.hpf.freq"), Some(0.5));
    // ручки гейта и компрессора — такие же крутилки
    test.click("Компрессор");
    let from = center(&test, "Компрессор: порог");
    test.drag(from, from + Vec2::new(-0.25 * knob::TRAVEL, 0.0));
    let last = last_of(&commands(&test), "i.0.dyn.threshold").unwrap();
    assert!((last - 0.5).abs() < 1e-6, "{last}");
}

#[test]
fn band_handles_on_the_curve_turn_two_knobs() {
    let mut test = at_home(true);
    open_voice(&mut test);
    let plot = eq_plot(&test);
    let (w, h) = (plot.area.width(), plot.area.height());
    // ручка полосы стоит на кривой на своей частоте и своём усилении
    let from = center(&test, "Полоса 2 на кривой");
    assert!((from.x - plot.x(1000.0)).abs() < 1.0, "{from:?}");
    assert!((from.y - plot.y(0.0)).abs() < 1.0, "{from:?}");
    let third = center(&test, "Полоса 3 на кривой");
    assert!((third.y - plot.y(-6.0)).abs() < 1.0, "{third:?}");
    // вбок — частота, вверх — усиление: ход ручек пульта лежит по ширине и высоте поля графика
    test.drag(from, from + Vec2::new(0.1 * w, -0.2 * h));
    let sent = commands(&test);
    let freq = last_of(&sent, "i.0.eq.b2.freq").unwrap();
    let gain = last_of(&sent, "i.0.eq.b2.gain").unwrap();
    assert!((freq - 0.6).abs() < 0.003, "{freq}");
    assert!((gain - 0.7).abs() < 0.003, "{gain}");
    assert!(
        sent.iter()
            .all(|c| c["key"] == "i.0.eq.b2.freq" || c["key"] == "i.0.eq.b2.gain"),
        "{sent:?}"
    );
    // пока программа не ответила, ручка и крутилки стоят там, куда их привели
    assert!((position(&test, "Полоса 2: частота") - freq).abs() < 1e-9);
    let now = center(&test, "Полоса 2 на кривой");
    assert!((now.x - (from.x + 0.1 * w)).abs() < 1.5, "{now:?}");
    assert!((now.y - (from.y - 0.2 * h)).abs() < 1.5, "{now:?}");
    // полоса, за ручку которой взялись, выбрана: под кривой — её крутилки
    assert!(selected(&test, "Полоса 2") && !selected(&test, "Полоса 1"));
    assert!(test.window.query_by_label("Полоса 1: частота").is_none());
    // двойной щелчок по ручке на кривой — усиление в нуль
    test.double_click(third);
    let sent = commands(&test);
    assert_eq!(last_of(&sent, "i.0.eq.b3.gain"), Some(0.5), "{sent:?}");
    assert!(selected(&test, "Полоса 3"));
    // колесо над ручкой на кривой — её Q
    test.wheel(third, 2.0);
    let q = last_of(&commands(&test), "i.0.eq.b3.q").unwrap();
    assert!((q - 0.54).abs() < 1e-9, "{q}");
    // колесо над крутилкой — сотая её хода за щелчок
    let was = position(&test, "Полоса 3: частота");
    test.wheel(center(&test, "Полоса 3: частота"), -3.0);
    let freq = last_of(&commands(&test), "i.0.eq.b3.freq").unwrap();
    assert!((freq - (was - 0.03)).abs() < 1e-9, "{freq} после {was}");
}

#[test]
fn filter_handles_switch_off_at_the_edge() {
    let mut test = at_home(true);
    open_voice(&mut test);
    let plot = eq_plot(&test);
    // HPF стоит на линии нуля у своего среза, выключенный LPF — у правого края
    let hpf = center(&test, "HPF на кривой");
    assert!(
        (hpf.x - plot.x(80.0)).abs() < 1.0 && (hpf.y - plot.y(0.0)).abs() < 1.0,
        "{hpf:?}"
    );
    let lpf = center(&test, "LPF на кривой");
    assert!((lpf.x - plot.area.right()).abs() < 1.0, "{lpf:?}");
    assert_eq!(value(&test, "LPF на кривой"), "выкл");
    // HPF вправо: только частота, усиления у фильтра нет
    test.drag(hpf, hpf + Vec2::new(0.1 * plot.area.width(), -30.0));
    let sent = commands(&test);
    assert!(sent.iter().all(|c| c["key"] == "i.0.eq.hpf.freq"), "{sent:?}");
    let freq = last_of(&sent, "i.0.eq.hpf.freq").unwrap();
    assert!((freq - 0.3).abs() < 0.003, "{freq}");
    // до левого края — выключен; дальше предела от программы (0.5) вправо не идёт
    test.window.run_steps(4);
    let hpf = center(&test, "HPF на кривой");
    test.drag(hpf, Pos2::new(plot.area.left() - 40.0, hpf.y));
    assert_eq!(last_of(&commands(&test), "i.0.eq.hpf.freq"), Some(0.0));
    test.window.run_steps(4);
    let hpf = center(&test, "HPF на кривой");
    test.drag(hpf, Pos2::new(plot.area.right(), hpf.y));
    assert_eq!(last_of(&commands(&test), "i.0.eq.hpf.freq"), Some(0.5));
    // LPF от края влево — включается
    test.drag(lpf, lpf - Vec2::new(0.2 * plot.area.width(), 0.0));
    let freq = last_of(&commands(&test), "i.0.eq.lpf.freq").unwrap();
    assert!((freq - 0.8).abs() < 0.003, "{freq}");
    // выключенный EQ ручек на кривой не даёт тянуть
    let mut off = detail(1);
    off["units"]["eq"]["on"] = json!(false);
    off["raw"]["i.0.eq.bypass"] = json!(1.0);
    test.message(off);
    test.window.run_steps(4);
    let band = center(&test, "Полоса 2 на кривой");
    test.drag(band, band + Vec2::new(40.0, -40.0));
    assert!(commands(&test).is_empty());
}

#[test]
fn the_deesser_tab_turns_its_three_knobs() {
    let mut test = at_home(true);
    open_voice(&mut test);
    test.click("Де-эссер");
    assert!(test.window.query_by_label("Кривая EQ").is_none());
    assert_eq!(value(&test, "Де-эссер: частота"), "7.00 кГц");
    assert_eq!(value(&test, "Де-эссер: порог"), "−30.0 дБ");
    assert_eq!(value(&test, "Де-эссер: ratio"), "2.00:1");
    assert!(selected(&test, "Де-эссер: вкл/выкл"));
    // ручка стоит на дне выреза: на частоте де-эссера, где при 2:1 остаётся половина звука
    let (plot, y) = deesser_plot(&test);
    assert_eq!(
        value(&test, "Де-эссер на графике"),
        "7.00 кГц · 2.00:1 · до −6.0 дБ"
    );
    let from = center(&test, "Де-эссер на графике");
    assert!((from.x - plot.x(7000.0)).abs() < 1.0, "{from:?}");
    assert!((from.y - y(0.5)).abs() < 1.0, "{from:?} и {}", y(0.5));
    // вбок — частота: её ход лежит между концами, которые прислала программа; вниз — ratio: ход
    // ручки — вся высота поля
    let run = plot.x(14_000.0) - plot.x(2500.0);
    let by = Vec2::new(-0.2 * run, y(0.2) - y(0.5));
    test.drag(from, from + by);
    let sent = commands(&test);
    let freq = last_of(&sent, "i.0.deesser.freq").unwrap();
    let ratio = last_of(&sent, "i.0.deesser.ratio").unwrap();
    assert!((freq - 0.4).abs() < 0.003, "{freq}");
    assert!((ratio - 0.2).abs() < 0.003, "{ratio}");
    assert!(
        sent.iter()
            .all(|c| c["key"] == "i.0.deesser.freq" || c["key"] == "i.0.deesser.ratio"),
        "{sent:?}"
    );
    // пока программа не ответила, вырез с ручкой и крутилки стоят там, куда их привели
    let now = center(&test, "Де-эссер на графике");
    assert!((now - (from + by)).length() < 1.5, "{now:?}");
    assert!((position(&test, "Де-эссер: частота") - freq).abs() < 1e-9);
    // программа так и не ответила — ручка вернулась на место. Колесо над ней — порог
    test.window.run_steps(4);
    test.wheel(from, 3.0);
    let sent = commands(&test);
    assert_eq!(sent.len(), 1, "{sent:?}");
    let threshold = last_of(&sent, "i.0.deesser.threshold").unwrap();
    assert!((threshold - 0.53).abs() < 1e-9, "{threshold}");
    // двойной щелчок — всё, как после сброса; положения прислала программа
    test.double_click(from);
    let sent = commands(&test);
    for (key, value) in [("freq", 0.7), ("threshold", 0.4), ("ratio", 0.25)] {
        assert_eq!(
            last_of(&sent, &format!("i.0.deesser.{key}")),
            Some(value),
            "{sent:?}"
        );
    }
    // крутилка — как у остальных: вниз — меньше
    test.window.run_steps(4);
    let from = center(&test, "Де-эссер: порог");
    test.drag(from, from + Vec2::new(0.0, 0.25 * knob::TRAVEL));
    let last = last_of(&commands(&test), "i.0.deesser.threshold").unwrap();
    assert!((last - 0.25).abs() < 1e-6, "{last}");
    // выключатель; у выключенного ручка на графике не тянется
    test.click("Де-эссер: вкл/выкл");
    assert_eq!(
        commands(&test),
        [json!({ "type": "mixer-set", "key": "i.0.deesser.enabled", "value": 0.0 })]
    );
    let mut detail = detail(1);
    detail["units"]["deesser"]["on"] = json!(false);
    test.message(detail);
    test.window.run_steps(4);
    let from = center(&test, "Де-эссер на графике");
    test.drag(from, from + Vec2::new(-20.0, 20.0));
    assert!(commands(&test).is_empty());
    test.click("Де-эссер: вкл/выкл");
    assert_eq!(last_of(&commands(&test), "i.0.deesser.enabled"), Some(1.0));
}

#[test]
fn the_deesser_shows_what_it_takes_away() {
    let mut test = at_home(true);
    open_voice(&mut test);
    test.click("Де-эссер");
    assert_eq!(value(&test, "Де-эссер: ослабление"), "0 дБ");
    let status = status_with(
        json!({ "lesson": "probe-1", "session": "running", "mixerSetDb": true, "mixerDetail": true }),
    );
    let mut mirror = mixer();
    mirror["channels"][0]["deesser"] = json!(true);
    mirror["channels"][0]["deesserGr"] = json!(0.25);
    test.message(json!({
        "type": "state", "status": status, "session": session("running", 1, 52.0), "mirror": mirror,
    }));
    assert_eq!(value(&test, "Де-эссер: ослабление"), "5 дБ");
    // ratio ∞:1 — ручка у самого низа: в полосе может не остаться ничего
    let mut hard = detail(1);
    hard["units"]["deesser"]["ratio"] = Value::Null;
    hard["raw"]["i.0.deesser.ratio"] = json!(0.0);
    test.message(hard);
    assert_eq!(value(&test, "Де-эссер на графике"), "7.00 кГц · ∞:1 · до −∞ дБ");
    let (_, y) = deesser_plot(&test);
    let handle = center(&test, "Де-эссер на графике");
    assert!((handle.y - y(0.0)).abs() < 1.0, "{handle:?} и {}", y(0.0));
    // выключенный ничего не убавляет
    let mut off = detail(1);
    off["units"]["deesser"]["on"] = json!(false);
    test.message(off);
    assert_eq!(value(&test, "Де-эссер: ослабление"), "0 дБ");
}

#[test]
fn a_sound_program_without_the_deesser_has_no_tab_for_it() {
    let without = |channel: u32| {
        let mut detail = detail(channel);
        detail["units"].as_object_mut().unwrap().remove("deesser");
        detail
    };
    let mut test = at_home(true);
    test.click("Голос: панель канала");
    test.message(without(1));
    assert!(test.shows("Посылы") && !test.shows("Де-эссер"));
    // новая программа звука подключилась — вкладка появилась
    test.message(detail(1));
    test.click("Де-эссер");
    assert!(test.shows("График де-эссера"));
    // программа звука перезапускается: де-эссера пока нет, вместо него — EQ, а выбор помнится
    test.message(without(1));
    assert!(test.shows("Кривая EQ") && !test.shows("Де-эссер"));
    test.message(detail(1));
    assert!(test.shows("График де-эссера"));
    // и панель другого канала открывается на нём же
    test.click("Музыка: панель канала");
    assert!(
        selected(&test, "Де-эссер"),
        "вкладки не прыгают, пока панель не пришла"
    );
    test.message(detail(2));
    assert!(test.shows("График де-эссера"));
}

#[test]
fn the_hint_at_the_channel_name_says_what_is_inside() {
    for (deesser, hint) in [
        (true, "EQ, гейт, компрессор, де-эссер и посылы на эффекты"),
        (false, "EQ, гейт, компрессор и посылы на эффекты"),
    ] {
        let mut test = at_home(true);
        let status = status_with(json!({
            "lesson": "probe-1", "session": "running", "mixerSetDb": true, "mixerDetail": true,
            "mixerDeesser": deesser,
        }));
        test.message(json!({
            "type": "state", "status": status, "session": session("running", 1, 52.0), "mirror": mixer(),
        }));
        test.window.get_by_label("Голос: панель канала").hover();
        test.window.run_steps(4);
        assert!(test.shows(hint), "{hint}");
    }
}

#[test]
fn the_deesser_fits_every_window_without_scrolling() {
    for (size, scale) in [
        (Vec2::new(1920.0, 1080.0), 1.0),
        (Vec2::new(1280.0, 800.0), 1.0),
        (Vec2::new(1280.0, 720.0), 1.0),
        // 1920×1080 при 150 %
        (Vec2::new(1280.0, 649.0), 1.5),
        (Vec2::new(900.0, 800.0), 1.0),
        // 1280×800 при 150 %
        (Vec2::new(853.0, 533.0), 1.5),
    ] {
        let mut test = voice_in(size, scale);
        test.click("Де-эссер");
        test.window.run_steps(4);
        let below = test.window.get_by_label("Закончить урок").rect().top();
        for label in [
            "EQ",
            "Компрессор",
            "Посылы",
            "График де-эссера",
            "Де-эссер на графике",
            "Де-эссер: ослабление",
            "Де-эссер: вкл/выкл",
            "Де-эссер: частота",
            "Де-эссер: порог",
            "Де-эссер: ratio",
        ] {
            let rect = test.window.get_by_label(label).rect();
            assert!(
                rect.right() < size.x - 16.0 && rect.bottom() < below - 8.0,
                "{size:?}: {label} {rect:?}, ниже — {below}"
            );
        }
        let screen = test.window.get_by_label("График де-эссера").rect();
        let meter = test.window.get_by_label("Де-эссер: ослабление").rect();
        assert!(
            screen.width() >= 240.0 && screen.height() >= 69.0,
            "{size:?}: {screen:?}"
        );
        assert!(meter.left() >= screen.right(), "{size:?}: {screen:?} и {meter:?}");
        // панель помещается целиком — колесо крутит ручки, а не прокручивает её
        test.wheel(center(&test, "Де-эссер: порог"), 2.0);
        let threshold = last_of(&commands(&test), "i.0.deesser.threshold").unwrap();
        assert!((threshold - 0.52).abs() < 1e-9, "{size:?}: {threshold}");
    }
}

#[test]
fn the_send_fader_and_what_the_meters_show() {
    let mut test = at_home(true);
    open_voice(&mut test);
    // сжатие компрессора — на метре рядом с графиком
    let mut mirror = mixer();
    mirror["channels"][0]["gr"] = json!(0.3);
    let status = status_with(
        json!({ "lesson": "probe-1", "session": "running", "mixerSetDb": true, "mixerDetail": true }),
    );
    test.message(json!({
        "type": "state", "status": status, "session": session("running", 1, 52.0), "mirror": mirror,
    }));
    test.click("Компрессор");
    assert_eq!(value(&test, "Компрессор: сжатие"), "6 дБ");
    // фейдер посыла: щелчок ставит его в точку, протяжка ведёт
    test.click("Посылы");
    let pos = on_track(&test, "FX1: уровень", 0.5);
    test.press(pos);
    let last = last_of(&commands(&test), "i.0.fx.0.value").unwrap();
    assert!((last - 0.5).abs() < 0.01, "{last}");
    let to = on_track(&test, "FX1: уровень", 0.9);
    test.drag(pos, to);
    let last = last_of(&commands(&test), "i.0.fx.0.value").unwrap();
    assert!((last - 0.9).abs() < 0.01, "{last}");
    assert!((position(&test, "FX1: уровень") - 0.9).abs() < 0.01);
    // посыл открыт, а возврат эффекта на пульте урока закрыт — окно об этом говорит
    assert!(!test.shows_part("Возврат FX1 на пульте закрыт"));
    let mut open = detail(1);
    open["units"]["sends"][0]["db"] = json!(-12.5);
    open["raw"]["i.0.fx.0.value"] = json!(0.6);
    test.message(open);
    assert_eq!(value(&test, "FX1: уровень"), "−12.5 дБ");
    assert!(test.shows_part("Возврат FX1 на пульте закрыт"));
    // панорама — крутилка с нулём посередине: двойной щелчок ставит её в центр
    let pan = center(&test, "Канал: панорама");
    test.drag(pan, pan + Vec2::new(0.25 * knob::TRAVEL, 0.0));
    let last = last_of(&commands(&test), "i.0.pan").unwrap();
    assert!((last - 0.75).abs() < 1e-6, "{last}");
    test.double_click(pan);
    assert_eq!(last_of(&commands(&test), "i.0.pan"), Some(0.5));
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
        Vec2::new(1920.0, 1080.0),
        Vec2::new(1280.0, 800.0),
        Vec2::new(1280.0, 720.0),
        Vec2::new(900.0, 800.0),
    ] {
        let mut test = voice_in(size, 1.0);
        let screen = egui::Rect::from_min_size(Pos2::ZERO, size);
        // панель — на месте шага, над пультом урока, и пульт не закрывает
        let strip = test.window.get_by_label("Голос: панель канала").rect();
        let curve = test.window.get_by_label("Кривая EQ").rect();
        assert!(
            curve.bottom() < strip.top(),
            "{size:?}: кривая {curve:?}, полоса {strip:?}"
        );
        assert!(curve.height() >= 119.0, "{size:?}: кривая {curve:?}");
        let wide = size.x >= 1280.0;
        let labels: &[&str] = if wide {
            // широкая панель: вкладка EQ целиком, без прокрутки
            &[
                "← К шагам урока",
                "Кривая EQ",
                "EQ: вкл/выкл",
                "EQ: HPF",
                "срез HPF: 24 дБ/окт",
                "Полоса 4",
                "Полоса 1: Q",
                "EQ: LPF",
                "LPF на кривой",
            ]
        } else {
            &["← К шагам урока", "Кривая EQ", "EQ: вкл/выкл", "HPF на кривой"]
        };
        let above = |test: &Test, label: &str| {
            let rect = test.window.get_by_label(label).rect();
            assert!(screen.contains_rect(rect), "{size:?}: {label} {rect:?}");
            assert!(
                rect.bottom() < strip.top(),
                "{size:?}: {label} над пультом {rect:?}"
            );
            rect
        };
        for label in labels {
            above(&test, label);
        }
        // в узкой панели ручки под кривой — прокруткой
        if !wide {
            test.window.get_by_label("EQ: LPF").scroll_to_me();
            test.window.run_steps(4);
        }
        for label in ["EQ: HPF", "Полоса 1: частота", "EQ: LPF"] {
            let dial = above(&test, label);
            assert!(
                dial.width() >= 48.0 && dial.height() >= 69.0,
                "{size:?}: {label} {dial:?}"
            );
        }
        // гейт и компрессор: график и ручки рядом, в узкой панели — столбиком
        for (tab, graph, dial) in [
            ("Гейт", "График гейта", "Гейт: восстановление"),
            ("Компрессор", "График компрессора", "Компрессор: восстановление"),
        ] {
            test.click(tab);
            let graph = above(&test, graph);
            assert!(graph.width() >= 140.0, "{size:?}: {tab} {graph:?}");
            assert!(
                (graph.width() - graph.height()).abs() < 0.5,
                "{size:?}: {tab} {graph:?}"
            );
            if !wide {
                test.window.get_by_label(dial).scroll_to_me();
                test.window.run_steps(4);
            }
            above(&test, dial);
        }
        if wide {
            let meter = above(&test, "Компрессор: сжатие");
            let graph = test.window.get_by_label("График компрессора").rect();
            assert!(
                meter.left() >= graph.right(),
                "{size:?}: метр {meter:?} справа от {graph:?}"
            );
        }
        // посылы и панорама — на вкладке «Посылы»
        test.click("Посылы");
        let fader = above(&test, "FX1: уровень");
        assert!(fader.width() >= 80.0, "{size:?}: фейдер посыла {fader:?}");
        test.window.get_by_label("Канал: панорама").scroll_to_me();
        test.window.run_steps(4);
        above(&test, "Канал: панорама");
        above(&test, "Канал: фаза");
    }
}

#[test]
fn a_wide_panel_shows_the_knobs_of_all_bands() {
    // урок без видео на большом экране: панель во всю ширину окна
    let mut test = window_sized(None, Vec2::new(1920.0, 1080.0), 1.0);
    let status = status_with(
        json!({ "lesson": "probe-1", "session": "running", "mixerSetDb": true, "mixerDetail": true }),
    );
    let mut lesson = common::lesson();
    lesson["video"] = Value::Null;
    test.hello(status, lesson, session("running", 1, 52.0));
    lesson_with(&mut test, true);
    open_voice(&mut test);
    let curve = test.window.get_by_label("Кривая EQ").rect();
    assert!(curve.width() > 1000.0, "{curve:?}");
    // кнопок полос нет: у каждой полосы свои три крутилки в один ряд
    assert!(test.window.query_by_label("Полоса 1").is_none());
    let row: Vec<egui::Rect> = [
        "EQ: HPF",
        "Полоса 1: частота",
        "Полоса 2: усиление",
        "Полоса 3: Q",
        "Полоса 4: Q",
        "EQ: LPF",
    ]
    .iter()
    .map(|label| test.window.get_by_label(label).rect())
    .collect();
    for pair in row.windows(2) {
        assert!((pair[0].top() - pair[1].top()).abs() < 0.5, "один ряд: {pair:?}");
        assert!(pair[0].right() <= pair[1].left() + 0.5, "по порядку: {pair:?}");
    }
    assert_eq!(value(&test, "Полоса 3: усиление"), "−6.0 дБ");
    // крутилка полосы выбирает её: на кривой её ручка сверху
    let from = center(&test, "Полоса 4: усиление");
    test.drag(from, from + Vec2::new(0.0, -0.1 * knob::TRAVEL));
    let last = last_of(&commands(&test), "i.0.eq.b4.gain").unwrap();
    assert!((last - 0.6).abs() < 1e-6, "{last}");
}

#[test]
fn the_wheel_scrolls_a_panel_that_does_not_fit() {
    // узкое окно: панель не помещается, колесо её прокручивает, а ручек не крутит
    let mut test = voice_in(Vec2::new(900.0, 800.0), 1.0);
    let curve = test.window.get_by_label("Кривая EQ").rect();
    test.wheel(center(&test, "Полоса 3 на кривой"), -2.0);
    assert!(commands(&test).is_empty(), "{:?}", commands(&test));
    let moved = test.window.get_by_label("Кривая EQ").rect();
    assert!(
        moved.top() < curve.top() - 10.0,
        "прокрутилась: {curve:?} → {moved:?}"
    );
    // протяжкой ручки работают и здесь
    test.window.get_by_label("EQ: HPF").scroll_to_me();
    test.window.run_steps(4);
    let from = center(&test, "EQ: HPF");
    test.drag(from, from + Vec2::new(40.0, 0.0));
    assert!(last_of(&commands(&test), "i.0.eq.hpf.freq").is_some());
}

#[test]
fn in_a_low_window_the_panel_head_is_one_line() {
    // 1280×800 при 150 %: шапка панели — одной строкой, кривая EQ видна целиком
    let size = Vec2::new(853.0, 533.0);
    let mut test = voice_in(size, 1.5);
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
    // выключатель EQ — справа от кривой: на ней он закрыл бы ручку LPF
    let power = test.window.get_by_label("EQ: вкл/выкл").rect();
    let lpf = test.window.get_by_label("LPF на кривой").rect();
    assert!(
        power.left() > lpf.right(),
        "выключатель {power:?}, ручка LPF {lpf:?}"
    );
    // ручки на кривой тянутся и в низком окне
    let from = center(&test, "Полоса 2 на кривой");
    test.drag(from, from + Vec2::new(30.0, 0.0));
    assert!(last_of(&commands(&test), "i.0.eq.b2.freq").is_some());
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
