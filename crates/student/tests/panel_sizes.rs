//! Панель канала, мастера и эффекта на обычных экранах: любая её страница помещается целиком, без
//! прокрутки, — и на ноутбуке 1920×1080 при 150 %, где видео, пульт на 13 каналов и кнопка
//! «Интерфейс Ui24R» оставляют ей мало высоты. Шаг урока с итогами проверок остаётся на виду.

mod common;

use common::{
    channel_detail, chorus_detail, fx_detail, master_detail, stage_lesson, stage_running, thirteen_channels,
    ui24_status, window_with_pages, with_sends, Test,
};
use egui::{Rect, Vec2};
use egui_kittest::kittest::Queryable;
use serde_json::{json, Value};

/// Окно во весь экран: сколько точек остаётся уроку, когда своё забрали масштаб, панель задач и
/// заголовок окна, — и сам масштаб.
type Screen = (Vec2, f32);

const SCREENS: [Screen; 7] = [
    LAPTOP,
    // 1920×1080 при 125 % и при 100 %
    (Vec2::new(1536.0, 793.0), 1.25),
    BIG,
    // 1366×768
    (Vec2::new(1366.0, 697.0), 1.0),
    // 1280×800 и 1920×1200 при 150 %
    (Vec2::new(1280.0, 729.0), 1.0),
    (Vec2::new(1280.0, 729.0), 1.5),
    // 2560×1440 при 150 %
    (Vec2::new(1707.0, 889.0), 1.5),
];
/// Ноутбук 1920×1080 при 150 %.
const LAPTOP: Screen = (Vec2::new(1280.0, 649.0), 1.5);
/// Экран 1920×1080.
const BIG: Screen = (Vec2::new(1920.0, 1009.0), 1.0);

const TABS: [&str; 5] = ["EQ", "Гейт", "Компрессор", "Де-эссер", "Посылы"];

/// Урок на 13 каналах идёт дома в окне `screen`, видео открыто.
fn lesson_in(screen: Screen) -> Test {
    let (mut test, _pages) = window_with_pages(screen.0, screen.1);
    let mut status = ui24_status("stage-1", 0);
    for key in [
        "mixerSetDb",
        "mixerDetail",
        "mixerDeesser",
        "mixerFx",
        "mixerMaster",
    ] {
        status[key] = json!(true);
    }
    let session = stage_running(0, 47.0);
    test.hello(status.clone(), stage_lesson(), session.clone());
    test.message(json!({
        "type": "state", "status": status, "session": session, "mirror": thirteen_channels(),
    }));
    test
}

/// Открыть панель: щёлкнуть по имени полосы `name` и получить её от программы.
fn open(test: &mut Test, name: &str, detail: Value) {
    test.click(name);
    test.message(detail);
    test.window.run_steps(3);
}

/// Эффекты урока: на сцене их обычно три, а бывает и четыре.
const EFFECTS: [&[(u32, &str)]; 3] = [
    &[(1, "Plate")],
    &[(1, "Plate"), (2, "Large Hall"), (4, "")],
    &[(1, "Plate"), (2, "Large Hall"), (3, "Ping Pong"), (4, "")],
];

const VOICE: &str = "Вокал 2: панель канала";
const MASTER: &str = "Мастер: панель мастера";
const EFFECT: &str = "FX1 · Plate: панель эффекта";

fn rect(test: &Test, label: &str) -> Rect {
    test.window.get_by_label(label).rect()
}

/// На сколько точек колесо мыши прокручивает панель: помещается целиком — ни на сколько.
fn scrolls_by(test: &mut Test) -> f32 {
    test.window.run_steps(3);
    let head = rect(test, "← К шагам урока");
    test.wheel(head.center(), -5.0);
    test.window.run_steps(4);
    head.top() - rect(test, "← К шагам урока").top()
}

/// Все страницы панели в окне `screen` помещаются.
fn every_page_fits(screen: Screen) {
    let mut test = lesson_in(screen);
    let fits = |test: &mut Test, page: &str| {
        let by = scrolls_by(test);
        // и доля точки показала бы полосу прокрутки
        assert!(by.abs() < 0.01, "{screen:?}: {page} прокручивается на {by}");
    };
    open(&mut test, VOICE, channel_detail(7));
    for tab in TABS {
        test.click(tab);
        fits(&mut test, tab);
    }
    for effects in EFFECTS {
        test.message(with_sends(channel_detail(7), effects));
        fits(&mut test, &format!("посылы на {} эффекта", effects.len()));
    }
    for linked in [true, false] {
        open(&mut test, MASTER, master_detail(linked));
        for tab in ["EQ", "Компрессор"] {
            test.click(tab);
            fits(&mut test, &format!("мастер, {tab}"));
        }
        test.click(MASTER);
    }
    open(&mut test, EFFECT, fx_detail(1, false));
    fits(&mut test, "реверб");
    test.message(fx_detail(1, true));
    fits(&mut test, "дилей");
    test.message(chorus_detail(1));
    fits(&mut test, "хорус");
}

#[test]
fn every_page_fits_a_common_screen() {
    for screen in SCREENS {
        every_page_fits(screen);
    }
}

