//! Задержка дорожки в окне: часы в её панели и окошко у них, пункты меню и то же число в микшере.
//! Как звучит дорожка с задержкой, проверено в программе звука.

mod common;

use common::window::{
    add_recording, click, double_click, down, drag, key, live_window, move_to, press, right_click, settle,
    type_text, up, window, Window, CTRL,
};
use common::{scratch, tone, RATE};
use egui::accesskit::Toggled;
use egui::{pos2, vec2, Key, Modifiers, Pos2};
use egui_kittest::kittest::{NodeT, Queryable};
use mixpilot_editor_core::{Action, Time, TrackId};

const CLOCK: &str = "Задержка дорожки 1";
const FIELD: &str = "Поле задержки дорожки 1";
const MIXER: &str = "Задержка дорожки 1 в микшере";

fn ms(value: f64) -> Time {
    Time::from_millis_f64(value)
}

/// Задержка первой дорожки, записанная в проекте.
fn delay(harness: &Window) -> Time {
    harness.state().editor.project().tracks[0].delay
}

/// Задержка, с которой первая дорожка сейчас звучит.
fn heard(harness: &Window) -> Time {
    harness.state().editor.shown().tracks[0].delay
}

fn value(harness: &Window, name: &str) -> String {
    harness.get_by_label(name).value().unwrap_or_default()
}

fn center(harness: &Window, name: &str) -> Pos2 {
    harness.get_by_label(name).rect().center()
}

fn lit(harness: &Window, name: &str) -> bool {
    harness.get_by_label(name).accesskit_node().toggled() == Some(Toggled::True)
}

fn open(harness: &Window, name: &str) -> bool {
    harness.query_by_label(name).is_some()
}

/// Проект из `count` дорожек, на каждой по записи.
fn tracks(harness: &mut Window, name: &str, count: usize) -> Vec<TrackId> {
    let dir = scratch(name);
    let files: Vec<_> = (0..count).map(|k| dir.join(format!("{k}.wav"))).collect();
    for file in &files {
        tone(file, RATE, 2, 1.0);
    }
    assert_eq!(harness.state_mut().editor.import_files(&files), count);
    settle(harness);
    let project = harness.state().editor.project();
    project.tracks.iter().map(|track| track.id).collect()
}

#[test]
fn the_clock_of_a_track_opens_its_delay() {
    let (mut harness, _) = window(vec![]);
    add_recording(&mut harness, "track-delay-clock", 1.0);
    assert!(!lit(&harness, CLOCK) && !open(&harness, FIELD));
    assert_eq!(value(&harness, CLOCK), "0 мс");

    click(&mut harness, CLOCK);
    assert_eq!(value(&harness, FIELD), "0 мс");
    let field = center(&harness, FIELD);
    press(&mut harness, field, Modifiers::NONE);
    type_text(&mut harness, "-42,05");
    assert_eq!(heard(&harness), ms(-42.05), "набранное уже слышно");
    assert_eq!(delay(&harness), Time::ZERO, "но ещё не записано");
    key(&mut harness, Modifiers::NONE, Key::Enter);
    assert_eq!(delay(&harness), ms(-42.05));
    assert!(open(&harness, FIELD), "окошко остаётся: число ещё подбирают");
    assert!(lit(&harness, CLOCK));
    assert_eq!(value(&harness, CLOCK), "−42,05 мс");
    assert_eq!(value(&harness, FIELD), "−42,05 мс");
    let editor = &harness.state().editor;
    assert_eq!(editor.session().undo_label(), Some("Задержка дорожки"));

    // тянут вправо: слышно сразу, а записывается одним шагом, когда отпустили
    let steps = editor.session().serial();
    down(&mut harness, field, Modifiers::NONE);
    move_to(&mut harness, field + vec2(20.0, 0.0));
    move_to(&mut harness, field + vec2(60.0, 0.0));
    assert!(heard(&harness) > ms(-35.0), "{:?}", heard(&harness));
    assert_eq!(delay(&harness), ms(-42.05));
    up(&mut harness, field + vec2(60.0, 0.0));
    harness.run_steps(2);
    assert_eq!(delay(&harness), heard(&harness));
    assert!(
        (ms(-35.0)..ms(-25.0)).contains(&delay(&harness)),
        "{:?}",
        delay(&harness)
    );
    assert_eq!(harness.state().editor.session().serial(), steps + 1);

    // дальше секунды дорожку не сдвинуть
    press(&mut harness, field, Modifiers::NONE);
    type_text(&mut harness, "5000");
    key(&mut harness, Modifiers::NONE, Key::Enter);
    assert_eq!(delay(&harness), ms(1000.0));
    assert_eq!(value(&harness, FIELD), "+1000 мс");

    click(&mut harness, "Убрать");
    assert_eq!(delay(&harness), Time::ZERO);
    assert!(!lit(&harness, CLOCK) && open(&harness, FIELD));
    assert!(harness.get_by_label("Убрать").accesskit_node().is_disabled());

    // повторный щелчок по часам закрывает окошко
    click(&mut harness, CLOCK);
    assert!(!open(&harness, FIELD));
}

