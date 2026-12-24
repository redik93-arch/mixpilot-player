//! Микшер: открывается и закрывается (Ctrl+M, меню «Вид», кнопка у часов), в нём у каждой дорожки
//! столбик с панорамой, кнопками M, S и FX, фейдером, индикатором и громкостью числом, а справа
//! столбик мастера.

mod common;

use common::window::{
    add_recording, click, double_click, down, key, live_window, move_to, press, settle, type_text, up,
    window, window_with_card, window_with_recording, Window, CTRL,
};
use common::{scratch, steady_tone, tone, RATE};
use egui::accesskit::Toggled;
use egui::{vec2, Key, Modifiers, Pos2, Rect};
use egui_kittest::kittest::{NodeT, Queryable};
use mixpilot_editor::editor::db_text;
use mixpilot_editor::mixer::{fader_db, fader_share};
use mixpilot_editor_core::{Action, ChainOf, JournalEvent};
use std::time::{Duration, Instant};

fn open(harness: &Window) -> bool {
    harness.state().editor.mixer_open()
}

/// Сколько раз в журнале занятия записано событие `code`.
fn noted(harness: &Window, code: &str) -> usize {
    harness
        .state()
        .editor
        .session()
        .journal()
        .iter()
        .filter(|entry| matches!(&entry.event, JournalEvent::Note { code: c } if c == code))
        .count()
}

/// Громкости совпадают с точностью до шага фейдера: десятой доли децибела.
fn close(a: f32, b: f32) -> bool {
    (a - b).abs() <= 0.1001
}

/// Ход фейдера: от его нижней точки до верхней.
fn travel(fader: Rect) -> (f32, f32) {
    (fader.bottom() - 6.0, fader.top() + 6.0)
}

/// Где на фейдере ручка, когда громкость `db`.
fn knob(fader: Rect, db: f32) -> Pos2 {
    let (bottom, top) = travel(fader);
    Pos2::new(fader.center().x, bottom - fader_share(db) * (bottom - top))
}

#[test]
fn ctrl_m_the_view_menu_and_the_transport_button_open_and_close_the_mixer() {
    let (mut harness, _) = window_with_recording("mixer-open", 1.0, vec![]);
    assert!(!open(&harness));
    assert!(harness.query_by_label("Фейдер дорожки 1").is_none());

    key(&mut harness, CTRL, Key::M);
    assert!(open(&harness));
    harness.get_by_label("Фейдер дорожки 1");
    harness.get_by_label("Фейдер мастера");
    harness.get_by_label("Столбик дорожки 1 в микшере");
    assert_eq!(noted(&harness, "mixer"), 1, "урок видит, что микшер открывали");
    let notice = harness.state().editor.notice().unwrap().text.clone();
    assert!(notice.starts_with("Микшер:"), "{notice}");

    key(&mut harness, CTRL, Key::M);
    assert!(!open(&harness));
    assert!(harness.query_by_label("Фейдер дорожки 1").is_none());
    assert_eq!(harness.state().editor.notice().unwrap().text, "Микшер закрыт");

    // меню «Вид»: пункт «Микшер» с клавишами, отмеченный, пока микшер открыт
    let marked = |harness: &Window| {
        harness.get_by_label("Микшер Ctrl+M").accesskit_node().toggled() == Some(Toggled::True)
    };
    click(&mut harness, "Вид");
    assert!(!marked(&harness));
    click(&mut harness, "Микшер Ctrl+M");
    assert!(open(&harness));
    click(&mut harness, "Вид");
    assert!(marked(&harness));
    click(&mut harness, "Микшер Ctrl+M");
    assert!(!open(&harness), "тот же пункт закрывает микшер");
    // кнопка с тем же именем внизу, у часов
    click(&mut harness, "Микшер");
    assert!(open(&harness));
    click(&mut harness, "Микшер");
    assert!(!open(&harness), "кнопка у часов закрывает микшер");
    click(&mut harness, "Микшер");
    assert!(open(&harness));
    assert_eq!(noted(&harness, "mixer"), 4);
    // открытый микшер открывают ещё раз: ничего не происходит
    harness.state_mut().editor.set_mixer_open(true);
    assert_eq!(noted(&harness, "mixer"), 4);
}

