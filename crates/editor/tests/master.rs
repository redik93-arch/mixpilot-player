//! Мастер: первая строка над дорожками с кнопкой M, ползунком и громкостью всего звука проекта.

mod common;

use common::window::{add_recording, click, key, press, stroke, window_with_recording, CTRL};
use egui::{pos2, Key, Modifiers};
use egui_kittest::kittest::Queryable;

#[test]
fn the_master_mutes_and_turns_down_the_whole_project() {
    let (mut harness, _) = window_with_recording("master", 2.0, vec![]);
    let steps = harness.state().editor.session().serial();

    // M мастера заглушает весь звук; это шаг отмены, а дорожка остаётся какой была
    click(&mut harness, "M мастера");
    let editor = &harness.state().editor;
    assert!(editor.project().master.mute);
    assert!(!editor.project().tracks[0].mute);
    assert_eq!(editor.session().undo_label(), Some("Заглушить мастер"));
    click(&mut harness, "M мастера");
    assert!(!harness.state().editor.project().master.mute);

    // громкость мастера набирают числом, как у дорожки: набранное слышно сразу, а записывается
    // по Enter
    let field = harness.get_by_label("Громкость мастера").rect().center();
    press(&mut harness, field, Modifiers::NONE);
    stroke(&mut harness, CTRL, Key::A, "");
    stroke(&mut harness, Modifiers::NONE, Key::Minus, "-");
    stroke(&mut harness, Modifiers::NONE, Key::Num3, "3");
    assert_eq!(
        harness.state().editor.shown().master.gain_db,
        -3.0,
        "набранное уже слышно"
    );
    assert_eq!(
        harness.state().editor.project().master.gain_db,
        0.0,
        "но ещё не записано"
    );
    key(&mut harness, Modifiers::NONE, Key::Enter);
    let editor = &harness.state().editor;
    assert_eq!(editor.project().master.gain_db, -3.0);
    assert_eq!(editor.project().tracks[0].gain_db, 0.0, "громкость дорожки та же");
    assert_eq!(editor.session().undo_label(), Some("Громкость мастера"));
    assert_eq!(editor.session().serial(), steps + 3);

    // Escape бросает набранное: в проекте и в звуке остаётся −3 дБ
    let field = harness.get_by_label("Громкость мастера").rect().center();
    press(&mut harness, field, Modifiers::NONE);
    stroke(&mut harness, CTRL, Key::A, "");
    stroke(&mut harness, Modifiers::NONE, Key::Num6, "6");
    assert_eq!(harness.state().editor.shown().master.gain_db, 6.0);
    key(&mut harness, Modifiers::NONE, Key::Escape);
    harness.run_steps(2);
    let editor = &harness.state().editor;
    assert_eq!(editor.shown().master.gain_db, -3.0);
    assert_eq!(editor.project().master.gain_db, -3.0);
    assert_eq!(editor.session().serial(), steps + 3);

    // отмена возвращает мастер на 0 дБ
    key(&mut harness, CTRL, Key::Z);
    assert_eq!(harness.state().editor.project().master.gain_db, 0.0);
}

#[test]
fn the_master_stays_in_place_over_any_number_of_tracks() {
    let (mut harness, _) = window_with_recording("master-place-1", 2.0, vec![]);
    let place = harness.get_by_label("M мастера").rect();
    let track = harness.get_by_label("Панель дорожки 1").rect();
    assert!(place.bottom() < track.top(), "мастер над дорожкой");

    // строка мастера — не лента: щелчок по ней курсор не двигает, а по пустому месту ленты под
    // дорожкой двигает
    let cursor = harness.state().editor.cursor();
    press(&mut harness, pos2(700.0, place.center().y), Modifiers::NONE);
    assert_eq!(harness.state().editor.cursor(), cursor, "щелчок по мастеру");
    press(&mut harness, pos2(700.0, track.bottom() + 30.0), Modifiers::NONE);
    assert_ne!(harness.state().editor.cursor(), cursor, "щелчок по ленте");

    // дорожек больше, чем помещается: они листаются, а мастер стоит на месте
    for n in 2..=6 {
        add_recording(&mut harness, &format!("master-place-{n}"), 2.0);
    }
    assert_eq!(harness.state().editor.project().tracks.len(), 6);
    assert_eq!(harness.get_by_label("M мастера").rect(), place);
    // у каждой дорожки своё поле громкости, названное её номером
    let first = harness.get_by_label("Громкость дорожки 1").rect();
    let sixth = harness.get_by_label("Громкость дорожки 6").rect();
    assert!(sixth.top() > first.bottom(), "{first:?} {sixth:?}");
}
