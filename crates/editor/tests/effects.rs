//! Эффекты дорожки в редакторе: окно эффектов и его выбор, цепочка (добавить, убрать,
//! переставить, обход), отпечаток шума с выделенной паузы и «Запоминать шум» во время звука.

mod common;

use common::window::{
    add_recording, click, double_click, down, key, live_window, move_to, press, send, settle, type_text, up,
    window_with_card, window_with_recording, Window,
};
use common::{editor, scratch, secs, steady_tone, RATE};
use egui::accesskit::Toggled;
use egui::{vec2, Key, Modifiers, Pos2, Rect};
use egui_kittest::kittest::{NodeT, Queryable};
use mixpilot_editor::editor::Editor;
use mixpilot_editor_audio::{SampleFormat, WavWriter};
use mixpilot_editor_core::{
    Action, Band, BandKind, Compressor, DeEsser, Denoise, EffectId, EffectKind, EffectType, Gate, Limiter,
    NoiseProfile, Reverb, ReverbKind, Time, TrackId,
};
use std::path::Path;

/// Записать стереозапись: ровное шипение −40 дБFS всю дорогу, а с `voice_from` секунд поверх него
/// тон 440 Гц, −12 дБFS. До `voice_from` — пауза, где слышен только шум.
fn noisy(path: &Path, seconds: f64, voice_from: f64) {
    let frames = (RATE as f64 * seconds).round() as usize;
    let mut seed: u32 = 0x1234_5678;
    let mut samples = Vec::with_capacity(frames * 2);
    for n in 0..frames {
        let t = n as f64 / RATE as f64;
        let mut frame = [0.0f32; 2];
        for value in &mut frame {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let white = (seed >> 8) as f64 / (1u32 << 24) as f64 * 2.0 - 1.0;
            let mut sample = 0.01 * 3f64.sqrt() * white;
            if t >= voice_from {
                sample += 0.25 * (2.0 * std::f64::consts::PI * 440.0 * t).sin();
            }
            *value = sample as f32;
        }
        samples.extend_from_slice(&frame);
    }
    let mut writer = WavWriter::create(path, RATE, 2, SampleFormat::Float32).unwrap();
    writer.write(&samples).unwrap();
    assert_eq!(writer.finish().unwrap(), frames as u64);
}

/// Редактор с шумной записью на первой дорожке.
fn noisy_editor(name: &str) -> (Editor, common::Card, TrackId) {
    let wav = scratch(name).join("проповедь.wav");
    noisy(&wav, 3.0, 1.0);
    let (mut editor, card) = editor();
    assert_eq!(editor.import_files(&[wav]), 1);
    let track = editor.project().tracks[0].id;
    (editor, card, track)
}

fn notice(editor: &Editor) -> String {
    editor.notice().expect("редактор что-то сообщил").text.clone()
}

fn chain(editor: &Editor) -> Vec<EffectId> {
    editor.project().tracks[0].fx.iter().map(|e| e.id).collect()
}

fn profile(editor: &Editor, effect: EffectId) -> Option<NoiseProfile> {
    match &editor.project().tracks[0].effect(effect)?.kind {
        EffectKind::Denoise(Denoise { profile, .. }) => profile.clone(),
        _ => None,
    }
}

/// Звук идёт `seconds` секунд, и экран после каждой десятой доли видит, где он.
fn listen(editor: &mut Editor, card: &mut common::Card, seconds: f64) {
    let steps = (seconds * 10.0).round() as usize;
    for _ in 0..steps {
        assert_eq!(card.play(editor.player(), RATE as usize / 10), RATE as usize / 10);
        editor.tick();
    }
}

#[test]
fn the_effects_window_shows_one_track_and_its_chosen_effect() {
    let (mut editor, _card, track) = noisy_editor("fx-chain");
    editor.unselect_track();
    editor.open_effects(track);
    assert_eq!(editor.effects_of(), Some(track.into()));
    assert_eq!(editor.selected_track(), Some(track), "дорожка окна выбрана");
    assert_eq!(editor.chosen_effect(), None, "эффектов пока нет");

    let eq = editor.add_effect(track, EffectType::Equalizer).unwrap();
    assert_eq!(editor.chosen_effect(), Some(eq), "новый эффект сразу выбран");
    assert_eq!(notice(&editor), "Эффект «Эквалайзер» добавлен на дорожку 1");
    let denoise = editor.add_effect(track, EffectType::Denoise).unwrap();
    assert!(
        notice(&editor).contains("Пока нет отпечатка шума, звук идёт как есть"),
        "{}",
        notice(&editor)
    );
    let gate = editor.add_effect(track, EffectType::Gate).unwrap();
    assert_eq!(chain(&editor), [eq, denoise, gate]);
    assert_eq!(editor.chosen_effect(), Some(gate));

    editor.move_effect(track, gate, 0);
    assert_eq!(chain(&editor), [gate, eq, denoise]);
    assert_eq!(editor.session().undo_label(), Some("Переставить эффект"));

    // убрали выбранный: выбран следующий, а у последнего — прежний
    editor.choose_effect(eq);
    assert!(editor.remove_effect(track, eq));
    assert_eq!(notice(&editor), "Эффект «Эквалайзер» удалён");
    assert_eq!(editor.chosen_effect(), Some(denoise));
    assert!(editor.remove_effect(track, denoise));
    assert_eq!(editor.chosen_effect(), Some(gate));
    editor.undo();
    assert_eq!(chain(&editor), [gate, denoise]);
    assert_eq!(editor.chosen_effect(), Some(gate), "отмена выбора не сбивает");

    editor.set_effect_enabled(track, gate, false);
    assert!(!editor.project().tracks[0].fx[0].enabled);
    assert_eq!(editor.session().undo_label(), Some("Обойти эффект"));
    assert_eq!(
        notice(&editor),
        "Эффект «Гейт» в обходе: звук идёт мимо него, настройки остаются"
    );
    editor.set_effect_enabled(track, gate, true);
    assert_eq!(notice(&editor), "Эффект «Гейт» включён");

    // окно другой дорожки: в нём свои эффекты, а чужой эффект в нём не выбрать
    let second = editor.add_track(true).unwrap();
    editor.open_effects(second);
    assert_eq!(editor.effects_of(), Some(second.into()));
    assert_eq!(editor.chosen_effect(), None);
    editor.choose_effect(gate);
    assert_eq!(editor.chosen_effect(), None);
    // дорожки не стало — окна тоже
    assert!(editor.remove_track(second));
    assert_eq!(editor.effects_of(), None);

    // клавиша F: окно выбранной дорожки, вторым нажатием закрыть
    editor.select_track(track);
    editor.toggle_chosen_effects();
    assert_eq!(editor.effects_of(), Some(track.into()));
    assert_eq!(editor.chosen_effect(), Some(gate), "выбран первый эффект цепочки");
    editor.toggle_chosen_effects();
    assert_eq!(editor.effects_of(), None);
    editor.unselect_track();
    editor.clear_selection();
    editor.toggle_chosen_effects();
    assert_eq!(editor.effects_of(), None);
    assert_eq!(
        notice(&editor),
        "Сначала выберите дорожку: щёлкните по её панели слева"
    );

    // другой проект — окно прежнего закрыто
    editor.open_effects(track);
    editor.new_project();
    assert_eq!(editor.effects_of(), None);
    assert_eq!(editor.chosen_effect(), None);
}