#[test]
fn the_fader_is_heard_while_dragged_and_written_once_when_released() {
    let (mut harness, _) = window_with_recording("mixer-fader", 1.0, vec![]);
    key(&mut harness, CTRL, Key::M);
    let fader = harness.get_by_label("Фейдер дорожки 1").rect();
    let (bottom, top) = travel(fader);
    let span = bottom - top;
    let from = knob(fader, 0.0);
    let steps = harness.state().editor.session().serial();

    // тянут вверх на 40 точек: громкость растёт, её уже слышно, но в проекте ещё прежняя
    down(&mut harness, from, Modifiers::NONE);
    move_to(&mut harness, from - vec2(0.0, 20.0));
    move_to(&mut harness, from - vec2(0.0, 40.0));
    let editor = &harness.state().editor;
    let wanted = editor.shown().tracks[0].gain_db;
    assert!(
        close(wanted, fader_db(fader_share(0.0) + 40.0 / span)),
        "{wanted}"
    );
    assert!(wanted > 3.0, "{wanted}");
    assert_eq!(editor.project().tracks[0].gain_db, 0.0);
    assert_eq!(
        editor.session().serial(),
        steps,
        "пока тянут, в историю ничего не пишется"
    );
    let field = harness.get_by_label("Громкость дорожки 1 в микшере");
    assert_eq!(
        field.value(),
        Some(format!("{} дБ", db_text(wanted))),
        "число под фейдером идёт за ним"
    );
    up(&mut harness, from - vec2(0.0, 40.0));
    let editor = &harness.state().editor;
    assert_eq!(editor.project().tracks[0].gain_db, wanted);
    assert_eq!(editor.session().serial(), steps + 1, "отпустили: один шаг");
    assert_eq!(editor.session().undo_label(), Some("Громкость дорожки"));

    // с Shift фейдер идёт впятеро медленнее
    let from = knob(fader, wanted);
    down(&mut harness, from, Modifiers::SHIFT);
    move_to(&mut harness, from + vec2(0.0, 20.0));
    move_to(&mut harness, from + vec2(0.0, 40.0));
    up(&mut harness, from + vec2(0.0, 40.0));
    let fine = harness.state().editor.project().tracks[0].gain_db;
    assert!(
        close(fine, fader_db(fader_share(wanted) - 40.0 / span * 0.2)),
        "{wanted} {fine}"
    );
    assert!(wanted - fine > 0.5 && wanted - fine < 2.0, "{wanted} {fine}");

    // Escape во время протяжки: громкость прежняя, в историю ничего
    let steps = harness.state().editor.session().serial();
    let from = knob(fader, fine);
    down(&mut harness, from, Modifiers::NONE);
    move_to(&mut harness, from + vec2(0.0, 30.0));
    move_to(&mut harness, from + vec2(0.0, 60.0));
    assert!(harness.state().editor.shown().tracks[0].gain_db < fine - 3.0);
    key(&mut harness, Modifiers::NONE, Key::Escape);
    let editor = &harness.state().editor;
    assert_eq!(editor.shown().tracks[0].gain_db, fine);
    move_to(&mut harness, from + vec2(0.0, 90.0));
    up(&mut harness, from + vec2(0.0, 90.0));
    let editor = &harness.state().editor;
    assert_eq!(editor.project().tracks[0].gain_db, fine);
    assert_eq!(
        editor.shown().tracks[0].gain_db,
        fine,
        "брошенная протяжка не продолжается"
    );
    assert_eq!(editor.session().serial(), steps);
}

