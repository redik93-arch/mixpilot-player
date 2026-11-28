//! Окно редактора: кнопки, меню, клавиши, мышь на ленте, вопрос о несохранённых правках.
//!
//! Настоящего окна здесь нет: кадры считаются в памяти, а щелчки и клавиши приходят в них так
//! же, как пришли бы от мыши и клавиатуры. Видеокарта этим тестам не нужна.

mod common;

use common::{deaf_player, scratch, secs, tone, RATE};
use egui::{accesskit::Role, Key, Modifiers, PointerButton, Pos2, Vec2};
use egui_kittest::kittest::{NodeT, Queryable};
use egui_kittest::Harness;
use mixpilot_editor::app::EditorApp;
use mixpilot_editor::dialogs::Scripted;
use mixpilot_editor::editor::NoticeKind;
use mixpilot_editor_core::{file, Time};
use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};

type Window = Harness<'static, EditorApp>;
type Asked = Rc<RefCell<Vec<String>>>;

const CTRL: Modifiers = Modifiers::COMMAND;

/// Окно редактора и список того, что оно спросило у окон выбора файла. `answers` — что в этих
/// окнах «выбрали», по порядку; когда ответы кончились, в окне «нажали „Отмена“».
fn window(answers: Vec<PathBuf>) -> (Window, Asked) {
    let dialogs = Scripted::new(answers);
    let asked = dialogs.asked.clone();
    let mut harness = Harness::builder()
        .with_size(Vec2::new(1280.0, 760.0))
        .build_eframe(|cc| EditorApp::new(&cc.egui_ctx, deaf_player(), Box::new(dialogs)));
    harness.run_steps(2);
    (harness, asked)
}

/// Окно с одной записью на ленте длиной `seconds`.
fn window_with_recording(name: &str, seconds: f64, answers: Vec<PathBuf>) -> (Window, Asked) {
    let dir = scratch(name);
    let wav = dir.join("запись.wav");
    tone(&wav, RATE, 2, seconds);
    let (mut harness, asked) = window(answers);
    assert_eq!(harness.state_mut().editor.import_files(&[wav]), 1);
    settle(&mut harness);
    (harness, asked)
}

/// Дать окну дорисоваться: пока строится волна, оно перерисовывается само.
fn settle(harness: &mut Window) {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        harness.run_steps(2);
        if !harness.state().editor.busy() {
            break;
        }
        assert!(Instant::now() < deadline, "окно не успокоилось за 30 секунд");
        std::thread::sleep(Duration::from_millis(2));
    }
    harness.run_steps(2);
}

fn click(harness: &mut Window, label: &str) {
    harness.get_by_label(label).click();
    harness.run_steps(3);
}

fn key(harness: &mut Window, modifiers: Modifiers, key: Key) {
    harness.key_press_modifiers(modifiers, key);
    harness.run_steps(2);
}

/// Нажать и отпустить левую кнопку мыши в точке окна.
fn press(harness: &mut Window, pos: Pos2, modifiers: Modifiers) {
    let button = |pressed| egui::Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers,
    };
    harness.event(egui::Event::PointerMoved(pos));
    harness.event(egui::Event::ModifiersChanged(modifiers));
    harness.event(button(true));
    harness.event(button(false));
    harness.event(egui::Event::ModifiersChanged(Modifiers::NONE));
    harness.run_steps(2);
}

fn items(harness: &Window) -> usize {
    harness.state().editor.project().item_count()
}

