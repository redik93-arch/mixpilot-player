//! Рабочее поле в тестах: лента с дорожками, которые все сразу в окно не помещаются, что и где на
//! ней видно и колесо мыши над ней.

use super::window::{add_recording, live_window, send, settle, window, Window};
use egui::{vec2, Event, Modifiers, MouseWheelSource, MouseWheelUnit, Pos2, Rect, TouchPhase};
use egui_kittest::kittest::Queryable;
use mixpilot_editor::view::TimeView;
use mixpilot_editor_core::{Project, Time, TrackId};

pub fn rect(harness: &Window, label: &str) -> Rect {
    harness.get_by_label(label).rect()
}

pub fn lane(harness: &Window, number: usize) -> Rect {
    rect(harness, &format!("Лента дорожки {number}"))
}

pub fn view(harness: &Window) -> TimeView {
    harness.state().editor.view
}

/// Какой момент сейчас под точкой `x` окна, секунды.
pub fn under(harness: &Window, x: f32) -> f64 {
    let from = rect(harness, "Линейка времени").left();
    view(harness).secs_at((x - from) as f64)
}

#[track_caller]
pub fn assert_near(actual: f64, expected: f64) {
    assert!((actual - expected).abs() < 1e-6, "{actual} вместо {expected}");
}

/// Нажать клавишу, с которой сейчас покрутят колесо. Человек делает это чуть раньше, чем крутит, а Ctrl,
/// который пришёл вместе с колесом, считается щипком на сенсорной панели.
fn hold_first(harness: &mut Window, modifiers: Modifiers) {
    send(harness, Event::ModifiersChanged(modifiers));
    harness.run_steps(3);
}

/// Повернуть колесо над точкой `at`: `notches` щелчков от себя (или на себя, если меньше нуля).
pub fn turn(harness: &mut Window, at: Pos2, notches: f32, modifiers: Modifiers) {
    send(harness, Event::PointerMoved(at));
    hold_first(harness, modifiers);
    send(
        harness,
        Event::MouseWheel {
            unit: MouseWheelUnit::Line,
            delta: vec2(0.0, notches),
            phase: TouchPhase::Move,
            source: MouseWheelSource::Unknown,
            modifiers,
        },
    );
    harness.run_steps(12);
    send(harness, Event::ModifiersChanged(Modifiers::NONE));
}

/// Сделать все дорожки высотой `height` точек: колесом с Ctrl над линейкой. Мелкие шаги колеса, как у
/// мыши с плавной прокруткой, складываются точно.
pub fn stretch_tracks(harness: &mut Window, height: f32) {
    let at = rect(harness, "Линейка времени").center();
    let now = harness.state().editor.heights().all();
    send(harness, Event::PointerMoved(at));
    hold_first(harness, Modifiers::COMMAND);
    send(
        harness,
        Event::MouseWheel {
            unit: MouseWheelUnit::Point,
            delta: vec2(0.0, 200.0 * (height / now).ln()),
            phase: TouchPhase::Move,
            source: MouseWheelSource::Unknown,
            modifiers: Modifiers::COMMAND,
        },
    );
    harness.run_steps(24);
    send(harness, Event::ModifiersChanged(Modifiers::NONE));
    let now = harness.state().editor.heights().all();
    assert!((now - height).abs() < 0.1, "дорожки высотой {now}, а не {height}");
}

/// Окно с десятью дорожками, все сразу в него не помещаются. На первой лежит минута записи, лента
/// стоит на десятой секунде, дорожки пролистаны до начала.
pub fn tall_window(name: &str) -> Window {
    let mut harness = window(vec![]).0;
    fill(&mut harness, name);
    harness
}

/// Такое же окно, но кадры в нём идут 60 раз в секунду, как на настоящем экране: движение пальцев
/// по трекпаду и разгон после них зависят от времени.
pub fn live_tall_window(name: &str) -> Window {
    let mut harness = live_window(vec![]).0;
    fill(&mut harness, name);
    harness
}

fn fill(harness: &mut Window, name: &str) {
    add_recording(harness, name, 60.0);
    for _ in 1..10 {
        harness.state_mut().editor.add_track(true);
        settle(harness);
    }
    let editor = &mut harness.state_mut().editor;
    let first = editor.project().tracks[0].id;
    editor.show_track(first);
    editor.clear_selection();
    editor.view = TimeView {
        px_per_sec: 50.0,
        left: 10.0,
    };
    // список едет к первой дорожке плавно, а потом видно, что он встал
    let mut row = f32::NAN;
    while row != lane(harness, 1).top() {
        row = lane(harness, 1).top();
        harness.run_steps(8);
    }
    let top = rect(harness, "Ползунок громкости мастера").bottom();
    assert!(
        row > top && row < top + 30.0,
        "дорожки пролистаны до начала: {row}"
    );
}

/// Всё, чего движение поля менять не должно: проект, курсор, выделение и выбранная дорожка.
pub fn untouched(harness: &Window) -> (Project, Time, usize, Option<TrackId>, u64) {
    let editor = &harness.state().editor;
    (
        editor.shown().clone(),
        editor.cursor(),
        editor.selection().len(),
        editor.selected_track(),
        editor.session().serial(),
    )
}