#[test]
fn the_master_fader_goes_down_to_minus_60_and_a_double_click_puts_0_db() {
    let (mut harness, _) = live_window(vec![]);
    add_recording(&mut harness, "mixer-master-fader", 1.0);
    key(&mut harness, CTRL, Key::M);
    let fader = harness.get_by_label("Фейдер мастера").rect();
    // протянули далеко вниз, за край хода: громкость на нижнем краю шкалы
    let from = knob(fader, 0.0);
    down(&mut harness, from, Modifiers::NONE);
    move_to(&mut harness, from + vec2(0.0, 300.0));
    move_to(&mut harness, from + vec2(0.0, 600.0));
    assert_eq!(harness.state().editor.shown().master.gain_db, -60.0);
    // ручка стоит на краю хода: пошли обратно, и она сразу идёт вверх
    let (bottom, top) = travel(fader);
    move_to(&mut harness, from + vec2(0.0, 580.0));
    let back = harness.state().editor.shown().master.gain_db;
    assert!(
        close(back, fader_db(20.0 / (bottom - top))),
        "ход за краем не копится: {back}"
    );
    assert!(back > -60.0);
    move_to(&mut harness, from + vec2(0.0, 600.0));
    up(&mut harness, from + vec2(0.0, 600.0));
    let editor = &harness.state().editor;
    assert_eq!(editor.project().master.gain_db, -60.0);
    assert_eq!(editor.session().undo_label(), Some("Громкость мастера"));

    double_click(&mut harness, knob(fader, -60.0));
    assert_eq!(harness.state().editor.project().master.gain_db, 0.0);
    // и у дорожки так же
    let track = harness.state().editor.project().tracks[0].id;
    harness.state_mut().editor.apply(Action::SetTrackGain {
        track,
        gain_db: -10.0,
    });
    harness.run_steps(2);
    let fader = harness.get_by_label("Фейдер дорожки 1").rect();
    double_click(&mut harness, knob(fader, -10.0));
    let editor = &harness.state().editor;
    assert_eq!(editor.project().tracks[0].gain_db, 0.0);
    assert_eq!(editor.session().undo_label(), Some("Громкость дорожки"));
}

#[test]
fn a_strip_has_the_same_buttons_and_numbers_as_the_track_panel() {
    let (mut harness, _) = window(vec![]);
    let dir = scratch("mixer-strip");
    let (voice, music) = (dir.join("голос.wav"), dir.join("музыка.wav"));
    tone(&voice, RATE, 2, 1.0);
    tone(&music, RATE, 2, 1.0);
    assert_eq!(harness.state_mut().editor.import_files(&[voice, music]), 2);
    settle(&mut harness);
    key(&mut harness, CTRL, Key::M);
    let (first, second) = {
        let tracks = &harness.state().editor.project().tracks;
        (tracks[0].id, tracks[1].id)
    };

    click(&mut harness, "M дорожки 1 в микшере");
    assert!(harness.state().editor.project().tracks[0].mute);
    click(&mut harness, "S дорожки 2 в микшере");
    assert!(harness.state().editor.project().tracks[1].solo);
    assert!(!harness.state().editor.project().tracks[0].solo);
    click(&mut harness, "Эффекты дорожки 2 в микшере");
    assert_eq!(harness.state().editor.effects_of(), Some(second.into()));
    click(&mut harness, "Эффекты дорожки 2 в микшере");
    assert_eq!(harness.state().editor.effects_of(), None);
    // те же кнопки снимают заглушение и соло
    click(&mut harness, "M дорожки 1 в микшере");
    click(&mut harness, "S дорожки 2 в микшере");
    let tracks = &harness.state().editor.project().tracks;
    assert!(!tracks[0].mute && !tracks[1].solo);

    // громкость и панораму набирают, как в панели дорожки; Enter записывает
    let gain = harness
        .get_by_label("Громкость дорожки 1 в микшере")
        .rect()
        .center();
    press(&mut harness, gain, Modifiers::NONE);
    type_text(&mut harness, "-7");
    assert_eq!(
        harness.state().editor.shown().tracks[0].gain_db,
        -7.0,
        "набранное уже слышно"
    );
    assert_eq!(
        harness.state().editor.project().tracks[0].gain_db,
        0.0,
        "но ещё не записано"
    );
    key(&mut harness, Modifiers::NONE, Key::Enter);
    assert_eq!(harness.state().editor.project().tracks[0].gain_db, -7.0);
    assert_eq!(
        harness.get_by_label("Громкость дорожки 1").value().as_deref(),
        Some("−7,0 дБ"),
        "панель дорожки на ленте показывает то же"
    );
    let pan = harness
        .get_by_label("Панорама дорожки 2 в микшере")
        .rect()
        .center();
    press(&mut harness, pan, Modifiers::NONE);
    type_text(&mut harness, "30 п");
    key(&mut harness, Modifiers::NONE, Key::Enter);
    assert!((harness.state().editor.project().tracks[1].pan - 0.3).abs() < 1e-6);
    assert_eq!(
        harness.state().editor.session().undo_label(),
        Some("Панорама дорожки")
    );
    let shown = |harness: &Window, label: &str| harness.get_by_label(label).value();
    assert_eq!(
        shown(&harness, "Панорама дорожки 2 в микшере").as_deref(),
        Some("30% П")
    );
    assert_eq!(
        shown(&harness, "Панорама дорожки 2").as_deref(),
        Some("30% П"),
        "панель дорожки на ленте показывает то же"
    );
    // Escape бросает набранное
    press(&mut harness, pan, Modifiers::NONE);
    type_text(&mut harness, "центр");
    key(&mut harness, Modifiers::NONE, Key::Escape);
    harness.run_steps(2);
    assert!((harness.state().editor.shown().tracks[1].pan - 0.3).abs() < 1e-6);

    // щелчок по столбику выбирает дорожку
    harness.state_mut().editor.select_track(first);
    let strip = harness.get_by_label("Столбик дорожки 2 в микшере").rect();
    // пустое место столбика: справа от индикатора, ниже цифры пика
    press(
        &mut harness,
        Pos2::new(strip.right() - 3.0, strip.top() + 100.0),
        Modifiers::NONE,
    );
    assert_eq!(harness.state().editor.selected_track(), Some(second));

    // мастер: кнопки M и FX и громкость числом
    click(&mut harness, "M мастера в микшере");
    assert!(harness.state().editor.project().master.mute);
    click(&mut harness, "M мастера в микшере");
    assert!(!harness.state().editor.project().master.mute);
    click(&mut harness, "FX мастера в микшере");
    assert_eq!(harness.state().editor.effects_of(), Some(ChainOf::Master));
    click(&mut harness, "FX мастера в микшере");
    assert_eq!(harness.state().editor.effects_of(), None);
    let master = harness
        .get_by_label("Громкость мастера в микшере")
        .rect()
        .center();
    press(&mut harness, master, Modifiers::NONE);
    type_text(&mut harness, "-4");
    key(&mut harness, Modifiers::NONE, Key::Enter);
    let editor = &harness.state().editor;
    assert_eq!(editor.project().master.gain_db, -4.0);
    assert_eq!(editor.session().undo_label(), Some("Громкость мастера"));
}

