//! Два пальца на трекпаде Mac: вверх и вниз едут дорожки, вбок — время, щипок меняет масштаб. Мышь
//! работает, как работала.
//!
//! Окно получает те же события, какие macOS шлёт настоящему: касание, движение, конец и разгон.

mod common;

use common::field::{assert_near, lane, live_tall_window, rect, under, untouched, view};
use common::window::{move_to, right_click, send, Window};
use egui::{pos2, vec2, Event, Modifiers, MouseWheelSource, MouseWheelUnit, Pos2, Role, TouchPhase, Vec2};
use egui_kittest::kittest::Queryable;

const PLAIN: Modifiers = Modifiers::NONE;

fn touch(source: MouseWheelSource, phase: TouchPhase, by: Vec2, modifiers: Modifiers) -> Event {
    Event::MouseWheel {
        unit: MouseWheelUnit::Point,
        delta: by,
        phase,
        source,
        modifiers,
    }
}

/// Пальцы на трекпаде прошли `by` точек.
fn go(harness: &mut Window, by: Vec2) {
    send(
        harness,
        touch(MouseWheelSource::Trackpad, TouchPhase::Move, by, PLAIN),
    );
}

/// Указатель стоит в точке `at`, на трекпад легли два пальца.
fn down(harness: &mut Window, at: Pos2) {
    send(harness, Event::PointerMoved(at));
    send(
        harness,
        touch(MouseWheelSource::Trackpad, TouchPhase::Start, Vec2::ZERO, PLAIN),
    );
}

fn lift(harness: &mut Window) {
    send(
        harness,
        touch(MouseWheelSource::Trackpad, TouchPhase::End, Vec2::ZERO, PLAIN),
    );
}

/// Провести двумя пальцами: по одному движению из `moves` на кадр.
fn swipe(harness: &mut Window, at: Pos2, moves: &[Vec2]) {
    down(harness, at);
    for by in moves {
        go(harness, *by);
    }
    lift(harness);
}

/// Пальцы подняли с разгона: macOS шлёт движение дальше, само.
fn run(harness: &mut Window, moves: &[Vec2]) {
    let momentum = |phase, by| touch(MouseWheelSource::Momentum, phase, by, PLAIN);
    send(harness, momentum(TouchPhase::Start, Vec2::ZERO));
    for by in moves {
        send(harness, momentum(TouchPhase::Move, *by));
    }
    send(harness, momentum(TouchPhase::End, Vec2::ZERO));
}

/// Места ленты и её панелей: пальцы ведут поле над любым.
const FIELD: [&str; 7] = [
    "Лента дорожки 3",
    "Панель дорожки 3",
    "Ползунок громкости дорожки 2",
    "Линейка времени",
    "Ползунок громкости мастера",
    "Громкость мастера",
    "Прокрутка ленты",
];

#[test]
fn two_fingers_up_and_down_leaf_through_the_tracks() {
    let mut harness = live_tall_window("swipe-tracks");
    let before = untouched(&harness);
    let (shown, row) = (view(&harness), lane(&harness, 5).top());
    for label in FIELD {
        let at = rect(&harness, label).center();
        // прямо пальцы не идут никогда: их уводит то влево, то вправо
        swipe(
            &mut harness,
            at,
            &[
                vec2(1.0, -4.0),
                vec2(3.0, -13.0),
                vec2(-4.0, -20.0),
                vec2(6.0, -13.0),
            ],
        );
        assert_eq!(lane(&harness, 5).top(), row - 50.0, "над «{label}»");
        // подняли с разгона — дорожки доезжают сами
        run(
            &mut harness,
            &[vec2(3.0, -10.0), vec2(2.0, -6.0), vec2(1.0, -2.0)],
        );
        assert_eq!(lane(&harness, 5).top(), row - 68.0, "разгон над «{label}»");
        assert_eq!(view(&harness), shown, "время и масштаб стоят над «{label}»");
        // и обратно
        swipe(&mut harness, at, &[vec2(-2.0, 28.0), vec2(5.0, 40.0)]);
        assert_eq!(lane(&harness, 5).top(), row, "обратно над «{label}»");
        assert_eq!(view(&harness), shown, "обратно над «{label}»");
    }
    assert!(untouched(&harness) == before);
}

