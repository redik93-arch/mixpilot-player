//! Высота дорожек: колесо с Ctrl, клавиши, ползунок и кнопки под панелями, нижний край панели. Что
//! остаётся на низкой дорожке, как на дорожках разной высоты двигают элементы и что из этого помнится.

mod common;

use common::field::{lane, live_tall_window, rect, stretch_tracks, tall_window, turn, untouched, view};
use common::window::{
    button, click, double_click, down, drag, hold, key, live_window, move_to, press, release, right_click,
    send, settle, type_text, up, window, Window, CTRL,
};
use common::{scratch, secs};
use egui::accesskit::Role;
use egui::{
    pos2, vec2, CursorIcon, Event, Key, Modifiers, MouseWheelSource, MouseWheelUnit, Pos2, Rect, TouchPhase,
};
use egui_kittest::kittest::{NodeT, Queryable};
use mixpilot_editor::anchor;
use mixpilot_editor::commands::Command;
use mixpilot_editor::editor::{TRACK_HEIGHT, TRACK_HEIGHT_LEAST, TRACK_HEIGHT_MOST};
use mixpilot_editor::prefs::Prefs;
use mixpilot_editor_core::{Item, TrackId};
use mixpilot_editor_lesson::Anchor;

const NONE: Modifiers = Modifiers::NONE;
const SLIDER: &str = "Высота дорожек";
const FIT: &str = "Все дорожки на экране";
const NEW_TRACK: &str = "+ Новая дорожка";

/// Общая высота дорожек.
fn common_height(harness: &Window) -> f32 {
    harness.state().editor.heights().all()
}

fn track(harness: &Window, number: usize) -> TrackId {
    harness.state().editor.project().tracks[number - 1].id
}

fn is_own(harness: &Window, number: usize) -> bool {
    let track = track(harness, number);
    harness.state().editor.heights().is_own(track)
}

/// Середина нижнего края панели дорожки: за неё дорожку тянут.
fn edge(harness: &Window, number: usize) -> Pos2 {
    rect(harness, &format!("Нижний край дорожки {number}")).center()
}

/// Пустое место на панели дорожки, левее индикатора: по нему щёлкают, чтобы её выбрать.
fn panel(harness: &Window, number: usize) -> Pos2 {
    let lane = lane(harness, number);
    pos2(lane.left() - 17.0, lane.center().y)
}

fn has(harness: &Window, label: &str) -> bool {
    harness.query_by_label(label).is_some()
}

fn disabled(harness: &Window, label: &str) -> bool {
    harness.get_by_label(label).accesskit_node().is_disabled()
}

fn run(harness: &mut Window, command: Command) {
    let ctx = harness.ctx.clone();
    harness.state_mut().run(command, &ctx);
    harness.run_steps(2);
}

fn items(harness: &Window, number: usize) -> Vec<Item> {
    let tracks = &harness.state().editor.project().tracks;
    tracks[number - 1].items.clone()
}

/// Где на экране стоит момент `at` ленты, секунды.
fn x_of(harness: &Window, at: f64) -> f32 {
    rect(harness, "Линейка времени").left() + view(harness).x_of(secs(at)) as f32
}

#[track_caller]
fn assert_close(actual: f32, expected: f32, within: f32) {
    assert!((actual - expected).abs() <= within, "{actual} вместо {expected}");
}

#[test]
fn ctrl_and_the_wheel_change_the_height_under_the_pointer() {
    let mut harness = tall_window("heights-wheel");
    let before = untouched(&harness);
    let time = (view(&harness).px_per_sec, view(&harness).left);
    // список пролистан: дорожки есть и выше, и ниже окна
    let over_panels = panel(&harness, 3);
    turn(&mut harness, over_panels, -8.0, NONE);

    let tape = lane(&harness, 6).left_top() + vec2(300.0, 30.0);
    let panels = pos2(130.0, lane(&harness, 5).top() + 70.0);
    for (at, number) in [(tape, 6), (panels, 5)] {
        for notches in [1.0, 2.0, -2.0, -1.0] {
            let share = |harness: &Window| {
                let lane = lane(harness, number);
                (at.y - lane.top()) / lane.height()
            };
            let (was, height) = (share(&harness), common_height(&harness));
            turn(&mut harness, at, notches, CTRL);
            let times = common_height(&harness) / height;
            assert_close(times, (0.2 * notches).exp(), 0.001);
            // под указателем то же место той же дорожки
            let now = lane(&harness, number).height();
            assert_close(now, common_height(&harness).round(), 0.01);
            assert_close(share(&harness) * now, was * now, 1.5);
        }
        assert_close(common_height(&harness), TRACK_HEIGHT, 0.01);
    }
    // время при этом стоит, а проект не меняется
    assert_eq!((view(&harness).px_per_sec, view(&harness).left), time);
    assert_eq!(untouched(&harness), before);

    // за пределы высота не выходит
    turn(&mut harness, tape, 20.0, CTRL);
    assert_eq!(common_height(&harness), TRACK_HEIGHT_MOST);
    turn(&mut harness, tape, -40.0, CTRL);
    assert_eq!(common_height(&harness), TRACK_HEIGHT_LEAST);
    assert_eq!(lane(&harness, 10).height(), TRACK_HEIGHT_LEAST);
    // низкие дорожки помещаются все, и список начинается с первой
    let ruler = rect(&harness, "Линейка времени");
    assert!(lane(&harness, 1).top() > ruler.bottom());
    assert!(rect(&harness, NEW_TRACK).bottom() < rect(&harness, "Прокрутка ленты").top());
}