#[test]
fn a_noise_profile_is_taken_from_the_selected_pause() {
    let (mut editor, _card, track) = noisy_editor("fx-profile");
    let denoise = editor.add_effect(track, EffectType::Denoise).unwrap();
    let mode = |editor: &Editor| editor.project().tracks[0].fx[0].kind.params()[0].text.clone();
    assert!(
        !mode(&editor).contains("вычит"),
        "без отпечатка шум не вычитается"
    );

    assert!(!editor.learn_noise_from_selection(track, denoise));
    assert_eq!(
        notice(&editor),
        "Выделите на линейке паузу, где слышен только шум, и снимите отпечаток ещё раз"
    );
    assert_eq!(profile(&editor, denoise), None);

    editor.select_time(secs(0.2), secs(0.9));
    assert!(editor.learn_noise_from_selection(track, denoise));
    let taken = profile(&editor, denoise).expect("отпечаток снят");
    assert_eq!((taken.from, taken.len), (secs(0.2), secs(0.7)));
    assert_eq!(taken.rate, RATE);
    assert_eq!(notice(&editor), "Отпечаток шума снят: 0,7 с звука от 0:00.200");
    assert_eq!(editor.session().undo_label(), Some("Снять отпечаток шума"));
    // так его видит проверка урока: режим — вычитание
    assert!(mode(&editor).contains("вычит"), "{}", mode(&editor));

    // за концом записи тишина: из неё отпечатка нет, а прежний остаётся
    editor.select_time(secs(5.0), secs(6.0));
    assert!(!editor.learn_noise_from_selection(track, denoise));
    assert!(
        notice(&editor).starts_with("В отрезке тишина"),
        "{}",
        notice(&editor)
    );
    assert_eq!(profile(&editor, denoise), Some(taken.clone()));

    editor.reset_noise_profile(track, denoise);
    assert_eq!(profile(&editor, denoise), None);
    assert_eq!(editor.session().undo_label(), Some("Сбросить отпечаток шума"));
    assert_eq!(
        notice(&editor),
        "Отпечаток шума сброшен: пока нового нет, звук идёт как есть"
    );
    editor.undo();
    assert_eq!(profile(&editor, denoise), Some(taken));
}

#[test]
fn the_noise_is_learnt_while_the_sound_plays() {
    let (mut editor, mut card, track) = noisy_editor("fx-learn");
    let denoise = editor.add_effect(track, EffectType::Denoise).unwrap();
    editor.set_noise_learning(track, denoise, true);
    assert!(notice(&editor).contains("пустите звук"), "{}", notice(&editor));
    assert_eq!(editor.noise_learning(), Some((track.into(), denoise, Time::ZERO)));
    // пока звук стоит, ничего не запоминается
    editor.tick();
    assert_eq!(editor.noise_learning(), Some((track.into(), denoise, Time::ZERO)));

    editor.set_cursor(secs(0.1));
    editor.toggle_play();
    listen(&mut editor, &mut card, 0.3);
    assert_eq!(editor.noise_learning(), Some((track.into(), denoise, secs(0.3))));
    // перескок: шаг до нового места не звучал, а дальше звучит
    editor.set_cursor(secs(0.6));
    listen(&mut editor, &mut card, 0.2);
    assert_eq!(editor.noise_learning(), Some((track.into(), denoise, secs(0.5))));
    editor.toggle_play();
    editor.tick();

    editor.set_noise_learning(track, denoise, false);
    assert_eq!(editor.noise_learning(), None);
    let taken = profile(&editor, denoise).expect("отпечаток снят");
    assert_eq!((taken.from, taken.len), (secs(0.1), secs(0.5)));
    assert_eq!(notice(&editor), "Отпечаток шума снят: 0,5 с звука от 0:00.100");
    assert_eq!(editor.session().undo_label(), Some("Снять отпечаток шума"));
}

#[test]
fn learning_the_noise_ends_with_the_window_or_the_effect() {
    let (mut editor, mut card, track) = noisy_editor("fx-learn-end");
    let denoise = editor.add_effect(track, EffectType::Denoise).unwrap();

    // окно закрыли посреди звука: то, что прозвучало, становится отпечатком
    editor.open_effects(track);
    editor.toggle_play();
    editor.set_noise_learning(track, denoise, true);
    assert!(
        notice(&editor).starts_with("Запоминаю шум"),
        "{}",
        notice(&editor)
    );
    listen(&mut editor, &mut card, 0.4);
    editor.close_effects();
    assert_eq!(editor.noise_learning(), None);
    let taken = profile(&editor, denoise).expect("отпечаток снят при закрытии окна");
    assert_eq!(taken.len, secs(0.4));
    editor.toggle_play();

    // включили и сразу выключили: звука не было, отпечаток прежний
    editor.set_noise_learning(track, denoise, true);
    editor.set_noise_learning(track, denoise, false);
    assert_eq!(
        notice(&editor),
        "Отпечаток шума не снят: пока его запоминали, звук не шёл"
    );
    assert_eq!(profile(&editor, denoise), Some(taken));

    // эффекта не стало — запоминать некуда
    editor.set_noise_learning(track, denoise, true);
    assert!(editor.remove_effect(track, denoise));
    assert_eq!(editor.noise_learning(), None);
    // у гейта отпечатка не бывает
    let gate = editor.add_effect(track, EffectType::Gate).unwrap();
    editor.set_noise_learning(track, gate, true);
    assert_eq!(editor.noise_learning(), None);
}