#[test]
fn escape_drops_the_number_and_a_click_elsewhere_writes_it() {
    let (mut harness, _) = window(vec![]);
    add_recording(&mut harness, "track-delay-escape", 1.0);
    let steps = harness.state().editor.session().serial();
    click(&mut harness, CLOCK);
    let field = center(&harness, FIELD);
    press(&mut harness, field, Modifiers::NONE);
    type_text(&mut harness, "15");
    assert_eq!(heard(&harness), ms(15.0));
    key(&mut harness, Modifiers::NONE, Key::Escape);
    harness.run_steps(2);
    let editor = &harness.state().editor;
    assert!(!editor.previewing());
    assert_eq!((heard(&harness), delay(&harness)), (Time::ZERO, Time::ZERO));
    assert_eq!(editor.session().serial(), steps);

    // Escape посреди протяжки тоже возвращает прежнее
    if !open(&harness, FIELD) {
        click(&mut harness, CLOCK);
    }
    down(&mut harness, field, Modifiers::NONE);
    move_to(&mut harness, field + vec2(20.0, 0.0));
    move_to(&mut harness, field + vec2(60.0, 0.0));
    assert!(heard(&harness) > Time::ZERO);
    key(&mut harness, Modifiers::NONE, Key::Escape);
    up(&mut harness, field + vec2(60.0, 0.0));
    harness.run_steps(2);
    let editor = &harness.state().editor;
    assert!(!editor.previewing());
    assert_eq!((heard(&harness), delay(&harness)), (Time::ZERO, Time::ZERO));
    assert_eq!(editor.session().serial(), steps);

    // щелчок мимо окошка закрывает его, а набранное записывается, как у громкости и панорамы
    if !open(&harness, FIELD) {
        click(&mut harness, CLOCK);
    }
    press(&mut harness, field, Modifiers::NONE);
    type_text(&mut harness, "7,5");
    press(&mut harness, pos2(900.0, 640.0), Modifiers::NONE);
    harness.run_steps(2);
    assert!(!open(&harness, FIELD));
    assert_eq!(delay(&harness), ms(7.5));
    assert_eq!(harness.state().editor.session().serial(), steps + 1);
}

#[test]
fn a_double_click_takes_the_delay_away() {
    let (mut harness, _) = live_window(vec![]);
    add_recording(&mut harness, "track-delay-reset", 1.0);
    let editor = &mut harness.state_mut().editor;
    let track = editor.project().tracks[0].id;
    editor.apply(Action::SetTrackDelay {
        track,
        delay: ms(30.0),
    });
    harness.run_steps(2);
    click(&mut harness, CLOCK);
    let field = center(&harness, FIELD);
    double_click(&mut harness, field);
    assert_eq!(delay(&harness), Time::ZERO);
    let editor = &harness.state().editor;
    assert!(!editor.previewing());
    let steps = editor.session().serial();
    double_click(&mut harness, field);
    assert_eq!(harness.state().editor.session().serial(), steps, "убирать нечего");
}