#[test]
fn the_pinch_and_the_bare_wheel_leave_the_height_alone() {
    let mut harness = tall_window("heights-pinch");
    let zoom = |harness: &Window| view(harness).px_per_sec;
    let (tape, panels) = (lane(&harness, 2).center(), panel(&harness, 2));
    for at in [tape, panels] {
        let was = zoom(&harness);
        send(&mut harness, Event::PointerMoved(at));
        send(&mut harness, Event::Zoom(1.5));
        harness.run_steps(2);
        assert_close((zoom(&harness) / was) as f32, 1.5, 0.001);
        assert_eq!(common_height(&harness), TRACK_HEIGHT);
    }
    let was = zoom(&harness);
    turn(&mut harness, tape, 1.0, NONE);
    assert!(zoom(&harness) > was, "колесо само по себе меняет масштаб времени");
    assert_eq!(common_height(&harness), TRACK_HEIGHT);

    // щипок и колесо с Ctrl в одном кадре друг другу не мешают
    let was = zoom(&harness);
    send(&mut harness, Event::ModifiersChanged(CTRL));
    harness.event(Event::Zoom(0.5));
    turn(&mut harness, tape, 1.0, CTRL);
    assert_close((zoom(&harness) / was) as f32, 0.5, 0.001);
    assert_close(common_height(&harness), TRACK_HEIGHT * 0.2_f32.exp(), 0.05);
}

/// Колесо, которое повернули на `notches` щелчков с нажатым Ctrl.
fn wheel(source: MouseWheelSource, notches: f32) -> Event {
    Event::MouseWheel {
        unit: MouseWheelUnit::Line,
        delta: vec2(0.0, notches),
        phase: TouchPhase::Move,
        source,
        modifiers: CTRL,
    }
}

/// Сенсорная панель ноутбука с Windows выдаёт щипок за колесо с Ctrl и нажимает его сама, вместе с первым
/// поворотом. Это по-прежнему масштаб времени, а высоту меняет Ctrl, который держит человек.
#[test]
fn a_pinch_dressed_as_the_wheel_with_ctrl_still_zooms_the_time() {
    let mut harness = live_tall_window("heights-touchpad");
    let zoom = |harness: &Window| view(harness).px_per_sec;
    let turned = |notches: f32| wheel(MouseWheelSource::Unknown, notches);
    let at = lane(&harness, 2).center();
    send(&mut harness, Event::PointerMoved(at));
    let notch = 0.2_f32.exp();

    // Ctrl и первый поворот приходят в одном кадре или в соседних, а отпускают его после последнего
    for between in [0, 1] {
        let was = zoom(&harness);
        harness.event(Event::ModifiersChanged(CTRL));
        harness.run_steps(between);
        for _ in 0..5 {
            send(&mut harness, turned(0.2));
        }
        harness.run_steps(10);
        send(&mut harness, turned(1.0));
        send(&mut harness, Event::ModifiersChanged(NONE));
        harness.run_steps(24);
        assert_close((zoom(&harness) / was) as f32, notch * notch, 0.001);
        assert_eq!(common_height(&harness), TRACK_HEIGHT);
    }
    // или нажимают и отпускают на каждом повороте
    let was = zoom(&harness);
    for _ in 0..3 {
        harness.event_modifiers(turned(-1.0), CTRL);
        harness.run_steps(2);
    }
    harness.run_steps(24);
    assert_close((zoom(&harness) / was) as f32, notch.powi(-3), 0.001);
    assert_eq!(common_height(&harness), TRACK_HEIGHT);

    // человек сначала берётся за клавишу
    let was = zoom(&harness);
    send(&mut harness, Event::ModifiersChanged(CTRL));
    harness.run_steps(5);
    send(&mut harness, turned(1.0));
    harness.run_steps(24);
    send(&mut harness, Event::ModifiersChanged(NONE));
    assert_eq!(zoom(&harness), was);
    assert_close(common_height(&harness), TRACK_HEIGHT * notch, 0.05);

    // Mac о щипке говорит отдельно, и ⌘ там всегда держит человек
    harness.event_modifiers(wheel(MouseWheelSource::Wheel, 1.0), CTRL);
    harness.run_steps(24);
    assert_eq!(zoom(&harness), was);
    assert_close(common_height(&harness), TRACK_HEIGHT * notch * notch, 0.05);
}

