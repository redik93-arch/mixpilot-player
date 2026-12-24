//! Мастер: первая строка над дорожками с кнопками M и FX, ползунком и громкостью всего звука
//! проекта, и эффекты мастера: окно, команды, отпечаток шума и живые показания.

mod common;

use common::window::{
    add_recording, click, key, press, settle, stroke, type_text, window_with_card, window_with_recording,
    Window, CTRL,
};
use common::{editor, scratch, secs, steady_tone, RATE};
use egui::accesskit::Toggled;
use egui::{pos2, Key, Modifiers};
use egui_kittest::kittest::{NodeT, Queryable};
use mixpilot_editor::commands::Command;
use mixpilot_editor::editor::Editor;
use mixpilot_editor_core::{Action, ChainOf, EffectId, EffectKind, EffectType, Limiter, Time};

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

// ---------------------------------------------------------------- эффекты мастера

fn notice(editor: &Editor) -> String {
    editor.notice().expect("редактор что-то сообщил").text.clone()
}

/// Эффекты мастера по порядку: номер, название и включён ли.
fn chain(editor: &Editor) -> Vec<(EffectId, &'static str, bool)> {
    let fx = &editor.project().master.fx;
    fx.iter().map(|e| (e.id, e.title(), e.enabled)).collect()
}

fn limiter_of(editor: &Editor) -> Limiter {
    match editor.project().master.fx.first().map(|e| &e.kind) {
        Some(EffectKind::Limiter(limiter)) => *limiter,
        other => panic!("первым на мастере не лимитер: {other:?}"),
    }
}

/// Что сказано в кнопке FX мастера: какие эффекты на нём стоят и открыто ли их окно.
fn fx_button(harness: &Window) -> (String, Option<Toggled>) {
    let node = harness.get_by_label("FX мастера");
    (node.value().unwrap_or_default(), node.accesskit_node().toggled())
}

fn said(harness: &Window, label: &str) -> String {
    harness.get_by_label(label).value().unwrap_or_default()
}

#[test]
fn the_fx_button_of_the_master_opens_its_own_window() {
    let (mut harness, _) = window_with_recording("master-fx", 2.0, vec![]);
    let track = harness.state().editor.project().tracks[0].id;
    harness.state_mut().editor.unselect_track();
    harness.run_steps(2);
    assert_eq!(fx_button(&harness), ("эффектов нет".into(), Some(Toggled::False)));
    click(&mut harness, "FX мастера");
    assert_eq!(harness.state().editor.effects_of(), Some(ChainOf::Master));
    assert_eq!(
        harness.state().editor.selected_track(),
        None,
        "дорожку мастер не выбирает"
    );
    assert_eq!(
        fx_button(&harness).1,
        Some(Toggled::True),
        "кнопка нажата, пока окно открыто"
    );
    assert!(
        harness.query_all_by_label("Эффекты мастера").next().is_some(),
        "заголовок окна"
    );
    harness.get_by_label("Потом звук идёт через громкость мастера");

    // эффект встаёт на мастер, а не на дорожку
    click(&mut harness, "Добавить эффект");
    click(&mut harness, "Лимитер");
    let editor = &harness.state().editor;
    assert_eq!(notice(editor), "Эффект «Лимитер» добавлен на мастер");
    assert!(matches!(chain(editor)[..], [(_, "Лимитер", true)]));
    assert!(editor.project().tracks[0].fx.is_empty());
    assert_eq!(fx_button(&harness).0, "Лимитер");

    // число набирают в поле: слышно сразу, в проекте — одним шагом по Enter
    let steps = harness.state().editor.session().serial();
    let field = harness.get_by_label("Потолок лимитера").rect().center();
    press(&mut harness, field, Modifiers::NONE);
    type_text(&mut harness, "-3");
    let shown = |harness: &Window| match &harness.state().editor.shown().master.fx[0].kind {
        EffectKind::Limiter(limiter) => limiter.ceiling_db,
        other => panic!("{other:?}"),
    };
    assert_eq!(shown(&harness), -3.0, "набранное уже слышно");
    assert_eq!(
        limiter_of(&harness.state().editor),
        Limiter::default(),
        "но ещё не записано"
    );
    key(&mut harness, Modifiers::NONE, Key::Enter);
    harness.run_steps(2);
    assert_eq!(limiter_of(&harness.state().editor).ceiling_db, -3.0);
    assert_eq!(harness.state().editor.session().serial(), steps + 1);
    key(&mut harness, CTRL, Key::Z);
    assert_eq!(limiter_of(&harness.state().editor), Limiter::default());

    // обход галочкой
    click(&mut harness, "Эффект 1 включён");
    assert_eq!(fx_button(&harness).0, "Лимитер (в обходе)");

    // F открывает в том же окне эффекты выбранной дорожки, Shift+F — снова мастера
    harness.state_mut().editor.select_track(track);
    key(&mut harness, Modifiers::NONE, Key::F);
    assert_eq!(harness.state().editor.effects_of(), Some(track.into()));
    assert_eq!(fx_button(&harness).1, Some(Toggled::False));
    key(&mut harness, Modifiers::SHIFT, Key::F);
    assert_eq!(harness.state().editor.effects_of(), Some(ChainOf::Master));
    assert_eq!(
        harness.state().editor.selected_track(),
        Some(track),
        "выбор дорожки тот же"
    );
    key(&mut harness, Modifiers::SHIFT, Key::F);
    assert_eq!(harness.state().editor.effects_of(), None);
    assert!(harness.query_by_label("График лимитера").is_none());
}