#[test]
fn a_double_click_on_a_number_puts_0_db_and_the_centre() {
    let (mut harness, _) = live_window(vec![]);
    add_recording(&mut harness, "mixer-numbers-reset", 1.0);
    let editor = &mut harness.state_mut().editor;
    let track = editor.project().tracks[0].id;
    editor.apply(Action::SetTrackGain { track, gain_db: -9.0 });
    editor.apply(Action::SetTrackPan { track, pan: 0.4 });
    editor.set_master_gain(-5.0);
    key(&mut harness, CTRL, Key::M);
    let at = |harness: &Window, label: &str| harness.get_by_label(label).rect().center();

    let gain = at(&harness, "Громкость дорожки 1 в микшере");
    double_click(&mut harness, gain);
    let editor = &harness.state().editor;
    assert_eq!(editor.project().tracks[0].gain_db, 0.0);
    assert_eq!(editor.session().undo_label(), Some("Громкость дорожки"));
    let pan = at(&harness, "Панорама дорожки 1 в микшере");
    double_click(&mut harness, pan);
    let editor = &harness.state().editor;
    assert_eq!(editor.project().tracks[0].pan, 0.0);
    assert_eq!(editor.session().undo_label(), Some("Панорама дорожки"));
    let master = at(&harness, "Громкость мастера в микшере");
    double_click(&mut harness, master);
    let editor = &harness.state().editor;
    assert_eq!(editor.project().master.gain_db, 0.0);
    assert_eq!(editor.session().undo_label(), Some("Громкость мастера"));
    // на 0 дБ двойной щелчок шага не добавляет и ничего не говорит
    let steps = editor.session().serial();
    let said = editor.notice().map(|notice| notice.text.clone());
    double_click(&mut harness, gain);
    let editor = &harness.state().editor;
    assert_eq!(editor.session().serial(), steps);
    assert_eq!(editor.notice().map(|notice| notice.text.clone()), said);
    assert!(!editor.previewing());
}