/// На медленном компьютере кадр идёт дольше, чем драйвер нажимает Ctrl и крутит колесо: щипок узнаётся и
/// там.
#[test]
fn a_slow_window_still_knows_the_pinch() {
    // кадры в этом окне идут четыре раза в секунду
    let mut harness = tall_window("heights-slow");
    let zoom = |harness: &Window| view(harness).px_per_sec;
    let at = lane(&harness, 2).center();
    send(&mut harness, Event::PointerMoved(at));
    for (wait, pinch) in [(0, true), (1, false)] {
        let (was, height) = (zoom(&harness), common_height(&harness));
        send(&mut harness, Event::ModifiersChanged(CTRL));
        harness.run_steps(wait);
        send(&mut harness, wheel(MouseWheelSource::Unknown, 1.0));
        harness.run_steps(12);
        send(&mut harness, Event::ModifiersChanged(NONE));
        assert_eq!(zoom(&harness) > was, pinch, "колесо через {wait} кадра");
        assert_eq!(
            common_height(&harness) > height,
            !pinch,
            "колесо через {wait} кадра"
        );
    }
}

#[test]
fn without_tracks_there_is_nothing_to_stretch() {
    let (mut harness, _) = window(vec![]);
    let tools = ["Дорожки ниже", SLIDER, "Дорожки выше", FIT];
    for tool in tools {
        assert!(disabled(&harness, tool), "{tool}");
    }
    let at = rect(&harness, "Линейка времени").center() + vec2(0.0, 300.0);
    turn(&mut harness, at, 2.0, CTRL);
    key(&mut harness, CTRL, Key::ArrowUp);
    assert_eq!(common_height(&harness), TRACK_HEIGHT);
    harness.state_mut().editor.add_track(false);
    harness.run_steps(2);
    for tool in tools {
        assert!(!disabled(&harness, tool), "{tool}");
    }
    key(&mut harness, CTRL, Key::ArrowUp);
    assert_eq!(common_height(&harness), 130.0);
}

#[test]
fn the_keys_change_the_height_of_all_the_tracks() {
    let mut harness = tall_window("heights-keys");
    let over_panels = panel(&harness, 3);
    turn(&mut harness, over_panels, -7.0, NONE);
    let at = panel(&harness, 5);
    press(&mut harness, at, NONE);
    assert_eq!(harness.state().editor.selected_track(), Some(track(&harness, 5)));
    let before = untouched(&harness);

    // выбранная дорожка стоит на месте, остальные раздвигаются от неё
    let top = lane(&harness, 5).top();
    key(&mut harness, CTRL, Key::ArrowUp);
    assert_eq!(lane(&harness, 5).height(), 130.0);
    assert_eq!(lane(&harness, 9).height(), 130.0);
    assert_close(lane(&harness, 5).top(), top, 1.0);
    // клавишу держат: дорожки становятся ниже с каждым повтором
    hold(&mut harness, CTRL, Key::ArrowDown, "", 1);
    release(&mut harness, Key::ArrowDown);
    assert_close(common_height(&harness), TRACK_HEIGHT / 1.25, 0.01);
    assert_close(lane(&harness, 5).top(), top, 1.0);

    // имя набирают: стрелки с Ctrl принадлежат полю
    run(&mut harness, Command::RenameTrack);
    type_text(&mut harness, "Вокал");
    key(&mut harness, CTRL, Key::ArrowUp);
    assert_close(common_height(&harness), TRACK_HEIGHT / 1.25, 0.01);
    key(&mut harness, NONE, Key::Escape);
    assert_eq!(untouched(&harness), before);

    // то же самое есть в меню «Вид»
    click(&mut harness, "Вид");
    click(&mut harness, "Дорожки выше Ctrl+↑");
    assert_close(common_height(&harness), TRACK_HEIGHT, 0.01);
    click(&mut harness, "Вид");
    click(&mut harness, "Дорожки ниже Ctrl+↓");
    assert_close(common_height(&harness), TRACK_HEIGHT / 1.25, 0.01);
    click(&mut harness, "Вид");
    click(&mut harness, "Обычная высота дорожек");
    assert_eq!(common_height(&harness), TRACK_HEIGHT);
    assert_eq!(untouched(&harness), before);
}