/// Между обычными экранами дыр нет: окно пониже или повыше — шапка и вкладки перестраиваются без
/// прокрутки.
#[test]
fn every_page_fits_in_between() {
    for height in (620..=780).step_by(20) {
        every_page_fits((Vec2::new(1280.0, height as f32), 1.5));
    }
}

#[test]
fn on_a_laptop_the_step_stays_above_the_knobs() {
    let mut test = lesson_in(LAPTOP);
    open(&mut test, VOICE, channel_detail(7));
    // шаг и итоги проверок — в строке с «← К шагам урока», под ней канал и вкладки
    let back = rect(&test, "← К шагам урока");
    let step = rect(&test, "Шаг 1 из 7 · Настройка перед номером");
    let tab = rect(&test, "Компрессор");
    assert!(
        (step.center().y - back.center().y).abs() < 4.0,
        "{back:?} и {step:?}"
    );
    assert!(tab.top() > back.bottom(), "{back:?} и {tab:?}");
    // ручки EQ — под кривой, целиком над лентой урока
    let below = rect(&test, "Закончить урок").top();
    let curve = rect(&test, "Кривая EQ");
    for label in ["EQ: HPF", "Полоса 1: частота", "Полоса 1: Q", "EQ: LPF"] {
        let dial = rect(&test, label);
        assert!(
            dial.top() > curve.bottom() && dial.bottom() < below - 20.0,
            "{label} {dial:?}"
        );
    }
    // выключатель EQ не закрывает ручку LPF
    let (power, lpf) = (rect(&test, "EQ: вкл/выкл"), rect(&test, "LPF на кривой"));
    assert!(!power.intersects(lpf), "{power:?} и {lpf:?}");
    // ручки компрессора и гейта — в один ряд
    for (tab, first, last) in [
        ("Гейт", "Гейт: порог", "Гейт: восстановление"),
        ("Компрессор", "Компрессор: порог", "Компрессор: восстановление"),
    ] {
        test.click(tab);
        let (first, last) = (rect(&test, first), rect(&test, last));
        assert!(
            (first.top() - last.top()).abs() < 0.5,
            "{tab}: {first:?} и {last:?}"
        );
    }
    // у де-эссера ручки под экраном, рядом — пояснение
    test.click("Де-эссер");
    let screen = rect(&test, "График де-эссера");
    let dial = rect(&test, "Де-эссер: порог");
    assert!(
        screen.height() >= 80.0 && dial.top() > screen.bottom(),
        "{screen:?} и {dial:?}"
    );
    assert!(test.shows_part("Опускай порог, пока метр не покажет"));
}

/// Команды пульту с прошлого раза, без запросов самой панели.
fn commands(test: &Test) -> Vec<Value> {
    let ours = |c: &Value| {
        c["type"]
            .as_str()
            .is_some_and(|t| t.starts_with("mixer-") && t != "mixer-detail")
    };
    test.sent().into_iter().filter(ours).collect()
}

fn same_line(a: Rect, b: Rect) -> bool {
    (a.center().y - b.center().y).abs() < 6.0
}

/// На большом экране посыл — плашкой в две строки, а где три посыла так не помещаются, — в одну: имя,
/// фейдер, уровень и кнопки.
#[test]
fn the_sends_stand_in_one_line_each_on_a_laptop() {
    let effects = EFFECTS[1];
    let mut quiet = with_sends(channel_detail(7), effects);
    for send in quiet["units"]["sends"].as_array_mut().unwrap() {
        send["db"] = Value::Null;
    }
    for (size, line) in [(BIG, false), (LAPTOP, true)] {
        let mut test = lesson_in(size);
        open(&mut test, VOICE, quiet.clone());
        test.click("Посылы");
        let fader = |test: &Test, fx: u32| rect(test, &format!("FX{fx}: уровень"));
        let before = [1, 2, 4].map(|fx| fader(&test, fx));
        for (k, (fx, name)) in effects.iter().enumerate() {
            let title = if name.is_empty() {
                format!("FX{fx}")
            } else {
                format!("FX{fx} · {name}")
            };
            // то же имя стоит и на полосе эффекта внизу: нужное — в панели, у своего фейдера
            let near =
                |label: &egui_kittest::Node| (label.rect().center().y - before[k].center().y).abs() < 40.0;
            let title = test.window.get_all_by_label(&title).find(near).unwrap().rect();
            assert_eq!(
                same_line(title, before[k]),
                line,
                "{size:?}: {title:?} и {:?}",
                before[k]
            );
            let buttons = ["вкл/выкл", "после фейдера", "до фейдера"];
            let buttons = buttons.map(|what| rect(&test, &format!("FX{fx}: {what}")));
            assert!(before[k].width() >= 80.0, "{size:?}: {:?}", before[k]);
            assert!(before[k].right() < buttons[0].left(), "{size:?}: по порядку");
            assert!(
                buttons.iter().all(|button| same_line(*button, before[k])),
                "{size:?}"
            );
            assert!(
                k == 0 || before[k - 1].bottom() <= before[k].top() + 0.5,
                "{size:?}: {before:?}"
            );
        }
        // фейдер и кнопки работают
        commands(&test);
        test.press(before[1].center());
        let sent = commands(&test);
        let last = sent.last().unwrap();
        assert_eq!(last["key"], "i.6.fx.1.value");
        assert!((last["value"].as_f64().unwrap() - 0.5).abs() < 0.02, "{last}");
        test.click("FX4: до фейдера");
        assert_eq!(
            commands(&test),
            [json!({ "type": "mixer-set", "key": "i.6.fx.3.post", "value": 0.0 })]
        );
        // посылы открыли, а возвраты FX2 и FX4 закрыты: окно говорит об этом, и фейдеры в одну строку
        // остаются на местах
        assert!(!test.shows_part("на пульте закрыт"));
        test.message(with_sends(channel_detail(7), effects));
        test.window.run_steps(3);
        if line {
            assert!(test.shows("Возвраты FX2, FX4 на пульте закрыты: эффектов не слышно."));
            assert_eq!([1, 2, 4].map(|fx| fader(&test, fx)), before);
        } else {
            assert!(test.shows_part("Возврат FX2 на пульте закрыт"));
            assert!(test.shows_part("Возврат FX4 на пульте закрыт"));
        }
    }
}