#[test]
fn two_fingers_sideways_move_the_time_and_do_not_zoom() {
    let mut harness = live_tall_window("swipe-time");
    let before = untouched(&harness);
    let row = lane(&harness, 5).top();
    for label in FIELD {
        let at = rect(&harness, label).center();
        swipe(
            &mut harness,
            at,
            &[
                vec2(-5.0, 1.0),
                vec2(-20.0, 5.0),
                vec2(-30.0, -8.0),
                vec2(-25.0, 9.0),
            ],
        );
        run(
            &mut harness,
            &[vec2(-12.0, 3.0), vec2(-6.0, 2.0), vec2(-2.0, 1.0)],
        );
        // сто точек по пятьдесят на секунду
        assert_near(view(&harness).left, 12.0);
        assert_eq!(lane(&harness, 5).top(), row, "дорожки стоят над «{label}»");
        swipe(&mut harness, at, &[vec2(40.0, -6.0), vec2(60.0, 11.0)]);
        assert_near(view(&harness).left, 10.0);
        assert_eq!(view(&harness).px_per_sec, 50.0, "масштаб стоит над «{label}»");
        assert_eq!(lane(&harness, 5).top(), row, "обратно над «{label}»");
    }
    assert!(untouched(&harness) == before);
}

#[test]
fn slanting_fingers_carry_the_field_like_a_sheet_of_paper() {
    let mut harness = live_tall_window("swipe-slant");
    let at = lane(&harness, 4).center();
    let (moment, row) = (under(&harness, at.x), lane(&harness, 4).top());
    swipe(&mut harness, at, &[vec2(-9.0, -8.0); 10]);
    assert_near(under(&harness, at.x - 90.0), moment);
    assert_eq!(lane(&harness, 4).top(), row - 80.0);
    // не отрывая пальцев: вбок, потом вниз — и дорожки пошли за ними, а время встало
    down(&mut harness, at);
    for _ in 0..12 {
        go(&mut harness, vec2(10.0, 1.0));
    }
    assert_near(under(&harness, at.x + 30.0), moment);
    assert_eq!(lane(&harness, 4).top(), row - 80.0);
    for _ in 0..30 {
        go(&mut harness, vec2(0.0, 2.0));
    }
    let left = view(&harness).left;
    assert!(lane(&harness, 4).top() > row - 50.0, "дорожки пошли вниз");
    go(&mut harness, vec2(0.0, 4.0));
    assert_eq!(view(&harness).left, left);
    lift(&mut harness);
}

#[test]
fn the_tracks_spring_back_at_their_edges() {
    let mut harness = live_tall_window("swipe-edges");
    let (shown, row) = (view(&harness), lane(&harness, 1).top());
    let at = lane(&harness, 3).center();
    // выше первой дорожки листать некуда: список поддаётся, но туже, и возвращается сам
    swipe(&mut harness, at, &[vec2(0.0, 20.0); 5]);
    let pulled = lane(&harness, 1).top() - row;
    assert!(
        pulled > 0.0 && pulled < 100.0,
        "первую дорожку оттянули на {pulled}"
    );
    harness.run_steps(60);
    assert_eq!(lane(&harness, 1).top(), row);
    // вниз — до последней дорожки и кнопки новой, и тоже не дальше
    for _ in 0..4 {
        swipe(&mut harness, at, &[vec2(0.0, -60.0); 5]);
    }
    harness.run_steps(60);
    let bar = rect(&harness, "Прокрутка ленты").top();
    let end = rect(&harness, "+ Новая дорожка").bottom();
    assert!(
        end < bar && end > bar - 40.0,
        "внизу кнопка новой дорожки: {end}, {bar}"
    );
    // над линейкой — до тех же краёв
    let ruler = rect(&harness, "Линейка времени").center();
    let last = lane(&harness, 10).top();
    swipe(&mut harness, ruler, &[vec2(0.0, -60.0); 5]);
    assert_eq!(lane(&harness, 10).top(), last);
    swipe(&mut harness, ruler, &[vec2(0.0, 300.0); 5]);
    assert_eq!(lane(&harness, 1).top(), row);
    assert_eq!(view(&harness), shown);
    // раньше начала проекта время не едет
    swipe(&mut harness, at, &[vec2(200.0, 0.0); 5]);
    assert_eq!(view(&harness).left, 0.0);
}