#[test]
fn the_chosen_effect_and_the_f_key_follow_what_is_there() {
    let (mut editor, _card, track) = noisy_editor("fx-choice");
    editor.open_effects(track);
    let eq = editor.add_effect(track, EffectType::Equalizer).unwrap();
    let denoise = editor.add_effect(track, EffectType::Denoise).unwrap();
    let gate = editor.add_effect(track, EffectType::Gate).unwrap();
    // убрали не тот эффект, что выбран: выбор остаётся
    editor.choose_effect(eq);
    assert!(editor.remove_effect(track, gate));
    assert_eq!(editor.chosen_effect(), Some(eq));
    // выбранного эффекта не стало от повтора шага: выбран первый в цепочке
    editor.undo();
    assert_eq!(chain(&editor), [eq, denoise, gate]);
    editor.choose_effect(gate);
    editor.redo();
    assert_eq!(chain(&editor), [eq, denoise]);
    assert_eq!(editor.chosen_effect(), Some(eq));

    // клавиша F без выбранной дорожки: окно дорожки выделенного элемента
    editor.close_effects();
    editor.unselect_track();
    let item = editor.project().tracks[0].items[0].id;
    editor.click_item(item, false);
    editor.toggle_chosen_effects();
    assert_eq!(editor.effects_of(), Some(track.into()));
}

#[test]
fn only_what_was_heard_goes_into_the_print() {
    let (mut editor, mut card, track) = noisy_editor("fx-learn-heard");
    let denoise = editor.add_effect(track, EffectType::Denoise).unwrap();
    let other = editor.add_effect(track, EffectType::Denoise).unwrap();
    editor.open_effects(track);
    editor.set_noise_learning(track, denoise, true);
    editor.set_cursor(secs(0.1));
    editor.toggle_play();
    listen(&mut editor, &mut card, 0.3);
    // галочку сняли у другого шумоподавления: это запоминание идёт дальше
    editor.set_noise_learning(track, other, false);
    assert_eq!(editor.noise_learning(), Some((track.into(), denoise, secs(0.3))));

    // экран замер дольше секунды: такой шаг не отличить от перескока, в отпечаток он не идёт
    let stall = RATE as usize * 3 / 2;
    assert_eq!(card.play(editor.player(), stall), stall);
    editor.tick();
    assert_eq!(editor.noise_learning(), Some((track.into(), denoise, secs(0.3))));
    listen(&mut editor, &mut card, 0.2);
    assert_eq!(editor.noise_learning(), Some((track.into(), denoise, secs(0.5))));

    // звук после последнего кадра тоже прозвучал, а окно другой дорожки кончает запоминание
    let tail = RATE as usize / 5;
    assert_eq!(card.play(editor.player(), tail), tail);
    let second = editor.add_track(true).unwrap();
    editor.open_effects(second);
    assert_eq!(editor.noise_learning(), None);
    let taken = profile(&editor, denoise).expect("отпечаток снят, когда открыли окно другой дорожки");
    assert_eq!(taken.len, secs(0.7));
}

// ---------------------------------------------------------------- окно

fn track_of(harness: &Window) -> TrackId {
    harness.state().editor.project().tracks[0].id
}

fn effects(harness: &Window) -> Vec<EffectKind> {
    harness.state().editor.project().tracks[0]
        .fx
        .iter()
        .map(|e| e.kind.clone())
        .collect()
}

fn bands(harness: &Window) -> Vec<Band> {
    match effects(harness).first() {
        Some(EffectKind::Equalizer(eq)) => eq.bands.clone(),
        other => panic!("первым стоит не эквалайзер: {other:?}"),
    }
}

/// Что сказано в кнопке FX первой дорожки: какие эффекты на ней стоят.
fn fx_button(harness: &Window) -> (String, Option<Toggled>) {
    let node = harness.get_by_label("Эффекты дорожки 1");
    (node.value().unwrap_or_default(), node.accesskit_node().toggled())
}

fn window_notice(harness: &Window) -> String {
    notice(&harness.state().editor)
}

/// Набрать в поле с этим именем число и нажать Enter.
fn type_into(harness: &mut Window, label: &str, text: &str) {
    let field = harness.get_by_label(label).rect().center();
    press(harness, field, Modifiers::NONE);
    type_text(harness, text);
    key(harness, Modifiers::NONE, Key::Enter);
    harness.run_steps(2);
}

#[test]
fn the_fx_button_opens_the_window_where_effects_are_added_and_set() {
    let (mut harness, _) = window_with_recording("fx-window", 2.0, vec![]);
    let track = track_of(&harness);
    assert_eq!(fx_button(&harness), ("эффектов нет".into(), Some(Toggled::False)));
    click(&mut harness, "Эффекты дорожки 1");
    assert_eq!(harness.state().editor.effects_of(), Some(track.into()));
    assert_eq!(
        fx_button(&harness).1,
        Some(Toggled::True),
        "кнопка нажата, пока окно открыто"
    );

    click(&mut harness, "Добавить эффект");
    click(&mut harness, "Эквалайзер");
    assert!(matches!(effects(&harness)[..], [EffectKind::Equalizer(_)]));
    assert_eq!(fx_button(&harness).0, "Эквалайзер");
    harness.get_by_label("График эквалайзера");

    click(&mut harness, "Добавить полосу");
    click(&mut harness, "ФВЧ");
    assert_eq!(bands(&harness), [Band::new(BandKind::HighPass, 100.0)]);
    let steps = harness.state().editor.session().serial();
    type_into(&mut harness, "Частота полосы 1", "80");
    assert_eq!(bands(&harness)[0].freq, 80.0);
    assert_eq!(
        harness.state().editor.session().serial(),
        steps + 1,
        "одним шагом"
    );
    assert_eq!(
        harness.state().editor.session().undo_label(),
        Some("Полосы эквалайзера")
    );
    type_into(&mut harness, "Частота полосы 1", "2,87 кГц");
    assert_eq!(bands(&harness)[0].freq, 2870.0);

    // вид полосы меняется в её строке; у выреза своя обычная ширина
    harness.get_by_label("Вид полосы 1").click();
    harness.run_steps(2);
    click(&mut harness, "Вырез");
    let notch = bands(&harness)[0];
    assert_eq!(
        (notch.kind, notch.freq, notch.width),
        (BandKind::Notch, 2870.0, 0.1)
    );
    type_into(&mut harness, "Ширина полосы 1", "0,2");
    assert!((bands(&harness)[0].width - 0.2).abs() < 1e-6);

    // обход галочкой в цепочке: кнопка FX говорит, что эффект в обходе
    click(&mut harness, "Эффект 1 включён");
    assert!(!harness.state().editor.project().tracks[0].fx[0].enabled);
    assert_eq!(fx_button(&harness).0, "Эквалайзер (в обходе)");

    // клавиша F закрывает окно выбранной дорожки
    key(&mut harness, Modifiers::NONE, Key::F);
    assert_eq!(harness.state().editor.effects_of(), None);
    assert!(harness.query_by_label("График эквалайзера").is_none());
    key(&mut harness, Modifiers::NONE, Key::F);
    assert_eq!(harness.state().editor.effects_of(), Some(track.into()));
}

