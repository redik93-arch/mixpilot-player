//! Окно ученика целиком: экраны по состоянию программы и команды, которые окно ей отправляет.
//! Программу играет сам тест (`common::Fake`), кадры считаются в памяти, видеокарта не нужна.

mod common;

use common::{
    at_start, home_status, in_lesson, lesson, lessons_event, scratch, session, status_with, window,
};
use egui::accesskit::Role;
use egui::{Key, Modifiers, Pos2};
use egui_kittest::kittest::{NodeT, Queryable};
use mixpilot_student::link::{Event, Request};
use mixpilot_student::model::Setting;
use mixpilot_student::prefs::{Prefs, Regime, StartState};
use serde_json::{json, Value};

#[test]
fn waits_for_the_program_then_offers_the_modes() {
    let mut test = window(None);
    assert!(test.shows("Связываемся с программой MixPilot…"));
    assert!(test.shows("связь: нет"));
    test.arrive(vec![Event::Link(true)]);
    assert!(test.shows("Получаем состояние программы…"));
    assert!(test.shows("связь: в порядке"));
    test.state(
        json!({ "mode": null, "modes": ["stand", "home", "editor"], "homeSound": "browser" }),
        Value::Null,
    );
    assert!(test.shows("Как занимаемся сегодня?"));
    assert!(test.shows("режим не выбран"));
    assert!(test.shows("Звукооператор: Со стендом"));
    assert!(test.shows("Звукоредактор: Монтаж, запись и сведение в REAPER"));
    test.click("Звукооператор: Дома, без пульта");
    assert_eq!(test.requests(), [Request::Mode(Some("home".into()))]);
    // пока программа сохраняет выбор, второй щелчок ничего не делает
    test.click("Звукооператор: Со стендом");
    assert_eq!(test.requests(), Vec::<Request>::new());
    test.arrive(vec![Event::Saved(Ok(()))]);
    // тренажёр радиосистем — свой экран окна: площадки спрашиваются у программы
    test.click("Радиосистемы: Настройка радиомикрофонов");
    assert_eq!(test.requests(), [Request::RfPack]);
    assert!(test.shows("Жду площадки тренажёра от программы MixPilot…"));
    assert!(test.opened.borrow().is_empty());
    test.click("← MixPilot");
    // выбор звука для дома: окну нужна своя программа. Выборы проверочного срока — в свёрнутом
    // «Дополнительно» под карточками
    assert!(!test.shows("Своя программа MixPilot"));
    test.click("Дополнительно: проверочный срок");
    test.click("Своя программа MixPilot");
    assert_eq!(
        test.requests(),
        [Request::Setting(Setting::HomeSound, "native".into())]
    );
}

/// Выбран ли этот кружок выбора.
fn checked(test: &common::Test, label: &str) -> bool {
    test.window.get_by_label(label).accesskit_node().toggled() == Some(egui::accesskit::Toggled::True)
}

#[test]
fn the_first_screen_has_the_choices_of_the_page() {
    let mut test = window(None);
    test.hello(
        json!({
            "mode": null, "modes": ["stand", "home", "editor"],
            "homeSound": "native", "standPlayer": "reaper", "editorApp": "native"
        }),
        Value::Null,
        Value::Null,
    );
    // как на первом экране страницы ученика: плеер стенда, звук дома, редактор курса — в свёрнутом
    // «Дополнительно» под карточками режимов
    assert!(!test.shows("На стенде записи играет"));
    test.click("Дополнительно: проверочный срок");
    assert!(test.shows("На стенде записи играет"));
    assert!(test.shows("Дома звук считает"));
    assert!(test.shows("В курсе «Звукоредактор» работаем"));
    assert!(checked(&test, "REAPER"));
    assert!(checked(&test, "Своя программа MixPilot"));
    assert!(checked(&test, "В MixPilot Studio"));
    assert!(test.shows("Звукоредактор: Монтаж, запись и сведение"));
    assert!(test.shows("В MixPilot Studio: задание, проверки и подсказки прямо в окне редактора."));

    // выбор виден сразу, пока программа его сохраняет; второй выбор ждёт, пока она не ответит
    test.click("Свой плеер MixPilot, без REAPER");
    assert_eq!(
        test.requests(),
        [Request::Setting(Setting::StandPlayer, "native".into())]
    );
    assert!(checked(&test, "Свой плеер MixPilot, без REAPER"));
    test.click("В REAPER");
    assert_eq!(test.requests(), Vec::<Request>::new());
    test.arrive(vec![Event::Saved(Ok(()))]);
    test.state(
        json!({
            "mode": null, "modes": ["stand", "home", "editor"],
            "homeSound": "native", "standPlayer": "native", "editorApp": "native"
        }),
        Value::Null,
    );
    assert!(checked(&test, "Свой плеер MixPilot, без REAPER"));

    // щелчок по пояснению тоже выбирает, карточка курса сразу говорит про REAPER
    test.click("как раньше: MixPilot запускает REAPER и следит за проектом");
    assert_eq!(
        test.requests(),
        [Request::Setting(Setting::EditorApp, "reaper".into())]
    );
    assert!(test.shows("Звукоредактор: Монтаж, запись и сведение в REAPER"));
    // программа не сохранила: выбор возвращается к её состоянию, причина видна
    test.arrive(vec![Event::Saved(Err(
        "идёт урок — закончи его, потом меняй, в чём работать".into(),
    ))]);
    assert!(checked(&test, "В MixPilot Studio"));
    assert!(test.shows("Звукоредактор: Монтаж, запись и сведение"));
    assert!(test.shows_part("идёт урок"));
}

