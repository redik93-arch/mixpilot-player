//! Громкость элементов: «Нормализовать» (пик каждого элемента на −1 дБFS) из меню элемента и из
//! меню «Элемент», и колесо мыши с Alt над элементом.

mod common;

use common::window::{button, click, key, right_click, send, settle, window_with_recording, Window};
use common::{editor, scratch, steady_tone, RATE};
use egui::{Key, Modifiers, MouseWheelSource, MouseWheelUnit, Pos2, TouchPhase, Vec2};
use egui_kittest::kittest::{NodeT, Queryable};
use mixpilot_editor::commands::Command;
use mixpilot_editor::editor::{Editor, NORMALIZE_PEAK_DB};
use mixpilot_editor_audio::{item_peak, SampleFormat, WavFile, WavWriter};
use mixpilot_editor_core::{Action, Channels, ItemId};
use std::path::Path;

fn gains(editor: &Editor) -> Vec<f32> {
    editor
        .project()
        .tracks
        .iter()
        .flat_map(|track| &track.items)
        .map(|item| item.gain_db)
        .collect()
}

fn items(editor: &Editor) -> Vec<ItemId> {
    editor
        .project()
        .tracks
        .iter()
        .flat_map(|track| &track.items)
        .map(|item| item.id)
        .collect()
}

fn notice(editor: &Editor) -> String {
    editor.notice().expect("редактор что-то сообщил").text.clone()
}

/// Пик того, что звучит из элемента после его громкости, дБFS.
fn peak_after_gain(editor: &Editor, item: ItemId) -> f32 {
    let item = editor.project().item(item).expect("элемент в проекте");
    let source = editor.project().source(item.source).expect("запись элемента");
    let file = WavFile::open(Path::new(&source.path)).unwrap();
    20.0 * item_peak(&file, item).unwrap().log10() + item.gain_db
}

/// Стереозапись в секунду: слева тишина, справа ровный тон с пиком −12 дБFS.
fn right_only(path: &Path) {
    let amp = 10f32.powf(-12.0 / 20.0);
    let samples: Vec<f32> = (0..RATE as usize)
        .flat_map(|n| {
            let value = amp * (2.0 * std::f32::consts::PI * 500.0 * n as f32 / RATE as f32).sin();
            [0.0, value]
        })
        .collect();
    let mut writer = WavWriter::create(path, RATE, 2, SampleFormat::Float32).unwrap();
    writer.write(&samples).unwrap();
    writer.finish().unwrap();
}