#[test]
fn the_pinch_zooms_around_the_pointer() {
    let mut harness = live_tall_window("swipe-pinch");
    let before = untouched(&harness);
    let row = lane(&harness, 5).top();
    let at = lane(&harness, 3).center() + vec2(130.0, 0.0);
    let moment = under(&harness, at.x);
    move_to(&mut harness, at);
    let pinch = |harness: &mut Window, by: f32| {
        for _ in 0..5 {
            send(harness, Event::Zoom(by));
        }
    };
    pinch(&mut harness, 1.1);
    assert_near(under(&harness, at.x), moment);
    let near = view(&harness).px_per_sec;
    assert!((near - 50.0 * 1.1_f64.powi(5)).abs() < 1e-3, "{near}");
    pinch(&mut harness, 1.0 / 1.1);
    assert_near(under(&harness, at.x), moment);
    assert!((view(&harness).px_per_sec - 50.0).abs() < 1e-3);
    // над панелями дорожек времени нет: масштаб меняется, как от клавиш и кнопок
    let panel = rect(&harness, "Панель дорожки 2").center();
    move_to(&mut harness, panel);
    pinch(&mut harness, 1.2);
    let near = view(&harness).px_per_sec;
    assert!((near - 50.0 * 1.2_f64.powi(5)).abs() < 1e-3, "{near}");
    assert_eq!(lane(&harness, 5).top(), row);
    assert!(untouched(&harness) == before);
}

/// С ⌥ над элементом пальцы крутят его громкость: ни пальцы, ни разгон после них поле не везут.
#[test]
fn the_field_stands_while_the_fingers_turn_the_gain() {
    let mut harness = live_tall_window("swipe-gain");
    let (shown, row) = (view(&harness), lane(&harness, 5).top());
    let gain = |harness: &Window| harness.state().editor.shown().tracks[0].items[0].gain_db;
    let at = lane(&harness, 1).center();
    let turned = |phase, by| touch(MouseWheelSource::Trackpad, phase, by, Modifiers::ALT);
    send(&mut harness, Event::PointerMoved(at));
    send(&mut harness, Event::ModifiersChanged(Modifiers::ALT));
    send(&mut harness, turned(TouchPhase::Start, Vec2::ZERO));
    for _ in 0..6 {
        send(&mut harness, turned(TouchPhase::Move, vec2(1.0, -20.0)));
    }
    assert!((gain(&harness) + 3.0).abs() < 0.2, "громкость {}", gain(&harness));
    let turned_to = gain(&harness);
    lift(&mut harness);
    send(&mut harness, Event::ModifiersChanged(PLAIN));
    run(&mut harness, &[vec2(0.0, -20.0); 12]);
    harness.run_steps(30);
    assert_eq!(gain(&harness), turned_to);
    assert_eq!(view(&harness), shown);
    assert_eq!(lane(&harness, 5).top(), row);
    // следующее движение без клавиши поле везёт
    swipe(&mut harness, at, &[vec2(0.0, -20.0); 2]);
    assert_eq!(lane(&harness, 5).top(), row - 40.0);
    assert_eq!(gain(&harness), turned_to);
}