/// Все доли такта дилея на ноутбуке стоят в один ряд: на второй ряд панели не хватило бы высоты.
#[test]
fn the_beat_fractions_of_the_delay_stand_in_one_row_on_a_laptop() {
    let mut test = lesson_in(LAPTOP);
    open(&mut test, EFFECT, fx_detail(1, true));
    let button = |test: &Test, name: &str| rect(test, &format!("FX1: доля такта {name}"));
    let (first, last) = (button(&test, "4/1"), button(&test, "1/32"));
    assert!(same_line(first, last), "{first:?} и {last:?}");
    assert!(
        first.width() >= 24.0 && first.height() >= 22.0,
        "мышью не промахнуться: {first:?}"
    );
    assert!(rect(&test, "FX1: TAP").bottom() <= first.top(), "{first:?}");
    commands(&test);
    test.click("FX1: доля такта 1/32");
    assert_eq!(
        commands(&test),
        [json!({ "type": "mixer-fx-ratio", "fx": 1, "ratio": "1/32" })]
    );
}

#[test]
fn the_row_under_the_title_moves_beside_it() {
    let sides = "Компрессор мастера: стороны L и R связаны";
    // на большом экране ряд — под заголовком, на ноутбуке — рядом
    for (size, beside) in [(BIG, false), (LAPTOP, true)] {
        let mut test = lesson_in(size);
        open(&mut test, MASTER, master_detail(false));
        test.click("Компрессор");
        let (tab, link) = (rect(&test, "Компрессор"), rect(&test, sides));
        assert_eq!(same_line(tab, link), beside, "{size:?}: {tab:?} и {link:?}");
        let right = rect(&test, "R");
        assert!(link.right() < right.left(), "{size:?}: по порядку");
        assert!(
            !beside || right.right() < rect(&test, "EQ").left(),
            "{size:?}: не на вкладках"
        );
        // ряд работает и там
        test.click("R");
        commands(&test);
        test.click(sides);
        assert_eq!(
            commands(&test),
            [json!({ "type": "mixer-set", "key": "m.dyn.linked", "value": 1.0 })],
            "{size:?}"
        );

        open(&mut test, EFFECT, fx_detail(1, false));
        let back = rect(&test, "← К шагам урока");
        let (kind, preset) = (rect(&test, "дилей"), rect(&test, "FX1: пресет"));
        assert!(same_line(kind, preset) && kind.right() < preset.left());
        let title = if beside {
            "FX1"
        } else {
            "FX1 · реверб · Зал"
        };
        let title = rect(&test, title);
        assert_eq!(same_line(title, kind), beside, "{size:?}: {title:?} и {kind:?}");
        assert!(title.top() >= back.bottom(), "{size:?}");
        commands(&test);
        test.click("дилей");
        assert_eq!(
            commands(&test),
            [json!({ "type": "mixer-fx-type", "fx": 1, "kind": 1 })],
            "{size:?}"
        );
    }
}

#[test]
fn hpf_and_lpf_of_the_master_stand_abreast_by_a_low_screen() {
    for (size, abreast) in [(BIG, false), (LAPTOP, true)] {
        let mut test = lesson_in(size);
        open(&mut test, MASTER, master_detail(true));
        let screen = rect(&test, "EQ мастера");
        let (hpf, lpf) = (rect(&test, "EQ мастера: HPF"), rect(&test, "EQ мастера: LPF"));
        assert!(
            screen.right() < hpf.left() && screen.height() >= 70.0,
            "{size:?}: {screen:?}"
        );
        assert_eq!(
            (hpf.top() - lpf.top()).abs() < 0.5,
            abreast,
            "{size:?}: {hpf:?} и {lpf:?}"
        );
        if abreast {
            assert!(hpf.right() <= lpf.left() + 0.5, "{hpf:?} и {lpf:?}");
        } else {
            assert!(hpf.bottom() <= lpf.top() + 0.5, "{hpf:?} и {lpf:?}");
        }
    }
}
