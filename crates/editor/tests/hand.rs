//! Рабочее поле под рукой: зажатым колёсиком мыши его двигают в любую сторону, а колесо над
//! панелями дорожек листает дорожки. Во время звука лента остаётся там, куда её увели.
//!
//! События мыши приходят в окно по одному на кадр, как приходили бы от настоящей мыши.

mod common;

use common::window::{
    add_recording, button, click, drag, key, live_window, move_to, press, right_click, send, settle,
    window_with_card, window_with_recording, Window,
};
use common::{scratch, secs, tone, Card, RATE};
use egui::{
    vec2, CursorIcon, Event, Key, Modifiers, MouseWheelSource, MouseWheelUnit, PointerButton, Pos2, Rect,
    Role, TouchPhase,
};
use egui_kittest::kittest::Queryable;
use mixpilot_editor::view::TimeView;
use mixpilot_editor_core::{Project, Time, TrackId};

const SHIFT: Modifiers = Modifiers::SHIFT;

fn rect(harness: &Window, label: &str) -> Rect {
    harness.get_by_label(label).rect()
}

fn lane(harness: &Window, number: usize) -> Rect {
    rect(harness, &format!("Лента дорожки {number}"))
}

fn view(harness: &Window) -> TimeView {
    harness.state().editor.view
}

/// Какой момент сейчас под точкой `x` окна, секунды.
fn under(harness: &Window, x: f32) -> f64 {
    let from = rect(harness, "Линейка времени").left();
    view(harness).secs_at((x - from) as f64)
}

#[track_caller]
fn assert_near(actual: f64, expected: f64) {
    assert!((actual - expected).abs() < 1e-6, "{actual} вместо {expected}");
}

fn wheel_button(at: Pos2, pressed: bool) -> Event {
    Event::PointerButton {
        pos: at,
        button: PointerButton::Middle,
        pressed,
        modifiers: Modifiers::NONE,
    }
}

/// Нажать колёсико в точке `at` и держать.
fn hold(harness: &mut Window, at: Pos2) {
    send(harness, Event::PointerMoved(at));
    send(harness, wheel_button(at, true));
}

/// Отпустить колёсико.
fn let_go(harness: &mut Window, at: Pos2) {
    send(harness, wheel_button(at, false));
    harness.step();
}

/// Повернуть колесо над точкой `at`: `notches` щелчков от себя (или на себя, если меньше нуля).
fn turn(harness: &mut Window, at: Pos2, notches: f32, modifiers: Modifiers) {
    send(harness, Event::PointerMoved(at));
    send(harness, Event::ModifiersChanged(modifiers));
    send(
        harness,
        Event::MouseWheel {
            unit: MouseWheelUnit::Line,
            delta: vec2(0.0, notches),
            phase: TouchPhase::Move,
            source: MouseWheelSource::Wheel,
            modifiers,
        },
    );
    harness.run_steps(12);
    send(harness, Event::ModifiersChanged(Modifiers::NONE));
}

/// Окно с десятью дорожками, все сразу в него не помещаются. На первой лежит минута записи, лента
/// стоит на десятой секунде, дорожки пролистаны до начала.
fn tall_window(name: &str) -> Window {
    let (mut harness, _) = window_with_recording(name, 60.0, vec![]);
    for _ in 1..10 {
        harness.state_mut().editor.add_track(true);
        settle(&mut harness);
    }
    let first = harness.state().editor.project().tracks[0].id;
    let editor = &mut harness.state_mut().editor;
    editor.select_track(first);
    editor.clear_selection();
    editor.view = TimeView {
        px_per_sec: 50.0,
        left: 10.0,
    };
    let header = rect(&harness, "Панель дорожки 9").center();
    turn(&mut harness, header, 100.0, Modifiers::NONE);
    let top = rect(&harness, "Ползунок громкости мастера").bottom();
    let row = lane(&harness, 1).top();
    assert!(
        row > top && row < top + 30.0,
        "дорожки пролистаны до начала: {row}"
    );
    harness
}

/// Всё, чего движение поля менять не должно: проект, курсор, выделение и выбранная дорожка.
fn untouched(harness: &Window) -> (Project, Time, usize, Option<TrackId>, u64) {
    let editor = &harness.state().editor;
    (
        editor.shown().clone(),
        editor.cursor(),
        editor.selection().len(),
        editor.selected_track(),
        editor.session().serial(),
    )
}