#[test]
fn the_master_effects_are_in_the_track_menu() {
    let (mut harness, _) = window_with_recording("master-fx-menu", 1.0, vec![]);
    harness.state_mut().editor.unselect_track();
    // мастер есть всегда: команде не нужна выбранная дорожка
    assert!(harness.state().enabled(Command::MasterEffects));
    for (item, open) in [
        ("Эффекты мастера (FX)…", Some(ChainOf::Master)),
        ("Закрыть эффекты мастера", None),
    ] {
        click(&mut harness, "Дорожка");
        let found = harness.get_by_label_contains(item);
        assert!(!found.accesskit_node().is_disabled(), "{item}");
        found.click();
        harness.run_steps(3);
        assert_eq!(harness.state().editor.effects_of(), open, "после пункта «{item}»");
    }
}

#[test]
fn the_commands_of_the_effects_window_work_on_the_master() {
    let dir = scratch("master-commands");
    let wav = dir.join("запись.wav");
    steady_tone(&wav, RATE, 2.0, 440.0, -12.0);
    let (mut editor, _card) = editor();
    assert_eq!(editor.import_files(&[wav]), 1);
    let track = editor.project().tracks[0].id;
    let master = ChainOf::Master;

    editor.open_effects(master);
    let eq = editor.add_effect(master, EffectType::Equalizer).unwrap();
    let compressor = editor.add_effect(master, EffectType::Compressor).unwrap();
    let limiter = editor.add_effect(master, EffectType::Limiter).unwrap();
    assert_eq!(editor.chosen_effect(), Some(limiter), "новый эффект сразу выбран");
    editor.move_effect(master, limiter, 0);
    assert_eq!(
        chain(&editor),
        [
            (limiter, "Лимитер", true),
            (eq, "Эквалайзер", true),
            (compressor, "Компрессор", true)
        ]
    );
    editor.set_effect_enabled(master, eq, false);
    assert!(
        notice(&editor).contains("«Эквалайзер» в обходе"),
        "{}",
        notice(&editor)
    );
    // убрали выбранный — выбран соседний
    assert!(editor.remove_effect(master, limiter));
    assert_eq!(editor.chosen_effect(), Some(eq));
    assert!(!editor.remove_effect(master, limiter), "его уже нет");
    assert!(!editor.remove_effect(track, eq), "на дорожке его и не было");
    assert_eq!(
        chain(&editor),
        [(eq, "Эквалайзер", false), (compressor, "Компрессор", true)]
    );

    // другая цепочка: её эффекты в окне, а эффект мастера в нём уже не выбрать
    let gate = editor.add_effect(track, EffectType::Gate).unwrap();
    assert_eq!(notice(&editor), "Эффект «Гейт» добавлен на дорожку 1");
    assert_eq!(editor.chosen_effect(), Some(eq), "окно мастера показывает своё");
    editor.open_effects(track);
    assert_eq!(editor.chosen_effect(), Some(gate));
    editor.choose_effect(eq);
    assert_eq!(editor.chosen_effect(), Some(gate));

    // дорожки не стало: окно мастера остаётся открытым, окно дорожки закрылось бы
    editor.open_effects(master);
    assert!(editor.remove_track(track));
    assert_eq!(editor.effects_of(), Some(master));
    editor.undo();
    editor.open_effects(track);
    assert!(editor.remove_track(track));
    assert_eq!(editor.effects_of(), None);
    editor.undo();

    // проект с эффектами на мастере сохраняется и открывается таким же, окно эффектов закрыто
    editor.open_effects(master);
    let file = dir.join("с мастером.mixproj");
    assert!(editor.save_as(&file), "{}", notice(&editor));
    let saved = editor.project().master.clone();
    editor.new_project();
    assert!(editor.effects_of().is_none() && editor.project().master.fx.is_empty());
    assert!(editor.open_project(&file), "{}", notice(&editor));
    assert_eq!(editor.project().master, saved);
}