/// Где на графике стоит частота `hz`: шкала логарифмическая, от 20 Гц до 20 кГц; у краёв экрана
/// поле в 14 точек, чтобы ручка на краю хода была видна целиком.
fn graph_x(graph: Rect, hz: f32) -> f32 {
    graph.left() + 14.0 + (graph.width() - 28.0) * (hz / 20.0).ln() / 1000f32.ln()
}

/// Высота громкости `db` на графике эквалайзера: от −24 до +24 дБ, сверху поле в 12 точек, снизу
/// в 18 под подписи частот.
fn graph_y(graph: Rect, db: f32) -> f32 {
    let (top, bottom) = (graph.top() + 12.0, graph.bottom() - 18.0);
    (top + bottom) / 2.0 - db / 24.0 * (bottom - top) / 2.0
}

#[test]
fn a_band_is_dragged_by_its_handle_on_the_graph() {
    // кадры как на экране: два щелчка подряд складываются в двойной
    let (mut harness, _) = live_window(vec![]);
    add_recording(&mut harness, "fx-graph", 2.0);
    let track = track_of(&harness);
    let editor = &mut harness.state_mut().editor;
    editor.open_effects(track);
    let eq = editor.add_effect(track, EffectType::Equalizer).unwrap();
    let mut peak = Band::new(BandKind::Peak, 1000.0);
    peak.gain_db = 6.0;
    editor.apply(Action::SetEqualizer {
        chain: track.into(),
        effect: eq,
        bands: vec![peak],
    });
    harness.run_steps(3);
    let graph = harness.get_by_label("График эквалайзера").rect();
    let handle = Pos2::new(graph_x(graph, 1000.0), graph_y(graph, 6.0));
    let steps = harness.state().editor.session().serial();

    // тянут вправо и вниз: громче на 2 кГц? нет — ниже частоты и тише
    let to = Pos2::new(graph_x(graph, 2000.0), graph_y(graph, -3.0));
    down(&mut harness, handle, Modifiers::NONE);
    move_to(&mut harness, handle + (to - handle) * 0.5);
    move_to(&mut harness, to);
    let shown = match &harness.state().editor.shown().tracks[0].fx[0].kind {
        EffectKind::Equalizer(eq) => eq.bands[0],
        _ => unreachable!(),
    };
    assert!((shown.freq - 2000.0).abs() < 20.0, "{}", shown.freq);
    assert!((shown.gain_db + 3.0).abs() < 0.3, "{}", shown.gain_db);
    assert_eq!(
        bands(&harness)[0],
        peak,
        "пока мышь не отпустили, в истории прежнее"
    );
    up(&mut harness, to);
    let moved = bands(&harness)[0];
    assert_eq!((moved.freq, moved.gain_db), (shown.freq, shown.gain_db));
    assert_eq!(harness.state().editor.session().serial(), steps + 1);

    // Escape посреди протяжки бросает её, а выделение времени на ленте не снимает
    let time = (secs(0.2), secs(0.6));
    harness.state_mut().editor.select_time(time.0, time.1);
    let handle = Pos2::new(graph_x(graph, moved.freq), graph_y(graph, moved.gain_db));
    down(&mut harness, handle, Modifiers::NONE);
    move_to(&mut harness, handle + vec2(30.0, -20.0));
    send(
        &mut harness,
        egui::Event::Key {
            key: Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        },
    );
    move_to(&mut harness, handle + vec2(60.0, -30.0));
    up(&mut harness, handle + vec2(60.0, -30.0));
    assert_eq!(harness.state().editor.time_selection(), Some(time));
    assert_eq!(bands(&harness)[0], moved);
    assert_eq!(harness.state().editor.session().serial(), steps + 1);
    assert_eq!(harness.state().editor.shown(), harness.state().editor.project());

    // двойной щелчок мимо ручек ставит новую полосу
    let spot = Pos2::new(graph_x(graph, 200.0), graph_y(graph, 4.0));
    double_click(&mut harness, spot);
    let added = bands(&harness);
    assert_eq!(added.len(), 2, "{added:?}");
    assert_eq!(added[1].kind, BandKind::Peak);
    assert!((added[1].freq - 200.0).abs() < 3.0, "{}", added[1].freq);
    assert!((added[1].gain_db - 4.0).abs() < 0.6, "{}", added[1].gain_db);
}

#[test]
fn the_noise_print_and_the_gate_are_set_in_the_window() {
    let (mut harness, _) = window_with_recording("fx-denoise", 2.0, vec![]);
    let track = track_of(&harness);
    let editor = &mut harness.state_mut().editor;
    editor.open_effects(track);
    let denoise = editor.add_effect(track, EffectType::Denoise).unwrap();
    harness.run_steps(3);
    assert!(
        harness.query_by_label("Отпечаток шума").is_none(),
        "отпечатка ещё нет"
    );

    click(&mut harness, "Снять с выделения");
    assert!(window_notice(&harness).starts_with("Выделите на линейке паузу"));
    harness.state_mut().editor.select_time(secs(0.5), secs(1.5));
    click(&mut harness, "Снять с выделения");
    assert!(profile(&harness.state().editor, denoise).is_some());
    harness.get_by_label("Отпечаток шума");

    click(&mut harness, "Запоминать шум");
    assert_eq!(
        harness.state().editor.noise_learning(),
        Some((track.into(), denoise, Time::ZERO))
    );
    click(&mut harness, "Запоминать шум");
    assert_eq!(harness.state().editor.noise_learning(), None);

    type_into(&mut harness, "Глубина шумоподавления", "12");
    match &effects(&harness)[0] {
        EffectKind::Denoise(d) => assert_eq!((d.reduction_db, d.threshold_db), (12.0, 6.0)),
        other => panic!("{other:?}"),
    }
    assert_eq!(
        harness.state().editor.session().undo_label(),
        Some("Настройка шумоподавления")
    );
    click(&mut harness, "Сбросить");
    assert_eq!(profile(&harness.state().editor, denoise), None);

    // гейт: порог набирают, Escape бросает набранное
    click(&mut harness, "Добавить эффект");
    click(&mut harness, "Гейт");
    type_into(&mut harness, "Порог гейта", "-50");
    let gate = |harness: &Window| match &effects(harness)[1] {
        EffectKind::Gate(gate) => *gate,
        other => panic!("{other:?}"),
    };
    assert_eq!(gate(&harness).threshold_db, -50.0);
    assert_eq!(
        harness.state().editor.session().undo_label(),
        Some("Настройка гейта")
    );
    let field = harness.get_by_label("Восстановление гейта").rect().center();
    press(&mut harness, field, Modifiers::NONE);
    type_text(&mut harness, "900");
    assert_eq!(
        harness.state().editor.shown().tracks[0].fx[1].kind,
        EffectKind::Gate(Gate {
            release_ms: 900.0,
            ..gate(&harness)
        }),
        "набранное слышно сразу"
    );
    key(&mut harness, Modifiers::NONE, Key::Escape);
    harness.run_steps(2);
    assert_eq!(gate(&harness).release_ms, Gate::default().release_ms);
    assert_eq!(harness.state().editor.shown(), harness.state().editor.project());

    // эффект убирают крестиком в цепочке
    click(&mut harness, "Убрать эффект 1");
    assert!(matches!(effects(&harness)[..], [EffectKind::Gate(_)]));
    assert_eq!(fx_button(&harness).0, "Гейт");
}

