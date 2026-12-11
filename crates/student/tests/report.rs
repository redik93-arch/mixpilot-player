//! Отчёт об уроке в окне: на экране «Урок закончен» — что разобрать, проверки по шагам, уровни по
//! метрам и пульт в конце урока. Раньше всё это было только страницей в браузере.

mod common;

use common::{in_lesson, report_summary, session, status_with, Test};
use egui_kittest::kittest::Queryable;
use mixpilot_student::link::{Event, Request};
use mixpilot_student::model::Summary;
use serde_json::{json, Value};

/// Урок закончен: «Бас не гудит» с замечанием на 0:45, «Музыка не громче голоса» не выполнена на
/// 1:00, третий шаг пропущен.
fn finished_session() -> Value {
    let mut done = session("finished", -1, 180.0);
    done["checks"][0]["decidedAt"] = json!(20.0);
    done["checks"][1]["decidedAt"] = json!(30.0);
    done["checks"][2]["decidedAt"] = json!(60.0);
    done["checks"][3]["status"] = json!("warn");
    done["checks"][3]["decidedAt"] = json!(45.0);
    done["checks"][4]["status"] = json!("skipped");
    done
}

fn finished() -> Test {
    let mut test = in_lesson(1, 52.0);
    test.requests();
    test.state(
        status_with(json!({ "lesson": "probe-1", "session": "finished" })),
        finished_session(),
    );
    test
}

fn summary() -> Summary {
    serde_json::from_value(report_summary()).unwrap()
}

/// Верх надписи с таким текстом.
fn top(test: &Test, label: &str) -> f32 {
    test.window.get_by_label(label).rect().top()
}

#[test]
fn the_report_is_in_the_window() {
    let mut test = finished();
    assert_eq!(test.requests(), [Request::Summary], "окно спросило сводку урока");
    assert!(test.shows("Урок закончен"));
    // что разобрать — по времени, когда решилось: сначала замечание 0:45, потом ошибка 1:00
    assert!(test.shows("Что разобрать"));
    let warn = top(&test, "Разобрать: Бас не гудит: с замечанием");
    let fail = top(&test, "Разобрать: Музыка не громче голоса: не выполнено");
    assert!(warn < fail, "{warn} {fail}");
    // шаги со своими проверками, как в отчёте
    for title in ["Голос над музыкой", "Баланс", "Пространство"] {
        assert!(test.shows(title), "{title}");
    }
    assert!(test.shows("0:40–1:30"));
    assert!(test.shows("Голос слышен: выполнено"));
    assert!(test.shows("Реверберация на голосе: пропущено"));
    // уровни и пульт ещё грузятся
    assert!(test.shows("Загружаю уровни и пульт в конце урока…"));
    // кнопок «Новый урок» и «Отчёт в браузере» — по одной
    assert_eq!(test.window.query_all_by_label("Новый урок").count(), 1);
    test.click("Отчёт в браузере");
    assert_eq!(*test.opened.borrow(), ["http://127.0.0.1:3000/api/report/latest"]);
    test.click("Новый урок");
    assert_eq!(test.sent(), [json!({ "type": "reset" })]);
}

#[test]
fn levels_and_the_mixer_at_the_end() {
    let mut test = finished();
    test.arrive(vec![Event::Summary(Ok(summary()))]);
    assert!(!test.shows("Загружаю уровни и пульт в конце урока…"));
    assert!(test.shows_part("движений на пульте 14"));
    // отчёт — вкладками: проверки по шагам, уровни, пульт; сначала — проверки
    assert!(test.shows("Пространство"));
    assert!(!test.shows("1 Голос: пик −9.0 дБFS, в среднем −18.0 дБFS, клипов 0"));
    test.click("Уровни по метрам");
    assert!(test.shows("Перегруз: 3 Бас — 2 раза, пик +0.4 дБFS."));
    assert!(test.shows("1 Голос: пик −9.0 дБFS, в среднем −18.0 дБFS, клипов 0"));
    assert!(test.shows("2 Музыка: пик —, в среднем сигнала не было, клипов 0"));
    assert!(test.shows("3 Бас: пик +0.4 дБFS, в среднем −12.0 дБFS, клипов 2, перегруз — убавить гейн"));
    assert!(test.shows("мастер: пик −4.0 дБFS, в среднем −34.0 дБFS, клипов 0, тихо — прибавить гейн"));
    assert!(!test.shows("Пространство"), "шаги — на своей вкладке");
    test.click("Пульт в конце урока");
    assert!(test.shows("1 Голос: фейдер −6.0 дБ, HPF 80 Гц, гейн +3.0 дБ, движений 4"));
    assert!(test.shows("2 Музыка: фейдер −∞ дБ, MUTE, HPF —, гейн 0.0 дБ, движений 2"));
    assert!(test.shows("3 Бас: фейдер 0.0 дБ, HPF 40 Гц, гейн —, движений 0"));
    assert!(test.shows("FX 1 · Plate"));
    // итоги и кнопки — слева, отчёт — справа
    let tabs = test.window.get_by_label("Проверки по шагам").rect();
    let new = test.window.get_by_label("Новый урок").rect();
    assert!(new.right() < tabs.left(), "кнопки {new:?} левее вкладок {tabs:?}");
    test.click("Проверки по шагам");
    assert!(test.shows("Пространство"));
}

