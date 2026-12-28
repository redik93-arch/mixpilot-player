//! Огибающая громкости дорожки на ленте: полоса под дорожкой, кнопка в панели и клавиша V,
//! точки двойным щелчком и щелчком с Shift, перенос точки мышью, меню полосы и перенос элемента
//! на другую дорожку мимо полосы огибающей.

mod common;

use common::window::{
    click, double_click, down, drag, key, live_window, move_to, press, right_click, send, settle, up,
    window_with_recording, Window, CTRL,
};
use common::{editor, scratch, secs, tone, RATE};
use egui::accesskit::Toggled;
use egui::{vec2, Event, Key, Modifiers, Pos2, Rect};
use egui_kittest::kittest::{NodeT, Queryable};
use mixpilot_editor::commands::Command;
use mixpilot_editor_core::{Action, EnvPoint, Time, TrackId};

/// Полоса огибающей дорожки с этим номером.
fn lane(harness: &Window, number: usize) -> Rect {
    harness
        .get_by_label(&format!("Полоса огибающей дорожки {number}"))
        .rect()
}

/// Видна ли полоса огибающей: скрытой полосы среди нарисованного нет.
fn lane_shown(harness: &Window, number: usize) -> bool {
    harness
        .query_by_label(&format!("Полоса огибающей дорожки {number}"))
        .is_some()
}

/// Нажата ли кнопка огибающей в панели первой дорожки.
fn toggled(harness: &Window) -> Option<Toggled> {
    harness
        .get_by_label("Огибающая дорожки 1")
        .accesskit_node()
        .toggled()
}

/// Надпись на кнопке огибающей в панели первой дорожки.
fn button_text(harness: &Window) -> String {
    harness
        .get_by_label("Огибающая дорожки 1")
        .value()
        .unwrap_or_default()
}

/// Высота громкости `db` на полосе: +12 дБ в восьми точках от её верха, −24 дБ в восьми точках
/// от низа, между ними — ровно.
fn y_of(lane: Rect, db: f32) -> f32 {
    let (top, bottom) = (lane.top() + 8.0, lane.bottom() - 8.0);
    top + (12.0 - db) / 36.0 * (bottom - top)
}

/// Громкость на высоте `y` полосы, с шагом в десятую долю децибела, как её ставит лента.
fn db_at(lane: Rect, y: f32) -> f32 {
    let (top, bottom) = (lane.top() + 8.0, lane.bottom() - 8.0);
    let db = 12.0 - ((y - top) / (bottom - top)).clamp(0.0, 1.0) * 36.0;
    (db * 10.0).round() / 10.0
}

/// Точка полосы огибающей первой дорожки: момент `time` на высоте громкости `db`.
fn spot(harness: &Window, time: Time, db: f32) -> Pos2 {
    let rect = lane(harness, 1);
    Pos2::new(
        rect.left() + harness.state().editor.view.x_of(time) as f32,
        y_of(rect, db),
    )
}

/// Сколько секунд занимает точка экрана.
fn px(harness: &Window, points: f32) -> Time {
    Time::from_secs_f64(points as f64 / harness.state().editor.view.px_per_sec)
}

/// Место совпало с точностью до сэмпла: путь указателя считается в точках экрана.
#[track_caller]
fn assert_near(actual: Time, expected: Time) {
    let frame = Time::from_frames(1, RATE).0;
    assert!(
        (actual - expected).0.abs() <= 2 * frame,
        "{} с вместо {} с",
        actual.as_secs_f64(),
        expected.as_secs_f64()
    );
}

fn points(harness: &Window) -> Vec<EnvPoint> {
    harness.state().editor.project().tracks[0].volume_envelope.clone()
}

fn steps(harness: &Window) -> u64 {
    harness.state().editor.session().serial()
}

fn undo_label(harness: &Window) -> Option<&str> {
    harness.state().editor.session().undo_label()
}

fn notice(harness: &Window) -> String {
    harness
        .state()
        .editor
        .notice()
        .expect("редактор что-то сообщил")
        .text
        .clone()
}

fn first_track(harness: &Window) -> TrackId {
    harness.state().editor.project().tracks[0].id
}