#[test]
fn normalizing_puts_the_peak_of_each_selected_item_at_minus_one_dbfs() {
    let dir = scratch("levels-normalize");
    let paths = ["громко", "тихо", "тишина", "еле слышно"].map(|name| dir.join(format!("{name}.wav")));
    for (path, peak_db) in paths.iter().zip([-6.0, -20.0, -200.0, -40.0]) {
        steady_tone(path, RATE, 1.0, 440.0, peak_db);
    }
    let (mut editor, _card) = editor();
    assert_eq!(editor.import_files(&paths[..2]), 2);
    editor.clear_selection();
    let before = editor.session().serial();

    // без выделения нормализовать нечего: редактор подсказывает, что сделать
    editor.normalize_selected();
    assert_eq!(
        notice(&editor),
        "Сначала выделите элементы, которые нужно нормализовать"
    );
    assert_eq!(editor.session().serial(), before);

    // оба: у каждого своя громкость, пики встают на −1 дБFS, шаг отмены один
    editor.select_all();
    editor.normalize_selected();
    assert_eq!(
        notice(&editor),
        "Нормализовано: 2 элемента, пик каждого теперь −1,0 дБFS."
    );
    let raised = gains(&editor);
    assert!(
        (raised[0] - 5.0).abs() < 0.05 && (raised[1] - 19.0).abs() < 0.05,
        "{raised:?}"
    );
    for item in items(&editor) {
        let peak = peak_after_gain(&editor, item);
        assert!((peak - NORMALIZE_PEAK_DB).abs() < 0.006, "{peak} дБFS");
    }
    assert_eq!(editor.session().serial(), before + 1);
    assert_eq!(editor.session().undo_label(), Some("Нормализовать"));

    // второй раз ничего не меняется, и редактор так и говорит
    editor.normalize_selected();
    assert_eq!(notice(&editor), "Уже нормализовано: пик на −1,0 дБFS.");
    assert_eq!(editor.session().serial(), before + 1);
    editor.undo();
    assert_eq!(gains(&editor), [0.0, 0.0]);

    // тишину не трогают, а слишком тихое поднимают только до предела громкости элемента
    assert_eq!(editor.import_files(&paths[2..]), 2);
    editor.select_all();
    editor.normalize_selected();
    assert_eq!(
        notice(&editor),
        "Нормализовано: 3 элемента, пик каждого теперь −1,0 дБFS. Без звука, не тронуты: 1 \
         элемент. Слишком тихие, подняты только на +24 дБ: 1 элемент."
    );
    let after = gains(&editor);
    assert_eq!((after[2], after[3]), (0.0, 24.0), "{after:?}");
    // слишком тихое второй раз не поднять: громкость та же, и редактор говорит почему
    let serial = editor.session().serial();
    editor.normalize(&[items(&editor)[3]]);
    assert_eq!(
        notice(&editor),
        "Громкость не изменилась. Слишком тихие, подняты только на +24 дБ: 1 элемент."
    );
    assert_eq!(
        (gains(&editor), editor.session().serial()),
        (after.clone(), serial)
    );

    // выделен один: нормализуется он один, даже если рядом тишина
    let all = items(&editor);
    editor.undo();
    editor.click_item(all[1], false);
    editor.normalize_selected();
    assert_eq!(gains(&editor), [0.0, 19.0, 0.0, 0.0]);
    assert_eq!(notice(&editor), "Элемент нормализован: его пик теперь −1,0 дБFS.");
    editor.undo();
    editor.click_item(all[1], false);
    editor.click_item(all[2], true);
    editor.normalize_selected();
    assert_eq!(
        notice(&editor),
        "Элемент нормализован: его пик теперь −1,0 дБFS. Без звука, не тронуты: 1 элемент."
    );
    assert_eq!(gains(&editor), [0.0, 19.0, 0.0, 0.0]);

    // один элемент: первый раз он нормализуется, второй раз уже нечего
    let first = items(&editor)[0];
    editor.normalize(&[first]);
    assert_eq!(notice(&editor), "Элемент нормализован: его пик теперь −1,0 дБFS.");
    let once = gains(&editor);
    assert!(
        (once[0] - 5.0).abs() < 0.05 && once[1..] == [19.0, 0.0, 0.0],
        "{once:?}"
    );
    editor.normalize(&[first]);
    assert_eq!(notice(&editor), "Уже нормализовано: пик на −1,0 дБFS.");
    assert_eq!(gains(&editor), once);
    editor.apply(Action::SetItemGain {
        item: first,
        gain_db: 0.0,
    });
    editor.normalize(&[first]);
    assert_eq!(notice(&editor), "Элемент нормализован: его пик теперь −1,0 дБFS.");
}

#[test]
fn normalizing_hears_the_channels_the_item_plays() {
    let dir = scratch("levels-channels");
    let path = dir.join("правый канал.wav");
    right_only(&path);
    let (mut editor, _card) = editor();
    assert_eq!(editor.import_files(&[path]), 1);
    let item = items(&editor)[0];

    // из левого канала звучит тишина: нормализовать нечего
    editor.apply(Action::SetItemChannels {
        item,
        channels: Channels::MonoLeft,
    });
    let before = editor.session().serial();
    editor.normalize(&[item]);
    assert_eq!(
        notice(&editor),
        "Нормализовать нечего. Без звука, не тронуты: 1 элемент."
    );
    assert_eq!(editor.session().serial(), before);

    // из правого звучит тон −12 дБFS; в сумме вполовину он на 6 дБ тише
    for (mode, gain) in [(Channels::MonoRight, 11.0), (Channels::Mono, 17.0)] {
        editor.apply(Action::SetItemChannels { item, channels: mode });
        editor.normalize(&[item]);
        let raised = gains(&editor)[0];
        assert!((raised - gain).abs() < 0.05, "{mode:?}: {raised}");
    }
}