#[test]
fn the_held_wheel_moves_the_field_in_every_direction() {
    let mut harness = tall_window("hand-every-direction");
    let before = untouched(&harness);
    let at = lane(&harness, 3).center();
    let (moment, row) = (under(&harness, at.x), lane(&harness, 3).top());

    hold(&mut harness, at);
    assert_eq!(
        harness.output().platform_output.cursor_icon,
        CursorIcon::Grabbing,
        "видно, что поле взяли"
    );
    assert_near(view(&harness).left, 10.0);
    // влево и вверх, потом вправо, потом обратно вниз: под указателем всё время то, что под ним
    // нажали, — тот же момент и то же место той же дорожки
    for by in [
        vec2(-200.0, -60.0),
        vec2(150.0, -160.0),
        vec2(-320.0, -35.0),
        vec2(40.0, 0.0),
    ] {
        move_to(&mut harness, at + by);
        assert_near(under(&harness, at.x + by.x), moment);
        assert_eq!(lane(&harness, 3).top() - row, by.y, "дорожка едет за указателем");
        assert_near(view(&harness).left, 10.0 - by.x as f64 / 50.0);
    }
    // отпустили — поле стоит, а мышь ходит сама
    let_go(&mut harness, at + vec2(40.0, 0.0));
    let left = view(&harness).left;
    move_to(&mut harness, at + vec2(300.0, -100.0));
    assert_eq!(view(&harness).left, left);
    assert_eq!(lane(&harness, 3).top(), row);
    assert_ne!(harness.output().platform_output.cursor_icon, CursorIcon::Grabbing);
    assert_eq!(untouched(&harness), before);

    // нажали и повели за один кадр: путь от места нажатия не теряется
    harness.event(Event::PointerMoved(at));
    harness.step();
    let (moment, row) = (under(&harness, at.x), lane(&harness, 3).top());
    harness.input_mut().events.extend([
        wheel_button(at, true),
        Event::PointerMoved(at + vec2(-90.0, -70.0)),
    ]);
    harness.step();
    assert_near(under(&harness, at.x - 90.0), moment);
    assert_eq!(lane(&harness, 3).top(), row - 70.0);
    // повели и отпустили за один кадр: тоже
    harness.input_mut().events.extend([
        Event::PointerMoved(at + vec2(-120.0, -80.0)),
        wheel_button(at + vec2(-120.0, -80.0), false),
    ]);
    harness.step();
    assert_near(under(&harness, at.x - 120.0), moment);
    assert_eq!(lane(&harness, 3).top(), row - 80.0);
    assert_eq!(untouched(&harness), before);
}

#[test]
fn the_field_stops_at_its_edges_and_comes_back_with_the_hand() {
    let mut harness = tall_window("hand-edges");
    let at = lane(&harness, 2).center();
    let (moment, row) = (under(&harness, at.x), lane(&harness, 2).top());
    hold(&mut harness, at);
    // правее начала проекта и ниже первой дорожки поле не едет
    move_to(&mut harness, at + vec2(560.0, 130.0));
    assert_eq!(view(&harness).left, 0.0);
    assert_eq!(lane(&harness, 2).top(), row);
    // рука вернулась туда, где нажали, — и поле там же, где было
    move_to(&mut harness, at);
    assert_near(under(&harness, at.x), moment);
    assert_eq!(lane(&harness, 2).top(), row);
    let_go(&mut harness, at);

    // вверх — до последней дорожки, и не дальше, сколько бы мышь ни вели
    let bar = rect(&harness, "Прокрутка ленты").top();
    for _ in 0..4 {
        hold(&mut harness, at + vec2(0.0, 250.0));
        move_to(&mut harness, at + vec2(0.0, -100.0));
        let_go(&mut harness, at + vec2(0.0, -100.0));
    }
    let end = rect(&harness, "+ Новая дорожка").bottom();
    assert!(
        end < bar && end > bar - 40.0,
        "внизу кнопка новой дорожки: {end}, {bar}"
    );
    assert!(lane(&harness, 10).bottom() < end);

    // указатель вышел за край окна, и окно об этом узнало: пока колёсико держат, поле едет дальше
    let moment = under(&harness, at.x);
    hold(&mut harness, at);
    send(&mut harness, Event::PointerGone);
    assert_near(under(&harness, at.x), moment);
    move_to(&mut harness, Pos2::new(-140.0, at.y));
    assert_near(under(&harness, -140.0), moment);
    move_to(&mut harness, at + vec2(-10.0, 0.0));
    assert_near(under(&harness, at.x - 10.0), moment);
    let_go(&mut harness, at + vec2(-10.0, 0.0));
}

