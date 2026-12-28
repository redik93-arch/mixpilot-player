//! Окно редактора: кнопки, меню, клавиши, вопрос о несохранённых правках. Мышь на ленте
//! проверяется отдельно, в `mouse.rs`.
//!
//! Настоящего окна здесь нет: кадры считаются в памяти, а щелчки и клавиши приходят в них так
//! же, как пришли бы от мыши и клавиатуры. Видеокарта этим тестам не нужна.

mod common;

use common::window::{
    add_recording, click, hold, items, key, live_window, press, release, settle, stroke, window,
    window_with_recording, CTRL,
};
use common::{scratch, secs, steady_tone, tone, RATE};
use egui::{accesskit::Role, Key, Modifiers};
use egui_kittest::kittest::{NodeT, Queryable};
use mixpilot_editor::commands::Command;
use mixpilot_editor::editor::NoticeKind;
use mixpilot_editor::prefs::Prefs;
use mixpilot_editor_core::{file, Time};

#[test]
fn every_control_is_in_place_and_has_a_name() {
    let (harness, _) = window(vec![]);
    for label in [
        "Файл",
        "Правка",
        "Вид",
        "Вставка",
        "Элемент",
        "Дорожка",
        "Транспорт",
    ] {
        harness.get_by_label(label);
    }
    for label in [
        "Новый проект",
        "Открыть проект",
        "Сохранить проект",
        "Параметры проекта",
        "Импорт",
        "Привязка",
        "Кроссфейд",
        "Маркер",
        "Мельче",
        "Крупнее",
        "В начало",
        "Стоп",
        "Пуск",
        "Пауза",
        "Повтор",
        "В конец",
        "Микшер",
    ] {
        assert!(
            !harness
                .get_by_role_and_label(Role::Button, label)
                .accesskit_node()
                .is_disabled(),
            "{label}"
        );
    }
    // в пустом проекте нечего резать, удалять, отменять и экспортировать, нет выделения времени
    // для региона и дорожки для огибающей
    for label in [
        "Экспорт",
        "Отменить",
        "Вернуть",
        "Разрезать",
        "Удалить",
        "Удалить область",
        "Регион",
        "Огибающая",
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

/// Пустой проект зовёт перетащить запись или нажать кнопку посреди ленты; рамка пропадает, как
/// только в проекте появилась дорожка.
#[test]
fn an_empty_project_invites_a_recording() {
    let (mut harness, asked) = window(vec![]);
    harness.get_by_label("Перетащите сюда запись: WAV, MP3, M4A, FLAC…");
    harness.get_by_label("или Файл → Новый проект, когда нужен чистый лист");
    // рамка — на ленте: правее панелей дорожек и ниже линейки
    let ruler = harness.get_by_label("Линейка времени").rect();
    for label in ["Импорт записи…", "Открыть проект…"] {
        let rect = harness.get_by_role_and_label(Role::Button, label).rect();
        assert!(
            rect.left() > ruler.left() && rect.top() > ruler.bottom(),
            "{label}: {rect:?}"
        );
    }
    harness.check_accessibility();
    click(&mut harness, "Открыть проект…");
    assert_eq!(*asked.borrow(), ["open"]);

    let dir = scratch("window-empty");
    let wav = dir.join("голос.wav");
    tone(&wav, RATE, 2, 1.0);
    let (mut harness, asked) = window(vec![wav]);
    click(&mut harness, "Импорт записи…");
    assert_eq!(*asked.borrow(), ["import"]);
    assert_eq!(items(&harness), 1);
    settle(&mut harness);
    assert!(harness
        .query_by_label("Перетащите сюда запись: WAV, MP3, M4A, FLAC…")
        .is_none());
    assert!(harness
        .query_by_role_and_label(Role::Button, "Импорт записи…")
        .is_none());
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

    // Ctrl+0 и Ctrl+PgDn показывают весь проект
    harness.state_mut().editor.zoom_fit();
    let fit = harness.state().editor.view.px_per_sec;
    for whole in [Key::Num0, Key::PageDown] {
        harness.state_mut().editor.zoom(4.0);
        harness.run_steps(2);
        key(&mut harness, CTRL, whole);
        assert_eq!(harness.state().editor.view.px_per_sec, fit, "{whole:?}");
    }

    key(&mut harness, Modifiers::NONE, Key::Space);
    assert!(harness.state().editor.playing(), "пробел пускает звук");
    harness.get_by_label("Стоп");
    key(&mut harness, Modifiers::NONE, Key::Space);
    assert!(!harness.state().editor.playing(), "и останавливает");
    harness.get_by_label("Пуск");
}

#[test]
fn tab_leaves_the_keys_with_the_editor_but_a_typed_number_takes_them() {
    let (mut harness, asked) = live_window(vec![]);
    add_recording(&mut harness, "window-tab", 2.0);
    harness.state_mut().editor.clear_selection();
    harness.state_mut().editor.set_cursor(secs(1.0));
    harness.run_steps(2);

    // Tab переводит рамку на кнопку окна. Клавиши редактора при этом работают как работали
    key(&mut harness, Modifiers::NONE, Key::Tab);
    assert!(harness.ctx.egui_wants_keyboard_input(), "рамка стоит на кнопке");
    stroke(&mut harness, Modifiers::NONE, Key::M, "m");
    assert_eq!(harness.state().editor.project().markers.len(), 1);
    stroke(&mut harness, Modifiers::NONE, Key::S, "s");
    assert_eq!(items(&harness), 2);
    // пробел зажали: звук пущен один раз, а до кнопки с рамкой не дошло ни нажатие, ни повторы
    hold(&mut harness, Modifiers::NONE, Key::Space, " ", 3);
    release(&mut harness, Key::Space);
    assert!(
        harness.state().editor.playing(),
        "пробел пускает звук, а не нажимает кнопку"
    );
    assert!(
        harness.query_by_label("Выход").is_none() && asked.borrow().is_empty(),
        "кнопка с рамкой не нажата"
    );
    stroke(&mut harness, Modifiers::NONE, Key::Space, " ");
    assert!(!harness.state().editor.playing());
    key(&mut harness, Modifiers::NONE, Key::Escape);
    assert!(!harness.ctx.egui_wants_keyboard_input());

    // громкость дорожки вводят числом, щелчок по ней открывает ввод. Пока число набирают, минус
    // и буквы — текст, а не команды
    let zoom = harness.state().editor.view.px_per_sec;
    let gain = harness.get_by_label("Громкость дорожки 1").rect().center();
    press(&mut harness, gain, Modifiers::NONE);
    assert!(harness.get_by_label("Громкость дорожки 1").is_focused());
    stroke(&mut harness, CTRL, Key::A, "");
    stroke(&mut harness, Modifiers::NONE, Key::Minus, "-");
    stroke(&mut harness, Modifiers::NONE, Key::Num6, "6");
    stroke(&mut harness, Modifiers::NONE, Key::M, "m");
    assert_eq!(
        harness.state().editor.view.px_per_sec,
        zoom,
        "минус не сменил масштаб"
    );
    assert_eq!(harness.state().editor.project().markers.len(), 1);
    assert_eq!(items(&harness), 2, "Ctrl+A выделил текст в поле, а не элементы");
    assert!(harness.state().editor.selection().is_empty());
    key(&mut harness, Modifiers::NONE, Key::Backspace);
    key(&mut harness, Modifiers::NONE, Key::Enter);
    assert_eq!(harness.state().editor.project().tracks[0].gain_db, -6.0);
    // число принято: клавиши снова командуют редактором
    stroke(&mut harness, Modifiers::NONE, Key::M, "m");
    assert_eq!(harness.state().editor.project().markers.len(), 2);

    // Escape бросает число, которое набрали, но не приняли: пока его набирали, оно было слышно,
    // а в проекте осталась прежняя громкость
    let steps = harness.state().editor.session().serial();
    let gain = harness.get_by_label("Громкость дорожки 1").rect().center();
    press(&mut harness, gain, Modifiers::NONE);
    stroke(&mut harness, CTRL, Key::A, "");
    stroke(&mut harness, Modifiers::NONE, Key::Minus, "-");
    stroke(&mut harness, Modifiers::NONE, Key::Num9, "9");
    assert_eq!(harness.state().editor.shown().tracks[0].gain_db, -9.0);
    key(&mut harness, Modifiers::NONE, Key::Escape);
    harness.run_steps(2);
    assert_eq!(harness.state().editor.shown().tracks[0].gain_db, -6.0);
    assert_eq!(harness.state().editor.project().tracks[0].gain_db, -6.0);
    assert_eq!(harness.state().editor.session().serial(), steps);
    assert!(!harness.get_by_label("Громкость дорожки 1").is_focused());
}

#[test]
fn a_held_key_runs_its_command_once_unless_it_is_zoom_or_undo() {
    let (mut harness, _) = window_with_recording("window-held", 2.0, vec![]);
    harness.state_mut().editor.clear_selection();
    harness.state_mut().editor.set_cursor(secs(1.0));
    let markers = |harness: &common::window::Window| harness.state().editor.project().markers.len();

    // пробел зажали: клавиатура шлёт повторы, а звук пущен один раз и идёт
    hold(&mut harness, Modifiers::NONE, Key::Space, " ", 5);
    assert!(harness.state().editor.playing());
    release(&mut harness, Key::Space);
    assert!(harness.state().editor.playing());
    stroke(&mut harness, Modifiers::NONE, Key::Space, " ");
    assert!(!harness.state().editor.playing());

    // маркер и разрез тоже по одному на нажатие
    harness.state_mut().editor.set_cursor(secs(1.0));
    hold(&mut harness, Modifiers::NONE, Key::M, "m", 4);
    release(&mut harness, Key::M);
    assert_eq!(markers(&harness), 1);
    hold(&mut harness, Modifiers::NONE, Key::S, "s", 4);
    release(&mut harness, Key::S);
    assert_eq!(items(&harness), 2);
    assert_eq!(
        harness.state().editor.notice().map(|n| n.text.as_str()),
        Some("Разрезано на 0:01.000"),
        "повторы не дошли до команды: она не жаловалась, что резать нечего"
    );

    // масштаб листается, пока клавишу держат: нажатие и три повтора
    let before = harness.state().editor.view.px_per_sec;
    hold(&mut harness, Modifiers::NONE, Key::Plus, "+", 3);
    release(&mut harness, Key::Plus);
    let zoomed = harness.state().editor.view.px_per_sec / before;
    assert!((zoomed - 1.5f64.powi(4)).abs() < 1e-6, "{zoomed}");

    // и отмена тоже: маркер и разрез уходят за одно долгое нажатие
    hold(&mut harness, CTRL, Key::Z, "", 1);
    release(&mut harness, Key::Z);
    assert_eq!((markers(&harness), items(&harness)), (0, 1));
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

    // «Переместить элементы к курсору» в меню «Элемент» ждёт выделения, а с ним ставит элемент
    // к курсору
    let editor = &mut harness.state_mut().editor;
    editor.clear_selection();
    editor.go_start();
    click(&mut harness, "Элемент");
    assert!(harness
        .get_by_label("Переместить элементы к курсору")
        .accesskit_node()
        .is_disabled());
    harness.key_press(Key::Escape);
    harness.run_steps(2);
    let right = harness.state().editor.project().tracks[0].items[1].id;
    harness.state_mut().editor.click_item(right, false);
    click(&mut harness, "Элемент");
    click(&mut harness, "Переместить элементы к курсору");
    let project = harness.state().editor.project();
    assert_eq!(project.item(right).map(|item| item.pos), Some(Time::ZERO));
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
    assert_eq!(harness.state().editor.title(), "проект — MixPilot Studio");

    // а с несохранёнными правками сначала вопрос
    harness.state_mut().editor.add_marker();
    harness.state_mut().open_paths(&[project], &ctx);
    harness.run_steps(2);
    assert!(harness.state().asking());
    click(&mut harness, "Не сохранять");
    assert!(harness.state().editor.project().markers.is_empty());
}

#[test]
fn export_shows_what_is_in_the_file() {
    let dir = scratch("window-export");
    let wav = dir.join("тон.wav");
    // стереотон 1 кГц с пиком −20 дБFS
    steady_tone(&wav, RATE, 3.0, 1000.0, -20.0);
    let (mut harness, asked) = window(vec![dir.join("ровно.wav"), dir.join("стык.wav")]);
    // запись лежит с половины секунды: в начале готового файла тишина
    harness.state_mut().editor.set_cursor(secs(0.5));
    assert_eq!(harness.state_mut().editor.import_files(&[wav]), 1);
    settle(&mut harness);
    let results = |harness: &common::window::Window| {
        harness
            .query_by_role_and_label(Role::Window, "Готовый файл")
            .is_some()
    };
    assert!(!results(&harness) && !harness.state().enabled(Command::Results));

    // после экспорта окно с измерениями открывается само
    click(&mut harness, "Экспорт");
    assert_eq!(*asked.borrow(), ["export Новый проект.wav"]);
    settle(&mut harness);
    assert!(results(&harness));
    for label in [
        "ровно.wav",
        "0:03.500",
        "−20,2 LUFS",
        "−20,0 dBTP",
        "0,50 с",
        "0,00 с",
        "−23,0 дБFS",
    ] {
        harness.get_by_label(label);
    }
    // ровный тон стоит на одной частоте: это звон, а гула в нём нет
    assert_eq!(
        harness.query_all_by_label("нет").count(),
        3,
        "ни перегруза, ни щелчков, ни гула"
    );
    assert!(harness.query_by_label_contains("1,0 кГц на 0:00").is_some());

    // жёсткий стык: в готовом файле щелчок, и по его времени в окне курсор встаёт на стык
    {
        let editor = &mut harness.state_mut().editor;
        editor.clear_selection();
        for at in [secs(1.5), secs(1.6) + Time::from_frames(12, RATE)] {
            editor.set_cursor(at);
            editor.split();
        }
        let middle = editor.project().tracks[0].items[1].id;
        editor.click_item(middle, false);
        editor.delete(true);
        editor.set_cursor(Time::ZERO);
    }
    click(&mut harness, "Экспорт");
    settle(&mut harness);
    harness.get_by_label("стык.wav");
    assert_eq!(
        harness.query_all_by_label("нет").count(),
        2,
        "перегруза и гула нет"
    );
    click(&mut harness, "0:01.500");
    assert_eq!(harness.state().editor.cursor(), secs(1.5));

    // колесо над окном измерений ленту под ним не трогает, а над лентой меняет масштаб
    let wheel = |harness: &mut common::window::Window, at: egui::Pos2| {
        harness.event(egui::Event::PointerMoved(at));
        harness.event(egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Line,
            delta: egui::vec2(0.0, 1.0),
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Wheel,
            modifiers: Modifiers::NONE,
        });
        harness.run_steps(12);
        harness.state().editor.view.px_per_sec
    };
    let before = harness.state().editor.view.px_per_sec;
    let over_window = harness
        .get_by_role_and_label(Role::Window, "Готовый файл")
        .rect()
        .center();
    assert_eq!(wheel(&mut harness, over_window), before);
    let over_tape = harness.get_by_label("Лента дорожки 1").rect().center();
    assert!(wheel(&mut harness, over_tape) > before);

    // окно закрывается и открывается снова из меню
    click(&mut harness, "Close window");
    assert!(!results(&harness));
    click(&mut harness, "Вид");
    click(&mut harness, "Измерения готового файла");
    assert!(results(&harness));

    // у нового проекта готового файла нет
    key(&mut harness, CTRL, Key::N);
    click(&mut harness, "Не сохранять");
    assert!(!results(&harness) && !harness.state().enabled(Command::Results));
}

/// «Вид → Оформление»: светлая или тёмная тема, как в MChat. Выбор лежит в файле, общем с
/// окном MixPilot, и окно подхватывает тему, которую выбрали в другом окне.
#[test]
fn the_look_is_chosen_in_the_view_menu_and_shared() {
    use mixpilot_editor::theme::{load_choice, save_choice, Choice};
    let (mut harness, _) = window(vec![]);
    let file = scratch("window-look").join("theme.json");
    let ctx = harness.ctx.clone();
    harness.state_mut().use_theme_file(Some(file.clone()), &ctx);
    harness.run_steps(2);
    assert_eq!(
        harness.state().theme_choice(),
        Choice::Light,
        "пока тему не выбирали — светлая"
    );
    assert_eq!(harness.ctx.theme(), egui::Theme::Light);

    click(&mut harness, "Вид");
    click(&mut harness, "Оформление");
    click(&mut harness, "Тёмная");
    harness.run_steps(2);
    assert_eq!(harness.ctx.theme(), egui::Theme::Dark);
    assert_eq!(load_choice(&file), Choice::Dark);

    // тему сменили в окне MixPilot: редактор перечитывает файл раз в секунду
    std::thread::sleep(std::time::Duration::from_millis(20));
    save_choice(&file, Choice::Light).unwrap();
    std::thread::sleep(std::time::Duration::from_millis(1100));
    harness.run_steps(3);
    assert_eq!(harness.ctx.theme(), egui::Theme::Light);
    assert_eq!(harness.state().theme_choice(), Choice::Light);
}

/// Масштаб всего окна: в меню «Вид» и клавишами Ctrl+плюс и Ctrl+минус, как в браузере. Окно
/// помнит его в файле вида.
#[test]
fn the_window_zoom_is_chosen_and_remembered() {
    let (mut harness, _) = window(vec![]);
    let file = scratch("window-zoom").join("editor").join("view.json");
    let ctx = harness.ctx.clone();
    harness.state_mut().remember_view(Some(file.clone()), &ctx);
    harness.run_steps(2);
    assert_eq!(harness.ctx.zoom_factor(), 1.0);

    click(&mut harness, "Вид");
    click(&mut harness, "Масштаб окна");
    click(&mut harness, "150 %");
    harness.run_steps(2);
    assert_eq!(harness.ctx.zoom_factor(), 1.5);
    assert_eq!(Prefs::load(&file).zoom, 1.5);

    key(&mut harness, CTRL, Key::Minus);
    harness.run_steps(2);
    assert_eq!(harness.ctx.zoom_factor(), 1.4);
    assert_eq!(Prefs::load(&file).zoom, 1.4);

    // окно, открытое заново, берёт масштаб из файла
    let (mut again, _) = window(vec![]);
    let ctx = again.ctx.clone();
    again.state_mut().remember_view(Some(file.clone()), &ctx);
    again.run_steps(2);
    assert_eq!(again.ctx.zoom_factor(), 1.4);
}