/// Колесо мыши: `notches` щелчков вверх (меньше нуля — вниз) с нажатым Alt над точкой `at`.
fn alt_wheel(harness: &mut Window, at: Pos2, unit: MouseWheelUnit, notches: f32) {
    send(harness, egui::Event::PointerMoved(at));
    send(harness, egui::Event::ModifiersChanged(Modifiers::ALT));
    send(
        harness,
        egui::Event::MouseWheel {
            unit,
            delta: Vec2::new(0.0, notches),
            phase: TouchPhase::Move,
            source: MouseWheelSource::Unknown,
            modifiers: Modifiers::ALT,
        },
    );
}

fn release_alt(harness: &mut Window) {
    send(harness, egui::Event::ModifiersChanged(Modifiers::NONE));
    harness.run_steps(2);
}

#[test]
fn alt_and_the_wheel_over_an_item_turn_its_gain_in_one_step() {
    let (mut harness, _) = window_with_recording("levels-wheel", 2.0, vec![]);
    let item = items(&harness.state().editor)[0];
    let lane = harness.get_by_label("Лента дорожки 1").rect();
    let on_item = lane.center();
    let zoom = harness.state().editor.view.px_per_sec;
    let before = harness.state().editor.session().serial();
    let shown_gain = |harness: &Window| harness.state().editor.shown().item(item).unwrap().gain_db;
    let recorded_gain = |harness: &Window| harness.state().editor.project().item(item).unwrap().gain_db;

    // три щелчка вверх: громкость слышна и видна сразу, а в проект ещё не записана
    for _ in 0..3 {
        alt_wheel(&mut harness, on_item, MouseWheelUnit::Line, 1.0);
    }
    assert_eq!(shown_gain(&harness), 3.0);
    assert_eq!(recorded_gain(&harness), 0.0);
    assert_eq!(
        harness.state().readout().as_deref(),
        Some("Громкость элемента: +3,0 дБ")
    );
    // масштаб колесо с Alt над элементом не трогает
    assert_eq!(harness.state().editor.view.px_per_sec, zoom);

    // Alt отпустили: громкость записана одним шагом
    release_alt(&mut harness);
    assert_eq!(recorded_gain(&harness), 3.0);
    assert_eq!(harness.state().editor.session().serial(), before + 1);
    assert_eq!(
        harness.state().editor.session().undo_label(),
        Some("Громкость элемента")
    );
    assert!(harness.state().readout().is_none());

    // два вниз, и колесо стоит: громкость записывается и без того, чтобы отпустили Alt
    alt_wheel(&mut harness, on_item, MouseWheelUnit::Line, -2.0);
    assert_eq!(shown_gain(&harness), 1.0);
    harness.run_steps(5);
    assert_eq!(recorded_gain(&harness), 1.0);
    assert_eq!(harness.state().editor.session().serial(), before + 2);
    release_alt(&mut harness);

    // Escape бросает накрученное
    alt_wheel(&mut harness, on_item, MouseWheelUnit::Line, 4.0);
    assert_eq!(shown_gain(&harness), 5.0);
    key(&mut harness, Modifiers::ALT, Key::Escape);
    assert_eq!(shown_gain(&harness), 1.0);
    release_alt(&mut harness);
    assert_eq!(recorded_gain(&harness), 1.0);
    assert_eq!(harness.state().editor.session().serial(), before + 2);

    // сенсорная панель присылает точки: 20 точек — полщелчка, полдецибела
    alt_wheel(&mut harness, on_item, MouseWheelUnit::Point, 20.0);
    release_alt(&mut harness);
    assert_eq!(recorded_gain(&harness), 1.5);

    // без Alt колесо, как и было, меняет масштаб, а громкость стоит
    send(&mut harness, egui::Event::PointerMoved(on_item));
    send(
        &mut harness,
        egui::Event::MouseWheel {
            unit: MouseWheelUnit::Line,
            delta: Vec2::new(0.0, 1.0),
            phase: TouchPhase::Move,
            source: MouseWheelSource::Unknown,
            modifiers: Modifiers::NONE,
        },
    );
    settle(&mut harness);
    assert_ne!(harness.state().editor.view.px_per_sec, zoom);
    assert_eq!(recorded_gain(&harness), 1.5);

    // нажали кнопку мыши: громкость записана сразу, колесу стоять не нужно
    alt_wheel(&mut harness, on_item, MouseWheelUnit::Line, 2.0);
    assert_eq!(recorded_gain(&harness), 1.5);
    send(&mut harness, button(on_item, true, Modifiers::ALT));
    assert_eq!(recorded_gain(&harness), 3.5);
    send(&mut harness, button(on_item, false, Modifiers::ALT));
    release_alt(&mut harness);
    assert_eq!(recorded_gain(&harness), 3.5);
}