#[test]
fn the_band_table_and_the_chain_buttons_do_what_they_say() {
    let (mut harness, _) = window_with_recording("fx-table", 2.0, vec![]);
    let track = track_of(&harness);
    let editor = &mut harness.state_mut().editor;
    editor.open_effects(track);
    let eq = editor.add_effect(track, EffectType::Equalizer).unwrap();
    let cut = Band {
        gain_db: -6.0,
        ..Band::new(BandKind::Peak, 1000.0)
    };
    let off = Band {
        enabled: false,
        ..Band::new(BandKind::Peak, 4000.0)
    };
    editor.apply(Action::SetEqualizer {
        chain: track.into(),
        effect: eq,
        bands: vec![cut, off],
    });
    harness.run_steps(3);

    // галочка полосы выключает её и включает снова
    click(&mut harness, "Полоса 1 включена");
    assert!(!bands(&harness)[0].enabled);
    click(&mut harness, "Полоса 1 включена");
    assert!(bands(&harness)[0].enabled);
    // другой вид полосы: усиление и выключенность остаются
    harness.get_by_label("Вид полосы 1").click();
    harness.run_steps(2);
    click(&mut harness, "Низкая полка");
    let shelf = bands(&harness)[0];
    assert_eq!((shelf.kind, shelf.gain_db), (BandKind::LowShelf, -6.0));
    harness.get_by_label("Вид полосы 2").click();
    harness.run_steps(2);
    click(&mut harness, "Вырез");
    let notch = bands(&harness)[1];
    assert_eq!((notch.kind, notch.enabled), (BandKind::Notch, false));
    // крестик убирает свою полосу
    click(&mut harness, "Убрать полосу 1");
    assert_eq!(bands(&harness), [notch]);
    // частоту тянут тем быстрее, чем она выше: от 4 кГц за 50 точек уходят далеко
    let field = harness.get_by_label("Частота полосы 1").rect().center();
    down(&mut harness, field, Modifiers::NONE);
    for step in 1..=5 {
        move_to(&mut harness, field + vec2(10.0 * step as f32, 0.0));
    }
    up(&mut harness, field + vec2(50.0, 0.0));
    harness.run_steps(2);
    let dragged = bands(&harness)[0].freq;
    assert!(dragged > 4400.0, "{dragged}");
    // больше 16 полос не бывает: кнопка «Добавить полосу» погашена
    let editor = &mut harness.state_mut().editor;
    editor.apply(Action::SetEqualizer {
        chain: track.into(),
        effect: eq,
        bands: vec![Band::new(BandKind::Peak, 500.0); 16],
    });
    harness.run_steps(3);
    assert!(harness
        .get_by_label("Добавить полосу")
        .accesskit_node()
        .is_disabled());

    // цепочка: «ниже» и «выше» двигают на одно место, галочка ставит в обход и возвращает
    let editor = &mut harness.state_mut().editor;
    let denoise = editor.add_effect(track, EffectType::Denoise).unwrap();
    let gate = editor.add_effect(track, EffectType::Gate).unwrap();
    harness.run_steps(3);
    click(&mut harness, "Ниже эффект 1");
    assert_eq!(chain(&harness.state().editor), [denoise, eq, gate]);
    click(&mut harness, "Выше эффект 3");
    assert_eq!(chain(&harness.state().editor), [denoise, gate, eq]);
    click(&mut harness, "Эффект 1 включён");
    assert!(!harness.state().editor.project().tracks[0].fx[0].enabled);
    click(&mut harness, "Эффект 1 включён");
    assert!(harness.state().editor.project().tracks[0].fx[0].enabled);

    // кнопка FX закрывает открытое окно
    click(&mut harness, "Эффекты дорожки 1");
    assert_eq!(harness.state().editor.effects_of(), None);
}