/// С ⌘ пальцы меняют высоту дорожек: то, что под указателем, стоит, а время не едет, как бы криво их ни
/// вели. Разгон после них ничего не двигает.
#[test]
fn the_fingers_with_the_key_stretch_the_tracks() {
    let mut harness = live_tall_window("swipe-heights");
    let (shown, before) = (view(&harness), untouched(&harness));
    let height = |harness: &Window| harness.state().editor.heights().all();
    let was = height(&harness);
    let stretch = |phase, by| touch(MouseWheelSource::Trackpad, phase, by, Modifiers::COMMAND);
    for place in ["Лента дорожки 3", "Панель дорожки 3"] {
        let from = height(&harness);
        let at = lane(&harness, 3).center();
        let at = pos2(rect(&harness, place).center().x, at.y);
        send(&mut harness, Event::PointerMoved(at));
        send(&mut harness, Event::ModifiersChanged(Modifiers::COMMAND));
        harness.run_steps(6);
        send(&mut harness, stretch(TouchPhase::Start, Vec2::ZERO));
        for _ in 0..8 {
            send(&mut harness, stretch(TouchPhase::Move, vec2(0.0, 5.0)));
        }
        harness.run_steps(20);
        let grown = height(&harness);
        assert!(
            (grown / from - 0.2_f32.exp()).abs() < 0.001,
            "{place}: {from} → {grown}"
        );
        let middle = lane(&harness, 3).center().y;
        // высота дорожек — целое число точек, и место под указателем сходится с точностью до точки
        assert!((middle - at.y).abs() < 1.5, "{place}: {middle} вместо {}", at.y);
        lift(&mut harness);
        send(&mut harness, Event::ModifiersChanged(PLAIN));
        run(&mut harness, &[vec2(-3.0, 20.0); 12]);
        harness.run_steps(30);
        assert_eq!(height(&harness), grown);
        assert_eq!(lane(&harness, 3).center().y, middle);
    }
    assert!(height(&harness) > was * 1.4);

    // ⌘ нажали, когда пальцы уже ведут поле: оно встаёт, и дальше растут дорожки
    let from = height(&harness);
    let at = lane(&harness, 3).center();
    down(&mut harness, at);
    go(&mut harness, vec2(0.0, -10.0));
    go(&mut harness, vec2(0.0, 10.0));
    send(&mut harness, Event::ModifiersChanged(Modifiers::COMMAND));
    for _ in 0..8 {
        send(&mut harness, stretch(TouchPhase::Move, vec2(0.0, 5.0)));
    }
    harness.run_steps(20);
    let grown = height(&harness);
    assert!(
        (grown / from - 0.2_f32.exp()).abs() < 0.001,
        "на ходу: {from} → {grown}"
    );
    assert_eq!(view(&harness), shown);
    assert!(untouched(&harness) == before);
}

/// Дорожки ещё едут с разгона, а человек уже нажал ⌘Z: высота от этого не меняется.
#[test]
fn the_run_does_not_stretch_the_tracks_when_the_key_comes_late() {
    let mut harness = live_tall_window("swipe-late-key");
    let height = harness.state().editor.heights().all();
    let row = lane(&harness, 5).top();
    let at = lane(&harness, 3).center();
    swipe(&mut harness, at, &[vec2(0.0, -20.0); 3]);
    let momentum = |phase, modifiers| touch(MouseWheelSource::Momentum, phase, vec2(0.0, -15.0), modifiers);
    send(&mut harness, momentum(TouchPhase::Start, PLAIN));
    send(&mut harness, momentum(TouchPhase::Move, PLAIN));
    // список показывает сдвиг кадром позже
    harness.run_steps(1);
    assert_eq!(lane(&harness, 5).top(), row - 75.0);
    send(&mut harness, Event::ModifiersChanged(Modifiers::COMMAND));
    harness.run_steps(6);
    for _ in 0..10 {
        send(&mut harness, momentum(TouchPhase::Move, Modifiers::COMMAND));
    }
    harness.run_steps(20);
    assert_eq!(harness.state().editor.heights().all(), height);
    // новое движение с той же клавишей высоту меняет
    let fingers = |phase, by| touch(MouseWheelSource::Trackpad, phase, by, Modifiers::COMMAND);
    send(&mut harness, momentum(TouchPhase::End, Modifiers::COMMAND));
    send(&mut harness, fingers(TouchPhase::Start, Vec2::ZERO));
    send(&mut harness, fingers(TouchPhase::Move, vec2(0.0, -20.0)));
    harness.run_steps(20);
    assert!(harness.state().editor.heights().all() < height);
}