#[test]
fn the_edge_of_a_panel_gives_its_track_a_height_of_its_own() {
    let mut harness = live_tall_window("heights-edge");
    let before = untouched(&harness);
    let at = edge(&harness, 2);
    move_to(&mut harness, at);
    assert_eq!(
        harness.output().platform_output.cursor_icon,
        CursorIcon::ResizeVertical
    );
    let hint = |harness: &Window| {
        harness
            .query_by_label_contains("Потяните вверх или вниз")
            .is_some()
    };
    harness.run_steps(60);
    assert!(hint(&harness));
    let rows = |harness: &Window| [1, 2, 3].map(|number| lane(harness, number).height());
    down(&mut harness, at, NONE);
    for by in [10.0, 40.0, -30.0, 60.0] {
        move_to(&mut harness, at + vec2(25.0, by));
        assert_eq!(
            rows(&harness),
            [104.0, 104.0 + by, 104.0],
            "край идёт за указателем"
        );
        assert!(!hint(&harness), "подсказка закрыла бы дорожки под краем");
        assert_close(edge(&harness, 2).y, at.y + by, 0.6);
    }
    up(&mut harness, at + vec2(25.0, 60.0));
    move_to(&mut harness, at + vec2(0.0, 200.0));
    assert_eq!(rows(&harness), [104.0, 164.0, 104.0], "край отпустили");
    assert!(is_own(&harness, 2) && !is_own(&harness, 1));

    // Escape возвращает высоту, с которой начали
    let at = edge(&harness, 2);
    down(&mut harness, at, NONE);
    move_to(&mut harness, at + vec2(0.0, -80.0));
    assert_eq!(rows(&harness)[1], 84.0);
    key(&mut harness, NONE, Key::Escape);
    assert_eq!(rows(&harness)[1], 164.0);
    move_to(&mut harness, at + vec2(0.0, 40.0));
    up(&mut harness, at + vec2(0.0, 40.0));
    assert_eq!(rows(&harness)[1], 164.0, "до следующего нажатия край не едет");

    // дальше предела край не идёт
    let at = edge(&harness, 2);
    drag(&mut harness, at, at + vec2(0.0, 900.0), NONE);
    assert_eq!(rows(&harness)[1], TRACK_HEIGHT_MOST);
    let at = edge(&harness, 1);
    drag(&mut harness, at, at + vec2(0.0, -300.0), NONE);
    assert_eq!(rows(&harness)[0], TRACK_HEIGHT_LEAST);

    // щелчок дрогнувшей рукой своей высоты не даёт
    run(&mut harness, Command::TracksNormal);
    assert_eq!(rows(&harness), [104.0; 3]);
    let at = edge(&harness, 3);
    drag(&mut harness, at, at + vec2(6.0, 1.5), NONE);
    assert!(!is_own(&harness, 3));
    assert_eq!(rows(&harness), [104.0; 3]);
    assert_eq!(
        untouched(&harness),
        before,
        "ни проект, ни выбранная дорожка не менялись"
    );
}

#[test]
fn a_track_of_its_own_height_grows_with_the_others_and_can_join_them_again() {
    let mut harness = live_tall_window("heights-own");
    let at = edge(&harness, 2);
    drag(&mut harness, at, at + vec2(0.0, 104.0), NONE);
    assert_eq!(lane(&harness, 2).height(), 208.0);
    stretch_tracks(&mut harness, 52.0);
    assert_eq!(lane(&harness, 1).height(), 52.0);
    assert_eq!(lane(&harness, 2).height(), 104.0);

    // двойной щелчок по краю — как у остальных
    let at = edge(&harness, 2);
    double_click(&mut harness, at);
    assert_eq!(lane(&harness, 2).height(), 52.0);
    assert!(!is_own(&harness, 2));

    // то же самое в меню панели, но только у дорожки со своей высотой
    const JOIN: &str = "Высота как у остальных";
    let at = edge(&harness, 3);
    drag(&mut harness, at, at + vec2(0.0, 40.0), NONE);
    let at = panel(&harness, 2);
    right_click(&mut harness, at);
    assert!(has(&harness, "Удалить дорожку") && !has(&harness, JOIN));
    key(&mut harness, NONE, Key::Escape);
    // меню открывается и на самом крае
    let at = edge(&harness, 3);
    right_click(&mut harness, at);
    click(&mut harness, JOIN);
    assert!(!is_own(&harness, 3) && !has(&harness, JOIN));
    assert_eq!(lane(&harness, 3).height(), 52.0);

    // удалили и вернули: высота та же
    let at = edge(&harness, 4);
    drag(&mut harness, at, at + vec2(0.0, 48.0), NONE);
    let fourth = track(&harness, 4);
    harness.state_mut().editor.remove_track(fourth);
    settle(&mut harness);
    assert_eq!(lane(&harness, 4).height(), 52.0);
    harness.state_mut().editor.undo();
    settle(&mut harness);
    assert_eq!(track(&harness, 4), fourth);
    assert_eq!(lane(&harness, 4).height(), 100.0);
}