/// Показать полосу огибающей первой дорожки кнопкой в её панели.
fn show_lane(harness: &mut Window) {
    click(harness, "Огибающая дорожки 1");
    assert!(lane_shown(harness, 1), "полоса огибающей появилась");
}

/// Поставить точки на огибающую первой дорожки: (секунды, децибелы).
fn put_points(harness: &mut Window, points: &[(f64, f32)]) {
    let track = first_track(harness);
    for &(at, gain_db) in points {
        let added = harness.state_mut().editor.apply(Action::AddEnvelopePoint {
            track,
            pos: secs(at),
            gain_db,
        });
        assert!(added.is_some(), "точка на {at} с встала");
    }
    harness.run_steps(2);
}

#[test]
fn the_button_and_the_v_key_show_and_hide_the_lane_under_the_track() {
    let (mut harness, _) = window_with_recording("envelope-toggle", 2.0, vec![]);
    let track = first_track(&harness);
    let before = steps(&harness);
    assert_eq!(toggled(&harness), Some(Toggled::False));
    assert!(!lane_shown(&harness, 1));

    show_lane(&mut harness);
    assert_eq!(toggled(&harness), Some(Toggled::True));
    assert_eq!(
        notice(&harness),
        "Огибающая громкости дорожки 1: двойной щелчок по её полосе ставит точку"
    );
    // полоса стоит прямо под лентой дорожки и так же широка
    let (tape, envelope) = (harness.get_by_label("Лента дорожки 1").rect(), lane(&harness, 1));
    assert_eq!(envelope.x_range(), tape.x_range());
    assert!(
        (envelope.top() - tape.bottom()).abs() <= 1.5,
        "{envelope:?} под {tape:?}"
    );
    // полоса только показана: в проекте ничего не изменилось
    assert_eq!(steps(&harness), before);

    // клавиша V — огибающая выбранной дорожки
    harness.state_mut().editor.select_track(track);
    key(&mut harness, Modifiers::NONE, Key::V);
    assert!(!lane_shown(&harness, 1));
    assert_eq!(toggled(&harness), Some(Toggled::False));
    assert_eq!(notice(&harness), "Огибающая громкости дорожки 1 скрыта");
    click(&mut harness, "Дорожка");
    assert!(harness.query_by_label("Показать огибающую громкости V").is_some());
    key(&mut harness, Modifiers::NONE, Key::Escape);
    key(&mut harness, Modifiers::NONE, Key::V);
    assert!(lane_shown(&harness, 1));
    click(&mut harness, "Дорожка");
    assert!(harness.query_by_label("Скрыть огибающую громкости V").is_some());
    key(&mut harness, Modifiers::NONE, Key::Escape);

    // дорожка не выбрана, элемент не выделен: V подсказывает, что сделать
    harness.state_mut().editor.unselect_track();
    harness.state_mut().editor.clear_selection();
    harness.run_steps(2);
    assert!(!harness.state().enabled(Command::VolumeEnvelope));
    key(&mut harness, Modifiers::NONE, Key::V);
    assert!(lane_shown(&harness, 1));
    assert_eq!(
        notice(&harness),
        "Сначала выберите дорожку: щёлкните по её панели слева"
    );

    // без выбранной дорожки V берёт дорожку выделенного элемента
    let item = harness.state().editor.project().tracks[0].items[0].id;
    harness.state_mut().editor.click_item(item, false);
    key(&mut harness, Modifiers::NONE, Key::V);
    assert!(!lane_shown(&harness, 1));

    // на кнопке написано, сколько на огибающей точек: так их видно и при скрытой полосе
    assert_eq!(button_text(&harness), "Огибающая");
    put_points(&mut harness, &[(0.5, 0.0), (1.0, -6.0), (1.5, 0.0)]);
    assert_eq!(button_text(&harness), "Огибающая · 3");
}