#[test]
fn handles_are_taken_where_they_are_seen_and_only_there() {
    let (mut harness, _) = live_window(vec![]);
    add_recording(&mut harness, "fx-handles", 2.0);
    let track = track_of(&harness);
    let editor = &mut harness.state_mut().editor;
    editor.open_effects(track);
    let eq = editor.add_effect(track, EffectType::Equalizer).unwrap();
    let cut = Band {
        gain_db: -12.0,
        width: 2.0,
        ..Band::new(BandKind::Peak, 2000.0)
    };
    let filter = Band::new(BandKind::HighPass, 1000.0);
    editor.apply(Action::SetEqualizer {
        chain: track.into(),
        effect: eq,
        bands: vec![filter, cut],
    });
    harness.run_steps(3);
    let graph = harness.get_by_label("График эквалайзера").rect();
    let before = bands(&harness);
    let steps = harness.state().editor.session().serial();

    // мимо ручек протяжка ничего не берёт
    let empty = Pos2::new(graph_x(graph, 100.0), graph_y(graph, 12.0));
    down(&mut harness, empty, Modifiers::NONE);
    move_to(&mut harness, empty + vec2(20.0, 0.0));
    move_to(&mut harness, empty + vec2(40.0, -10.0));
    up(&mut harness, empty + vec2(40.0, -10.0));
    assert_eq!(bands(&harness), before);
    assert_eq!(harness.state().editor.session().serial(), steps);

    // ручка фильтра стоит на кривой: там её и берут; у фильтра нет усиления, тянется частота
    let on_curve = mixpilot_editor_audio::equalizer_response(
        &mixpilot_editor_core::Equalizer {
            bands: before.clone(),
        },
        RATE,
        &[1000.0],
    )[0] as f32;
    assert!(on_curve < -8.0, "{on_curve}");
    let handle = Pos2::new(graph_x(graph, 1000.0), graph_y(graph, on_curve));
    let to = Pos2::new(graph_x(graph, 500.0), graph_y(graph, 6.0));
    down(&mut harness, handle, Modifiers::NONE);
    move_to(&mut harness, handle + (to - handle) * 0.5);
    move_to(&mut harness, to);
    up(&mut harness, to);
    let moved = bands(&harness)[0];
    assert!((moved.freq - 500.0).abs() < 10.0, "{}", moved.freq);
    assert_eq!(moved.freq.fract(), 0.0, "частота с графика — в целых герцах");
    assert_eq!(moved.gain_db, 0.0);

    // двойной щелчок по ручке новой полосы не ставит
    let at = Pos2::new(graph_x(graph, 2000.0), graph_y(graph, -12.0));
    double_click(&mut harness, at);
    assert_eq!(bands(&harness).len(), 2);
}

#[test]
fn the_noise_buttons_belong_to_their_own_denoiser() {
    let (mut harness, _) = window_with_recording("fx-two-denoisers", 2.0, vec![]);
    let track = track_of(&harness);
    let editor = &mut harness.state_mut().editor;
    editor.open_effects(track);
    let first = editor.add_effect(track, EffectType::Denoise).unwrap();
    let second = editor.add_effect(track, EffectType::Denoise).unwrap();
    editor.choose_effect(first);
    harness.run_steps(3);
    // без отпечатка сбрасывать нечего
    assert!(harness.get_by_label("Сбросить").accesskit_node().is_disabled());
    click(&mut harness, "Запоминать шум");
    assert_eq!(
        harness.state().editor.noise_learning(),
        Some((track.into(), first, Time::ZERO))
    );
    // у второго шумоподавления галочка своя: она не стоит
    harness.state_mut().editor.choose_effect(second);
    harness.run_steps(3);
    let check = harness.get_by_label("Запоминать шум");
    assert_eq!(check.accesskit_node().toggled(), Some(Toggled::False));

    // поле с незаконченным жестом пропало (выбрали другой эффект): жест брошен
    let field = harness.get_by_label("Глубина шумоподавления").rect().center();
    press(&mut harness, field, Modifiers::NONE);
    type_text(&mut harness, "30");
    assert_ne!(harness.state().editor.shown(), harness.state().editor.project());
    harness.state_mut().editor.choose_effect(first);
    harness.run_steps(3);
    assert_eq!(harness.state().editor.shown(), harness.state().editor.project());
}

/// Что сказано в поле, ручке или на экране окна эффектов с этим именем.
fn said(harness: &Window, label: &str) -> String {
    harness.get_by_label(label).value().unwrap_or_default()
}

/// Набрать число в поле и проверить, что оно легло в проект одним шагом с этим именем.
fn typed(harness: &mut Window, label: &str, text: &str, undo: &str) {
    let steps = harness.state().editor.session().serial();
    type_into(harness, label, text);
    assert_eq!(
        harness.state().editor.session().serial(),
        steps + 1,
        "«{text}» в поле «{label}» — одним шагом"
    );
    assert_eq!(
        harness.state().editor.session().undo_label(),
        Some(undo),
        "{label}"
    );
}

