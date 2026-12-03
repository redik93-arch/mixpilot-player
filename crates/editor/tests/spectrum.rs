//! Спектрограмма на ленте: галочка «Спектрограмма вместо волны» в меню «Вид», спектрограммы
//! строятся в фоне и только тогда, когда их показывают.

mod common;

use common::window::{click, settle, window_with_recording, Window};
use common::{editor, scratch, tone, wait, RATE};
use egui_kittest::kittest::Queryable;
use mixpilot_editor::editor::Editor;
use mixpilot_editor::media::Spectrum;
use mixpilot_editor_core::SourceId;

fn notice(editor: &Editor) -> String {
    editor.notice().expect("редактор что-то сообщил").text.clone()
}

fn ready(editor: &Editor, source: SourceId) -> bool {
    matches!(editor.spectrum_of(source), Some(Spectrum::Ready(_)))
}

#[test]
fn spectrograms_are_built_only_while_they_are_shown() {
    let dir = scratch("spectrum-built");
    let (first, second) = (dir.join("запись.wav"), dir.join("вторая.wav"));
    tone(&first, RATE, 2, 2.0);
    tone(&second, RATE, 1, 1.0);
    let (mut editor, _card) = editor();
    assert_eq!(editor.import_files(&[first]), 1);
    let source = editor.project().sources[0].id;
    wait(&mut editor, "волна", |editor| !editor.busy());
    // волна есть, а спектрограммы никто не просил
    assert!(!editor.spectrogram());
    assert!(editor.spectrum_of(source).is_none());

    editor.set_spectrogram(true);
    assert!(editor.spectrogram());
    assert!(
        notice(&editor).starts_with("Спектрограмма: внизу низкие частоты"),
        "{}",
        notice(&editor)
    );
    wait(&mut editor, "спектрограмма", |editor| {
        ready(editor, source)
    });
    let Some(Spectrum::Ready(spectrum)) = editor.spectrum_of(source) else {
        unreachable!()
    };
    assert_eq!(spectrum.rate(), RATE);
    assert!(spectrum.columns() > 100);

    // запись, которую положили на ленту при спектрограмме, получает её сама
    assert_eq!(editor.import_files(std::slice::from_ref(&second)), 1);
    let other = editor.project().sources[1].id;
    wait(
        &mut editor,
        "спектрограмма второй записи",
        |editor| ready(editor, other),
    );

    editor.set_spectrogram(false);
    assert!(!editor.spectrogram());
    assert_eq!(notice(&editor), "На ленте снова волна");
    // новый проект: спектрограммы прежних записей забыты, а новых без спектрограммы не строят
    editor.new_project();
    assert_eq!(editor.import_files(&[second]), 1);
    let fresh = editor.project().sources[0].id;
    wait(&mut editor, "волна новой записи", |editor| {
        !editor.busy()
    });
    assert!(editor.spectrum_of(fresh).is_none());
}

fn open_view_menu(harness: &mut Window) {
    if harness.query_by_label("Спектрограмма вместо волны").is_none() {
        click(harness, "Вид");
    }
}

#[test]
fn the_view_menu_shows_the_spectrogram_instead_of_the_wave() {
    let (mut harness, _) = window_with_recording("spectrum-menu", 2.0, Vec::new());
    open_view_menu(&mut harness);
    click(&mut harness, "Спектрограмма вместо волны");
    assert!(harness.state().editor.spectrogram());
    settle(&mut harness);
    let source = harness.state().editor.project().sources[0].id;
    assert!(ready(&harness.state().editor, source));

    open_view_menu(&mut harness);
    click(&mut harness, "Спектрограмма вместо волны");
    assert!(!harness.state().editor.spectrogram());
}