#[test]
fn a_double_click_puts_a_point_on_the_line_or_at_the_height_of_the_pointer() {
    let (mut harness, _) = live_window(vec![]);
    common::window::add_recording(&mut harness, "envelope-double", 2.0);
    show_lane(&mut harness);
    let before = steps(&harness);

    // у самой линии (на три точки ниже): точка встаёт на линию, на 0 дБ
    let near_line = spot(&harness, secs(0.5), 0.0) + vec2(0.0, 3.0);
    double_click(&mut harness, near_line);
    let added = points(&harness);
    assert_eq!(added.len(), 1, "{added:?}");
    assert_near(added[0].pos, secs(0.5));
    assert_eq!(added[0].gain_db, 0.0);
    assert_eq!(steps(&harness), before + 1);
    assert_eq!(undo_label(&harness), Some("Точка огибающей"));

    // выше линии: точка встаёт на ту громкость, на какой высоте щёлкнули
    let higher = spot(&harness, secs(1.0), 6.0);
    double_click(&mut harness, higher);
    let added = points(&harness);
    assert_eq!(added.len(), 2, "{added:?}");
    assert_near(added[1].pos, secs(1.0));
    assert_eq!(added[1].gain_db, 6.0);

    // между ними, у наклонной линии: точка встаёт на неё, и форма огибающей не меняется
    let between = spot(&harness, secs(0.75), 3.0) + vec2(0.0, 2.0);
    double_click(&mut harness, between);
    let added = points(&harness);
    assert_eq!(added.len(), 3, "{added:?}");
    assert_near(added[1].pos, secs(0.75));
    assert!((added[1].gain_db - 3.0).abs() < 0.05, "{added:?}");
    assert_eq!(steps(&harness), before + 3);

    // двойной щелчок по самой точке новой точки не ставит
    let on_point = spot(&harness, added[2].pos, added[2].gain_db);
    double_click(&mut harness, on_point);
    assert_eq!(points(&harness).len(), 3);
    assert_eq!(steps(&harness), before + 3);
}

#[test]
fn shift_click_puts_a_point_that_follows_the_mouse_at_once() {
    let (mut harness, _) = window_with_recording("envelope-shift", 2.0, vec![]);
    show_lane(&mut harness);
    let before = steps(&harness);
    let at = spot(&harness, secs(1.0), -6.0);
    down(&mut harness, at, Modifiers::SHIFT);
    let added = points(&harness);
    assert_eq!(added.len(), 1, "{added:?}");
    assert_near(added[0].pos, secs(1.0));
    assert_eq!(added[0].gain_db, -6.0);
    assert_eq!(steps(&harness), before + 1);

    // кнопку не отпускали: точка едет за мышью, и подпись у указателя говорит, где она
    let to = at + vec2(60.0, -20.0);
    move_to(&mut harness, at + vec2(30.0, -10.0));
    move_to(&mut harness, to);
    let expected = db_at(lane(&harness, 1), to.y);
    let shown = harness.state().editor.shown().tracks[0].volume_envelope[0];
    assert_eq!(shown.gain_db, expected);
    assert_near(shown.pos, secs(1.0) + px(&harness, 60.0));
    let readout = harness.state().readout().expect("подпись у указателя");
    assert!(
        readout.starts_with("Точка огибающей: ") && readout.contains(" дБ на 0:01."),
        "{readout}"
    );
    // в проекте точка ещё там, где её поставили
    assert_eq!(points(&harness), added);
    up(&mut harness, to);

    let moved = points(&harness);
    assert_eq!(moved.len(), 1);
    assert_eq!(moved[0].gain_db, expected);
    assert_near(moved[0].pos, secs(1.0) + px(&harness, 60.0));
    assert_eq!(steps(&harness), before + 2);
    assert_eq!(undo_label(&harness), Some("Передвинуть точку огибающей"));
    assert!(harness.state().readout().is_none());
    // отмена возвращает точку туда, где её поставили
    key(&mut harness, egui::Modifiers::COMMAND, Key::Z);
    assert_eq!(points(&harness), added);
}