#[test]
fn a_drag_on_a_removed_track_is_not_written_when_the_track_comes_back() {
    let (mut harness, _) = window(vec![]);
    let dir = scratch("mixer-removed");
    let (voice, music) = (dir.join("голос.wav"), dir.join("музыка.wav"));
    tone(&voice, RATE, 2, 1.0);
    tone(&music, RATE, 2, 1.0);
    assert_eq!(harness.state_mut().editor.import_files(&[voice, music]), 2);
    settle(&mut harness);
    key(&mut harness, CTRL, Key::M);
    let second = harness.state().editor.project().tracks[1].id;
    let fader = harness.get_by_label("Фейдер дорожки 2").rect();
    let from = knob(fader, 0.0);
    down(&mut harness, from, Modifiers::NONE);
    move_to(&mut harness, from - vec2(0.0, 20.0));
    move_to(&mut harness, from - vec2(0.0, 40.0));
    assert!(harness.state().editor.shown().tracks[1].gain_db > 3.0);
    // дорожку удалили, пока тянут: кнопку отпускают там, где фейдера уже нет
    assert!(harness.state_mut().editor.remove_track(second));
    harness.run_steps(2);
    up(&mut harness, from - vec2(0.0, 40.0));
    assert!(!harness.state().editor.previewing());
    assert_eq!(
        harness.state().editor.session().undo_label(),
        Some("Удалить дорожку")
    );
    harness.state_mut().editor.undo();
    harness.run_steps(3);
    let editor = &harness.state().editor;
    assert_eq!(editor.project().tracks.len(), 2);
    assert_eq!(
        editor.project().tracks[1].gain_db,
        0.0,
        "натянутое до удаления не записалось на вернувшуюся дорожку"
    );
    assert_eq!(editor.session().redo_label(), Some("Удалить дорожку"));
    assert!(!editor.previewing());

    // то же с числом: дорожку удалили, пока в её поле набирали громкость
    let gain = harness
        .get_by_label("Громкость дорожки 2 в микшере")
        .rect()
        .center();
    press(&mut harness, gain, Modifiers::NONE);
    type_text(&mut harness, "-7");
    assert_eq!(harness.state().editor.shown().tracks[1].gain_db, -7.0);
    assert!(harness.state_mut().editor.remove_track(second));
    harness.run_steps(2);
    harness.state_mut().editor.undo();
    harness.run_steps(3);
    // щелчок мимо поля: если бы поле ещё ждало набора, он бы его закончил
    let strip = harness.get_by_label("Столбик дорожки 1 в микшере").rect();
    press(&mut harness, strip.center_top() + vec2(0.0, 3.0), Modifiers::NONE);
    harness.run_steps(2);
    let editor = &harness.state().editor;
    assert_eq!(
        editor.project().tracks[1].gain_db,
        0.0,
        "набранное до удаления не записалось на вернувшуюся дорожку"
    );
    assert_eq!(editor.session().redo_label(), Some("Удалить дорожку"));
    assert!(!editor.previewing());
}

#[test]
fn the_window_keeps_drawing_while_the_bars_fall_after_the_sound() {
    let (mut harness, mut card) = window_with_card(1.0);
    let wav = scratch("mixer-falling").join("тон.wav");
    steady_tone(&wav, RATE, 3.0, 440.0, -6.0);
    assert_eq!(harness.state_mut().editor.import_files(&[wav]), 1);
    settle(&mut harness);
    // поток, который строил волну, будит окно уже после того, как отдал её: на медленной машине эта
    // просьба приходит, когда волна давно на экране
    let deadline = Instant::now() + Duration::from_secs(10);
    while harness.ctx.has_requested_repaint() {
        assert!(Instant::now() < deadline, "тихое окно без звука рисуется зря");
        std::thread::sleep(Duration::from_millis(2));
        harness.run_steps(1);
    }
    harness.state_mut().editor.toggle_play();
    assert_eq!(
        card.play(harness.state().editor.player(), RATE as usize / 4),
        RATE as usize / 4
    );
    harness.run_steps(2);
    harness.state_mut().editor.toggle_play();
    harness.run_steps(2);
    let editor = &harness.state().editor;
    assert!(!editor.playing() && editor.meters().moving());
    assert!(
        harness.ctx.has_requested_repaint(),
        "звук стоит, а столбики ещё опускаются: окно рисует дальше"
    );
}