#[test]
fn all_the_tracks_fit_the_screen() {
    let mut harness = tall_window("heights-fit");
    let top = lane(&harness, 1).top();
    let bar = |harness: &Window| rect(harness, "Прокрутка ленты").top();
    let first = track(&harness, 1);
    harness.state_mut().editor.toggle_envelope(first);
    let at = panel(&harness, 5);
    turn(&mut harness, at, -5.0, NONE);
    assert!(lane(&harness, 1).top() < top);

    click(&mut harness, FIT);
    assert_eq!(lane(&harness, 1).top(), top);
    let end = rect(&harness, NEW_TRACK).bottom();
    assert!(
        end < bar(&harness) && end > bar(&harness) - 24.0,
        "дорожки занимают всё окно: {end} из {}",
        bar(&harness)
    );
    // списку листаться некуда
    turn(&mut harness, at, -3.0, NONE);
    assert_eq!(lane(&harness, 1).top(), top);

    // своя высота при этом остаётся своей
    let at = edge(&harness, 3);
    drag(&mut harness, at, at + vec2(0.0, 60.0), NONE);
    let times = lane(&harness, 3).height() / lane(&harness, 4).height();
    click(&mut harness, FIT);
    assert_close(
        lane(&harness, 3).height() / lane(&harness, 4).height(),
        times,
        0.05,
    );
    assert!(rect(&harness, NEW_TRACK).bottom() < bar(&harness));

    // одной дорожке столько места не нужно
    let (mut single, _) = window(vec![]);
    single.state_mut().editor.add_track(true);
    single.run_steps(2);
    click(&mut single, FIT);
    assert_close(lane(&single, 1).height(), TRACK_HEIGHT_MOST, 1.0);

    // сорок дорожек не помещаются и самыми низкими
    for _ in 0..30 {
        harness.state_mut().editor.add_track(true);
    }
    harness.run_steps(2);
    click(&mut harness, FIT);
    assert_eq!(common_height(&harness), TRACK_HEIGHT_LEAST);
    assert_eq!(lane(&harness, 1).top(), top);
    let said = &harness.state().editor.notice().unwrap().text;
    assert!(said.starts_with("Все дорожки сразу не помещаются"), "{said}");
}

#[test]
fn the_slider_and_the_buttons_under_the_panels_set_the_height() {
    let mut harness = live_tall_window("heights-slider");
    let slider = rect(&harness, SLIDER);
    let percent = |harness: &Window| {
        let node = harness.get_by_label(SLIDER);
        node.accesskit_node().numeric_value().unwrap()
    };
    assert_eq!(percent(&harness), 100.0);
    let y = slider.center().y;
    let (left, right) = (pos2(slider.left() + 2.0, y), pos2(slider.right() - 2.0, y));
    press(&mut harness, right, NONE);
    assert_eq!(common_height(&harness), TRACK_HEIGHT_MOST);
    harness.run_steps(30);
    press(&mut harness, left, NONE);
    assert_eq!(common_height(&harness), TRACK_HEIGHT_LEAST);
    assert_eq!(percent(&harness), 29.0);
    assert_eq!(lane(&harness, 3).height(), TRACK_HEIGHT_LEAST);

    double_click(&mut harness, left);
    assert_eq!(common_height(&harness), TRACK_HEIGHT);

    // касание сенсорной панели: нажатие и отпускание приходят в одном кадре
    harness.run_steps(30);
    let tap = [
        Event::PointerMoved(right),
        button(right, true, NONE),
        button(right, false, NONE),
    ];
    harness.input_mut().events.extend(tap);
    harness.run_steps(2);
    assert_eq!(common_height(&harness), TRACK_HEIGHT_MOST);
    // правая кнопка ползунок не двигает
    right_click(&mut harness, left);
    assert_eq!(common_height(&harness), TRACK_HEIGHT_MOST);
    run(&mut harness, Command::TracksNormal);

    // ручку взяли не за середину: она не прыгает, а у обычной высоты притягивается к ней
    let travel = slider.x_range().shrink(5.0);
    let share = (TRACK_HEIGHT / TRACK_HEIGHT_LEAST).ln() / (TRACK_HEIGHT_MOST / TRACK_HEIGHT_LEAST).ln();
    let thumb = pos2(travel.min + share * travel.span(), y);
    let grab = thumb + vec2(3.5, 1.0);
    harness.run_steps(30);
    let hint = |harness: &Window| harness.query_by_label_contains("тяните вбок").is_some();
    move_to(&mut harness, grab);
    harness.run_steps(60);
    assert!(hint(&harness));
    down(&mut harness, grab, NONE);
    harness.run_steps(3);
    assert_eq!(common_height(&harness), TRACK_HEIGHT);
    assert!(!hint(&harness));
    move_to(&mut harness, grab + vec2(2.0, 0.0));
    assert_eq!(common_height(&harness), TRACK_HEIGHT);
    move_to(&mut harness, grab + vec2(20.0, 0.0));
    let expected = TRACK_HEIGHT * (16.0_f32.ln() * 20.0 / travel.span()).exp();
    assert_close(common_height(&harness), expected, 0.5);
    // за концом хода ручка стоит, и указатель, вернувшись, берёт её там же
    move_to(&mut harness, grab + vec2(900.0, 40.0));
    assert_eq!(common_height(&harness), TRACK_HEIGHT_MOST);
    move_to(&mut harness, grab + vec2(20.0, 0.0));
    assert_close(common_height(&harness), expected, 0.5);
    up(&mut harness, grab + vec2(20.0, 0.0));

    run(&mut harness, Command::TracksNormal);
    click(&mut harness, "Дорожки ниже");
    assert_close(common_height(&harness), TRACK_HEIGHT / 1.25, 0.01);
    click(&mut harness, "Дорожки выше");
    click(&mut harness, "Дорожки выше");
    assert_close(common_height(&harness), TRACK_HEIGHT * 1.25, 0.01);
    harness.check_accessibility();
}