#[test]
fn alt_and_the_wheel_over_a_selected_item_turn_all_selected_items() {
    let (mut harness, _) = window_with_recording("levels-wheel-many", 2.0, vec![]);
    let first = items(&harness.state().editor)[0];
    let editor = &mut harness.state_mut().editor;
    editor.apply(Action::SetItemGain {
        item: first,
        gain_db: -3.0,
    });
    editor.set_cursor(common::secs(1.0));
    editor.click_item(first, false);
    editor.split();
    let pieces = items(editor);
    assert_eq!(pieces.len(), 2);
    let before = editor.session().serial();
    let lane = harness.get_by_label("Лента дорожки 1").rect();
    let x =
        |harness: &Window, at: f64| lane.left() + harness.state().editor.view.x_of(common::secs(at)) as f32;
    let on_second = Pos2::new(x(&harness, 1.5), lane.center().y);

    // выделены оба куска: колесо над любым из них поворачивает громкость обоих, на столько же
    harness.state_mut().editor.select_all();
    alt_wheel(&mut harness, on_second, MouseWheelUnit::Line, 2.0);
    assert_eq!(
        harness.state().readout().as_deref(),
        Some("Выделенные элементы громче на 2,0 дБ")
    );
    release_alt(&mut harness);
    let editor = &harness.state().editor;
    assert_eq!(gains(editor), [-1.0, -1.0]);
    assert_eq!(editor.session().serial(), before + 1);
    assert_eq!(editor.session().undo_label(), Some("Громкость элементов"));
    alt_wheel(&mut harness, on_second, MouseWheelUnit::Line, -1.5);
    assert_eq!(
        harness.state().readout().as_deref(),
        Some("Выделенные элементы тише на 1,5 дБ")
    );
    release_alt(&mut harness);
    assert_eq!(gains(&harness.state().editor), [-2.5, -2.5]);

    // выделен один первый: колесо над вторым поворачивает только второй
    harness.state_mut().editor.click_item(pieces[0], false);
    alt_wheel(&mut harness, on_second, MouseWheelUnit::Line, 1.0);
    release_alt(&mut harness);
    assert_eq!(gains(&harness.state().editor), [-2.5, -1.5]);

    // с Alt колесо ушло с одного элемента на другой: громкость первого записана, второму своя
    harness.state_mut().editor.clear_selection();
    let on_first = Pos2::new(x(&harness, 0.5), lane.center().y);
    let steps = harness.state().editor.session().serial();
    alt_wheel(&mut harness, on_first, MouseWheelUnit::Line, 1.0);
    alt_wheel(&mut harness, on_second, MouseWheelUnit::Line, 1.0);
    assert_eq!(gains(&harness.state().editor), [-1.5, -1.5]);
    assert_eq!(harness.state().editor.session().serial(), steps + 1);
    release_alt(&mut harness);
    assert_eq!(gains(&harness.state().editor), [-1.5, -0.5]);
    assert_eq!(harness.state().editor.session().serial(), steps + 2);
    key(&mut harness, Modifiers::COMMAND, Key::Z);
    key(&mut harness, Modifiers::COMMAND, Key::Z);
    assert_eq!(gains(&harness.state().editor), [-2.5, -1.5]);

    // туда и обратно: громкость прежняя, шага отмены нет, и сказать редактору нечего
    let steps = harness.state().editor.session().serial();
    let said = |harness: &Window| harness.state().editor.notice().map(|notice| notice.text.clone());
    let before = said(&harness);
    alt_wheel(&mut harness, on_second, MouseWheelUnit::Line, 1.0);
    alt_wheel(&mut harness, on_second, MouseWheelUnit::Line, -1.0);
    release_alt(&mut harness);
    assert_eq!(gains(&harness.state().editor), [-2.5, -1.5]);
    assert_eq!(harness.state().editor.session().serial(), steps);
    assert_eq!(said(&harness), before);

    // над полосой огибающей элементов нет: колесо с Alt там меняет масштаб, как без Alt
    click(&mut harness, "Огибающая дорожки 1");
    let envelope = harness.get_by_label("Полоса огибающей дорожки 1").rect();
    let zoom = harness.state().editor.view.px_per_sec;
    alt_wheel(&mut harness, envelope.center(), MouseWheelUnit::Line, 1.0);
    release_alt(&mut harness);
    settle(&mut harness);
    assert_ne!(harness.state().editor.view.px_per_sec, zoom);
    assert_eq!(gains(&harness.state().editor), [-2.5, -1.5]);
}

