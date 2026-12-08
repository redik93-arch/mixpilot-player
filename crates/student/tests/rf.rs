//! Тренажёр «Радиосистемы» в окне: площадки от программы, базы и передатчик, пульт, план зала,
//! звук, сохранение. Площадка — придуманный «Учебный зал» (`mixpilot_rf::pack::example`).

mod common;

use common::{home_status, lessons_event, scratch, signed_status, window, window_sized, Test};
use egui::accesskit::Toggled;
use egui::{Key, Modifiers, Pos2, Vec2};
use egui_kittest::kittest::{NodeT, Queryable};
use mixpilot_rf::pack::{example, factory_scene};
use mixpilot_rf::sound::{synth_voice, Song};
use mixpilot_rf::units::fmt_mhz_unit;
use mixpilot_student::link::{Event, Request};
use mixpilot_student::rf::song::Loaded;
use serde_json::Value;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

/// Ссылка на тренажёр на стартовом экране.
const LINK: &str = "Радиосистемы — тренажёр настройки радиомикрофонов ew 500 G3";
const WAITING: &str = "Жду площадки тренажёра от программы MixPilot…";

/// Окно дома на стартовом экране, размером `size`.
fn home(prefs: Option<PathBuf>, size: Vec2) -> Test {
    let mut test = window_sized(prefs, size, 1.0);
    test.hello(home_status(), Value::Null, Value::Null);
    assert_eq!(test.requests(), [Request::Lessons], "окно спросило уроки");
    test.arrive(vec![lessons_event()]);
    test
}

/// Открыть тренажёр со стартового экрана: окно спрашивает площадки, программа их присылает.
fn open(test: &mut Test) {
    test.click(LINK);
    assert_eq!(test.requests(), [Request::RfPack]);
    assert!(test.shows(WAITING));
    test.arrive(vec![Event::RfPack(Ok(example()))]);
    assert!(!test.shows(WAITING));
}

/// Окно с открытым тренажёром на ноутбуке.
fn trainer(prefs: Option<PathBuf>) -> Test {
    let mut test = home(prefs, Vec2::new(1280.0, 800.0));
    open(&mut test);
    test
}

/// Прокрутить окно к тому, что так подписано. Просьбу прокрутить egui выполняет только через кадр,
/// и место на экране меняется ещё кадром позже.
fn scroll_to(test: &mut Test, label: &str) {
    test.window.get_by_label(label).scroll_to_me();
    test.window.run_steps(4);
}

/// Нажата ли кнопка-переключатель (вкладка, MUTE, «Готовый комплект»).
fn on(test: &Test, label: &str) -> bool {
    test.window.get_by_label(label).accesskit_node().toggled() == Some(Toggled::True)
}

/// Значение фейдера или регулятора.
fn value(test: &Test, label: &str) -> f64 {
    test.window
        .get_by_label(label)
        .accesskit_node()
        .numeric_value()
        .unwrap_or_else(|| panic!("у «{label}» нет значения"))
}

#[test]
fn opens_in_the_window_with_the_pack_from_the_program() {
    let mut test = trainer(None);
    assert!(test.shows("Радиосистемы"));
    assert!(test.shows("Sennheiser ew 500 G3 · диапазон B (626–668 МГц) · Учебный зал"));
    assert!(test.shows_part("Рэк: четыре базы EM 500 G3"));
    assert!(test.shows("В руках"));
    assert!(test.shows("Зал: антенны и певцы"));
    assert!(test.shows_part("Пульт — входы 5–8"));
    assert!(test.shows_part("Проверка настройки"));
    assert!(test.shows("Что видит база 1"));
    // приборы «из коробки»: все четыре базы и передатчик в руках, первый певец
    for n in 1..=4 {
        assert!(test.shows(&format!("База {n}: SET")));
    }
    assert!(on(&test, "Первый"));
    assert!(test.shows("Передатчик: ON/OFF"));
    assert!(test.shows("Из коробки"));
    assert!(on(&test, "Из коробки"));
    assert!(!on(&test, "Готовый комплект"));
    // вступление закрывается
    assert!(test.shows_part("Как заниматься."));
    test.click("Понятно");
    assert!(!test.shows_part("Как заниматься."));
    // назад на первый экран
    test.click("← MixPilot");
    assert!(!test.shows_part("Рэк: четыре базы"));
    assert!(test.shows(LINK));
    // второй раз площадки спрашиваются заново
    test.click(LINK);
    assert_eq!(test.requests(), [Request::RfPack]);
}