#[test]
fn whatever_lies_under_the_held_wheel_stays_as_it_was() {
    let mut harness = tall_window("hand-controls");
    let first = harness.state().editor.project().tracks[0].id;
    let editor = &mut harness.state_mut().editor;
    editor.toggle_envelope(first);
    editor.set_cursor(secs(12.0));
    editor.add_marker();
    harness.run_steps(3);
    let before = untouched(&harness);

    // ползунки, ручки и числа в панелях раньше от колёсика менялись, как от левой кнопки
    for label in [
        "Лента дорожки 1",
        "Панель дорожки 1",
        "Ползунок громкости дорожки 1",
        "Громкость дорожки 1",
        "Панорама дорожки 1",
        "Ручка панорамы дорожки 1",
        "Имя дорожки 1",
        "Запись на дорожку 1",
        "Задержка дорожки 1",
        "Полоса огибающей дорожки 1",
        "Ползунок громкости мастера",
        "Громкость мастера",
        "M мастера",
        "Линейка времени",
        "Маркер 1",
    ] {
        harness.state_mut().editor.view.left = 10.0;
        harness.run_steps(2);
        let at = rect(&harness, label).center();
        hold(&mut harness, at);
        for by in [vec2(-10.0, 4.0), vec2(-60.0, 30.0), vec2(-150.0, 45.0)] {
            move_to(&mut harness, at + by);
        }
        assert_near(view(&harness).left, 13.0);
        let_go(&mut harness, at + vec2(-150.0, 45.0));
        assert_near(view(&harness).left, 13.0);
        assert!(untouched(&harness) == before, "«{label}» изменилось");
    }

    // щелчок колёсиком без движения не меняет ничего
    for label in [
        "Лента дорожки 2",
        "Панель дорожки 2",
        "Линейка времени",
        "Запись на дорожку 1",
        "Задержка дорожки 1",
    ] {
        let at = rect(&harness, label).center();
        let shown = view(&harness);
        harness
            .input_mut()
            .events
            .extend([wheel_button(at, true), wheel_button(at, false)]);
        harness.run_steps(2);
        hold(&mut harness, at);
        let_go(&mut harness, at);
        assert_eq!(view(&harness), shown, "«{label}»");
        assert!(untouched(&harness) == before, "«{label}» изменилось");
    }
}

#[test]
fn the_hand_takes_the_field_but_not_what_is_around_or_over_it() {
    let mut harness = tall_window("hand-around");
    let row = lane(&harness, 3).top();

    // за полосу прокрутки тянут её саму, и колёсиком тоже
    let bar = rect(&harness, "Прокрутка ленты");
    hold(&mut harness, bar.center());
    move_to(&mut harness, bar.center() + vec2(30.0, -200.0));
    assert!(view(&harness).left > 10.0, "ползунок едет за указателем");
    assert_eq!(lane(&harness, 3).top(), row);
    let_go(&mut harness, bar.center());
    harness.state_mut().editor.view.left = 10.0;
    harness.run_steps(2);

    // полоса прокрутки дорожек у правого края: вниз — к последним дорожкам
    let edge = Pos2::new(bar.right() + 76.0 - 4.0, lane(&harness, 1).top() + 20.0);
    hold(&mut harness, edge);
    move_to(&mut harness, edge + vec2(0.0, 150.0));
    harness.step();
    assert!(lane(&harness, 3).top() < row - 100.0, "полоса пролистала дорожки");
    assert_eq!(view(&harness).left, 10.0);
    move_to(&mut harness, edge);
    let_go(&mut harness, edge);
    assert_eq!(lane(&harness, 3).top(), row);

    // панель инструментов — не поле
    let tool = rect(&harness, "Разрезать").center();
    hold(&mut harness, tool);
    move_to(&mut harness, tool + vec2(-80.0, 100.0));
    let_go(&mut harness, tool + vec2(-80.0, 100.0));
    assert_eq!(view(&harness).left, 10.0);
    assert_eq!(lane(&harness, 3).top(), row);

    // окно эффектов лежит поверх ленты: сквозь него поле не взять
    let first = harness.state().editor.project().tracks[0].id;
    harness.state_mut().editor.open_effects(first);
    harness.run_steps(4);
    let over = harness.get_by_role(Role::Window).rect();
    let at = over.left_bottom() + vec2(12.0, -12.0);
    hold(&mut harness, at);
    move_to(&mut harness, at + vec2(-60.0, -60.0));
    let_go(&mut harness, at + vec2(-60.0, -60.0));
    assert_eq!(view(&harness).left, 10.0);
    assert_eq!(lane(&harness, 3).top(), row);
}