#[test]
fn the_first_screen_shows_choices_only_for_installed_modes() {
    let mut test = window(None);
    test.hello(
        json!({ "mode": null, "modes": ["home"], "homeSound": "native" }),
        Value::Null,
        Value::Null,
    );
    test.click("Дополнительно: проверочный срок");
    assert!(test.shows("Дома звук считает"));
    assert!(!test.shows("На стенде записи играет"));
    assert!(!test.shows("В курсе «Звукоредактор» работаем"));
}

#[test]
fn starts_a_lesson_at_home_and_remembers_the_name() {
    let dir = scratch("start");
    let file = dir.join("student.json");
    let mut test = at_start(Some(file.clone()));
    assert!(test.shows_part("Своя программа MixPilot · Динамики (Realtek)"));
    assert!(test.shows("звук: в порядке"));
    assert!(test.shows("пульт (виртуальный): в порядке"));
    // версия программы — во всплывающем окошке над точками состояния
    assert!(!test.shows_part("MixPilot 0.9.0"));
    test.window.get_by_label("связь: в порядке").hover();
    test.window.run_steps(4);
    assert!(test.shows_part("MixPilot 0.9.0 · окно "));
    // урок выбран сам: первый, в котором нет ошибки
    assert_eq!(test.window.state().form().lesson, "probe-1");
    assert!(
        test.window
            .get_by_label("Начать урок")
            .accesskit_node()
            .is_disabled(),
        "без имени не начать"
    );
    test.type_in("Аня Смирнова");
    test.click("Как есть");
    test.click("Начать урок");
    assert_eq!(
        test.sent(),
        [json!({ "type": "start", "lessonId": "probe-1", "student": "Аня Смирнова", "startState": "keep" })]
    );
    assert!(test.shows("Открываем проект…"));
    assert_eq!(
        Prefs::load(&file),
        Prefs {
            student: "Аня Смирнова".into(),
            start_state: StartState::Keep,
            calib_ms: 0,
            regime: Regime::Learn,
            last_mode: String::new(),
        }
    );
    // программа открыла урок: экран урока
    test.message(json!({ "type": "lesson", "lesson": lesson() }));
    test.state(
        status_with(json!({ "lesson": "probe-1", "session": "running" })),
        session("running", 0, 0.0),
    );
    // путь в верхней строке: ученик › урок
    assert!(test.shows_some("Аня") && test.shows_some("Пробный урок: громкость и баланс"));
    assert!(test.shows("Голос над музыкой"));
    assert!(test.shows("Полоса урока"));

    // в следующий раз имя уже набрано
    let again = at_start(Some(file));
    assert_eq!(again.window.state().form().student, "Аня Смирнова");
    assert_eq!(again.window.state().form().start_state, StartState::Keep);
}