#[test]
fn an_old_program_without_the_pack_leaves_the_page() {
    let mut test = home(None, Vec2::new(1280.0, 800.0));
    test.click(LINK);
    assert_eq!(test.requests(), [Request::RfPack]);
    test.arrive(vec![Event::RfPack(Err("ответ 404".into()))]);
    assert!(test.shows("Тренажёр не открылся"));
    assert!(test.shows_part("не прислала окну площадки тренажёра: ответ 404"));
    test.click("Открыть в браузере");
    assert_eq!(*test.opened.borrow(), ["http://127.0.0.1:3000/rf"]);
    test.click("Попробовать ещё раз");
    assert_eq!(test.requests(), [Request::RfPack]);
    assert!(test.shows(WAITING));
    test.arrive(vec![Event::RfPack(Ok(example()))]);
    assert!(test.shows_part("Рэк: четыре базы EM 500 G3"));
}

#[test]
fn an_empty_or_broken_pack_is_not_opened() {
    let mut test = home(None, Vec2::new(1280.0, 800.0));
    test.click(LINK);
    test.requests();
    let mut empty = example();
    empty.ready.clear();
    test.arrive(vec![Event::RfPack(Ok(empty))]);
    assert!(test.shows_part("в программе MixPilot нет площадок тренажёра"));
    test.click("Попробовать ещё раз");
    test.requests();
    let mut broken = example();
    broken.ready[0].txs.pop();
    test.arrive(vec![Event::RfPack(Ok(broken))]);
    assert!(test.shows_part("площадка тренажёра не та: баз 4, передатчиков 3"));
}

#[test]
fn receiver_menu_and_sync_with_a_transmitter() {
    let mut test = trainer(None);
    test.click("Понятно");
    // ручка: нажать — меню, крутить — пункты
    test.click("База 1: SET");
    assert!(test.shows_part("Squelch: порог шумоподавителя"));
    test.click("База 1: ▶");
    assert!(test.shows_part("Easy Setup: поиск свободных частот"));
    test.click("База 1: SET");
    assert!(test.shows_part("Reset List: забыть результат сканирования"));
    for _ in 0..3 {
        test.click("База 1: ▶");
    }
    assert!(test.shows_part("Sync: передать частоту, имя и pilot"));
    test.click("База 1: SET");
    assert!(test.shows("Sync: какой передатчик поднесли к базе 1?"));
    // «из коробки» все передатчики на одной частоте
    let scene = factory_scene(&example().ready[0]);
    let second = format!("Второй · {}", fmt_mhz_unit(scene.txs[1].freq_mhz));
    test.click(&second);
    assert!(!test.shows("Sync: какой передатчик поднесли к базе 1?"));
    // база передала имя: оно на дисплее и в подписи базы, передатчик — в руках
    assert!(on(&test, "Второй"));
    assert!(!on(&test, "Первый"));
    // ESC выходит из меню
    test.click("База 1: ESC");
    test.click("База 1: ESC");
    assert!(!test.shows_part("Sync: передать частоту"));
    assert!(!test.shows_part("Easy Setup: поиск"));
}

#[test]
fn sync_can_be_cancelled() {
    let mut test = trainer(None);
    test.click("Понятно");
    test.click("База 2: SET");
    test.click("База 2: ▶");
    test.click("База 2: SET");
    for _ in 0..3 {
        test.click("База 2: ▶");
    }
    test.click("База 2: SET");
    assert!(test.shows("Sync: какой передатчик поднесли к базе 2?"));
    test.click("отмена");
    assert!(!test.shows("Sync: какой передатчик поднесли к базе 2?"));
    // в руках — тот же первый певец
    assert!(on(&test, "Первый"));
}