#[test]
fn the_left_button_and_the_held_wheel_do_not_mix() {
    let mut harness = tall_window("hand-left-button");
    let before = untouched(&harness);
    let at = lane(&harness, 1).center();
    let item = harness.state().editor.project().tracks[0].items[0].id;

    // поле держат, а левую кнопку задели: элемент не выделился и не поехал, курсор на месте
    hold(&mut harness, at);
    move_to(&mut harness, at + vec2(-20.0, 0.0));
    let moment = under(&harness, at.x - 20.0);
    send(&mut harness, button(at + vec2(-20.0, 0.0), true, Modifiers::NONE));
    move_to(&mut harness, at + vec2(-120.0, 0.0));
    assert_near(under(&harness, at.x - 120.0), moment);
    send(
        &mut harness,
        button(at + vec2(-120.0, 0.0), false, Modifiers::NONE),
    );
    // левую отпустили, колёсико держат: поле всё ещё под рукой
    move_to(&mut harness, at + vec2(-170.0, 0.0));
    assert_near(under(&harness, at.x - 170.0), moment);
    // ползунок громкости под указателем левую кнопку тоже не слушает
    let slider = rect(&harness, "Ползунок громкости дорожки 1").center();
    move_to(&mut harness, slider);
    send(&mut harness, button(slider, true, Modifiers::NONE));
    move_to(&mut harness, slider + vec2(-40.0, 0.0));
    send(
        &mut harness,
        button(slider + vec2(-40.0, 0.0), false, Modifiers::NONE),
    );
    let_go(&mut harness, slider + vec2(-40.0, 0.0));
    assert!(untouched(&harness) == before);

    // наоборот: элемент несут левой кнопкой, а нажалось колёсико — лента стоит, элемент едет
    harness.state_mut().editor.view.left = 0.0;
    harness.run_steps(2);
    send(&mut harness, Event::PointerMoved(at));
    send(&mut harness, button(at, true, Modifiers::NONE));
    move_to(&mut harness, at + vec2(100.0, 0.0));
    send(&mut harness, wheel_button(at + vec2(100.0, 0.0), true));
    move_to(&mut harness, at + vec2(150.0, 0.0));
    send(&mut harness, wheel_button(at + vec2(150.0, 0.0), false));
    move_to(&mut harness, at + vec2(200.0, 0.0));
    send(
        &mut harness,
        button(at + vec2(200.0, 0.0), false, Modifiers::NONE),
    );
    harness.step();
    assert_eq!(view(&harness).left, 0.0);
    let editor = &harness.state().editor;
    assert_eq!(editor.project().item(item).map(|item| item.pos), Some(secs(4.0)));
    assert!(editor.selection().contains(&item));
}

/// Из окна ушли по Alt+Tab, не отпуская колёсико: отпустили его уже над другим окном, и этого
/// редактор не увидел.
#[test]
fn a_window_that_lost_the_mouse_lets_the_field_go() {
    let mut harness = tall_window("hand-focus");
    let at = lane(&harness, 1).center();
    hold(&mut harness, at);
    move_to(&mut harness, at + vec2(-50.0, 0.0));
    assert_near(view(&harness).left, 11.0);
    send(&mut harness, Event::WindowFocused(false));
    send(&mut harness, Event::WindowFocused(true));
    move_to(&mut harness, at + vec2(-250.0, 0.0));
    move_to(&mut harness, at);
    assert_near(view(&harness).left, 11.0);
    // левая кнопка работает: щелчок ставит курсор и выделяет элемент, протяжка его несёт
    press(&mut harness, at, Modifiers::NONE);
    let editor = &harness.state().editor;
    assert_eq!(editor.selection().len(), 1);
    assert_near(editor.cursor().as_secs_f64(), under(&harness, at.x));
    drag(&mut harness, at, at + vec2(100.0, 0.0), Modifiers::NONE);
    assert_eq!(harness.state().editor.project().tracks[0].items[0].pos, secs(2.0));
    // и колёсико снова берёт поле
    let left = view(&harness).left;
    hold(&mut harness, at);
    move_to(&mut harness, at + vec2(-50.0, 0.0));
    let_go(&mut harness, at + vec2(-50.0, 0.0));
    assert_near(view(&harness).left, left + 1.0);
}