/// Мышь — и в Windows, и на Mac — работает, как раньше: над лентой колесо меняет масштаб, над
/// панелями листает дорожки.
#[test]
fn the_wheel_of_a_mouse_still_zooms() {
    let mut harness = live_tall_window("swipe-mouse");
    let (shown, row) = (view(&harness), lane(&harness, 5).top());
    let tape = lane(&harness, 3).center();
    let panel = rect(&harness, "Панель дорожки 3").center();
    let line = MouseWheelUnit::Line;
    let point = MouseWheelUnit::Point;
    for (mouse, unit, source, notch) in [
        ("колесо в Windows", line, MouseWheelSource::Unknown, 1.0),
        ("колесо на Mac", line, MouseWheelSource::Wheel, 1.0),
        ("плавное колесо на Mac", point, MouseWheelSource::Trackpad, 40.0),
    ] {
        let turn = |harness: &mut Window, at: Pos2, notches: f32| {
            // на трекпаде только что вели поле: мышь после него — всё равно мышь
            swipe(harness, tape, &[vec2(0.0, -20.0), vec2(0.0, 20.0)]);
            harness.run_steps(20);
            send(harness, Event::PointerMoved(at));
            send(
                harness,
                Event::MouseWheel {
                    unit,
                    delta: vec2(0.0, notches * notch),
                    phase: TouchPhase::Move,
                    source,
                    modifiers: PLAIN,
                },
            );
            harness.run_steps(40);
        };
        let moment = under(&harness, tape.x);
        turn(&mut harness, tape, 2.0);
        let near = view(&harness).px_per_sec / shown.px_per_sec;
        assert!((near - (0.0045_f64 * 80.0).exp()).abs() < 1e-3, "{mouse}: {near}");
        assert_near(under(&harness, tape.x), moment);
        assert_eq!(lane(&harness, 5).top(), row, "{mouse}: дорожки стоят");
        turn(&mut harness, tape, -2.0);
        assert!((view(&harness).px_per_sec - shown.px_per_sec).abs() < 1e-3);
        let here = view(&harness);
        turn(&mut harness, panel, -2.0);
        assert!(
            (row - lane(&harness, 5).top() - 80.0).abs() < 1.0,
            "{mouse}: дорожки пролистаны"
        );
        assert_eq!(view(&harness), here, "{mouse}");
        turn(&mut harness, panel, 2.0);
        assert!(
            (row - lane(&harness, 5).top()).abs() < 1.0,
            "{mouse}: и вернулись"
        );
    }
}

#[test]
fn fingers_do_not_reach_the_field_under_a_window_or_a_menu() {
    let mut harness = live_tall_window("swipe-over");
    let (shown, row) = (view(&harness), lane(&harness, 5).top());
    let still = |harness: &Window, what: &str| {
        assert_eq!(view(harness), shown, "{what}");
        assert_eq!(lane(harness, 5).top(), row, "{what}");
    };
    // панель инструментов над панелями дорожек — не поле
    let tool = rect(&harness, "Разрезать").center();
    swipe(&mut harness, tool, &[vec2(-20.0, -2.0); 4]);
    swipe(&mut harness, tool, &[vec2(2.0, -20.0); 4]);
    still(&harness, "панель инструментов");
    // меню элемента
    let at = lane(&harness, 1).center();
    right_click(&mut harness, at);
    let item = rect(&harness, "Нормализовать").center();
    swipe(&mut harness, item, &[vec2(-20.0, -2.0); 4]);
    swipe(&mut harness, item, &[vec2(2.0, -20.0); 4]);
    still(&harness, "меню элемента");
    send(&mut harness, Event::PointerMoved(at));
    harness.key_press(egui::Key::Escape);
    harness.run_steps(3);
    // окно эффектов
    let first = harness.state().editor.project().tracks[0].id;
    harness.state_mut().editor.open_effects(first);
    harness.run_steps(4);
    let over = harness.get_by_role(Role::Window).rect();
    let at = over.left_bottom() + vec2(12.0, -12.0);
    swipe(&mut harness, at, &[vec2(-20.0, -2.0); 4]);
    swipe(&mut harness, at, &[vec2(2.0, -20.0); 4]);
    still(&harness, "окно эффектов");
}
