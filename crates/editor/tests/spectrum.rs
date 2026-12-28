//! Спектрограмма на ленте: галочка «Спектрограмма вместо волны» в меню «Вид», спектрограммы
//! строятся в фоне и только тогда, когда их показывают.

mod common;

use common::field::{live_tall_window, rect};
use common::window::{click, drag, send, settle, window_with_recording, Window, CTRL};
use common::{editor, scratch, tone, wait, RATE};
use egui::{vec2, Event, Modifiers, MouseWheelSource, MouseWheelUnit, TouchPhase};
use egui_kittest::kittest::Queryable;
use mixpilot_editor::commands::Command;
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

/// Сколько строк в картинках спектрограммы, которые сейчас держит окно: каждая высота один раз.
fn rows(harness: &Window) -> Vec<usize> {
    let textures = harness.ctx.tex_manager();
    let textures = textures.read();
    let mut rows: Vec<usize> = textures
        .allocated()
        .filter(|(_, meta)| meta.name.starts_with("spectrum"))
        .map(|(_, meta)| meta.size[1])
        .collect();
    rows.sort_unstable();
    rows.dedup();
    rows
}

/// Картинка спектрограммы снята точка в точку под высоту дорожки. Пока высоту меняют, прежняя
/// растягивается: снимать длинную запись заново на каждом кадре было бы медленно.
#[test]
fn the_pictures_wait_until_the_height_of_the_tracks_rests() {
    let mut harness = live_tall_window("spectrum-heights");
    harness.state_mut().editor.set_spectrogram(true);
    settle(&mut harness);
    assert_eq!(rows(&harness), [74]);

    let at = rect(&harness, "Лента дорожки 1").center();
    send(&mut harness, Event::PointerMoved(at));
    send(&mut harness, Event::ModifiersChanged(CTRL));
    // человек нажимает Ctrl чуть раньше, чем крутит
    harness.run_steps(3);
    for frame in 0..40 {
        if frame % 4 == 0 {
            harness.event(Event::MouseWheel {
                unit: MouseWheelUnit::Line,
                delta: vec2(0.0, -0.4),
                phase: TouchPhase::Move,
                source: MouseWheelSource::Unknown,
                modifiers: CTRL,
            });
        }
        harness.step();
        assert_eq!(rows(&harness), [74], "кадр {frame}");
    }
    harness.run_steps(30);
    send(&mut harness, Event::ModifiersChanged(Modifiers::NONE));
    let lane = |harness: &Window, number| rect(harness, &format!("Лента дорожки {number}")).height();
    let low = lane(&harness, 1);
    assert!((40.0..60.0).contains(&low), "{low}");
    // на низкой дорожке волна занимает весь элемент
    assert_eq!(rows(&harness), [low as usize - 7]);

    // та же запись на дорожках разной высоты снята для каждой, а лишнее отпускается
    let editor = &mut harness.state_mut().editor;
    let path = editor.project().sources[0].path.clone().into();
    let second = editor.project().tracks[1].id;
    editor.select_track(second);
    assert_eq!(editor.import_files(&[path]), 1);
    settle(&mut harness);
    let tracks = &harness.state().editor.project().tracks;
    let number = 1 + tracks.iter().rposition(|track| !track.items.is_empty()).unwrap();
    assert_ne!(number, 1);
    let edge = rect(&harness, &format!("Нижний край дорожки {number}")).center();
    drag(&mut harness, edge, edge + vec2(0.0, 30.0), Modifiers::NONE);
    harness.run_steps(30);
    let tall = lane(&harness, number);
    assert_eq!(rows(&harness), [low as usize - 7, tall as usize - 30]);
    let ctx = harness.ctx.clone();
    harness.state_mut().run(Command::TracksNormal, &ctx);
    harness.run_steps(30);
    assert_eq!(rows(&harness), [74]);
}