#[test]
fn a_dragged_point_stays_between_its_neighbours_and_escape_drops_the_drag() {
    let (mut harness, _) = window_with_recording("envelope-drag", 2.0, vec![]);
    show_lane(&mut harness);
    put_points(&mut harness, &[(0.5, 0.0), (1.0, -6.0), (1.5, 0.0)]);
    let before = steps(&harness);

    // соседа точка не обгоняет: встаёт на его место, а громкость идёт за мышью
    let middle = spot(&harness, secs(1.0), -6.0);
    let far = Pos2::new(lane(&harness, 1).right() - 4.0, middle.y + 10.0);
    drag(&mut harness, middle, far, Modifiers::NONE);
    let moved = points(&harness);
    assert_eq!(moved[1].pos, secs(1.5), "{moved:?}");
    assert_eq!(moved[1].gain_db, db_at(lane(&harness, 1), far.y));
    assert_eq!((moved[0].pos, moved[2].pos), (secs(0.5), secs(1.5)));
    assert_eq!(steps(&harness), before + 1);

    // ниже полосы громкость упирается в −24 дБ
    let first = spot(&harness, secs(0.5), 0.0);
    drag(&mut harness, first, first + vec2(0.0, 300.0), Modifiers::NONE);
    assert_eq!(points(&harness)[0].gain_db, -24.0);
    assert_eq!(points(&harness)[0].pos, secs(0.5));
    assert_eq!(steps(&harness), before + 2);

    // мышь забрало другое окно: точка остаётся там, куда её довели
    let last = spot(&harness, secs(1.5), 0.0);
    down(&mut harness, last, Modifiers::NONE);
    move_to(&mut harness, last + vec2(-20.0, 10.0));
    let led = harness.state().editor.shown().tracks[0].volume_envelope.clone();
    send(&mut harness, Event::PointerGone);
    harness.run_steps(2);
    send(&mut harness, Event::WindowFocused(false));
    assert_eq!(points(&harness), led);
    assert_eq!(steps(&harness), before + 3);
    send(&mut harness, Event::WindowFocused(true));
    move_to(&mut harness, last + vec2(-60.0, 20.0));
    assert_eq!(harness.state().editor.shown().tracks[0].volume_envelope, led);
    up(&mut harness, last);
    key(&mut harness, CTRL, Key::Z);
    assert_eq!(steps(&harness), before + 2);

    // Escape бросает жест: точка там, где стояла, шага отмены нет
    let recorded = points(&harness);
    let last = spot(&harness, secs(1.5), 0.0);
    down(&mut harness, last, Modifiers::NONE);
    move_to(&mut harness, last + vec2(-40.0, -30.0));
    assert_ne!(harness.state().editor.shown().tracks[0].volume_envelope, recorded);
    key(&mut harness, Modifiers::NONE, Key::Escape);
    assert_eq!(harness.state().editor.shown().tracks[0].volume_envelope, recorded);
    move_to(&mut harness, last + vec2(-60.0, -40.0));
    up(&mut harness, last + vec2(-60.0, -40.0));
    assert_eq!(points(&harness), recorded);
    assert_eq!(steps(&harness), before + 2);

    // щелчок по точке без протяжки ничего не меняет
    press(&mut harness, last, Modifiers::NONE);
    assert_eq!(points(&harness), recorded);
    assert_eq!(steps(&harness), before + 2);
}

#[test]
fn hiding_the_lane_drops_the_point_drag_and_the_hidden_envelope_still_plays() {
    let (mut harness, _) = window_with_recording("envelope-hide-drag", 2.0, vec![]);
    let track = first_track(&harness);
    show_lane(&mut harness);
    put_points(&mut harness, &[(1.0, -6.0)]);
    harness.state_mut().editor.select_track(track);
    let before = steps(&harness);
    let point = spot(&harness, secs(1.0), -6.0);
    down(&mut harness, point, Modifiers::NONE);
    move_to(&mut harness, point + vec2(30.0, 20.0));
    key(&mut harness, Modifiers::NONE, Key::V);
    assert!(!lane_shown(&harness, 1));
    assert_eq!(
        notice(&harness),
        "Огибающая громкости дорожки 1 скрыта, но звучит: на ней 1 точка"
    );
    let editor = &harness.state().editor;
    assert_eq!(editor.shown().tracks[0].volume_envelope, points(&harness));
    up(&mut harness, point + vec2(30.0, 20.0));
    assert_eq!(
        points(&harness),
        [EnvPoint {
            pos: secs(1.0),
            gain_db: -6.0
        }]
    );
    assert_eq!(steps(&harness), before);
}