/// Шумоподавлению мастера отпечаток снимают с того, что приходит на мастер: с суммы дорожек.
#[test]
fn the_noise_print_of_the_master_is_taken_from_the_sum_of_the_tracks() {
    let dir = scratch("master-noise");
    let (low, high) = (dir.join("низ.wav"), dir.join("верх.wav"));
    steady_tone(&low, RATE, 3.0, 300.0, -20.0);
    steady_tone(&high, RATE, 3.0, 6000.0, -20.0);
    let (mut editor, mut card) = editor();
    assert_eq!(editor.import_files(&[low, high]), 2);
    let master = ChainOf::Master;
    let denoise = editor.add_effect(master, EffectType::Denoise).unwrap();
    assert!(notice(&editor).starts_with("Шумоподавление добавлено на мастер. "));
    assert!(
        !editor.learn_noise_from_selection(master, denoise),
        "время не выделено"
    );
    editor.select_time(secs(0.5), secs(1.5));
    assert!(
        editor.learn_noise_from_selection(master, denoise),
        "{}",
        notice(&editor)
    );
    // громкость шума у частоты `hz`: столбик отпечатка — это четверть секунды по 23 Гц
    let level = |editor: &Editor, hz: f32| {
        let Some(EffectKind::Denoise(set)) = editor.project().effect(master, denoise).map(|e| &e.kind) else {
            panic!("на мастере нет шумоподавления");
        };
        let print = set.profile.as_ref().expect("отпечаток снят");
        let step = print.rate as f32 / 2.0 / (print.bins.len() - 1) as f32;
        print.bins[(hz / step).round() as usize]
    };
    let quiet = level(&editor, 1500.0);
    for hz in [300.0, 6000.0] {
        let tone = level(&editor, hz);
        assert!(
            tone > quiet + 30.0,
            "{hz} Гц: {tone} дБ против {quiet} дБ между тонами"
        );
    }
    editor.reset_noise_profile(master, denoise);
    assert_eq!(
        notice(&editor),
        "Отпечаток шума сброшен: пока нового нет, звук идёт как есть"
    );

    // «Запоминать шум» на мастере: отпечаток с того, что прозвучало
    editor.set_noise_learning(master, denoise, true);
    assert_eq!(editor.noise_learning(), Some((master, denoise, Time::ZERO)));
    editor.clear_selection();
    editor.set_cursor(secs(0.2));
    editor.toggle_play();
    for _ in 0..5 {
        assert_eq!(card.play(editor.player(), RATE as usize / 10), RATE as usize / 10);
        editor.tick();
    }
    let heard = editor.noise_learning().expect("ещё запоминает").2;
    assert!(heard >= secs(0.4) && heard <= secs(0.5), "{heard:?}");
    // включать запоминание у того же эффекта через дорожку нечего: его там нет
    let track = editor.project().tracks[0].id;
    editor.set_noise_learning(track, denoise, false);
    assert!(editor.noise_learning().is_some());
    editor.set_noise_learning(master, denoise, false);
    assert!(
        notice(&editor).starts_with("Отпечаток шума снят: "),
        "{}",
        notice(&editor)
    );
    assert!(level(&editor, 300.0) > level(&editor, 1500.0) + 30.0);
}