/// Нажать на колёсико и не повернуть его трудно: пока поле держат, поворот не меняет масштаб.
#[test]
fn a_wheel_turned_while_it_is_held_does_not_zoom() {
    let (mut harness, _) = live_window(vec![]);
    add_recording(&mut harness, "hand-turned", 60.0);
    harness.state_mut().editor.view = TimeView {
        px_per_sec: 50.0,
        left: 10.0,
    };
    harness.run_steps(2);
    let notch = |harness: &mut Window| {
        send(
            harness,
            Event::MouseWheel {
                unit: MouseWheelUnit::Line,
                delta: vec2(0.0, 1.0),
                phase: TouchPhase::Move,
                source: MouseWheelSource::Wheel,
                modifiers: Modifiers::NONE,
            },
        );
    };
    for label in ["Лента дорожки 1", "Панель дорожки 1"] {
        let at = rect(&harness, label).center();
        hold(&mut harness, at);
        notch(&mut harness);
        move_to(&mut harness, at + vec2(-50.0, 0.0));
        // повернулось под самый конец: окно ещё сглаживает поворот, когда колёсико уже отпустили
        notch(&mut harness);
        let_go(&mut harness, at + vec2(-50.0, 0.0));
        harness.run_steps(40);
        assert_eq!(view(&harness).px_per_sec, 50.0, "«{label}»");
    }
    assert_near(view(&harness).left, 12.0);
    // отпустили и повернули: масштаб меняется, как всегда
    let at = lane(&harness, 1).center();
    send(&mut harness, Event::PointerMoved(at));
    notch(&mut harness);
    harness.run_steps(40);
    assert!(view(&harness).px_per_sec > 55.0);
}

#[test]
fn an_open_menu_closes_when_the_field_is_taken() {
    let mut harness = tall_window("hand-menu");
    let at = lane(&harness, 1).center();
    right_click(&mut harness, at);
    assert!(harness.query_by_label("Нормализовать").is_some());
    let aside = lane(&harness, 3).center() - vec2(300.0, 0.0);
    hold(&mut harness, aside);
    move_to(&mut harness, aside + vec2(-50.0, 0.0));
    assert!(harness.query_by_label("Нормализовать").is_none());
    assert_near(view(&harness).left, 11.0);
    let_go(&mut harness, aside + vec2(-50.0, 0.0));
    // меню окна сверху — тоже
    click(&mut harness, "Вид");
    assert!(harness.query_by_label("Масштаб окна").is_some());
    hold(&mut harness, aside);
    let_go(&mut harness, aside);
    assert!(harness.query_by_label("Масштаб окна").is_none());
}

#[test]
fn the_wheel_over_the_track_panels_scrolls_the_tracks() {
    let mut harness = tall_window("hand-panels");
    let (row, shown) = (lane(&harness, 5).top(), view(&harness));
    let panel = rect(&harness, "Панель дорожки 2").center();
    turn(&mut harness, panel, -2.0, Modifiers::NONE);
    let moved = row - lane(&harness, 5).top();
    assert!(moved > 40.0, "дорожки ушли вверх на {moved}");
    assert_eq!(view(&harness), shown, "время и масштаб стоят");
    turn(&mut harness, panel, 5.0, Modifiers::NONE);
    assert_eq!(lane(&harness, 5).top(), row, "и вернулись к первой");
    // над самой лентой колесо, как и раньше, меняет масштаб, а дорожки стоят
    let at = lane(&harness, 2).center();
    turn(&mut harness, at, 1.0, Modifiers::NONE);
    assert!(view(&harness).px_per_sec > shown.px_per_sec);
    assert_eq!(lane(&harness, 5).top(), row);
}