#[test]
fn alt_and_the_wheel_over_overlapping_items_turn_the_one_on_top() {
    let (mut harness, _) = window_with_recording("levels-wheel-overlap", 2.0, vec![]);
    let first = items(&harness.state().editor)[0];
    let editor = &mut harness.state_mut().editor;
    editor.set_cursor(common::secs(1.0));
    editor.click_item(first, false);
    editor.split();
    let pieces = items(editor);
    // второй кусок наезжает на первый: с 0,7 до 1,0 с они лежат друг на друге
    editor.apply(Action::Move {
        items: vec![pieces[1]],
        delta: common::secs(-0.3),
        track_delta: 0,
    });
    editor.clear_selection();
    harness.run_steps(2);
    let lane = harness.get_by_label("Лента дорожки 1").rect();
    let at = lane.left() + harness.state().editor.view.x_of(common::secs(0.85)) as f32;
    alt_wheel(
        &mut harness,
        Pos2::new(at, lane.center().y),
        MouseWheelUnit::Line,
        2.0,
    );
    release_alt(&mut harness);
    // наверху тот, что нарисован последним: второй кусок, как и для щелчка
    let editor = &harness.state().editor;
    let gain = |item: ItemId| editor.project().item(item).unwrap().gain_db;
    assert_eq!((gain(pieces[0]), gain(pieces[1])), (0.0, 2.0));
}

#[test]
fn the_item_menu_and_the_main_menu_normalize() {
    let (mut harness, _) = window_with_recording("levels-menu", 2.0, vec![]);
    let item = items(&harness.state().editor)[0];
    let lane = harness.get_by_label("Лента дорожки 1").rect();
    right_click(&mut harness, lane.center());
    click(&mut harness, "Нормализовать");
    let editor = &harness.state().editor;
    assert!(editor.project().item(item).unwrap().gain_db > 0.0);
    assert_eq!(editor.session().undo_label(), Some("Нормализовать"));
    assert!((peak_after_gain(editor, item) - NORMALIZE_PEAK_DB).abs() < 0.006);
    assert!(
        harness.query_by_label("Нормализовать").is_none(),
        "меню закрылось"
    );

    // в меню «Элемент» команда для выделенных; без выделения она погашена
    harness.state_mut().editor.clear_selection();
    harness.run_steps(2);
    assert!(!harness.state().enabled(Command::Normalize));
    click(&mut harness, "Элемент");
    assert!(harness
        .get_by_label("Нормализовать")
        .accesskit_node()
        .is_disabled());
    key(&mut harness, Modifiers::NONE, Key::Escape);
    harness.state_mut().editor.select_all();
    harness.run_steps(2);
    click(&mut harness, "Элемент");
    click(&mut harness, "Нормализовать");
    assert_eq!(
        notice(&harness.state().editor),
        "Уже нормализовано: пик на −1,0 дБFS."
    );
}