#[test]
fn the_buttons_stay_in_view_and_a_narrow_window_has_one_column() {
    // 1280×720: кнопки «Новый урок» и «Отчёт в браузере» — внизу итогов, на экране
    let size = egui::Vec2::new(1280.0, 720.0);
    let mut test = common::window_sized(None, size, 1.0);
    test.hello(
        status_with(json!({ "lesson": "probe-1", "session": "finished" })),
        common::lesson(),
        finished_session(),
    );
    test.arrive(vec![Event::Summary(Ok(summary()))]);
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, size);
    for label in [
        "Новый урок",
        "Отчёт в браузере",
        "Проверки по шагам",
        "Что разобрать",
    ] {
        let rect = test.window.get_by_label(label).rect();
        assert!(screen.contains_rect(rect), "{label} {rect:?}");
    }
    let new = test.window.get_by_label("Новый урок").rect();
    assert!(new.bottom() > size.y - 80.0, "«Новый урок» внизу: {new:?}");
    // узкое окно: итоги над отчётом
    let size = egui::Vec2::new(853.0, 533.0);
    let mut test = common::window_sized(None, size, 1.5);
    test.hello(
        status_with(json!({ "lesson": "probe-1", "session": "finished" })),
        common::lesson(),
        finished_session(),
    );
    test.arrive(vec![Event::Summary(Ok(summary()))]);
    let what = top(&test, "Что разобрать");
    let tabs = top(&test, "Проверки по шагам");
    assert!(what < tabs, "итоги {what} над отчётом {tabs}");
}

#[test]
fn theory_opens_from_the_report() {
    let mut test = finished();
    test.requests();
    // у ошибки «Музыка не громче голоса» есть теория: и в «Что разобрать», и в шаге
    let links = test.window.query_all_by_label("Теория").count();
    assert_eq!(links, 2, "в «Что разобрать» и у проверки шага");
    test.window.query_all_by_label("Теория").next().unwrap().click();
    test.window.run_steps(3);
    assert_eq!(
        test.requests(),
        [Request::Theory {
            lesson: "probe-1".into(),
            file: "баланс.md".into()
        }]
    );
}

#[test]
fn an_older_program_keeps_levels_in_the_browser() {
    let mut test = finished();
    test.arrive(vec![Event::Summary(Err("ответ 404".into()))]);
    assert!(test.shows("Уровни по метрам и пульт в конце урока — в отчёте в браузере."));
    assert!(!test.shows("Уровни по метрам"));
    // что разобрать и шаги — из хода урока, они есть и так
    assert!(test.shows("Что разобрать"));
    assert!(test.shows("Голос над музыкой"));
}

#[test]
fn a_new_report_asks_again_and_a_break_retries() {
    let mut test = finished();
    test.requests();
    // тот же отчёт — второй раз не спрашиваем
    test.state(
        status_with(json!({ "lesson": "probe-1", "session": "finished" })),
        finished_session(),
    );
    assert!(test.requests().is_empty());
    // сводка не пришла: связь оборвалась — после связи спросить снова
    test.arrive(vec![Event::Summary(Err("нет связи с программой".into()))]);
    test.arrive(vec![Event::Link(false)]);
    test.arrive(vec![Event::Link(true)]);
    assert!(test.requests().contains(&Request::Summary));
    // следующий урок — свой отчёт и своя сводка
    let mut next = finished_session();
    next["reportFile"] = json!("C:\\ProgramData\\MixPilot\\students\\Аня\\2026-12-03 probe-1 (2).html");
    test.state(
        status_with(json!({ "lesson": "probe-1", "session": "finished" })),
        next,
    );
    assert_eq!(test.requests(), [Request::Summary]);
    assert!(test.shows("Загружаю уровни и пульт в конце урока…"));
}

#[test]
fn a_lesson_without_mistakes() {
    let mut test = in_lesson(1, 52.0);
    let mut done = session("finished", -1, 180.0);
    for check in done["checks"].as_array_mut().unwrap() {
        check["status"] = json!("ok");
    }
    test.state(
        status_with(json!({ "lesson": "probe-1", "session": "finished" })),
        done,
    );
    assert!(test.shows("Ошибок нет."));
    assert_eq!(
        test.window.query_all_by_label("Теория").count(),
        0,
        "теория — только у ошибок"
    );
}

#[test]
fn an_old_summary_does_not_stick_to_the_next_lesson() {
    let mut test = finished();
    test.arrive(vec![Event::Summary(Ok(summary()))]);
    assert!(test.shows("Уровни по метрам"));
    // следующий урок закончился, а отчёт у него не записался
    let mut next = finished_session();
    next["reportFile"] = Value::Null;
    test.state(
        status_with(json!({ "lesson": "probe-1", "session": "finished" })),
        next,
    );
    assert!(
        !test.shows("Уровни по метрам"),
        "уровни прошлого урока не показываем"
    );
    assert!(!test.shows_part("движений на пульте"));
    assert!(!test.shows("Отчёт в браузере"), "отчёта нет — и открывать нечего");
    assert!(
        !test.shows("Загружаю уровни и пульт в конце урока…"),
        "и ждать нечего"
    );
}