/// Окно с картой теста: минута записи, экран ленты — чуть больше двух секунд, звук идёт с
/// двенадцатой секунды, и видно её посередине.
fn playing_window(name: &str) -> (Window, Card) {
    let (mut harness, mut card) = window_with_card(1.0);
    let wav = scratch(name).join("запись.wav");
    tone(&wav, RATE, 2, 60.0);
    assert_eq!(harness.state_mut().editor.import_files(&[wav]), 1);
    settle(&mut harness);
    let editor = &mut harness.state_mut().editor;
    editor.view = TimeView {
        px_per_sec: 500.0,
        left: 11.0,
    };
    editor.set_cursor(secs(12.0));
    editor.toggle_play();
    play(&mut harness, &mut card, 0.1);
    assert_near(harness.state().editor.playhead().unwrap().as_secs_f64(), 12.1);
    assert_eq!(view(&harness).left, 11.0);
    (harness, card)
}

/// Проиграть `seconds` картой теста и нарисовать кадр.
fn play(harness: &mut Window, card: &mut Card, seconds: f64) {
    card.play(harness.state().editor.player(), (seconds * RATE as f64) as usize);
    harness.step();
}

#[test]
fn the_tape_stays_where_it_was_moved_while_the_sound_plays() {
    type Move = fn(&mut Window);
    // каждым способом ленту уводят на секунду с лишним раньше: звучащее место уходит за правый край
    let ways: [(&str, Move); 3] = [
        ("зажатым колёсиком", |harness| {
            let at = lane(harness, 1).center();
            hold(harness, at);
            move_to(harness, at + vec2(300.0, 0.0));
            harness.run_steps(3);
            move_to(harness, at + vec2(600.0, 0.0));
            let_go(harness, at + vec2(600.0, 0.0));
        }),
        ("колесом с Shift", |harness| {
            let at = lane(harness, 1).center();
            turn(harness, at, 15.0, SHIFT);
        }),
        ("полосой прокрутки", |harness| {
            let bar = rect(harness, "Прокрутка ленты");
            let at = Pos2::new(bar.left() + bar.width() * 0.05, bar.center().y);
            drag(harness, at, at, Modifiers::NONE);
        }),
    ];
    for (number, (how, by_hand)) in ways.into_iter().enumerate() {
        let (mut harness, mut card) = playing_window(&format!("hand-playing-{number}"));
        by_hand(&mut harness);
        let left = view(&harness).left;
        assert!(left < 9.9, "{how}: лента уехала на {left}");
        for _ in 0..3 {
            play(&mut harness, &mut card, 0.1);
            assert_eq!(view(&harness).left, left, "{how}: лента прыгнула обратно");
        }
        // звучащее место снова на экране — лента опять идёт за ним и перелистывается у края
        harness.state_mut().editor.view.left = 11.0;
        play(&mut harness, &mut card, 0.1);
        assert_eq!(view(&harness).left, 11.0);
        play(&mut harness, &mut card, 1.0);
        let at = harness.state().editor.playhead().unwrap().as_secs_f64();
        assert!(
            view(&harness).left > 13.0 && view(&harness).left < at,
            "{how}: не перелистнулась"
        );
    }
}

/// Пока поле держат, лента не перелистывается: место, которое рассматривают, не уезжает из-под руки.
#[test]
fn the_page_does_not_turn_under_the_hand() {
    let (mut harness, mut card) = playing_window("hand-page");
    let at = lane(&harness, 1).center();
    let moment = under(&harness, at.x);
    hold(&mut harness, at);
    play(&mut harness, &mut card, 1.5);
    assert!(harness.state().editor.playhead().unwrap() > secs(13.5));
    assert_near(under(&harness, at.x), moment);
    move_to(&mut harness, at + vec2(-40.0, 0.0));
    assert_near(under(&harness, at.x - 40.0), moment);
    let_go(&mut harness, at + vec2(-40.0, 0.0));
    play(&mut harness, &mut card, 0.1);
    assert_near(under(&harness, at.x - 40.0), moment);
    // звук остановили и пустили там, где он на экране: лента снова идёт за ним
    key(&mut harness, Modifiers::NONE, Key::Space);
    harness.state_mut().editor.set_cursor(secs(12.0));
    harness.run_steps(2);
    harness.state_mut().editor.toggle_play();
    play(&mut harness, &mut card, 0.1);
    let left = view(&harness).left;
    play(&mut harness, &mut card, 1.8);
    assert!(view(&harness).left > left + 1.0);
}