#[test]
fn the_menu_of_the_lane_removes_a_point_clears_the_points_and_hides_the_lane() {
    let (mut harness, _) = window_with_recording("envelope-menu", 2.0, vec![]);
    show_lane(&mut harness);
    put_points(&mut harness, &[(0.5, 0.0), (1.0, -6.0), (1.5, 0.0)]);

    // на точке: строка с точкой и «Удалить точку»
    let on_point = spot(&harness, secs(1.0), -6.0);
    right_click(&mut harness, on_point);
    assert!(harness.query_by_label("Точка 2: −6,0 дБ на 0:01.000").is_some());
    click(&mut harness, "Удалить точку");
    assert_eq!(
        points(&harness),
        [
            EnvPoint {
                pos: secs(0.5),
                gain_db: 0.0
            },
            EnvPoint {
                pos: secs(1.5),
                gain_db: 0.0
            }
        ]
    );
    assert_eq!(undo_label(&harness), Some("Удалить точку огибающей"));

    // мимо точек: строки точки нет, остальное есть
    let empty = spot(&harness, secs(1.0), 9.0);
    right_click(&mut harness, empty);
    assert!(harness.query_by_label("Удалить точку").is_none());
    click(&mut harness, "Удалить все точки");
    assert!(points(&harness).is_empty());
    assert_eq!(undo_label(&harness), Some("Удалить огибающую"));

    // без точек удалять нечего, а скрыть полосу можно
    let on_line = spot(&harness, secs(1.0), 0.0);
    right_click(&mut harness, on_line);
    assert!(harness
        .get_by_label("Удалить все точки")
        .accesskit_node()
        .is_disabled());
    click(&mut harness, "Скрыть огибающую");
    assert!(!lane_shown(&harness, 1));
    assert_eq!(notice(&harness), "Огибающая громкости дорожки 1 скрыта");

    // то же меню у панели слева от полосы
    show_lane(&mut harness);
    put_points(&mut harness, &[(1.0, 3.0)]);
    let panel = harness
        .get_by_label("Панель огибающей дорожки 1")
        .rect()
        .left_bottom()
        + vec2(20.0, -10.0);
    right_click(&mut harness, panel);
    assert!(harness.query_by_label("Удалить точку").is_none());
    click(&mut harness, "Удалить все точки");
    assert!(points(&harness).is_empty());
}

#[test]
fn a_press_on_the_lane_moves_the_cursor_and_its_panel_chooses_the_track() {
    let (mut harness, _) = window_with_recording("envelope-cursor", 2.0, vec![]);
    let track = first_track(&harness);
    show_lane(&mut harness);
    harness.state_mut().editor.unselect_track();
    let before = steps(&harness);
    let empty = spot(&harness, secs(1.25), 9.0);
    press(&mut harness, empty, Modifiers::NONE);
    assert_near(harness.state().editor.cursor(), secs(1.25));
    assert!(points(&harness).is_empty());
    assert_eq!(steps(&harness), before);

    let panel = harness
        .get_by_label("Панель огибающей дорожки 1")
        .rect()
        .left_bottom()
        + vec2(20.0, -10.0);
    press(&mut harness, panel, Modifiers::NONE);
    assert_eq!(harness.state().editor.selected_track(), Some(track));
}