#[test]
fn a_lesson_with_an_error_cannot_be_chosen() {
    let mut test = at_start(None);
    test.window.get_by_role(Role::ComboBox).click();
    test.window.run_steps(3);
    assert!(test.shows("Пробный урок: реверберация"));
    let broken = test.window.get_by_label("Урок с ошибкой — ошибка в уроке");
    assert!(broken.accesskit_node().is_disabled());
    assert!(
        test.window.query_by_label("Монтаж").is_none(),
        "урок звукоредактора не для этого окна"
    );
    test.click("Пробный урок: реверберация");
    assert_eq!(test.window.state().form().lesson, "probe-2");
}

#[test]
fn sound_in_the_browser_must_be_switched_first() {
    let mut test = window(None);
    test.hello(
        status_with(json!({ "homeSound": "browser" })),
        Value::Null,
        Value::Null,
    );
    test.arrive(vec![lessons_event()]);
    assert!(test.shows("звук (браузер): внимание"));
    test.type_in("Аня");
    assert!(
        test.window
            .get_by_label("Начать урок")
            .accesskit_node()
            .is_disabled(),
        "со звуком в браузере окно урок не начинает"
    );
    test.requests();
    test.click("Считать своей программой");
    assert_eq!(
        test.requests(),
        [Request::Setting(Setting::HomeSound, "native".into())]
    );
    test.arrive(vec![Event::Saved(Ok(()))]);
    test.state(home_status(), Value::Null);
    assert!(!test
        .window
        .get_by_label("Начать урок")
        .accesskit_node()
        .is_disabled());
    assert!(test.window.query_by_label("Считать своей программой").is_none());
}

#[test]
fn a_failed_switch_is_explained() {
    let mut test = window(None);
    test.hello(
        status_with(json!({ "homeSound": "browser" })),
        Value::Null,
        Value::Null,
    );
    test.click("Считать своей программой");
    test.arrive(vec![Event::Saved(
        Err("нельзя менять звук во время урока".into()),
    )]);
    assert!(test.shows("нельзя менять звук во время урока"));
    // щелчок по сообщению закрывает его
    test.click("нельзя менять звук во время урока");
    assert!(!test.shows("нельзя менять звук во время урока"));
    assert!(test.shows("Считать своей программой"), "звук остался в браузере");
}

#[test]
fn the_step_and_its_checks() {
    let mut test = in_lesson(1, 52.0);
    assert!(test.shows("Шаг 2 из 3 · 0:40–1:30"));
    assert!(test.shows(" · попытка 2"));
    assert!(test.shows("Баланс"));
    assert!(test.shows("Сведи музыку под голос: голос впереди, музыка вокруг."));
    assert!(test.shows("Музыка не громче голоса: не выполнено"));
    assert!(test.shows("Бас не гудит: проверяется"));
    assert!(test.shows(" · мягкая"));
    assert_eq!(test.window.get_all_by_label("−10…−4 дБ · −6,5 дБ").count(), 2);
    assert!(test.shows("Дальше: Пространство с 1:40"));
    // проверки чужих шагов здесь не видны
    assert!(!test.shows("Голос слышен: выполнено"));
    test.click("Теория");
    assert_eq!(
        test.requests(),
        [Request::Theory {
            lesson: "probe-1".into(),
            file: "баланс.md".into()
        }]
    );
    assert!(test.shows("Загружаю…"));
    test.arrive(vec![Event::Theory(Ok(
        "# Как свести баланс\n\nГолос **впереди**, музыка за ним.".into(),
    ))]);
    assert!(test.shows("Как свести баланс"));
    assert!(test.shows_part("музыка за ним."));
    test.click("Закрыть");
    assert!(!test.shows("Как свести баланс"), "теория закрылась");
    assert!(!test.shows_part("музыка за ним."));
    assert!(test.shows("Теория"), "ссылка на теорию осталась у проверки");
}

#[test]
fn the_mixer_is_one_click_away() {
    // пульта урока от программы нет: пульт — страница /mixer
    let mut test = in_lesson(1, 52.0);
    assert!(test.shows("Пульт урока — на странице /mixer"));
    test.click("Открыть пульт в браузере");
    assert_eq!(*test.opened.borrow(), ["http://127.0.0.1:3000/mixer"]);
}