#[test]
fn every_control_is_in_place_and_has_a_name() {
    let (harness, _) = window(vec![]);
    for label in ["Файл", "Правка", "Вид", "Транспорт"] {
        harness.get_by_label(label);
    }
    for label in [
        "Импорт",
        "Маркер",
        "Мельче",
        "Крупнее",
        "В начало",
        "Пуск",
        "В конец",
    ] {
        assert!(
            !harness
                .get_by_role_and_label(Role::Button, label)
                .accesskit_node()
                .is_disabled(),
            "{label}"
        );
    }
    // в пустом проекте нечего резать, удалять, отменять и экспортировать
    for label in [
        "Экспорт",
        "Отменить",
        "Вернуть",
        "Разрезать",
        "Удалить",
        "Весь проект",
    ] {
        assert!(
            harness
                .get_by_role_and_label(Role::Button, label)
                .accesskit_node()
                .is_disabled(),
            "{label}"
        );
    }
    harness.get_by_label("Линейка времени");
    harness.get_by_label("Прокрутка ленты");
    assert!(harness.query_by_label("Лента дорожки 1").is_none());
    // имя нужно и программам чтения с экрана, и этим тестам
    harness.check_accessibility();
}

#[test]
fn import_asks_for_a_file_and_puts_it_on_the_tape() {
    let dir = scratch("window-import");
    let wav = dir.join("голос.wav");
    tone(&wav, RATE, 2, 2.0);
    let (mut harness, asked) = window(vec![wav]);

    click(&mut harness, "Импорт");
    assert_eq!(*asked.borrow(), ["import"]);
    assert_eq!(items(&harness), 1);
    settle(&mut harness);
    harness.get_by_label("Лента дорожки 1");
    harness.check_accessibility();
    // проект показан целиком: конец записи виден на ленте
    let editor = &harness.state().editor;
    let end = editor.view.x_of(editor.project().end());
    assert!(
        end > editor.lane_width * 0.8 && end <= editor.lane_width,
        "{end} из {}",
        editor.lane_width
    );
    for label in ["Экспорт", "Отменить", "Разрезать", "Удалить", "Весь проект"]
    {
        assert!(
            !harness
                .get_by_role_and_label(Role::Button, label)
                .accesskit_node()
                .is_disabled(),
            "{label}"
        );
    }

    // в окне выбора нажали «Отмена»: ничего не происходит и никто не ругается
    click(&mut harness, "Импорт");
    assert_eq!(asked.borrow().len(), 2);
    assert_eq!(items(&harness), 1);
    assert_eq!(harness.state().editor.notice().unwrap().kind, NoticeKind::Info);
}

#[test]
fn toolbar_buttons_edit_the_project() {
    let (mut harness, _) = window_with_recording("window-toolbar", 2.0, vec![]);
    harness.state_mut().editor.set_cursor(secs(0.5));

    click(&mut harness, "Разрезать");
    assert_eq!(items(&harness), 2);
    click(&mut harness, "Маркер");
    assert_eq!(harness.state().editor.project().markers.len(), 1);
    click(&mut harness, "Отменить");
    click(&mut harness, "Отменить");
    assert_eq!(items(&harness), 1);
    assert!(harness.state().editor.project().markers.is_empty());
    click(&mut harness, "Вернуть");
    assert_eq!(items(&harness), 2);
    // выделенной осталась левая половина: «Удалить» убирает её одну
    click(&mut harness, "Удалить");
    assert_eq!(items(&harness), 1);
    assert_eq!(harness.state().editor.project().tracks[0].items[0].pos, secs(0.5));

    let before = harness.state().editor.view.px_per_sec;
    click(&mut harness, "Крупнее");
    assert!(harness.state().editor.view.px_per_sec > before);
    click(&mut harness, "Мельче");
    click(&mut harness, "Мельче");
    assert!(harness.state().editor.view.px_per_sec < before);
}