/// Две дорожки складываются на мастере громче нуля, и лимитер мастера держит потолок: на экране
/// видно, на сколько он прижимает, а индикатор мастера показывает звук уже после него.
#[test]
fn the_limiter_of_the_master_shows_how_much_it_holds() {
    let (mut harness, mut card) = window_with_card(1.0);
    let dir = scratch("master-live");
    let paths = ["первая.wav", "вторая.wav"].map(|name| dir.join(name));
    for path in &paths {
        // одинаковые тоны с пиками на −3 дБFS: вместе они дают +3 дБFS
        steady_tone(path, RATE, 3.0, 440.0, -3.0);
    }
    let editor = &mut harness.state_mut().editor;
    assert_eq!(editor.import_files(&paths), 2);
    editor.clear_selection();
    editor.open_effects(ChainOf::Master);
    let limiter = editor.add_effect(ChainOf::Master, EffectType::Limiter).unwrap();
    editor.apply(Action::SetLimiter {
        chain: ChainOf::Master,
        effect: limiter,
        limiter: Limiter {
            ceiling_db: -2.0,
            ..Limiter::default()
        },
    });
    settle(&mut harness);
    assert_eq!(said(&harness, "Лимитер: сжатие"), "0,0 дБ");

    harness.state_mut().editor.set_cursor(secs(0.5));
    harness.state_mut().editor.toggle_play();
    card.wait_for_sound(harness.state().editor.player());
    let quarter = RATE as usize / 4;
    assert_eq!(card.play(harness.state().editor.player(), quarter), quarter);
    harness.run_steps(1);
    let decibels = |text: String| -> f32 {
        let number = text.strip_suffix(" дБ").unwrap_or(&text);
        number
            .replace(',', ".")
            .replace('−', "-")
            .parse()
            .unwrap_or_else(|_| panic!("{text}"))
    };
    let squeeze = decibels(said(&harness, "Лимитер: сжатие"));
    assert!((squeeze - 5.0).abs() <= 0.3, "с +3 до −2 дБ: {squeeze}");
    for side in ["левого", "правого"] {
        let peak = decibels(said(&harness, &format!("Пик {side} канала мастера")));
        assert!((peak + 2.0).abs() <= 0.1, "мастер после лимитера: {peak}");
    }
    assert!(
        (20.0 * card.peak.log10() + 2.0).abs() <= 0.1,
        "и в карту ушло то же: {}",
        card.peak
    );
}

/// Громкость мастера стоит после его эффектов. Выше нуля она поднимает и прижатые пики, и у
/// лимитера мастера об этом сказано. У лимитера дорожки такой строки нет.
#[test]
fn the_limiter_of_the_master_warns_about_the_volume_after_it() {
    let (mut harness, _) = window_with_recording("master-warning", 1.0, vec![]);
    let track = harness.state().editor.project().tracks[0].id;
    let warning = "Громкость мастера стоит после лимитера";
    let warned = |harness: &Window| harness.query_by_label_contains(warning).is_some();
    let editor = &mut harness.state_mut().editor;
    editor.open_effects(ChainOf::Master);
    let limiter = editor.add_effect(ChainOf::Master, EffectType::Limiter).unwrap();
    harness.run_steps(3);
    assert!(!warned(&harness), "на 0 дБ потолок держится");
    harness.state_mut().editor.set_master_gain(3.0);
    harness.run_steps(3);
    harness.get_by_label_contains("сейчас она +3,0 дБ");
    // лимитер в обходе ничего не держит, и предупреждать не о чем
    harness
        .state_mut()
        .editor
        .set_effect_enabled(ChainOf::Master, limiter, false);
    harness.run_steps(3);
    assert!(!warned(&harness));
    harness
        .state_mut()
        .editor
        .set_effect_enabled(ChainOf::Master, limiter, true);
    harness.state_mut().editor.set_master_gain(-1.0);
    harness.run_steps(3);
    assert!(!warned(&harness), "тише нуля — потолок держится");
    harness.state_mut().editor.set_master_gain(3.0);
    harness.state_mut().editor.open_effects(track);
    harness
        .state_mut()
        .editor
        .add_effect(track, EffectType::Limiter)
        .unwrap();
    harness.run_steps(3);
    harness.get_by_label("График лимитера");
    assert!(!warned(&harness), "у дорожки своя громкость");
}