#[test]
fn the_menus_open_the_delay_of_a_track() {
    let (mut harness, _) = window(vec![]);
    let tracks = tracks(&mut harness, "track-delay-menus", 9);
    // правая кнопка на панели дорожки
    let spot = harness.get_by_label("Панель дорожки 1").rect().right_bottom() - vec2(8.0, 8.0);
    right_click(&mut harness, spot);
    click(&mut harness, "Задержка дорожки…");
    harness.run_steps(3);
    assert!(open(&harness, FIELD));
    assert_eq!(harness.state().editor.selected_track(), Some(tracks[0]));
    key(&mut harness, Modifiers::NONE, Key::Escape);
    assert!(!open(&harness, FIELD));

    // меню «Дорожка»: выбранную дорожку сначала видно, потом рядом открывается окошко
    harness.state_mut().editor.select_track(tracks[8]);
    harness.run_steps(2);
    let screen = harness.get_by_label("Прокрутка ленты").rect().top();
    let bottom = |harness: &Window| harness.get_by_label("Панель дорожки 9").rect().bottom();
    assert!(bottom(&harness) > screen, "девятой дорожки пока не видно");
    click(&mut harness, "Дорожка");
    click(&mut harness, "Задержка дорожки…");
    harness.run_steps(30);
    let field = "Поле задержки дорожки 9";
    assert!(open(&harness, field));
    assert!(
        bottom(&harness) <= screen + 1.0,
        "{} и {screen}",
        bottom(&harness)
    );
    let at = center(&harness, field);
    press(&mut harness, at, Modifiers::NONE);
    type_text(&mut harness, "3");
    key(&mut harness, Modifiers::NONE, Key::Enter);
    let project = harness.state().editor.project();
    let delays: Vec<Time> = project.tracks.iter().map(|track| track.delay).collect();
    assert_eq!(delays[..8], [Time::ZERO; 8]);
    assert_eq!(delays[8], ms(3.0));

    // дорожка не выбрана: настраивать нечего
    key(&mut harness, Modifiers::NONE, Key::Escape);
    harness.state_mut().editor.unselect_track();
    click(&mut harness, "Дорожка");
    let item = harness.get_by_label("Задержка дорожки…");
    assert!(item.accesskit_node().is_disabled());
}

#[test]
fn the_mixer_shows_and_sets_the_same_delay() {
    let (mut harness, _) = window(vec![]);
    let tracks = tracks(&mut harness, "track-delay-mixer", 2);
    key(&mut harness, CTRL, Key::M);
    let strip = harness.get_by_label("Столбик дорожки 1 в микшере").rect();
    let field = harness.get_by_label(MIXER).rect();
    assert!(strip.contains_rect(field), "{field:?} в {strip:?}");
    assert_eq!(value(&harness, MIXER), "0 мс");

    press(&mut harness, field.center(), Modifiers::NONE);
    type_text(&mut harness, "-42,05");
    assert_eq!(heard(&harness), ms(-42.05));
    key(&mut harness, Modifiers::NONE, Key::Enter);
    assert_eq!(delay(&harness), ms(-42.05));
    assert_eq!(value(&harness, CLOCK), "−42,05 мс", "и у часов на дорожке то же");
    assert_eq!(value(&harness, "Задержка дорожки 2 в микшере"), "0 мс");
    // самое длинное число не шире столбика
    let shown = harness.get_by_label(MIXER).rect();
    assert_eq!(shown, field);

    // тянут, а микшер закрыли: брошено
    let steps = harness.state().editor.session().serial();
    down(&mut harness, field.center(), Modifiers::NONE);
    move_to(&mut harness, field.center() + vec2(20.0, 0.0));
    move_to(&mut harness, field.center() + vec2(60.0, 0.0));
    assert!(heard(&harness) > ms(-42.0));
    harness.state_mut().editor.set_mixer_open(false);
    harness.run_steps(2);
    up(&mut harness, field.center());
    let editor = &harness.state().editor;
    assert!(!editor.previewing());
    assert_eq!(editor.session().serial(), steps);
    assert_eq!(delay(&harness), ms(-42.05));

    // дорожку удалили, пока число набирали, и вернули: брошено
    harness.state_mut().editor.set_mixer_open(true);
    harness.run_steps(2);
    press(&mut harness, field.center(), Modifiers::NONE);
    type_text(&mut harness, "100");
    assert_eq!(heard(&harness), ms(100.0));
    assert!(harness.state_mut().editor.remove_track(tracks[0]));
    harness.run_steps(2);
    harness.state_mut().editor.undo();
    harness.run_steps(3);
    press(
        &mut harness,
        strip.center_bottom() - vec2(0.0, 14.0),
        Modifiers::NONE,
    );
    harness.run_steps(2);
    let editor = &harness.state().editor;
    assert!(!editor.previewing());
    assert_eq!(editor.session().redo_label(), Some("Удалить дорожку"));
    assert_eq!(delay(&harness), ms(-42.05));

    let at = center(&harness, MIXER);
    drag(&mut harness, at, at + vec2(300.0, 0.0), Modifiers::NONE);
    assert!(delay(&harness) > ms(0.0), "{:?}", delay(&harness));
}