/// Компрессор, де-эссер, лимитер и ревербератор ставят из меню «Добавить эффект», а их числа
/// набирают в полях под ручками так, как их пишут люди: «4:1», «5,5 кГц», «1,5 с», «35 %». Каждое
/// набранное число — один шаг истории со своим именем, и ручка над полем встаёт на него.
#[test]
fn the_new_effects_are_added_from_the_menu_and_typed_into_their_fields() {
    let (mut harness, _) = window_with_recording("fx-new-effects", 2.0, vec![]);
    click(&mut harness, "Эффекты дорожки 1");
    for name in ["Компрессор", "Де-эссер", "Лимитер", "Ревербератор"] {
        click(&mut harness, "Добавить эффект");
        click(&mut harness, name);
    }
    assert_eq!(
        effects(&harness),
        [
            EffectKind::Compressor(Compressor::default()),
            EffectKind::DeEsser(DeEsser::default()),
            EffectKind::Limiter(Limiter::default()),
            EffectKind::Reverb(Reverb::default()),
        ]
    );
    assert_eq!(
        fx_button(&harness).0,
        "Компрессор, Де-эссер, Лимитер, Ревербератор"
    );
    // добавленный последним выбран: видны его экраны
    harness.get_by_label("График ревербератора");
    harness.get_by_label("Полоса отзвука");

    click(&mut harness, "1. Компрессор");
    assert_eq!(said(&harness, "График компрессора"), "звук не идёт");
    typed(&mut harness, "Порог компрессора", "-24", "Настройка компрессора");
    typed(
        &mut harness,
        "Отношение компрессора",
        "4:1",
        "Настройка компрессора",
    );
    typed(&mut harness, "Атака компрессора", "30", "Настройка компрессора");
    typed(
        &mut harness,
        "Усиление компрессора",
        "+3",
        "Настройка компрессора",
    );
    let EffectKind::Compressor(compressor) = effects(&harness)[0] else {
        panic!("{:?}", effects(&harness))
    };
    assert_eq!(
        compressor,
        Compressor {
            threshold_db: -24.0,
            ratio: 4.0,
            attack_ms: 30.0,
            makeup_db: 3.0,
            ..Compressor::default()
        }
    );
    assert_eq!(said(&harness, "Отношение компрессора, ручка"), "4:1");
    assert_eq!(said(&harness, "Порог компрессора, ручка"), "−24,0 дБ");
    // дальше края не уходит
    type_into(&mut harness, "Отношение компрессора", "50:1");
    let EffectKind::Compressor(compressor) = effects(&harness)[0] else {
        unreachable!()
    };
    assert_eq!(compressor.ratio, 20.0);

    click(&mut harness, "2. Де-эссер");
    typed(
        &mut harness,
        "Частота де-эссера",
        "5,5 кГц",
        "Настройка де-эссера",
    );
    typed(&mut harness, "Порог де-эссера", "-36", "Настройка де-эссера");
    typed(&mut harness, "Глубина де-эссера", "6", "Настройка де-эссера");
    assert_eq!(
        effects(&harness)[1],
        EffectKind::DeEsser(DeEsser {
            freq: 5500.0,
            threshold_db: -36.0,
            range_db: 6.0,
        })
    );
    assert_eq!(said(&harness, "Частота де-эссера, ручка"), "5,50 кГц");

    click(&mut harness, "3. Лимитер");
    typed(&mut harness, "Усиление лимитера", "6", "Настройка лимитера");
    typed(&mut harness, "Потолок лимитера", "-0,5", "Настройка лимитера");
    typed(
        &mut harness,
        "Восстановление лимитера",
        "250",
        "Настройка лимитера",
    );
    assert_eq!(
        effects(&harness)[2],
        EffectKind::Limiter(Limiter {
            gain_db: 6.0,
            ceiling_db: -0.5,
            release_ms: 250.0,
        })
    );

    click(&mut harness, "4. Ревербератор");
    typed(
        &mut harness,
        "Время ревербератора",
        "1,5 с",
        "Настройка ревербератора",
    );
    typed(
        &mut harness,
        "Доля ревербератора",
        "35 %",
        "Настройка ревербератора",
    );
    typed(
        &mut harness,
        "Предзадержка ревербератора",
        "40",
        "Настройка ревербератора",
    );
    typed(
        &mut harness,
        "Срез низа ревербератора",
        "200",
        "Настройка ревербератора",
    );
    typed(
        &mut harness,
        "Затухание верхов ревербератора",
        "4 кГц",
        "Настройка ревербератора",
    );
    assert_eq!(
        effects(&harness)[3],
        EffectKind::Reverb(Reverb {
            kind: ReverbKind::Hall,
            decay_sec: 1.5,
            predelay_ms: 40.0,
            low_cut_hz: 200.0,
            damping_hz: 4000.0,
            mix: 0.35,
        })
    );
    assert_eq!(said(&harness, "Доля ревербератора, ручка"), "35 %");

    // другой вид — его обычные настройки, а доля отзвука остаётся; одним шагом
    let steps = harness.state().editor.session().serial();
    click(&mut harness, "Комната");
    assert_eq!(
        effects(&harness)[3],
        EffectKind::Reverb(Reverb {
            mix: 0.35,
            ..ReverbKind::Room.usual()
        })
    );
    assert_eq!(harness.state().editor.session().serial(), steps + 1);
    assert_eq!(
        harness.state().editor.session().undo_label(),
        Some("Настройка ревербератора")
    );
    // выбранный вид ещё раз ничего не меняет
    click(&mut harness, "Комната");
    assert_eq!(harness.state().editor.session().serial(), steps + 1);

    // эффект в обходе: настройки на месте, их можно менять
    click(&mut harness, "Эффект 4 включён");
    typed(
        &mut harness,
        "Время ревербератора",
        "0,9",
        "Настройка ревербератора",
    );
    assert_eq!(
        fx_button(&harness).0,
        "Компрессор, Де-эссер, Лимитер, Ревербератор (в обходе)"
    );
}

/// Ручку тянут мышью вверх: число слышно сразу, а в проект оно ложится одним шагом, когда ручку
/// отпустили. Escape бросает протяжку, двойной щелчок ставит обычное значение.
#[test]
fn a_knob_is_turned_by_dragging_and_set_back_by_a_double_click() {
    // кадры как на экране: два щелчка подряд складываются в двойной
    let (mut harness, _) = live_window(vec![]);
    add_recording(&mut harness, "fx-knob", 2.0);
    let track = track_of(&harness);
    let editor = &mut harness.state_mut().editor;
    editor.open_effects(track);
    editor.add_effect(track, EffectType::Compressor).unwrap();
    harness.run_steps(3);
    let threshold = |project: &mixpilot_editor_core::Project| match &project.tracks[0].fx[0].kind {
        EffectKind::Compressor(compressor) => compressor.threshold_db,
        other => panic!("{other:?}"),
    };
    let steps = harness.state().editor.session().serial();
    let knob = harness.get_by_label("Порог компрессора, ручка").rect().center();

    // порог от −60 до 0 дБ на 160 точках хода: 32 точки вверх — на 12 дБ выше
    down(&mut harness, knob, Modifiers::NONE);
    move_to(&mut harness, knob - vec2(0.0, 16.0));
    move_to(&mut harness, knob - vec2(0.0, 32.0));
    assert_eq!(threshold(harness.state().editor.shown()), -6.0, "слышно сразу");
    assert_eq!(
        threshold(harness.state().editor.project()),
        -18.0,
        "пока ручку не отпустили, в истории прежнее"
    );
    up(&mut harness, knob - vec2(0.0, 32.0));
    harness.run_steps(2);
    assert_eq!(threshold(harness.state().editor.project()), -6.0);
    assert_eq!(harness.state().editor.session().serial(), steps + 1);
    assert_eq!(
        harness.state().editor.session().undo_label(),
        Some("Настройка компрессора")
    );
    assert_eq!(said(&harness, "Порог компрессора"), "−6,0 дБ");

    // вправо — тоже вверх: 12 точек — на 4,5 дБ; Escape посреди протяжки бросает её
    down(&mut harness, knob, Modifiers::NONE);
    move_to(&mut harness, knob + vec2(6.0, 0.0));
    move_to(&mut harness, knob + vec2(12.0, 0.0));
    assert_eq!(threshold(harness.state().editor.shown()), -1.5);
    send(
        &mut harness,
        egui::Event::Key {
            key: Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        },
    );
    move_to(&mut harness, knob + vec2(30.0, 0.0));
    up(&mut harness, knob + vec2(30.0, 0.0));
    harness.run_steps(2);
    assert_eq!(threshold(harness.state().editor.project()), -6.0);
    assert_eq!(harness.state().editor.session().serial(), steps + 1);
    assert_eq!(harness.state().editor.shown(), harness.state().editor.project());

    // с Shift ход в пять раз мельче и шаг 0,1 дБ: 16 точек вниз — на 1,2 дБ ниже
    down(&mut harness, knob, Modifiers::SHIFT);
    move_to(&mut harness, knob + vec2(0.0, 8.0));
    move_to(&mut harness, knob + vec2(0.0, 16.0));
    up(&mut harness, knob + vec2(0.0, 16.0));
    harness.run_steps(2);
    let fine = threshold(harness.state().editor.project());
    assert!((fine + 7.2).abs() < 1e-4, "{fine}");

    // двойной щелчок — обычное значение, тоже одним шагом
    double_click(&mut harness, knob);
    assert_eq!(
        threshold(harness.state().editor.project()),
        Compressor::default().threshold_db
    );
    assert_eq!(harness.state().editor.session().serial(), steps + 3);
}