#[test]
fn an_item_moves_to_the_track_under_the_pointer_past_a_shown_envelope() {
    // на первой дорожке запись в 2 с, на второй и третьей — в 1 с
    let (mut harness, _) = window_with_recording("envelope-move-item", 2.0, vec![]);
    let dir = scratch("envelope-move-item-more");
    let more = ["вторая", "третья"].map(|name| dir.join(format!("{name}.wav")));
    for path in &more {
        tone(path, RATE, 2, 1.0);
    }
    harness.state_mut().editor.set_cursor(secs(0.25));
    harness.state_mut().editor.unselect_track();
    assert_eq!(harness.state_mut().editor.import_files(&more), 2);
    assert_eq!(harness.state().editor.project().tracks.len(), 3);
    settle(&mut harness);
    show_lane(&mut harness);
    let first = harness.state().editor.project().tracks[0].items[0].id;
    let (top, bottom) = (
        harness.get_by_label("Лента дорожки 1").rect(),
        harness.get_by_label("Лента дорожки 2").rect(),
    );
    // между лентами дорожек стоит полоса огибающей первой
    assert!(bottom.top() >= lane(&harness, 1).bottom() - 1.0);

    let grab = Pos2::new(
        top.left() + harness.state().editor.view.x_of(secs(1.6)) as f32,
        top.center().y,
    );
    let dropped = Pos2::new(grab.x, bottom.center().y);
    drag(&mut harness, grab, dropped, Modifiers::ALT);
    // по высоте одних лент, без полосы огибающей, указатель был бы уже на третьей дорожке
    assert_eq!(harness.state().editor.project().find_item(first), Some((1, 0)));

    // на полосу огибающей первой дорожки — значит, на первую дорожку
    let envelope = lane(&harness, 1);
    let back = Pos2::new(grab.x, envelope.center().y);
    drag(&mut harness, dropped, back, Modifiers::ALT);
    assert_eq!(harness.state().editor.project().find_item(first), Some((0, 0)));
}

#[test]
fn the_v_key_takes_the_chosen_track_before_the_track_of_the_selected_item() {
    let dir = scratch("envelope-target");
    let paths = ["первая", "вторая"].map(|name| dir.join(format!("{name}.wav")));
    for path in &paths {
        tone(path, RATE, 2, 1.0);
    }
    let (mut editor, _card) = editor();
    assert_eq!(editor.import_files(&paths), 2);
    let tracks: Vec<TrackId> = editor.project().tracks.iter().map(|track| track.id).collect();
    let item = editor.project().tracks[0].items[0].id;
    editor.unselect_track();
    editor.click_item(item, false);
    assert_eq!(editor.envelope_target(), Some(tracks[0]));
    // выбранная дорожка важнее дорожки выделенного элемента
    editor.select_track(tracks[1]);
    assert_eq!(editor.envelope_target(), Some(tracks[1]));
    editor.toggle_chosen_envelope();
    assert!(editor.envelope_shown(tracks[1]));
    assert!(!editor.envelope_shown(tracks[0]));
}

#[test]
fn a_track_in_place_of_an_undone_one_starts_with_its_lane_hidden() {
    let (mut editor, _card) = editor();
    let first = editor.add_track(true).expect("новая дорожка");
    editor.toggle_envelope(first);
    assert!(editor.envelope_shown(first));
    editor.undo();
    // номер дорожки, которую отменили, достаётся новой, а полоса прежней ей не достаётся
    let again = editor.add_track(true).expect("новая дорожка");
    assert_eq!(again, first);
    assert!(!editor.envelope_shown(again));
}

#[test]
fn a_project_with_points_opens_with_its_lanes_shown() {
    let dir = scratch("envelope-open");
    let wav = dir.join("запись.wav");
    tone(&wav, RATE, 2, 1.0);
    let (mut editor, _card) = editor();
    assert_eq!(editor.import_files(&[wav]), 1);
    editor.set_cursor(Time::ZERO);
    let track = editor.add_track(false).expect("вторая дорожка");
    let first = editor.project().tracks[0].id;
    assert!(!editor.envelope_shown(first));
    for (at, gain_db) in [(0.25, 0.0), (0.5, -9.0)] {
        editor.apply(Action::AddEnvelopePoint {
            track: first,
            pos: secs(at),
            gain_db,
        });
    }
    // точки ставят и без полосы: она не показывается сама
    assert!(!editor.envelope_shown(first));
    let path = dir.join("проект.mixproj");
    assert!(editor.save_as(&path));

    let (mut opened, _card) = common::editor();
    assert!(opened.open_project(&path));
    assert!(opened.envelope_shown(first));
    assert!(!opened.envelope_shown(track));
    opened.toggle_envelope(first);
    assert!(!opened.envelope_shown(first));
    let notice = opened.notice().expect("сообщение").text.clone();
    assert_eq!(
        notice,
        "Огибающая громкости дорожки 1 скрыта, но звучит: на ней 2 точки"
    );
    // скрытая огибающая звучит: точки в проекте на месте
    assert_eq!(opened.project().tracks[0].volume_envelope.len(), 2);
}