#[test]
fn keys_run_the_same_commands() {
    let dir = scratch("window-keys");
    let project = dir.join(format!("проект.{}", file::EXTENSION));
    let (mut harness, asked) = window_with_recording("window-keys-wav", 2.0, vec![project.clone()]);
    harness.state_mut().editor.clear_selection();
    harness.state_mut().editor.set_cursor(secs(1.0));

    key(&mut harness, Modifiers::NONE, Key::S);
    assert_eq!(items(&harness), 2, "S режет");
    key(&mut harness, CTRL, Key::Z);
    assert_eq!(items(&harness), 1, "Ctrl+Z отменяет");
    key(&mut harness, CTRL | Modifiers::SHIFT, Key::Z);
    assert_eq!(
        items(&harness),
        2,
        "Ctrl+Shift+Z возвращает, а не отменяет ещё раз"
    );
    key(&mut harness, CTRL, Key::Z);
    key(&mut harness, CTRL, Key::Y);
    assert_eq!(items(&harness), 2, "Ctrl+Y тоже возвращает");

    key(&mut harness, Modifiers::NONE, Key::M);
    assert_eq!(
        harness.state().editor.project().markers.len(),
        1,
        "M ставит маркер"
    );

    // Ctrl+S сохраняет, а не режет
    key(&mut harness, CTRL, Key::S);
    assert_eq!(items(&harness), 2);
    assert!(project.is_file());
    assert_eq!(
        *asked.borrow(),
        [format!("save Новый проект.{}", file::EXTENSION)]
    );
    assert!(!harness.state().editor.session().is_dirty());
    // у проекта уже есть файл: второй раз окно выбора не появляется
    key(&mut harness, Modifiers::NONE, Key::M);
    key(&mut harness, CTRL, Key::S);
    assert_eq!(asked.borrow().len(), 1);
    assert!(!harness.state().editor.session().is_dirty());

    key(&mut harness, Modifiers::NONE, Key::Delete);
    assert_eq!(items(&harness), 2, "без выделения Delete ничего не удаляет");
    key(&mut harness, CTRL, Key::A);
    assert_eq!(harness.state().editor.selection().len(), 2, "Ctrl+A выделяет всё");
    key(&mut harness, Modifiers::NONE, Key::Delete);
    assert_eq!(items(&harness), 0);
    key(&mut harness, CTRL, Key::Z);

    // Shift+Delete удаляет с подтягиванием, а не просто удаляет
    let left = harness.state().editor.project().tracks[0].items[0].id;
    harness.state_mut().editor.click_item(left, false);
    key(&mut harness, Modifiers::SHIFT, Key::Delete);
    let project = harness.state().editor.project();
    assert_eq!(
        (project.item_count(), project.tracks[0].items[0].pos),
        (1, Time::ZERO)
    );

    key(&mut harness, Modifiers::NONE, Key::End);
    assert_eq!(harness.state().editor.cursor(), secs(1.0));
    key(&mut harness, Modifiers::NONE, Key::Home);
    assert_eq!(harness.state().editor.cursor(), Time::ZERO);

    key(&mut harness, Modifiers::NONE, Key::Space);
    assert!(harness.state().editor.playing(), "пробел пускает звук");
    harness.get_by_label("Стоп");
    key(&mut harness, Modifiers::NONE, Key::Space);
    assert!(!harness.state().editor.playing(), "и останавливает");
    harness.get_by_label("Пуск");
}

#[test]
fn the_edit_menu_says_what_will_be_undone() {
    let (mut harness, _) = window_with_recording("window-menu", 2.0, vec![]);
    harness.state_mut().editor.set_cursor(secs(1.0));
    click(&mut harness, "Разрезать");

    // в меню видно, что именно отменится, и клавиши команды
    click(&mut harness, "Правка");
    assert!(harness
        .get_by_label("Вернуть Ctrl+Shift+Z")
        .accesskit_node()
        .is_disabled());
    click(&mut harness, "Отменить: Разрезать Ctrl+Z");
    assert_eq!(items(&harness), 1);
    assert!(
        harness
            .query_by_label_contains("Отменить: Импорт записи")
            .is_none(),
        "меню закрылось после выбора"
    );

    click(&mut harness, "Правка");
    harness.get_by_label("Отменить: Импорт записи Ctrl+Z");
    click(&mut harness, "Вернуть: Разрезать Ctrl+Shift+Z");
    assert_eq!(items(&harness), 2);
}