#[test]
fn between_steps_and_after_the_lesson() {
    let mut test = in_lesson(-1, 95.0);
    assert!(test.shows("Между шагами"));
    assert!(test.shows("Позиция 1:35 — вне шагов урока."));
    assert!(test.shows("Дальше: Пространство с 1:40"));
    let before = in_lesson(-1, 0.0);
    assert!(before.shows("Ждём начала"));
    let after = in_lesson(-1, 160.0);
    assert!(after.shows("Все шаги позади"));
    assert!(!after.shows_part("Дальше:"));
    // запись доиграла: подсказка, что делать дальше
    let mut at_end = session("running", -1, 180.0);
    at_end["atEnd"] = json!(true);
    test.state(
        status_with(json!({ "lesson": "probe-1", "session": "running" })),
        at_end,
    );
    assert!(test.shows("Запись закончилась."));
}

#[test]
fn before_the_first_start_the_window_explains_what_to_do() {
    let mut test = window(None);
    let mut fresh = session("running", -1, 0.0);
    fresh["everPlayed"] = json!(false);
    test.hello(
        status_with(json!({ "lesson": "probe-1", "session": "running" })),
        lesson(),
        fresh,
    );
    assert!(test.shows("Пульт в стартовом состоянии."));
    test.click("Открыть пульт в браузере");
    assert_eq!(*test.opened.borrow(), ["http://127.0.0.1:3000/mixer"]);
    test.window.get_all_by_label("Старт").next().unwrap().click();
    test.window.run_steps(3);
    assert_eq!(test.sent(), [json!({ "type": "transport", "action": "play" })]);
}

#[test]
fn transport_buttons_and_keys() {
    let mut test = in_lesson(1, 52.0);
    test.click("Старт");
    assert_eq!(test.sent(), [json!({ "type": "transport", "action": "play" })]);
    // программа ответила, что играет: та же кнопка теперь «Стоп», пробел — тоже стоп
    test.state(
        status_with(json!({ "lesson": "probe-1", "session": "running", "playing": true })),
        session("running", 1, 52.0),
    );
    test.message(json!({ "type": "pos", "pos": 52.0, "play": false }));
    assert!(test.shows("Стоп"));
    test.key(Modifiers::NONE, Key::Space);
    assert_eq!(test.sent(), [json!({ "type": "transport", "action": "stop" })]);
    test.key(Modifiers::NONE, Key::ArrowRight);
    test.key(Modifiers::SHIFT, Key::ArrowLeft);
    assert_eq!(
        test.sent(),
        [
            json!({ "type": "transport", "action": "seek", "pos": 57.0 }),
            json!({ "type": "transport", "action": "seek", "pos": 22.0 }),
        ]
    );
    // соседние шаги: вперёд — к началу следующего, назад — к началу этого (играет дольше 3 с)
    test.key(Modifiers::NONE, Key::PageDown);
    test.key(Modifiers::NONE, Key::PageUp);
    test.click("Следующий шаг");
    assert_eq!(
        test.sent(),
        [
            json!({ "type": "transport", "action": "seek", "pos": 100.0 }),
            json!({ "type": "transport", "action": "seek", "pos": 40.0 }),
            json!({ "type": "transport", "action": "seek", "pos": 100.0 }),
        ]
    );
    // в самом начале шага «назад» — к предыдущему шагу
    test.message(json!({ "type": "pos", "pos": 41.0, "play": false }));
    test.click("Предыдущий шаг");
    assert_eq!(
        test.sent(),
        [json!({ "type": "transport", "action": "seek", "pos": 0.0 })]
    );
    test.click("Закончить урок");
    assert_eq!(test.sent(), [json!({ "type": "finish" })]);
}

#[test]
fn a_click_on_the_bar_seeks_there() {
    let mut test = in_lesson(1, 52.0);
    let bar = test.window.get_by_label("Полоса урока").rect();
    // три четверти полосы: полоса кончается на 3:00
    let at = Pos2::new(bar.left() + bar.width() * 0.75, bar.center().y);
    test.press(at);
    let sent = test.sent();
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert_eq!(sent[0]["action"], "seek");
    let pos = sent[0]["pos"].as_f64().unwrap();
    assert!((pos - 135.0).abs() < 0.5, "{pos}");
}

#[test]
fn keys_do_nothing_while_typing_or_reading_theory() {
    let mut test = in_lesson(1, 52.0);
    test.click("Теория");
    test.requests();
    test.key(Modifiers::NONE, Key::Space);
    assert_eq!(test.sent(), Vec::<Value>::new(), "окно теории открыто");
}

