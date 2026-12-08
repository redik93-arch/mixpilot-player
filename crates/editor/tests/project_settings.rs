//! «Параметры проекта» (Alt+Enter): частота проекта, с которой выходит готовый файл, и частоты
//! его записей. И «Сохранить как» по Ctrl+Alt+S.

mod common;

use common::window::{click, key, window_with_recording, Window, CTRL};
use egui::{Key, Modifiers};
use egui_kittest::kittest::Queryable;
use mixpilot_editor::commands::Command;
use mixpilot_editor_core::{file, JournalEvent};

fn rate(harness: &Window) -> u32 {
    harness.state().editor.project().sample_rate
}

fn settings_open(harness: &Window) -> bool {
    harness.state().project_settings_open()
}

#[test]
fn alt_enter_opens_the_settings_and_ok_writes_the_chosen_rate() {
    let (mut harness, _) = window_with_recording("settings-rate", 1.0, vec![]);
    assert_eq!(rate(&harness), 48_000, "частоту дала запись");
    key(&mut harness, Modifiers::ALT, Key::Enter);
    assert!(settings_open(&harness));
    for label in ["44,1 кГц", "48 кГц", "88,2 кГц", "96 кГц"] {
        harness.get_by_label(label);
    }
    harness.get_by_label("запись.wav: 48 кГц, как у проекта");
    let journal = harness.state().editor.session().journal();
    assert!(journal
        .iter()
        .any(|entry| matches!(&entry.event, JournalEvent::Note { code } if code == "project-settings")));

    // окно поверх всего: пробел не пускает звук
    key(&mut harness, Modifiers::NONE, Key::Space);
    assert!(!harness.state().editor.playing());

    click(&mut harness, "44,1 кГц");
    harness.get_by_label("запись.wav: 48 кГц, пересчитывается");
    assert_eq!(rate(&harness), 48_000, "до «ОК» проект прежний");
    click(&mut harness, "ОК");
    assert!(!settings_open(&harness));
    let editor = &harness.state().editor;
    assert_eq!(rate(&harness), 44_100);
    assert_eq!(editor.session().undo_label(), Some("Частота проекта"));
    assert_eq!(
        editor.notice().unwrap().text,
        "Частота проекта: 44,1 кГц. С ней выйдет готовый файл"
    );

    // Escape закрывает окно и ничего не меняет
    key(&mut harness, Modifiers::ALT, Key::Enter);
    click(&mut harness, "96 кГц");
    key(&mut harness, Modifiers::NONE, Key::Escape);
    assert!(!settings_open(&harness));
    assert_eq!(rate(&harness), 44_100);

    // Enter — как «ОК»; та же частота ничего не пишет в историю и ничего не говорит
    key(&mut harness, Modifiers::ALT, Key::Enter);
    click(&mut harness, "48 кГц");
    key(&mut harness, Modifiers::NONE, Key::Enter);
    assert_eq!(rate(&harness), 48_000);
    let steps = harness.state().editor.session().serial();
    let said = harness.state().editor.notice().map(|notice| notice.text.clone());
    key(&mut harness, Modifiers::ALT, Key::Enter);
    click(&mut harness, "ОК");
    let editor = &harness.state().editor;
    assert_eq!(editor.session().serial(), steps);
    assert_eq!(editor.notice().map(|notice| notice.text.clone()), said);
}

#[test]
fn the_settings_open_from_the_file_menu_and_from_the_rate_in_the_corner() {
    let (mut harness, _) = window_with_recording("settings-menu", 1.0, vec![]);
    click(&mut harness, "Файл");
    click(&mut harness, "Параметры проекта… Alt+Enter");
    assert!(settings_open(&harness));
    click(&mut harness, "96 кГц");
    click(&mut harness, "Отмена");
    assert!(!settings_open(&harness));
    assert_eq!(rate(&harness), 48_000, "«Отмена» ничего не меняет");

    let summary = harness.state().editor.summary();
    assert!(summary.starts_with("48 кГц"), "{summary}");
    click(&mut harness, &summary);
    assert!(settings_open(&harness));
}

#[test]
fn a_rate_that_is_not_in_the_list_is_offered_too() {
    let (mut harness, _) = window_with_recording("settings-odd-rate", 1.0, vec![]);
    harness.state_mut().editor.set_project_rate(22_050);
    assert_eq!(rate(&harness), 22_050);
    key(&mut harness, Modifiers::ALT, Key::Enter);
    let top = |label: &str| harness.get_by_label(label).rect().top();
    assert!(top("22,05 кГц") < top("44,1 кГц"), "частоты идут по порядку");
    click(&mut harness, "48 кГц");
    click(&mut harness, "ОК");
    assert_eq!(rate(&harness), 48_000);
}

#[test]
fn ctrl_alt_s_saves_the_project_under_a_new_name() {
    let dir = common::scratch("settings-save-as");
    let (first, second) = (
        dir.join(format!("первый.{}", file::EXTENSION)),
        dir.join(format!("второй.{}", file::EXTENSION)),
    );
    let (mut harness, asked) =
        window_with_recording("settings-save-as", 1.0, vec![first.clone(), second.clone()]);
    key(&mut harness, CTRL, Key::S);
    assert!(first.is_file());
    key(&mut harness, CTRL | Modifiers::ALT, Key::S);
    assert!(
        second.is_file(),
        "Ctrl+Alt+S спрашивает новое имя, как Ctrl+Shift+S"
    );
    assert_eq!(asked.borrow().len(), 2);
    assert_eq!(harness.state().editor.session().file(), Some(second.as_path()));
    assert!(Command::SaveAs.shortcuts().len() == 2);
}