/// Что есть на панели первой дорожки такой высоты и чего на ней уже нет.
fn controls(harness: &Window) -> (Vec<&'static str>, Vec<&'static str>) {
    [
        "Имя дорожки 1",
        "Эффекты дорожки 1",
        "Выделить дорожку 1",
        "Ползунок громкости дорожки 1",
        "Громкость дорожки 1",
        "Ручка панорамы дорожки 1",
        "Запись на дорожку 1",
        "Огибающая дорожки 1",
        "Панорама дорожки 1",
        "Пик дорожки 1",
    ]
    .into_iter()
    .partition(|label| has(harness, label))
}

#[test]
fn a_low_track_keeps_what_fits_in_it() {
    let mut harness = tall_window("heights-low");
    let mut seen = Vec::new();
    for height in [104.0, 97.0, 96.0, 66.0, 65.0, 46.0, 45.0, 30.0] {
        stretch_tracks(&mut harness, height);
        let (shown, hidden) = controls(&harness);
        seen.push((height as u32, hidden.len()));
        // всё, что видно, стоит внутри панели и друг на друга не заходит
        let lane = lane(&harness, 1);
        let mut places: Vec<(&str, Rect)> = Vec::new();
        for label in shown {
            let place = rect(&harness, label);
            assert!(
                place.top() >= lane.top() && place.bottom() <= lane.bottom(),
                "{label} выходит за дорожку высотой {height}: {place:?} из {lane:?}"
            );
            for (other, taken) in &places {
                let over = taken.intersect(place);
                assert!(
                    over.width() < 1.0 || over.height() < 1.0,
                    "на высоте {height} {label} заходит на {other}: {over:?}"
                );
            }
            places.push((label, place));
        }
        // место для подсказки урока есть на любой высоте
        for part in [
            Anchor::Volume,
            Anchor::Envelope,
            Anchor::Arm,
            Anchor::Fx,
            Anchor::Meter,
        ] {
            let place = anchor::drawn(&harness.ctx, part);
            let place = place.unwrap_or_else(|| panic!("{} не отмечено", part.name()));
            assert!(place.top() >= lane.top() - 0.5 && place.bottom() <= lane.bottom() + 0.5);
        }
    }
    assert_eq!(
        seen,
        [
            (104, 0),
            (97, 0),
            (96, 3),
            (66, 3),
            (65, 7),
            (46, 7),
            (45, 7),
            (30, 7)
        ]
    );

    // на самой низкой кнопки и галочка работают
    let row = lane(&harness, 1).y_range();
    let mute = harness
        .get_all_by_role_and_label(Role::Button, "M")
        .find(|button| row.contains(button.rect().center().y));
    mute.expect("кнопка M дорожки").click();
    harness.run_steps(2);
    assert!(harness.state().editor.project().tracks[0].mute);
    click(&mut harness, "Выделить дорожку 1");
    let first = track(&harness, 1);
    assert_eq!(harness.state().editor.ticked_tracks(), [first]);
    harness.check_accessibility();
}