#[test]
fn the_end_of_the_lesson() {
    let mut test = in_lesson(1, 52.0);
    let mut done = session("finished", -1, 180.0);
    done["checks"][3]["status"] = json!("warn");
    done["checks"][4]["status"] = json!("skipped");
    test.state(
        status_with(json!({ "lesson": "probe-1", "session": "finished" })),
        done,
    );
    assert!(test.shows("Урок закончен"));
    assert!(test.shows("выполнено: 2"));
    assert!(test.shows("не выполнено: 1"));
    assert!(test.shows("с замечанием: 1"));
    assert!(test.shows("1 пропущено, всего проверок 5"));
    assert!(test.shows_part("Отчёт и лог сохранены: C:\\ProgramData\\MixPilot\\students"));
    test.click("Отчёт в браузере");
    assert_eq!(*test.opened.borrow(), ["http://127.0.0.1:3000/api/report/latest"]);
    test.click("Новый урок");
    assert_eq!(test.sent(), [json!({ "type": "reset" })]);
}

#[test]
fn the_editor_course_is_in_the_window_too() {
    let mut test = window(None);
    test.hello(
        status_with(json!({ "mode": "editor", "home": false, "editor": true, "audio": null })),
        Value::Null,
        Value::Null,
    );
    assert!(test.shows("MixPilot · Звукоредактор"));
    assert!(
        !test.shows("пульт: в порядке"),
        "у курса «Звукоредактор» огонька пульта нет"
    );
    assert_eq!(test.requests(), [Request::Lessons], "страницу окно не просит");
    test.click("сменить режим");
    assert_eq!(test.requests(), [Request::Mode(None)]);
}

#[test]
fn a_program_error_stops_waiting() {
    let mut test = at_start(None);
    test.type_in("Аня");
    test.click("Начать урок");
    test.sent();
    assert!(test.shows("Открываем проект…"));
    test.message(json!({ "type": "error", "message": "урок не открылся: нет записи" }));
    assert!(test.shows("урок не открылся: нет записи"));
    assert!(test.shows("Начать урок"), "можно попробовать ещё раз");
}

#[test]
fn losing_the_link_and_getting_it_back() {
    let mut test = at_start(None);
    test.arrive(vec![Event::Link(false)]);
    assert!(test.shows("связь: нет"));
    assert!(test
        .window
        .get_by_label("Начать урок")
        .accesskit_node()
        .is_disabled());
    test.arrive(vec![Event::Link(true)]);
    test.window.run_steps(2);
    assert_eq!(test.requests(), [Request::Lessons], "уроки спрошены заново");
}

/// «Оформление» в строке состояния: светлая или тёмная тема. Выбор лежит в файле, общем с
/// MixPilot Studio, и окно подхватывает тему, которую выбрали в другом окне.
#[test]
fn the_look_is_chosen_in_the_status_bar_and_shared() {
    use mixpilot_ui::theme::{load_choice, save_choice, Choice};
    let file = scratch("look").join("theme.json");
    let mut test = window(None);
    test.window.state_mut().use_theme_file(Some(file.clone()));
    test.window.run_steps(2);
    assert_eq!(
        test.window.ctx.theme(),
        egui::Theme::Light,
        "пока тему не выбирали, окно светлое"
    );
    test.click("Оформление");
    assert!(test.shows("Как в системе"));
    test.click("Тёмная");
    assert_eq!(test.window.ctx.theme(), egui::Theme::Dark);
    assert_eq!(load_choice(&file), Choice::Dark);
    test.click("Оформление");
    test.click("Светлая");
    assert_eq!(test.window.ctx.theme(), egui::Theme::Light);
    assert_eq!(load_choice(&file), Choice::Light);
    test.click("Оформление");
    test.click("Тёмная");
    assert_eq!(test.window.ctx.theme(), egui::Theme::Dark);
    assert_eq!(load_choice(&file), Choice::Dark);
    // тему сменили в MixPilot Studio: окно перечитывает файл раз в секунду
    std::thread::sleep(std::time::Duration::from_millis(20));
    save_choice(&file, Choice::Light).unwrap();
    std::thread::sleep(std::time::Duration::from_millis(1100));
    test.window.run_steps(3);
    assert_eq!(test.window.ctx.theme(), egui::Theme::Light);
}