#[test]
fn the_mouse_on_the_tape_moves_the_cursor_and_selects() {
    let (mut harness, _) = window_with_recording("window-mouse", 2.0, vec![]);
    harness.state_mut().editor.set_cursor(secs(1.0));
    click(&mut harness, "Разрезать");
    harness.state_mut().editor.clear_selection();
    let ids: Vec<_> = harness.state().editor.project().tracks[0]
        .items
        .iter()
        .map(|i| i.id)
        .collect();
    let lane = harness.get_by_label("Лента дорожки 1").rect();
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
    let x_of = |harness: &Window, time: Time| lane.left() + harness.state().editor.view.x_of(time) as f32;

    // щелчок по левому элементу: курсор под указателем, элемент выделен
    let at = Pos2::new(x_of(&harness, secs(0.3)), lane.center().y);
    press(&mut harness, at, Modifiers::NONE);
    let editor = &harness.state().editor;
    assert_eq!(editor.cursor(), time_at(&harness, at.x));
    assert!((editor.cursor().as_secs_f64() - 0.3).abs() < 0.01);
    assert_eq!(editor.selection().iter().copied().collect::<Vec<_>>(), [ids[0]]);

    // щелчок по правому: выделение переходит на него
    let at = Pos2::new(x_of(&harness, secs(1.6)), lane.center().y);
    press(&mut harness, at, Modifiers::NONE);
    assert_eq!(
        harness
            .state()
            .editor
            .selection()
            .iter()
            .copied()
            .collect::<Vec<_>>(),
        [ids[1]]
    );

    // щелчок с Shift добавляет элемент к выделению, второй такой же убирает
    let at = Pos2::new(x_of(&harness, secs(0.6)), lane.center().y);
    press(&mut harness, at, Modifiers::SHIFT);
    assert_eq!(harness.state().editor.selection().len(), 2);
    press(&mut harness, at, Modifiers::SHIFT);
    assert_eq!(
        harness
            .state()
            .editor
            .selection()
            .iter()
            .copied()
            .collect::<Vec<_>>(),
        [ids[1]]
    );

    // щелчок по линейке двигает курсор, а выделение не трогает
    let at = Pos2::new(x_of(&harness, secs(0.9)), ruler.center().y);
    press(&mut harness, at, Modifiers::NONE);
    assert_eq!(harness.state().editor.cursor(), time_at(&harness, at.x));
    assert_eq!(harness.state().editor.selection().len(), 1);

    // щелчок по пустому месту под дорожкой снимает выделение
    let at = Pos2::new(x_of(&harness, secs(0.4)), lane.bottom() + 60.0);
    press(&mut harness, at, Modifiers::NONE);
    assert!(harness.state().editor.selection().is_empty());
    assert_eq!(harness.state().editor.cursor(), time_at(&harness, at.x));
}

#[test]
fn track_buttons_mute_and_solo() {
    let (mut harness, _) = window_with_recording("window-track", 1.0, vec![]);
    click(&mut harness, "M");
    assert!(harness.state().editor.project().tracks[0].mute);
    click(&mut harness, "S");
    assert!(harness.state().editor.project().tracks[0].solo);
    click(&mut harness, "M");
    assert!(!harness.state().editor.project().tracks[0].mute);
    assert_eq!(
        harness.state().editor.session().undo_label(),
        Some("Включить дорожку")
    );
}

