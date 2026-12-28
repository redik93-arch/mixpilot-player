//! Мышь на ленте: щелчки, выделение, подрезка краёв, перетаскивание, фейды.
//!
//! События мыши приходят в окно по одному на кадр, как приходили бы от настоящей мыши. Жест
//! идёт от нажатия до отпускания; что из него вышло, смотрим в проекте редактора.

mod common;

use common::window::{
    button, click, down, drag, key, move_to, press, send, settle, up, window_with_recording, Window, CTRL,
};
use common::{scratch, secs, tone, RATE};
use egui::{CursorIcon, Event, Key, Modifiers, Pos2, Rect};
use egui_kittest::kittest::Queryable;
use mixpilot_editor::drag::{Grip, Held};
use mixpilot_editor_core::{Item, ItemId, Time};

/// Высота полосы с именем элемента: в ней стоят ручки фейдов.
const TITLE: f32 = 17.0;

fn lane(harness: &Window, number: usize) -> Rect {
    harness.get_by_label(&format!("Лента дорожки {number}")).rect()
}

/// Где на экране стоит момент времени.
fn x_of(harness: &Window, time: Time) -> f32 {
    lane(harness, 1).left() + harness.state().editor.view.x_of(time) as f32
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

fn only_item(harness: &Window) -> Item {
    harness.state().editor.project().tracks[0].items[0].clone()
}

fn recorded(harness: &Window, id: ItemId) -> Item {
    harness
        .state()
        .editor
        .project()
        .item(id)
        .expect("элемент в проекте")
        .clone()
}

fn shown(harness: &Window, id: ItemId) -> Item {
    harness
        .state()
        .editor
        .shown()
        .item(id)
        .expect("элемент на ленте")
        .clone()
}

fn selection(harness: &Window) -> Vec<ItemId> {
    harness.state().editor.selection().iter().copied().collect()
}

fn steps(harness: &Window) -> u64 {
    harness.state().editor.session().serial()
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

#[test]
fn the_mouse_on_the_tape_moves_the_cursor_and_selects() {
    let (mut harness, _) = window_with_recording("mouse-click", 2.0, vec![]);
    harness.state_mut().editor.set_cursor(secs(1.0));
    click(&mut harness, "Разрезать");
    harness.state_mut().editor.clear_selection();
    let ids: Vec<_> = harness.state().editor.project().tracks[0]
        .items
        .iter()
        .map(|i| i.id)
        .collect();
    let lane = lane(&harness, 1);
    let ruler = harness.get_by_label("Линейка времени").rect();
    assert_eq!(
        lane.left(),
        ruler.left(),
        "лента и линейка начинаются на одной вертикали"
    );
    let time_at = |harness: &Window, x: f32| {
        let editor = &harness.state().editor;
        editor
            .view
            .time_at((x - lane.left()) as f64)
            .snap_to_frames(editor.project().sample_rate)
    };
    let before = steps(&harness);

    // щелчок по левому элементу: курсор под указателем, элемент выделен
    let at = Pos2::new(x_of(&harness, secs(0.3)), lane.center().y);
    press(&mut harness, at, Modifiers::NONE);
    let editor = &harness.state().editor;
    assert_eq!(editor.cursor(), time_at(&harness, at.x));
    assert!((editor.cursor().as_secs_f64() - 0.3).abs() < 0.01);
    assert_eq!(selection(&harness), [ids[0]]);

    // щелчок по правому: выделение переходит на него
    let at = Pos2::new(x_of(&harness, secs(1.6)), lane.center().y);
    press(&mut harness, at, Modifiers::NONE);
    assert_eq!(selection(&harness), [ids[1]]);

    // щелчок с Shift добавляет элемент к выделению, второй такой же убирает
    let at = Pos2::new(x_of(&harness, secs(0.6)), lane.center().y);
    press(&mut harness, at, Modifiers::SHIFT);
    assert_eq!(selection(&harness).len(), 2);
    assert_eq!(harness.state().editor.cursor(), time_at(&harness, at.x));
    press(&mut harness, at, Modifiers::SHIFT);
    assert_eq!(selection(&harness), [ids[1]]);

    // выделены оба; простой щелчок по одному оставляет выделенным его одного
    press(&mut harness, at, CTRL);
    assert_eq!(selection(&harness).len(), 2);
    press(&mut harness, at, Modifiers::NONE);
    assert_eq!(selection(&harness), [ids[0]]);

    // щелчок по линейке двигает курсор, а выделение не трогает
    let at = Pos2::new(x_of(&harness, secs(0.9)), ruler.center().y);
    press(&mut harness, at, Modifiers::NONE);
    assert_eq!(harness.state().editor.cursor(), time_at(&harness, at.x));
    assert_eq!(selection(&harness).len(), 1);

    // щелчок по пустому месту под дорожкой снимает выделение
    let at = Pos2::new(x_of(&harness, secs(0.4)), lane.bottom() + 60.0);
    press(&mut harness, at, Modifiers::NONE);
    assert!(selection(&harness).is_empty());
    assert_eq!(harness.state().editor.cursor(), time_at(&harness, at.x));

    assert_eq!(steps(&harness), before, "щелчки проект не меняют");
    assert!(harness.state().editor.drag().is_none());
}

#[test]
fn a_tap_a_slow_click_and_a_shaky_click_are_all_clicks() {
    let (mut harness, _) = window_with_recording("mouse-clicks", 2.0, vec![]);
    harness.state_mut().editor.clear_selection();
    let id = only_item(&harness).id;
    let lane = lane(&harness, 1);
    let before = steps(&harness);
    let cursor = |harness: &Window| harness.state().editor.cursor();

    // касание сенсорной панели: нажатие и отпускание приходят в одном кадре
    let at = Pos2::new(x_of(&harness, secs(0.5)), lane.center().y);
    harness.input_mut().events.extend([
        egui::Event::PointerMoved(at),
        button(at, true, Modifiers::NONE),
        button(at, false, Modifiers::NONE),
    ]);
    harness.step();
    harness.step();
    assert_near(cursor(&harness), secs(0.5));
    assert_eq!(selection(&harness), [id]);

    // то же касание по линейке и по пустому месту под дорожками
    let ruler = harness.get_by_label("Линейка времени").rect();
    for (y, time) in [(ruler.center().y, 0.8), (lane.bottom() + 40.0, 1.1)] {
        let at = Pos2::new(x_of(&harness, secs(time)), y);
        harness.input_mut().events.extend([
            egui::Event::PointerMoved(at),
            button(at, true, Modifiers::NONE),
            button(at, false, Modifiers::NONE),
        ]);
        harness.step();
        harness.step();
        assert_near(cursor(&harness), secs(time));
    }
    assert!(
        selection(&harness).is_empty(),
        "касание мимо элементов сняло выделение"
    );

    // медленный щелчок: кнопку держали две секунды, указатель стоял
    let at = Pos2::new(x_of(&harness, secs(1.5)), lane.center().y);
    down(&mut harness, at, Modifiers::NONE);
    harness.run_steps(8);
    assert!(harness.state().editor.drag().is_none());
    up(&mut harness, at);
    assert_near(cursor(&harness), secs(1.5));
    assert_eq!(selection(&harness), [id]);

    // рука дрогнула на пару точек: это всё ещё щелчок, элемент на месте
    let at = Pos2::new(x_of(&harness, secs(0.25)), lane.center().y);
    down(&mut harness, at, Modifiers::NONE);
    move_to(&mut harness, at + egui::vec2(3.0, 2.0));
    assert!(harness.state().editor.drag().is_none());
    up(&mut harness, at + egui::vec2(3.0, 2.0));
    assert_near(cursor(&harness), secs(0.25) + px(&harness, 3.0));

    assert_eq!(steps(&harness), before);
    assert_eq!(only_item(&harness).pos, Time::ZERO);
}

#[test]
fn dragging_an_edge_trims_the_item() {
    let (mut harness, _) = window_with_recording("mouse-trim", 2.0, vec![]);
    harness.state_mut().editor.set_cursor(secs(1.5));
    harness.run_steps(2);
    let id = only_item(&harness).id;
    let y = lane(&harness, 1).center().y;
    let before = steps(&harness);

    // правый край взят в двух точках левее него
    let grab = Pos2::new(x_of(&harness, secs(2.0)) - 2.0, y);
    down(&mut harness, grab, Modifiers::NONE);
    assert!(
        harness.state().editor.drag().is_none(),
        "нажали, но не повели: жеста ещё нет"
    );
    move_to(&mut harness, grab - egui::vec2(60.0, 0.0));
    let editor = &harness.state().editor;
    assert_eq!(editor.drag().map(|d| d.held()), Some(Held::Item(id, Grip::End)));
    assert_near(shown(&harness, id).len, secs(2.0) - px(&harness, 60.0));
    assert_eq!(
        recorded(&harness, id).len,
        secs(2.0),
        "в проекте край пока прежний"
    );
    assert_eq!(steps(&harness), before);
    assert_eq!(
        harness.output().platform_output.cursor_icon,
        CursorIcon::ResizeHorizontal
    );

    // край подошёл к курсору на пять точек: прилип, на экране линия и подпись
    let near_cursor = Pos2::new(x_of(&harness, secs(1.5)) + 3.0, y);
    move_to(&mut harness, near_cursor);
    let editor = &harness.state().editor;
    assert_eq!(shown(&harness, id).len, secs(1.5));
    assert_eq!(editor.drag().unwrap().snapped(), Some(secs(1.5)));
    let trimmed = "Конец: 0:01.500 (−0,50 с), длина 1,50 с";
    assert_eq!(editor.drag_readout().unwrap(), trimmed);

    up(&mut harness, near_cursor);
    let editor = &harness.state().editor;
    assert!(editor.drag().is_none());
    assert_eq!(recorded(&harness, id).len, secs(1.5));
    assert_eq!(steps(&harness), before + 1);
    assert_eq!(editor.session().undo_label(), Some("Подрезать конец"));
    assert_eq!(notice(&harness), trimmed);
    assert_eq!(editor.cursor(), secs(1.5), "протяжка курсор не двигает");
    assert_eq!(selection(&harness), [id]);

    key(&mut harness, CTRL, Key::Z);
    assert_eq!(recorded(&harness, id).len, secs(2.0));

    // с клавишей Alt край не прилипает: встаёт под указатель
    let grab = Pos2::new(x_of(&harness, secs(2.0)) - 2.0, y);
    drag(&mut harness, grab, near_cursor, Modifiers::ALT);
    let len = recorded(&harness, id).len;
    assert_ne!(len, secs(1.5));
    assert_near(len, secs(1.5) + px(&harness, 5.0));
    key(&mut harness, CTRL, Key::Z);

    // левый край: вместе с началом сдвигается место в записи, конец стоит
    let grab = Pos2::new(x_of(&harness, Time::ZERO) + 2.0, y);
    drag(&mut harness, grab, grab + egui::vec2(100.0, 0.0), Modifiers::ALT);
    let item = recorded(&harness, id);
    assert_near(item.pos, px(&harness, 100.0));
    assert_eq!((item.offset, item.end()), (item.pos, secs(2.0)));
    assert_eq!(
        harness.state().editor.session().undo_label(),
        Some("Подрезать начало")
    );
}

#[test]
fn dragging_the_middle_moves_the_item_in_time_and_between_tracks() {
    // на первой дорожке запись в 2 с с начала проекта, на второй — в 1 с с момента 0,25 с
    let (mut harness, _) = window_with_recording("mouse-move", 2.0, vec![]);
    let second = scratch("mouse-move-second").join("вторая.wav");
    tone(&second, RATE, 1, 1.0);
    harness.state_mut().editor.set_cursor(secs(0.25));
    assert_eq!(harness.state_mut().editor.import_files(&[second]), 1);
    harness.state_mut().editor.set_cursor(Time::ZERO);
    settle(&mut harness);
    let project = harness.state().editor.project();
    let (first, second) = (project.tracks[0].items[0].id, project.tracks[1].items[0].id);
    let (top, bottom) = (lane(&harness, 1), lane(&harness, 2));
    let before = steps(&harness);

    // первый элемент не выделен: нажатие выделяет его, и едет он один
    assert_eq!(selection(&harness), [second]);
    let grab = Pos2::new(x_of(&harness, secs(1.6)), top.center().y);
    let dropped = Pos2::new(grab.x + 80.0, bottom.center().y);
    down(&mut harness, grab, Modifiers::NONE);
    assert_eq!(selection(&harness), [first]);
    move_to(&mut harness, grab + egui::vec2(80.0, 0.0));
    let editor = &harness.state().editor;
    assert_eq!(
        editor.drag().map(|d| d.held()),
        Some(Held::Item(first, Grip::Body))
    );
    assert_eq!(editor.shown().find_item(first), Some((0, 0)));
    assert_eq!(harness.output().platform_output.cursor_icon, CursorIcon::Grabbing);
    // указатель ушёл на ленту ниже: элемент уже там, подпись называет дорожку
    move_to(&mut harness, dropped);
    let editor = &harness.state().editor;
    assert_eq!(editor.shown().find_item(first), Some((1, 0)));
    assert!(
        editor.drag_readout().unwrap().ends_with(", дорожка 2"),
        "{:?}",
        editor.drag_readout()
    );
    up(&mut harness, dropped);

    let editor = &harness.state().editor;
    assert_eq!(editor.project().find_item(first), Some((1, 0)));
    assert!(editor.project().tracks[0].items.is_empty());
    assert_near(recorded(&harness, first).pos, px(&harness, 80.0));
    assert_eq!(recorded(&harness, second).pos, secs(0.25));
    assert_eq!(steps(&harness), before + 1);
    assert_eq!(editor.session().undo_label(), Some("Передвинуть"));

    // обратно наверх, началом к началу проекта: до него шесть точек, элемент прилипает.
    // Берём там, где второй элемент первого не закрывает
    let grab = Pos2::new(x_of(&harness, secs(1.6)), bottom.center().y);
    let dropped = Pos2::new(grab.x - 74.0, top.center().y);
    drag(&mut harness, grab, dropped, Modifiers::NONE);
    assert_eq!(harness.state().editor.project().find_item(first), Some((0, 0)));
    assert_eq!(recorded(&harness, first).pos, Time::ZERO);

    // выделены оба: за какой ни возьми, едут вместе, и выделение остаётся
    let grab = Pos2::new(x_of(&harness, secs(0.75)), bottom.center().y);
    press(&mut harness, grab, CTRL);
    assert_eq!(selection(&harness).len(), 2);
    drag(&mut harness, grab, grab + egui::vec2(50.0, 0.0), Modifiers::ALT);
    assert_near(recorded(&harness, first).pos, px(&harness, 50.0));
    assert_near(recorded(&harness, second).pos, secs(0.25) + px(&harness, 50.0));
    assert_eq!(selection(&harness).len(), 2);
    assert_eq!(steps(&harness), before + 3);

    // там, где элементы на одной ленте лежат друг на друге, берётся верхний: тот, что начинается позже
    key(&mut harness, CTRL, Key::Z);
    let grab = Pos2::new(x_of(&harness, secs(1.0)), top.center().y);
    // выделены всё ещё оба, а вдвоём им некуда: щелчок оставляет выделенным один первый
    drag(
        &mut harness,
        grab,
        Pos2::new(grab.x, bottom.center().y),
        Modifiers::ALT,
    );
    assert_eq!(harness.state().editor.project().tracks[1].items.len(), 1);
    press(&mut harness, grab, Modifiers::NONE);
    assert_eq!(selection(&harness), [first]);
    drag(
        &mut harness,
        grab,
        Pos2::new(grab.x, bottom.center().y),
        Modifiers::ALT,
    );
    assert_eq!(harness.state().editor.project().tracks[1].items.len(), 2);
    let grab = Pos2::new(x_of(&harness, secs(1.0)), bottom.center().y);
    down(&mut harness, grab, Modifiers::NONE);
    assert_eq!(selection(&harness), [second]);
    up(&mut harness, grab);
}

#[test]
fn fade_handles_are_taken_in_the_title_strip() {
    let (mut harness, _) = window_with_recording("mouse-fades", 2.0, vec![]);
    let id = only_item(&harness).id;
    let top = lane(&harness, 1).top() + 5.0 + TITLE / 2.0;
    let before = steps(&harness);

    // ручка фейда в начале стоит в верхнем левом углу элемента
    let grab = Pos2::new(x_of(&harness, Time::ZERO) + 3.0, top);
    down(&mut harness, grab, Modifiers::ALT);
    move_to(&mut harness, grab + egui::vec2(120.0, 0.0));
    let editor = &harness.state().editor;
    assert_eq!(
        editor.drag().map(|d| d.held()),
        Some(Held::Item(id, Grip::FadeIn))
    );
    assert!(editor.drag_readout().unwrap().starts_with("Фейд в начале: 0,"));
    up(&mut harness, grab + egui::vec2(120.0, 0.0));
    let fade = recorded(&harness, id).fade_in.len;
    assert_near(fade, px(&harness, 120.0));
    assert_eq!(
        harness.state().editor.session().undo_label(),
        Some("Фейд в начале")
    );

    // ручка фейда в конце — в правом углу
    let grab = Pos2::new(x_of(&harness, secs(2.0)) - 3.0, top);
    drag(&mut harness, grab, grab - egui::vec2(60.0, 0.0), Modifiers::ALT);
    let item = recorded(&harness, id);
    assert_near(item.fade_out.len, px(&harness, 60.0));
    assert_eq!(
        (item.pos, item.len),
        (Time::ZERO, secs(2.0)),
        "сам элемент на месте"
    );
    assert_eq!(
        harness.state().editor.session().undo_label(),
        Some("Фейд в конце")
    );
    assert_eq!(steps(&harness), before + 2);

    // у готового фейда ручка стоит там, где он кончается: её уводят за левый край элемента
    let grab = Pos2::new(x_of(&harness, fade), top);
    drag(&mut harness, grab, grab - egui::vec2(300.0, 0.0), Modifiers::NONE);
    assert_eq!(recorded(&harness, id).fade_in.len, Time::ZERO);
    assert_eq!(notice(&harness), "Фейда в начале нет");

    // ниже полосы имени тот же угол подрезает край, а не делает фейд
    let grab = Pos2::new(x_of(&harness, Time::ZERO) + 3.0, top + TITLE + 20.0);
    down(&mut harness, grab, Modifiers::NONE);
    move_to(&mut harness, grab + egui::vec2(40.0, 0.0));
    assert_eq!(
        harness.state().editor.drag().map(|d| d.held()),
        Some(Held::Item(id, Grip::Start))
    );
    key(&mut harness, Modifiers::NONE, Key::Escape);
    up(&mut harness, grab + egui::vec2(40.0, 0.0));
    assert_eq!(recorded(&harness, id).pos, Time::ZERO);
}

/// Край тянут, а мышь забирает другое окно: снимок экрана по Win+Shift+S или окно, на которое ушли по
/// Alt+Tab. Как отпустили кнопку, Studio уже не видит, но правка остаётся там, куда её довели.
#[test]
fn an_edge_stays_where_it_was_when_another_window_takes_the_mouse() {
    let (mut harness, _) = window_with_recording("mouse-away", 2.0, vec![]);
    let id = only_item(&harness).id;
    let y = lane(&harness, 1).center().y;
    let before = steps(&harness);
    let grab = Pos2::new(x_of(&harness, secs(2.0)) - 2.0, y);
    down(&mut harness, grab, Modifiers::ALT);
    move_to(&mut harness, grab - egui::vec2(100.0, 0.0));
    let end = shown(&harness, id).end();
    assert_near(end, secs(2.0) - px(&harness, 100.0));

    // указателя над окном больше нет: край к прежнему месту не возвращается
    send(&mut harness, Event::PointerGone);
    harness.run_steps(2);
    assert_eq!(shown(&harness, id).end(), end);
    send(&mut harness, Event::WindowFocused(false));
    assert!(harness.state().editor.drag().is_none());
    assert_eq!(recorded(&harness, id).end(), end);
    assert_eq!(steps(&harness), before + 1);
    assert!(notice(&harness).starts_with("Конец: "), "{}", notice(&harness));

    // вернулись: край за указателем больше не едет, щелчок его не двигает
    send(&mut harness, Event::WindowFocused(true));
    let elsewhere = grab - egui::vec2(300.0, 0.0);
    move_to(&mut harness, elsewhere);
    assert_eq!(shown(&harness, id).end(), end);
    press(&mut harness, elsewhere, Modifiers::NONE);
    assert_eq!(recorded(&harness, id).end(), end);
    // и следующая протяжка работает как обычно
    let grab = Pos2::new(x_of(&harness, end) - 2.0, y);
    drag(&mut harness, grab, grab + egui::vec2(40.0, 0.0), Modifiers::ALT);
    assert_near(recorded(&harness, id).end(), end + px(&harness, 40.0));

    // нажали, но не повели, и окно ушло: ничего не изменилось
    let (cursor, before) = (harness.state().editor.cursor(), steps(&harness));
    down(&mut harness, elsewhere - egui::vec2(50.0, 0.0), Modifiers::NONE);
    send(&mut harness, Event::WindowFocused(false));
    let editor = &harness.state().editor;
    assert_eq!((editor.cursor(), steps(&harness)), (cursor, before));
}

#[test]
fn escape_or_a_command_drops_the_gesture() {
    let (mut harness, _) = window_with_recording("mouse-escape", 2.0, vec![]);
    let id = only_item(&harness).id;
    let y = lane(&harness, 1).center().y;
    harness.state_mut().editor.set_cursor(secs(1.0));
    harness.run_steps(2);
    let before = steps(&harness);

    let grab = Pos2::new(x_of(&harness, secs(0.5)), y);
    down(&mut harness, grab, Modifiers::ALT);
    move_to(&mut harness, grab + egui::vec2(100.0, 0.0));
    assert_near(shown(&harness, id).pos, px(&harness, 100.0));
    key(&mut harness, Modifiers::ALT, Key::Escape);
    let editor = &harness.state().editor;
    assert!(editor.drag().is_none());
    assert_eq!(editor.shown(), editor.project());
    assert_eq!(notice(&harness), "Правка мышью отменена");
    // кнопка ещё нажата, указатель едет дальше: ничего не происходит, пока её не отпустят
    move_to(&mut harness, grab + egui::vec2(160.0, 0.0));
    assert!(harness.state().editor.drag().is_none());
    assert_eq!(shown(&harness, id).pos, Time::ZERO);
    up(&mut harness, grab + egui::vec2(160.0, 0.0));
    let editor = &harness.state().editor;
    assert_eq!(steps(&harness), before);
    assert_eq!(recorded(&harness, id).pos, Time::ZERO);
    assert_eq!(editor.cursor(), secs(1.0), "брошенный жест курсор не двигает");

    // следующий жест работает как обычно
    drag(&mut harness, grab, grab + egui::vec2(100.0, 0.0), Modifiers::ALT);
    assert_near(recorded(&harness, id).pos, px(&harness, 100.0));
    key(&mut harness, CTRL, Key::Z);
    assert_eq!(steps(&harness), before);

    // команда с клавиатуры посреди жеста (здесь разрез по курсору): жест брошен, команда
    // выполнена над записанным проектом, а не над тем, что было на экране
    down(&mut harness, grab, Modifiers::ALT);
    move_to(&mut harness, grab + egui::vec2(100.0, 0.0));
    assert!(harness.state().editor.drag().is_some());
    key(&mut harness, Modifiers::NONE, Key::S);
    let editor = &harness.state().editor;
    assert!(editor.drag().is_none());
    let items = &editor.project().tracks[0].items;
    assert_eq!(items.len(), 2);
    assert_eq!((items[0].pos, items[1].pos), (Time::ZERO, secs(1.0)));
    let split = steps(&harness);
    move_to(&mut harness, grab + egui::vec2(140.0, 0.0));
    up(&mut harness, grab + egui::vec2(140.0, 0.0));
    let editor = &harness.state().editor;
    assert_eq!(steps(&harness), split, "после команды жест уже ничего не записал");
    assert_eq!(editor.session().undo_label(), Some("Разрезать"));
    assert_eq!(editor.project().tracks[0].items[0].pos, Time::ZERO);
    key(&mut harness, CTRL, Key::Z);
    assert_eq!(steps(&harness), before, "и отменяется команда одним шагом");

    // так же с разрезом по выделению времени, где действий два
    harness.state_mut().editor.select_time(secs(1.0), secs(1.5));
    harness.run_steps(2);
    down(&mut harness, grab, Modifiers::ALT);
    move_to(&mut harness, grab + egui::vec2(100.0, 0.0));
    assert!(harness.state().editor.drag().is_some());
    key(&mut harness, Modifiers::SHIFT, Key::S);
    let editor = &harness.state().editor;
    assert!(editor.drag().is_none());
    assert_eq!(editor.shown(), editor.project());
    let starts: Vec<Time> = editor.project().tracks[0]
        .items
        .iter()
        .map(|item| item.pos)
        .collect();
    assert_eq!(starts, vec![Time::ZERO, secs(1.0), secs(1.5)]);
    let split = steps(&harness);
    move_to(&mut harness, grab + egui::vec2(140.0, 0.0));
    up(&mut harness, grab + egui::vec2(140.0, 0.0));
    assert_eq!(steps(&harness), split, "после команды жест уже ничего не записал");
    key(&mut harness, CTRL, Key::Z);
    assert_eq!(steps(&harness), before);
}

#[test]
fn a_quick_flick_is_not_lost() {
    // рывок мышью уложился в один кадр: указатель ушёл далеко, и кнопку уже отпустили
    let (mut harness, _) = window_with_recording("mouse-flick", 2.0, vec![]);
    let id = only_item(&harness).id;
    let y = lane(&harness, 1).center().y;
    let before = steps(&harness);

    let grab = Pos2::new(x_of(&harness, secs(0.5)), y);
    let dropped = grab + egui::vec2(90.0, 0.0);
    down(&mut harness, grab, Modifiers::ALT);
    harness.input_mut().events.extend([
        egui::Event::PointerMoved(dropped),
        button(dropped, false, Modifiers::ALT),
    ]);
    harness.step();
    harness.step();
    assert!(harness.state().editor.drag().is_none());
    assert_near(recorded(&harness, id).pos, px(&harness, 90.0));
    assert_eq!(steps(&harness), before + 1);
}

#[test]
fn a_press_in_the_frame_of_a_release_starts_its_own_gesture() {
    // окно было занято, и в один кадр попали отпускание кнопки и новое нажатие (двойной щелчок):
    // первое нажатие кончилось щелчком, а второе ведёт свой жест, пока кнопку не отпустят
    let (mut harness, _) = window_with_recording("mouse-double", 2.0, vec![]);
    let id = only_item(&harness).id;
    let y = lane(&harness, 1).center().y;
    let before = steps(&harness);

    let grab = Pos2::new(x_of(&harness, secs(0.5)), y);
    down(&mut harness, grab, Modifiers::ALT);
    harness.input_mut().events.extend([
        button(grab, false, Modifiers::ALT),
        button(grab, true, Modifiers::ALT),
    ]);
    harness.step();
    harness.step();
    let editor = &harness.state().editor;
    assert!(editor.drag().is_none());
    assert_near(editor.cursor(), secs(0.5));
    assert_eq!(selection(&harness), [id]);

    // кнопка всё ещё нажата: указатель повели, и элемент поехал
    let dropped = grab + egui::vec2(90.0, 0.0);
    move_to(&mut harness, dropped);
    let editor = &harness.state().editor;
    assert_eq!(editor.drag().map(|d| d.held()), Some(Held::Item(id, Grip::Body)));
    assert_near(shown(&harness, id).pos, px(&harness, 90.0));
    up(&mut harness, dropped);
    let editor = &harness.state().editor;
    assert!(editor.drag().is_none());
    assert_near(recorded(&harness, id).pos, px(&harness, 90.0));
    assert_eq!(steps(&harness), before + 1);
    assert_near(editor.cursor(), secs(0.5));
}

#[test]
fn the_pointer_shows_what_it_would_take() {
    let (mut harness, _) = window_with_recording("mouse-hover", 2.0, vec![]);
    let lane = lane(&harness, 1);
    let top = lane.top() + 5.0 + TITLE / 2.0;
    let (left, right) = (x_of(&harness, Time::ZERO), x_of(&harness, secs(2.0)));
    let icon_at = |harness: &mut Window, pos: Pos2| {
        harness.event(egui::Event::PointerMoved(pos));
        harness.run_steps(2);
        harness.output().platform_output.cursor_icon
    };
    let resize = CursorIcon::ResizeHorizontal;

    // края и ручки фейдов: указатель становится стрелками в стороны
    assert_eq!(
        icon_at(&mut harness, Pos2::new(left + 2.0, lane.center().y)),
        resize
    );
    assert_eq!(
        icon_at(&mut harness, Pos2::new(right - 2.0, lane.center().y)),
        resize
    );
    assert_eq!(icon_at(&mut harness, Pos2::new(left + 3.0, top)), resize);
    assert_eq!(icon_at(&mut harness, Pos2::new(right - 3.0, top)), resize);
    // середина элемента и пустое место: обычная стрелка
    for pos in [
        Pos2::new((left + right) / 2.0, lane.center().y),
        Pos2::new((left + right) / 2.0, top),
        Pos2::new(right + 30.0, lane.center().y),
    ] {
        assert_eq!(icon_at(&mut harness, pos), CursorIcon::Default, "{pos:?}");
    }
    assert!(harness.state().editor.drag().is_none());
}