/// Ручку де-эссера тянут на его экране: в сторону — частота, вверх и вниз — глубина.
#[test]
fn the_deesser_is_set_by_its_handle_on_the_screen() {
    let (mut harness, _) = window_with_recording("fx-deesser", 2.0, vec![]);
    let track = track_of(&harness);
    let editor = &mut harness.state_mut().editor;
    editor.open_effects(track);
    editor.add_effect(track, EffectType::DeEsser).unwrap();
    harness.run_steps(3);
    let screen = harness.get_by_label("График де-эссера").rect();
    let plot = mixpilot_editor::effects::deesser_plot(screen);
    let usual = DeEsser::default();
    let handle = Pos2::new(plot.x(f64::from(usual.freq)), plot.y(-f64::from(usual.range_db)));
    let steps = harness.state().editor.session().serial();

    // мимо ручки протяжка ничего не берёт
    let empty = Pos2::new(plot.x(500.0), plot.y(-3.0));
    down(&mut harness, empty, Modifiers::NONE);
    move_to(&mut harness, empty + vec2(20.0, 10.0));
    move_to(&mut harness, empty + vec2(40.0, 20.0));
    up(&mut harness, empty + vec2(40.0, 20.0));
    assert_eq!(effects(&harness)[0], EffectKind::DeEsser(usual));

    let to = Pos2::new(plot.x(8000.0), plot.y(-16.0));
    down(&mut harness, handle, Modifiers::NONE);
    move_to(&mut harness, handle + (to - handle) * 0.5);
    move_to(&mut harness, to);
    up(&mut harness, to);
    harness.run_steps(2);
    let EffectKind::DeEsser(moved) = effects(&harness)[0] else {
        unreachable!()
    };
    assert!((moved.freq - 8000.0).abs() < 80.0, "{}", moved.freq);
    assert!((moved.range_db - 16.0).abs() < 0.6, "{}", moved.range_db);
    assert_eq!(moved.threshold_db, usual.threshold_db);
    assert_eq!(harness.state().editor.session().serial(), steps + 1);
}

/// Пока идёт звук, у эффектов живые показания: на графике компрессора уровень на его входе и
/// сжатие, метр сжатия — на сколько он убавляет, огонёк гейта — открыт ли он. Звук кончился —
/// показаний нет.
#[test]
fn the_effects_show_what_they_do_while_the_sound_plays() {
    let (mut harness, mut card) = window_with_card(1.0);
    // ровный тон с пиками на −6 дБFS: компрессор с порогом −18 дБ и отношением 3:1 убавляет его
    // на 12 · (1 − 1/3) = 8 дБ
    let wav = scratch("fx-live").join("тон.wav");
    steady_tone(&wav, RATE, 3.0, 440.0, -6.0);
    let editor = &mut harness.state_mut().editor;
    assert_eq!(editor.import_files(&[wav]), 1);
    let track = editor.project().tracks[0].id;
    editor.open_effects(track);
    let gate = editor.add_effect(track, EffectType::Gate).unwrap();
    let compressor = editor.add_effect(track, EffectType::Compressor).unwrap();
    let limiter = editor.add_effect(track, EffectType::Limiter).unwrap();
    editor.choose_effect(compressor);
    editor.clear_selection();
    settle(&mut harness);
    assert_eq!(said(&harness, "Компрессор: сжатие"), "0,0 дБ");

    harness.state_mut().editor.set_cursor(secs(0.5));
    harness.state_mut().editor.toggle_play();
    card.wait_for_sound(harness.state().editor.player());
    let quarter = RATE as usize / 4;
    // показания отпускают по настоящим часам, пока окно рисует, и на медленной машине уходят
    // далеко. Поэтому перед каждой проверкой звучит ещё четверть секунды: на кадре, который
    // получил свежий звук, показания одинаковы на любой машине
    let mut play = |harness: &mut Window| {
        assert_eq!(card.play(harness.state().editor.player(), quarter), quarter);
        harness.run_steps(1);
    };
    play(&mut harness);

    // «8,1 дБ» → 8.1
    let decibels = |text: &str| -> f32 {
        let number = text.strip_suffix(" дБ").unwrap_or_else(|| panic!("{text}"));
        number.replace(',', ".").replace('−', "-").parse().unwrap()
    };
    let graph = said(&harness, "График компрессора");
    let squeezed = graph
        .strip_prefix("уровень −6 дБ, тише на ")
        .unwrap_or_else(|| panic!("{graph}"));
    assert!((decibels(squeezed) - 8.0).abs() <= 0.3, "{graph}");
    let squeeze = decibels(&said(&harness, "Компрессор: сжатие"));
    assert!((squeeze - 8.0).abs() <= 0.3, "{squeeze}");
    // после компрессора звук на −14 дБ: лимитер его не трогает
    harness.state_mut().editor.choose_effect(limiter);
    harness.run_steps(2);
    play(&mut harness);
    assert_eq!(said(&harness, "Лимитер: сжатие"), "0,0 дБ");
    assert_eq!(
        said(&harness, "График лимитера"),
        "уровень −14 дБ, тише на 0,0 дБ"
    );
    // гейт открыт: тон громче порога
    harness.state_mut().editor.choose_effect(gate);
    harness.run_steps(2);
    play(&mut harness);
    harness.get_by_label("открыт: звук идёт как есть");

    // звук остановлен: гейт уже не показывает, что звук идёт
    harness.state_mut().editor.toggle_play();
    std::thread::sleep(std::time::Duration::from_millis(250));
    harness.run_steps(2);
    harness.get_by_label("звук не идёт");
    assert_eq!(said(&harness, "График гейта"), "звук не идёт");
    // а сжатие компрессора отпускает плавно и скоро сходит на нет
    harness.state_mut().editor.choose_effect(compressor);
    std::thread::sleep(std::time::Duration::from_millis(400));
    harness.run_steps(2);
    assert_eq!(said(&harness, "Компрессор: сжатие"), "0,0 дБ");
}