#[test]
fn closing_the_mixer_in_the_middle_of_a_drag_drops_it() {
    let (mut harness, _) = window_with_recording("mixer-close", 1.0, vec![]);
    key(&mut harness, CTRL, Key::M);
    let fader = harness.get_by_label("Фейдер дорожки 1").rect();
    let from = knob(fader, 0.0);
    down(&mut harness, from, Modifiers::NONE);
    move_to(&mut harness, from + vec2(0.0, 20.0));
    move_to(&mut harness, from + vec2(0.0, 40.0));
    assert!(harness.state().editor.previewing());
    harness.state_mut().editor.set_mixer_open(false);
    harness.run_steps(2);
    let editor = &harness.state().editor;
    assert!(!editor.previewing(), "на экране и в звуке снова записанное");
    assert_eq!(editor.shown().tracks[0].gain_db, 0.0);
    up(&mut harness, from + vec2(0.0, 40.0));
    assert_eq!(harness.state().editor.project().tracks[0].gain_db, 0.0);
}

#[test]
fn peak_numbers_show_the_loudest_peak_until_a_click_resets_them() {
    let (mut harness, mut card) = window_with_card(1.0);
    let wav = scratch("mixer-peaks").join("тон.wav");
    steady_tone(&wav, RATE, 3.0, 440.0, -6.0);
    assert_eq!(harness.state_mut().editor.import_files(&[wav]), 1);
    settle(&mut harness);
    let value = |harness: &Window, label: &str| harness.get_by_label(label).value().unwrap_or_default();
    assert_eq!(value(&harness, "Пик дорожки 1"), "−∞");
    harness.state_mut().editor.toggle_play();
    assert_eq!(
        card.play(harness.state().editor.player(), RATE as usize / 4),
        RATE as usize / 4
    );
    harness.run_steps(2);
    assert_eq!(value(&harness, "Пик дорожки 1"), "−6,0");
    assert_eq!(value(&harness, "Пик левого канала мастера"), "−6,0");
    assert_eq!(value(&harness, "Пик правого канала мастера"), "−6,0");

    click(&mut harness, "Пик дорожки 1");
    assert_eq!(value(&harness, "Пик дорожки 1"), "−∞");
    assert_eq!(
        value(&harness, "Пик левого канала мастера"),
        "−6,0",
        "мастер не сброшен"
    );
    click(&mut harness, "Пик правого канала мастера");
    assert_eq!(
        value(&harness, "Пик левого канала мастера"),
        "−∞",
        "сбрасываются оба канала"
    );
    assert_eq!(value(&harness, "Пик правого канала мастера"), "−∞");

    // в микшере те же цифры. Дорожка уведена вправо: её цифра — пик правого канала, а у мастера
    // звучит только правый. Звук пущен заново, чтобы в карту не пошло приготовленное до правки
    let track = harness.state().editor.project().tracks[0].id;
    let editor = &mut harness.state_mut().editor;
    editor.toggle_play();
    editor.apply(Action::SetTrackPan { track, pan: 1.0 });
    editor.toggle_play();
    key(&mut harness, CTRL, Key::M);
    assert_eq!(
        card.play(harness.state().editor.player(), RATE as usize / 4),
        RATE as usize / 4
    );
    harness.run_steps(2);
    assert_eq!(value(&harness, "Пик дорожки 1 в микшере"), "−6,0");
    assert_eq!(value(&harness, "Пик дорожки 1"), "−6,0");
    assert_eq!(value(&harness, "Пик левого канала мастера в микшере"), "−∞");
    assert_eq!(value(&harness, "Пик правого канала мастера в микшере"), "−6,0");
    assert_eq!(value(&harness, "Пик левого канала мастера"), "−∞");
    assert_eq!(value(&harness, "Пик правого канала мастера"), "−6,0");
    click(&mut harness, "Пик дорожки 1 в микшере");
    assert_eq!(value(&harness, "Пик дорожки 1"), "−∞", "и на ленте сброшено");
    assert_eq!(value(&harness, "Пик правого канала мастера в микшере"), "−6,0");
    click(&mut harness, "Пик левого канала мастера в микшере");
    assert_eq!(value(&harness, "Пик правого канала мастера в микшере"), "−∞");
}