#[test]
fn keys_go_to_the_receiver_that_was_clicked() {
    let mut test = trainer(None);
    test.click("Понятно");
    test.click("База 2: ESC");
    test.key(Modifiers::NONE, Key::Enter);
    assert!(test.shows_part("Squelch: порог шумоподавителя"));
    test.key(Modifiers::NONE, Key::ArrowRight);
    assert!(test.shows_part("Easy Setup: поиск свободных частот"));
    test.key(Modifiers::NONE, Key::Escape);
    assert!(!test.shows_part("Easy Setup: поиск"));
    assert!(!test.shows_part("Squelch: порог"));
    // щелчок мимо приборов отпускает клавиатуру
    test.click("Что видит база 2");
    test.key(Modifiers::NONE, Key::Enter);
    assert!(!test.shows_part("Squelch: порог"));
}

#[test]
fn transmitter_in_hand_switches_off_and_on() {
    let mut test = trainer(None);
    test.click("Понятно");
    test.click("Третий");
    assert!(on(&test, "Третий"));
    // ON/OFF у включённого передатчика надо держать: короткое нажатие только выходит из меню
    let button = test.window.get_by_label("Передатчик: ON/OFF").rect().center();
    let at = |pressed| egui::Event::PointerButton {
        pos: button,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    test.window.event(egui::Event::PointerMoved(button));
    test.window.step();
    test.window.event(at(true));
    test.window.step();
    // удержание меряется по часам, а не по кадрам: 1,2 с
    std::thread::sleep(Duration::from_millis(1400));
    test.window.step();
    test.window.event(at(false));
    test.window.run_steps(3);
    assert!(on(&test, "Третий · выкл"));
    assert!(test.shows_part("Передатчик выключен. ON/OFF — включить."));
    test.click("Передатчик: ON/OFF");
    assert!(on(&test, "Третий"));
}

#[test]
fn desk_mutes_and_faders() {
    let mut test = trainer(None);
    test.click("Понятно");
    assert!(!on(&test, "MUTE входа 5"));
    test.click("MUTE входа 5");
    assert!(on(&test, "MUTE входа 5"));
    assert!(!on(&test, "MUTE входа 6"));
    test.click("SOLO входа 7");
    assert!(on(&test, "SOLO входа 7"));
    test.click("MUTE музыки");
    assert!(on(&test, "MUTE музыки"));
    // фейдер: нажали на дорожке — ручка там; двойной щелчок — 0 дБ
    assert_eq!(value(&test, "фейдер входа 5"), 0.0);
    scroll_to(&mut test, "фейдер входа 5");
    let rect = test.window.get_by_label("фейдер входа 5").rect();
    let near_top = Pos2::new(rect.center().x, rect.top() + rect.height() * 0.1);
    test.press(near_top);
    assert_eq!(value(&test, "фейдер входа 5"), 3.0);
    test.double_click(near_top);
    assert_eq!(value(&test, "фейдер входа 5"), 0.0);
    assert_eq!(value(&test, "мастер"), -6.0);
}

#[test]
fn sound_loads_the_voices_and_plays() {
    let mut test = trainer(None);
    test.click("Понятно");
    assert!(test.shows("записи для тренажёра нет — поёт синтезатор"));
    test.click("▶ Звук");
    let requests = test.requests();
    let [Request::RfSong(ask)] = requests.as_slice() else {
        panic!("окно не спросило голоса: {requests:?}");
    };
    assert_eq!(ask.recording, None);
    assert_eq!(ask.order, ["one", "two", "three", "four"]);
    assert!(test.shows("Загружаю…"));
    test.arrive(vec![Event::RfSongProgress(1, 4)]);
    assert!(test.shows("Загружаю… 1/4"));
    let song = Song {
        rate: ask.rate,
        order: ask.order.clone(),
        voices: (0..4).map(|i| synth_voice(ask.rate, i, 1.0)).collect(),
        music: Vec::new(),
    };
    test.arrive(vec![Event::RfSong(Loaded {
        song: Arc::new(song),
        synth: 4,
        detail: None,
    })]);
    assert!(test.shows("■ Звук"));
    assert!(test.shows("записи для тренажёра нет — поёт синтезатор"));
    test.click("■ Звук");
    assert!(test.shows("▶ Звук"));
    // второй раз голоса уже есть: звук сразу, без загрузки
    test.click("▶ Звук");
    assert_eq!(test.requests(), Vec::<Request>::new());
    assert!(test.shows("■ Звук"));
    // назад на первый экран — звук выключается вместе с тренажёром
    test.click("← MixPilot");
    assert!(!test.shows("■ Звук"));
}

#[test]
fn restart_asks_first_and_the_bench_is_kept_between_launches() {
    let dir = scratch("rf-saves");
    let prefs = dir.join("student.json");
    let mut test = trainer(Some(prefs.clone()));
    test.click("Понятно");
    test.click("Готовый комплект");
    assert!(
        test.shows("Начать заново «Готовый комплект» — Учебный зал? Текущие настройки приборов сбросятся.")
    );
    test.click("Нет");
    assert!(!test.shows_part("Начать заново «Готовый комплект»"));
    assert!(on(&test, "Из коробки"));
    test.click("Готовый комплект");
    test.click("Да, начать");
    assert!(on(&test, "Готовый комплект"));
    assert!(!on(&test, "Из коробки"));
    // в готовом комплекте у баз имена певцов
    assert!(test.shows_part("База 1 · ONE → вход 5 пульта"));
    test.click("MUTE входа 6");
    // площадка записывается через полсекунды после правки (по часам)
    std::thread::sleep(Duration::from_millis(700));
    test.window.run_steps(2);
    let saved: Value = serde_json::from_str(&std::fs::read_to_string(dir.join("rf.json")).unwrap()).unwrap();
    assert_eq!(saved["start"], "ready");
    assert_eq!(saved["venue"], "example");
    assert_eq!(saved["intro"], false);
    assert_eq!(saved["desk"]["mute"]["rx-two"], true);
    assert!(
        saved["scene"].get("venue").is_none(),
        "зал не сохраняется: его присылает программа"
    );
    drop(test);

    // новый запуск: тот же комплект, вступления нет
    let mut test = trainer(Some(prefs));
    assert!(on(&test, "Готовый комплект"));
    assert!(on(&test, "MUTE входа 6"));
    assert!(!test.shows_part("Как заниматься."));
    test.click("Из коробки");
    test.click("Да, начать");
    assert!(on(&test, "Из коробки"));
    assert!(test.shows_part("База 1 → вход 5 пульта"));
}

/// Где на плане точка зала (метры): поле вокруг зала — 0,7 м, как у страницы.
fn on_plan(test: &Test, x: f64, y: f64) -> Pos2 {
    let rect = test.window.get_by_label("План зала").rect();
    let k = rect.width() as f64 / (16.0 + 1.4);
    Pos2::new(
        rect.left() + ((x + 0.7) * k) as f32,
        rect.top() + ((y + 0.7) * k) as f32,
    )
}

#[test]
fn antennas_move_on_the_hall_plan() {
    let mut test = home(None, Vec2::new(1700.0, 1000.0));
    open(&mut test);
    test.click("Понятно");
    scroll_to(&mut test, "План зала");
    assert!(test.shows_part("Антенны и певцов можно таскать мышью"));
    // антенна A учебного зала — слева у сцены, на 3 м от стены
    let a = on_plan(&test, 3.0, 6.5);
    test.press(a);
    // под планом — свойства антенны
    assert!(test.shows("Кабель до рэка: 15 м"));
    assert!(test.shows("Высота: 2,5 м"));
    // на 2 м ближе к рэку — кабель короче
    let to = on_plan(&test, 5.0, 6.5);
    test.drag(a, to);
    assert!(test.shows("Кабель до рэка: 13 м"));
    // певца тоже можно взять: Первый стоит на сцене в 5 м от левой стены
    let singer = factory_scene(&example().ready[0]).performers[0].pos;
    test.press(on_plan(&test, singer.x, singer.y));
    assert!(!test.shows_part("Кабель до рэка"));
    assert!(test.shows_part("«Первый»: тащите кружок"));
}

/// Части экрана не выходят за край окна, и ни одна надпись не сжата в столбик по букве в строке
/// (так бывает с надписью, которой в ряду досталось несколько точек ширины).
fn fits(test: &Test, width: f32) {
    for label in [
        "План зала",
        "База 1: SET",
        "Передатчик: SET",
        "фейдер входа 8",
        "мастер",
    ] {
        let rect = test.window.get_by_label(label).rect();
        assert!(
            rect.right() <= width + 0.5,
            "«{label}» вылезает за край окна: {rect:?}"
        );
    }
    for node in test.window.query_all_by_role(egui::accesskit::Role::Label) {
        let rect = node.rect();
        let text = node
            .accesskit_node()
            .label()
            .or_else(|| node.accesskit_node().value());
        assert!(
            rect.height() < 200.0 && rect.right() <= width + 0.5,
            "надпись {text:?} на {rect:?} — не помещается"
        );
    }
}

#[test]
fn layouts_for_wide_laptop_and_narrow_windows() {
    for (size, name) in [
        (Vec2::new(1700.0, 1000.0), "широкое"),
        (Vec2::new(1280.0, 800.0), "ноутбук"),
        (Vec2::new(900.0, 800.0), "узкое"),
    ] {
        let mut test = home(None, size);
        open(&mut test);
        assert!(test.shows_part("Рэк: четыре базы"), "{name}");
        assert!(test.shows("Что видит база 1"), "{name}");
        fits(&test, size.x);
    }
}

#[test]
fn signing_out_closes_the_trainer() {
    let mut test = window(None);
    test.hello(
        signed_status(Some(("u-1", "Аня Смирнова"))),
        Value::Null,
        Value::Null,
    );
    test.requests();
    test.arrive(vec![lessons_event()]);
    open(&mut test);
    assert!(test.shows_part("Рэк: четыре базы"));
    test.state(signed_status(None), Value::Null);
    assert!(!test.shows_part("Рэк: четыре базы"));
}

/// Знаки из строк экрана тренажёра, которых нет в шрифтах окна (файл:строка и знак). Шрифты те же,
/// что у окна на компьютере ученика, — чего нет в тесте, того нет и там (вместо знака — квадратик).
fn missing_glyphs(test: &Test) -> Vec<String> {
    // экран тренажёра и модель: надписи дисплеев, меню приборов и пункты проверки — оттуда
    let crate_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut files: Vec<_> = [crate_dir.join("src/rf"), crate_dir.join("../rf/src")]
        .iter()
        .flat_map(|dir| std::fs::read_dir(dir).unwrap())
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|x| x == "rs"))
        .collect();
    files.sort();
    let fonts = [egui::FontId::proportional(12.0), mixpilot_ui::theme::strong(12.0)];
    let mut missing = Vec::new();
    for file in files {
        let text = std::fs::read_to_string(&file).unwrap();
        let mut in_tests = false;
        for (n, line) in text.lines().enumerate() {
            // тесты модуля рисовать нечего
            if line.trim_start().starts_with("#[cfg(test)]") {
                in_tests = true;
            }
            if in_tests {
                break;
            }
            let code = line.split("//").next().unwrap_or("");
            // строки в кавычках этой строки кода
            let mut inside = false;
            let mut escaped = false;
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
                if c.is_ascii() || c.is_whitespace() {
                    continue;
                }
                for font in &fonts {
                    if !test.window.ctx.fonts_mut(|f| f.has_glyph(font, c)) {
                        missing.push(format!(
                            "{}:{} «{c}» U+{:04X} ({:?})",
                            file.file_name().unwrap().to_string_lossy(),
                            n + 1,
                            c as u32,
                            font.family
                        ));
                    }
                }
            }
        }
    }
    missing
}

#[test]
fn every_symbol_of_the_screen_is_in_the_fonts() {
    let test = window(None);
    let missing = missing_glyphs(&test);
    assert!(missing.is_empty(), "нет в шрифтах окна:\n{}", missing.join("\n"));
}