#[test]
fn unsaved_changes_are_never_lost_without_a_question() {
    let dir = scratch("window-unsaved");
    let project = dir.join(format!("работа.{}", file::EXTENSION));
    let (mut harness, asked) = window_with_recording("window-unsaved-wav", 1.0, vec![project.clone()]);
    assert!(!harness.state().asking());

    // «Новый проект» при несохранённых правках: сначала вопрос
    key(&mut harness, CTRL, Key::N);
    assert!(harness.state().asking());
    assert_eq!(items(&harness), 1, "пока не ответили, проект на месте");
    harness.get_by_label("Сохранить изменения?");
    // пока вопрос на экране, клавиши редактора не работают
    key(&mut harness, Modifiers::NONE, Key::Delete);
    assert_eq!(items(&harness), 1);

    click(&mut harness, "Отмена");
    assert!(!harness.state().asking());
    assert_eq!(items(&harness), 1, "«Отмена» оставляет всё как было");

    // «Сохранить»: проект пишется в выбранный файл, и только потом заменяется новым
    key(&mut harness, CTRL, Key::N);
    harness.get_by_role_and_label(Role::Button, "Сохранить").click();
    harness.run_steps(3);
    assert_eq!(
        *asked.borrow(),
        [format!("save Новый проект.{}", file::EXTENSION)]
    );
    assert!(project.is_file());
    assert!(!harness.state().asking());
    assert_eq!(items(&harness), 0);

    // сохранённый проект открывается без вопросов и возвращает запись на ленту
    assert!(harness.state_mut().editor.open_project(&project));
    settle(&mut harness);
    assert_eq!(items(&harness), 1);
    key(&mut harness, CTRL, Key::N);
    assert!(!harness.state().asking(), "правок нет: спрашивать не о чем");
    assert_eq!(items(&harness), 0);

    // «Не сохранять»: правки пропадают по прямому слову человека
    assert!(harness.state_mut().editor.open_project(&project));
    harness.state_mut().editor.add_marker();
    key(&mut harness, CTRL, Key::N);
    assert!(harness.state().asking());
    click(&mut harness, "Не сохранять");
    assert!(!harness.state().asking());
    assert!(harness.state().editor.project().is_empty());
    assert_eq!(asked.borrow().len(), 1, "окно выбора файла больше не появлялось");
}

#[test]
fn saving_can_be_cancelled_in_the_file_window() {
    // в окне выбора файла нажали «Отмена»: проект не сохранён и не заменён
    let (mut harness, asked) = window_with_recording("window-unsaved-cancel", 1.0, vec![]);
    key(&mut harness, CTRL, Key::N);
    harness.get_by_role_and_label(Role::Button, "Сохранить").click();
    harness.run_steps(3);
    assert_eq!(asked.borrow().len(), 1);
    assert!(!harness.state().asking());
    assert_eq!(items(&harness), 1);
    assert!(harness.state().editor.session().is_dirty());
}

#[test]
fn a_dropped_project_or_recording_opens() {
    let dir = scratch("window-open-paths");
    let wav = dir.join("запись.wav");
    tone(&wav, RATE, 1, 1.0);
    let project = dir.join(format!("проект.{}", file::EXTENSION));
    let (mut harness, _) = window(vec![]);
    let ctx = harness.ctx.clone();

    // запись ложится на ленту
    harness.state_mut().open_paths(std::slice::from_ref(&wav), &ctx);
    settle(&mut harness);
    assert_eq!(items(&harness), 1);
    assert!(harness.state_mut().editor.save_as(&project));

    // проект открывается; несохранённых правок нет, вопроса нет
    harness.state_mut().editor.new_project();
    harness
        .state_mut()
        .open_paths(&[wav.clone(), project.clone()], &ctx);
    settle(&mut harness);
    assert!(!harness.state().asking());
    assert_eq!(items(&harness), 1);
    assert_eq!(harness.state().editor.title(), "проект — Редактор MixPilot");

    // а с несохранёнными правками сначала вопрос
    harness.state_mut().editor.add_marker();
    harness.state_mut().open_paths(&[project], &ctx);
    harness.run_steps(2);
    assert!(harness.state().asking());
    click(&mut harness, "Не сохранять");
    assert!(harness.state().editor.project().markers.is_empty());
}