#[test]
fn a_number_being_typed_is_kept_when_the_track_gets_too_low_for_it() {
    let mut harness = tall_window("heights-typed");
    let gain = |harness: &Window| harness.state().editor.project().tracks[0].gain_db;
    let pan = |harness: &Window| harness.state().editor.project().tracks[0].pan;
    let field = rect(&harness, "Громкость дорожки 1").center();
    press(&mut harness, field, NONE);
    type_text(&mut harness, "-6");
    assert_eq!(gain(&harness), 0.0);
    stretch_tracks(&mut harness, 50.0);
    assert!(!has(&harness, "Громкость дорожки 1"));
    assert_eq!(gain(&harness), -6.0);
    assert!(!harness.state().editor.previewing());

    stretch_tracks(&mut harness, 104.0);
    let field = rect(&harness, "Панорама дорожки 1").center();
    press(&mut harness, field, NONE);
    type_text(&mut harness, "30");
    stretch_tracks(&mut harness, 80.0);
    assert_close(pan(&harness), 0.3, 0.001);
    assert!(!harness.state().editor.previewing());

    // ползунок держат, а дорожку делают ниже колесом
    let thumb = rect(&harness, "Ползунок громкости дорожки 1").center();
    press(&mut harness, thumb, NONE);
    let held = gain(&harness);
    down(&mut harness, thumb, NONE);
    let aside = thumb + vec2(-20.0, 0.0);
    move_to(&mut harness, aside);
    assert_eq!(gain(&harness), held);
    turn(&mut harness, aside, -4.0, CTRL);
    assert!(gain(&harness) < held, "{} из {held}", gain(&harness));
    assert!(!harness.state().editor.previewing());
    let kept = gain(&harness);
    up(&mut harness, aside);
    stretch_tracks(&mut harness, 104.0);
    assert_eq!(gain(&harness), kept);
}

#[test]
fn items_are_moved_and_trimmed_on_tracks_of_any_height() {
    let mut harness = tall_window("heights-items");
    harness.state_mut().editor.set_snap(false);
    stretch_tracks(&mut harness, 32.0);
    let at = edge(&harness, 3);
    drag(&mut harness, at, at + vec2(0.0, 150.0), NONE);
    assert_eq!(lane(&harness, 3).height(), 182.0);

    // с низкой дорожки на высокую и дальше вниз, к той, что под ней
    let grab = pos2(x_of(&harness, 14.0), lane(&harness, 1).center().y + 3.0);
    let to = |harness: &Window, number: usize| pos2(grab.x, lane(harness, number).center().y);
    let third = to(&harness, 3);
    drag(&mut harness, grab, third, NONE);
    assert!(items(&harness, 1).is_empty());
    assert_eq!(items(&harness, 3).len(), 1);
    assert_eq!(items(&harness, 3)[0].pos, secs(0.0));
    let fourth = to(&harness, 4);
    drag(&mut harness, third, fourth, NONE);
    assert_eq!(items(&harness, 4).len(), 1);

    // на низкой дорожке у элемента есть и край, и ручка фейда в верхнем углу
    harness.state_mut().editor.view.left = -1.0;
    harness.run_steps(2);
    let lane4 = lane(&harness, 4);
    let start = x_of(&harness, 0.0);
    let handle = pos2(start + 5.0, lane4.top() + 6.0);
    drag(&mut harness, handle, handle + vec2(100.0, 0.0), NONE);
    let item = &items(&harness, 4)[0];
    assert_close(item.fade_in.len.as_secs_f64() as f32, 2.0, 0.15);
    assert_eq!(item.pos, secs(0.0));
    let side = pos2(start + 1.5, lane4.bottom() - 8.0);
    drag(&mut harness, side, side + vec2(50.0, 0.0), NONE);
    assert_close(items(&harness, 4)[0].pos.as_secs_f64() as f32, 1.0, 0.1);

    // громкость колесом с Alt: у элемента, а не у полос под дорожкой
    let fourth = track(&harness, 4);
    harness.state_mut().editor.toggle_envelope(fourth);
    harness.run_steps(2);
    let strip = rect(&harness, "Полоса огибающей дорожки 4").center();
    let gain = |harness: &Window| items(harness, 4)[0].gain_db;
    let zoom = view(&harness).px_per_sec;
    turn(&mut harness, strip, 1.0, Modifiers::ALT);
    harness.run_steps(8);
    assert_eq!(gain(&harness), 0.0);
    assert_ne!(
        view(&harness).px_per_sec,
        zoom,
        "мимо элемента колесо меняет масштаб"
    );
    let over = pos2(x_of(&harness, 6.0), lane(&harness, 4).center().y);
    turn(&mut harness, over, 2.0, Modifiers::ALT);
    harness.run_steps(8);
    assert_eq!(gain(&harness), 2.0);
    right_click(&mut harness, over);
    assert!(
        has(&harness, "Заглушить элемент"),
        "меню элемента открывается и на низкой дорожке"
    );
}

#[test]
fn the_delay_of_a_low_track_opens_from_its_menu() {
    let mut harness = tall_window("heights-delay");
    stretch_tracks(&mut harness, 30.0);
    let at = panel(&harness, 2);
    right_click(&mut harness, at);
    click(&mut harness, "Задержка дорожки…");
    let field = rect(&harness, "Поле задержки дорожки 2");
    assert!(
        (field.center().y - lane(&harness, 2).center().y).abs() < 90.0 && field.left() < 260.0,
        "окошко открылось у своей дорожки: {field:?}"
    );
    press(&mut harness, field.center(), NONE);
    type_text(&mut harness, "12");
    key(&mut harness, NONE, Key::Enter);
    let delay = harness.state().editor.project().tracks[1].delay;
    assert_close(delay.as_secs_f64() as f32, 0.012, 1e-6);
    key(&mut harness, NONE, Key::Escape);
    assert!(!has(&harness, "Поле задержки дорожки 2"));
}

#[test]
fn the_common_height_is_remembered_once_it_rests() {
    let file = scratch("heights-remembered-view")
        .join("editor")
        .join("view.json");
    let remember = |harness: &mut Window| {
        let ctx = harness.ctx.clone();
        harness.state_mut().remember_view(Some(file.clone()), &ctx);
        harness.run_steps(2);
    };
    let mut harness = live_tall_window("heights-remembered");
    remember(&mut harness);
    harness.run_steps(60);
    assert!(!file.exists(), "ничего не менялось");
    // колесо крутят щелчок за щелчком: файл ждёт, пока высота постоит
    let at = lane(&harness, 1).center();
    for _ in 0..4 {
        turn(&mut harness, at, 1.0, CTRL);
        assert!(!file.exists());
    }
    harness.run_steps(40);
    let height = common_height(&harness);
    assert_close(height, TRACK_HEIGHT * 0.8_f32.exp(), 0.1);
    assert_close(Prefs::load(&file).track_height, height, 0.01);
    // своя высота одной дорожки туда не пишется
    let was = std::fs::read_to_string(&file).unwrap();
    let at = edge(&harness, 1);
    drag(&mut harness, at, at + vec2(0.0, 30.0), NONE);
    harness.run_steps(60);
    assert_eq!(std::fs::read_to_string(&file).unwrap(), was);

    // окно открыли заново: дорожки такие же
    let (mut again, _) = live_window(vec![]);
    remember(&mut again);
    again.state_mut().editor.add_track(true);
    again.run_steps(2);
    assert_eq!(lane(&again, 1).height(), height.round());
    // высоту поменяли перед самым закрытием
    key(&mut again, CTRL, Key::ArrowDown);
    let height = common_height(&again);
    drop(again);
    assert_close(Prefs::load(&file).track_height, height, 0.01);
}

#[test]
fn heights_of_their_own_are_kept_in_the_project_file() {
    let path = scratch("heights-file-project").join("служение.mixproj");
    let mut harness = tall_window("heights-file");
    assert!(harness.state_mut().editor.save_as(&path));
    let text = || std::fs::read_to_string(&path).unwrap();
    let plain = text();
    assert!(!plain.contains("look"));
    let saves = |harness: &Window| harness.state().enabled(Command::Save);
    assert!(!saves(&harness));

    // общая высота в файл проекта не идёт, а своя — да, хотя несохранённым проект от неё не станет
    stretch_tracks(&mut harness, 60.0);
    assert!(!saves(&harness));
    let at = edge(&harness, 2);
    drag(&mut harness, at, at + vec2(0.0, 60.0), NONE);
    assert!(!harness.state().editor.session().is_dirty());
    assert!(saves(&harness));
    run(&mut harness, Command::Save);
    assert!(!saves(&harness));
    let second = track(&harness, 2);
    let kept: serde_json::Value = serde_json::from_str(&text()).unwrap();
    let own = kept["look"]["trackHeights"].as_object().unwrap();
    assert_eq!(own.len(), 1);
    let times = own[&second.0.to_string()].as_f64().unwrap();
    assert_close(times as f32, 2.0, 0.001);

    // в другом окне общая высота своя, а эта дорожка всё так же вдвое выше остальных
    let (mut again, _) = window(vec![]);
    assert!(again.state_mut().editor.open_project(&path));
    settle(&mut again);
    assert_eq!(lane(&again, 1).height(), TRACK_HEIGHT);
    assert_eq!(lane(&again, 2).height(), 2.0 * TRACK_HEIGHT);
    assert!(!saves(&again));
    // удалённой дорожки в файле нет
    again.state_mut().editor.remove_track(second);
    settle(&mut again);
    run(&mut again, Command::Save);
    assert!(!text().contains("look"));
    // у нового проекта все дорожки одинаковы
    again.state_mut().editor.undo();
    again.state_mut().editor.new_project();
    for _ in 0..3 {
        again.state_mut().editor.add_track(true);
    }
    again.run_steps(2);
    assert!([1, 2, 3].map(|number| lane(&again, number).height()) == [TRACK_HEIGHT; 3]);
}
