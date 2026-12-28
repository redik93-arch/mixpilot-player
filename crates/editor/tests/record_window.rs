//! Запись на дорожку в окне: красная кнопка дорожки, полоса входа под ней, выбор входа и канала,
//! кнопка записи внизу. Звук со входа подаёт сам тест: настоящий микрофон здесь никто не слушает.

mod common;

use common::field::stretch_tracks;
use common::mic::{device, Mic};
use common::window::{add_recording, click, key, window_with_card, Window, CTRL};
use common::{scratch, secs, Card, RATE};
use egui::accesskit::{Role, Toggled};
use egui::{Key, Modifiers};
use egui_kittest::kittest::{NodeT, Queryable};
use mixpilot_editor::app::EditorApp;
use mixpilot_editor::editor::{InputChannels, InputChoice, InputState, NoticeKind};
use mixpilot_editor::prefs;
use mixpilot_editor_audio::{clock, InputError};
use mixpilot_editor_core::TrackId;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

const MS: u64 = 1_000_000;

/// Окно с пустым проектом, картой и микрофоном теста. Записи ложатся в папку теста.
fn studio(name: &str) -> (Window, Card, Arc<Mic>, PathBuf) {
    let dir = scratch(name);
    let (mut harness, card) = window_with_card(1.0);
    let mic = Mic::new(RATE, 2);
    let editor = &mut harness.state_mut().editor;
    editor.use_inputs(mic.clone(), Some(dir.join("Музыка")));
    editor.input_retry = Duration::from_millis(5);
    (harness, card, mic, dir)
}

/// Рисовать кадр за кадром, пока не станет так, как ждёт тест.
fn until(harness: &mut Window, what: &str, done: impl Fn(&EditorApp) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(20);
    while !done(harness.state()) {
        assert!(Instant::now() < deadline, "за 20 секунд не дождались: {what}");
        std::thread::sleep(Duration::from_millis(1));
        harness.step();
    }
    harness.run_steps(2);
}

fn opened(app: &EditorApp) -> bool {
    matches!(app.editor.input_state(), InputState::Open { .. })
}

fn add_track(harness: &mut Window, name: &str) -> TrackId {
    let editor = &mut harness.state_mut().editor;
    let track = editor.add_track(true).unwrap();
    editor.rename_track(track, name);
    harness.run_steps(2);
    track
}

fn lit(harness: &Window, name: &str) -> bool {
    harness.get_by_label(name).accesskit_node().toggled() == Some(Toggled::True)
}

fn value(harness: &Window, name: &str) -> String {
    harness.get_by_label(name).value().unwrap_or_default()
}

/// Слова о входе дорожки `number` в полосе под ней.
fn words(harness: &Window, number: usize) -> String {
    let start = format!("Вход дорожки {number}: ");
    let node = harness.get_by_label_contains(&start);
    let text = node.accesskit_node().value().unwrap_or_default();
    text.strip_prefix(&start).unwrap_or_default().to_string()
}

fn notice(harness: &Window) -> (NoticeKind, String) {
    let notice = harness.state().editor.notice().expect("сообщение");
    (notice.kind, notice.text.clone())
}

/// Звук громкостью `peak` в оба канала, `ms` миллисекунд.
fn sound(peak: f32, ms: u64) -> Vec<f32> {
    vec![peak; (u64::from(RATE) * ms / 1000) as usize * 2]
}

/// Открыть список с именем `name` и выбрать в нём `choice`.
fn choose(harness: &mut Window, name: &str, choice: &str) {
    click(harness, name);
    // надпись бывает и на самом списке: нужна строка в открывшемся окошке
    let row = harness
        .get_all_by_label(choice)
        .last()
        .unwrap_or_else(|| panic!("в списке «{name}» нет строки «{choice}»"));
    row.click();
    harness.run_steps(3);
}

#[test]
fn the_red_button_of_a_track_shows_its_input_and_the_level() {
    let (mut harness, _card, mic, _) = studio("record-window-arm");
    mic.count();
    add_track(&mut harness, "Вокал");
    add_track(&mut harness, "Гитара");
    let button = "Запись на дорожку 1";
    assert!(!lit(&harness, button));
    assert!(harness.query_by_label("Полоса входа дорожки 1").is_none());

    click(&mut harness, button);
    until(&mut harness, "вход открывается", opened);
    assert!(lit(&harness, button) && !lit(&harness, "Запись на дорожку 2"));
    let strip = harness.get_by_label("Полоса входа дорожки 1").rect();
    let lane = harness.get_by_label("Лента дорожки 1").rect();
    let next = harness.get_by_label("Лента дорожки 2").rect();
    assert!(
        strip.top() >= lane.bottom() && strip.bottom() <= next.top(),
        "полоса входа под дорожкой"
    );
    assert_eq!(value(&harness, "Вход записи дорожки 1"), "Микрофон ноутбука");
    assert_eq!(value(&harness, "Канал входа дорожки 1"), "Канал 1");
    assert!(harness.query_by_label("Полоса входа дорожки 2").is_none());

    // слова идут за уровнем, а цифра пика — та, что была громче всего
    let words = |harness: &Window| words(harness, 1);
    assert!(words(&harness).starts_with("Скажите"), "{}", words(&harness));
    mic.say(&sound(0.02, 20), clock::now());
    harness.run_steps(2);
    assert!(words(&harness).starts_with("Тихо"), "{}", words(&harness));
    mic.say(&sound(0.5, 20), clock::now());
    harness.run_steps(2);
    assert!(
        words(&harness).starts_with("Уровень хороший"),
        "{}",
        words(&harness)
    );
    assert_eq!(value(&harness, "Пик входа дорожки 1"), "−6,0");
    // индикатор самой дорожки тоже показывает вход, пока музыка стоит
    assert_eq!(value(&harness, "Пик дорожки 1"), "−6,0");
    mic.say(&sound(1.0, 20), clock::now());
    harness.run_steps(2);
    assert!(words(&harness).starts_with("Перегруз"), "{}", words(&harness));
    click(&mut harness, "Пик входа дорожки 1");
    assert_eq!(value(&harness, "Пик входа дорожки 1"), "−∞");
    assert!(words(&harness).starts_with("Скажите"), "{}", words(&harness));

    // ещё раз: дорожка обычная, вход закрыт
    click(&mut harness, button);
    assert!(!lit(&harness, button));
    assert!(harness.query_by_label("Полоса входа дорожки 1").is_none());
    until(&mut harness, "вход закрывается", |_| {
        mic.open_now() == 0
    });
}

#[test]
fn the_input_and_its_channels_are_chosen_under_the_track() {
    let (mut harness, _card, mic, _) = studio("record-window-choice");
    let track = add_track(&mut harness, "Вокал");
    click(&mut harness, "Запись на дорожку 1");
    until(&mut harness, "вход открывается", opened);

    choose(&mut harness, "Канал входа дорожки 1", "Каналы 1–2");
    assert_eq!(
        harness.state().editor.armed(track),
        Some(InputChannels::Stereo(0))
    );
    assert_eq!(value(&harness, "Канал входа дорожки 1"), "Каналы 1–2");

    // карту вставили, когда программа уже работала: список спрашивают заново, когда его открывают
    mic.plug_in(vec![
        device("laptop", "Микрофон ноутбука", 2, true),
        device("usb", "Focusrite USB", 2, false),
    ]);
    click(&mut harness, "Вход записи дорожки 1");
    until(&mut harness, "список входов", |app| {
        app.editor.input_devices().iter().any(|device| device.id == "usb")
    });
    assert!(harness
        .query_by_label("Выбранный в системе: Микрофон ноутбука")
        .is_some());
    harness.get_by_label("Focusrite USB").click();
    harness.run_steps(3);
    until(&mut harness, "другой вход открывается", opened);
    assert_eq!(value(&harness, "Вход записи дорожки 1"), "Focusrite USB");
    assert_eq!(mic.opened(), [None, Some("usb".into())]);
    let chosen = InputChoice {
        id: "usb".into(),
        name: "Focusrite USB".into(),
    };
    assert_eq!(harness.state().editor.input_choice(), Some(&chosen));

    // её вынули: уровня нет, а под дорожкой сказано, что делать
    mic.plug_in(vec![device("laptop", "Микрофон ноутбука", 2, true)]);
    mic.unplug();
    until(&mut harness, "вход пропал", |app| {
        matches!(app.editor.input_state(), InputState::Failed(_))
    });
    assert_eq!(
        words(&harness, 1),
        "Вход «Focusrite USB» не подключён: подключите его или выберите другой"
    );
    assert!(harness.query_by_label("Пик входа дорожки 1").is_none());
    click(&mut harness, "Вход записи дорожки 1");
    until(&mut harness, "список входов", |app| {
        app.editor.input_devices().len() == 1
    });
    assert!(harness.query_by_label("Focusrite USB (не подключён)").is_some());
    harness
        .get_by_label("Выбранный в системе: Микрофон ноутбука")
        .click();
    harness.run_steps(3);
    until(&mut harness, "вход открывается", opened);
    assert_eq!(value(&harness, "Вход записи дорожки 1"), "Микрофон ноутбука");
    assert_eq!(harness.state().editor.input_choice(), None);
}

#[test]
fn ctrl_r_records_a_voice_into_an_empty_project() {
    let (mut harness, _card, mic, _) = studio("record-window-empty");
    assert!(!lit(&harness, "Запись"));
    key(&mut harness, CTRL, Key::R);
    until(&mut harness, "запись идёт", |app| {
        app.editor.recording()
    });
    assert!(lit(&harness, "Запись"));
    // дорожку для записи программа завела сама, и под ней видно вход
    let track = harness.state().editor.project().tracks[0].id;
    assert!(lit(&harness, "Запись на дорожку 1"));
    let from = clock::now() + 30 * MS;
    mic.say(&sound(0.4, 300), from);
    harness.run_steps(2);
    assert_eq!(words(&harness, 1), "Идёт запись");
    // запись видно на ленте, пока она идёт
    until(&mut harness, "запись растёт на ленте", |app| {
        let take = app.editor.live_take(track);
        take.is_some_and(|take| take.len >= secs(0.2) && take.wave().is_some())
    });

    // пробел заканчивает запись, а кнопка «Пауза» после неё не горит
    key(&mut harness, Modifiers::NONE, Key::Space);
    until(&mut harness, "запись легла", |app| {
        !app.editor.recording()
    });
    assert!(!lit(&harness, "Запись") && !lit(&harness, "Пауза"));
    assert!(harness.query_by_label("Полоса входа дорожки 1").is_none());
    let items = harness.state().editor.project().tracks[0].items.clone();
    assert_eq!(items.len(), 1);
    assert!(
        notice(&harness).1.starts_with("Записано на дорожку «Дорожка 1»"),
        "{:?}",
        notice(&harness)
    );
    // один шаг отмены убирает запись, а дорожка остаётся
    key(&mut harness, CTRL, Key::Z);
    assert!(harness.state().editor.project().tracks[0].items.is_empty());
}

#[test]
fn the_button_below_records_onto_every_ready_track() {
    let (mut harness, mut card, mic, _) = studio("record-window-button");
    add_recording(&mut harness, "record-window-music", 3.0);
    let (voice, guitar) = (
        add_track(&mut harness, "Вокал"),
        add_track(&mut harness, "Гитара"),
    );
    harness.state_mut().editor.set_cursor(secs(0.5));
    click(&mut harness, "Запись на дорожку 2");
    until(&mut harness, "вход открывается", opened);
    click(&mut harness, "Запись на дорожку 3");
    assert_eq!(value(&harness, "Канал входа дорожки 3"), "Канал 2");

    click(&mut harness, "Запись");
    until(&mut harness, "запись идёт", |app| {
        app.editor.recording()
    });
    let heard = clock::now() + 40 * MS;
    let frames = RATE as usize / 2;
    assert_eq!(
        card.play_heard_at(harness.state().editor.player(), frames, heard),
        frames
    );
    mic.say(&sound(0.3, 500), heard);
    harness.run_steps(2);
    // пока пишется, другой вход не выбрать
    for name in ["Вход записи дорожки 2", "Канал входа дорожки 3"] {
        assert!(
            harness.get_by_label(name).accesskit_node().is_disabled(),
            "{name}"
        );
    }
    // пауза запись не держит, а заканчивает
    click(&mut harness, "Пауза");
    until(&mut harness, "запись легла", |app| {
        !app.editor.recording()
    });
    assert!(!lit(&harness, "Пауза"));
    for track in [voice, guitar] {
        let items = harness
            .state()
            .editor
            .project()
            .track(track)
            .unwrap()
            .items
            .clone();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].pos, secs(0.5), "запись начинается с курсора");
    }
    // дорожки остались готовы: можно писать следующий дубль
    assert!(lit(&harness, "Запись на дорожку 2") && lit(&harness, "Запись на дорожку 3"));
}

#[test]
fn the_mixer_and_the_menus_get_a_track_ready_too() {
    let (mut harness, _card, mic, _) = studio("record-window-menus");
    let track = add_track(&mut harness, "Вокал");
    key(&mut harness, CTRL, Key::M);
    click(&mut harness, "Запись на дорожку 1 в микшере");
    until(&mut harness, "вход открывается", opened);
    assert!(lit(&harness, "Запись на дорожку 1"));
    mic.say(&sound(0.25, 20), clock::now());
    harness.run_steps(2);
    assert_eq!(value(&harness, "Пик дорожки 1 в микшере"), "−12,0");

    // та же галочка в меню «Дорожка»
    click(&mut harness, "Дорожка");
    click(&mut harness, "Готова к записи");
    assert_eq!(harness.state().editor.armed(track), None);
    click(&mut harness, "Дорожка");
    click(&mut harness, "Готова к записи");
    assert!(harness.state().editor.armed(track).is_some());

    // вход выбирают и в меню «Транспорт», а запись там же начинают
    until(&mut harness, "вход открывается", opened);
    click(&mut harness, "Транспорт");
    click(&mut harness, "Вход для записи");
    until(&mut harness, "список входов", |app| {
        !app.editor.input_devices().is_empty()
    });
    click(&mut harness, "Звуковая карта");
    until(&mut harness, "другой вход открывается", opened);
    assert_eq!(value(&harness, "Вход записи дорожки 1"), "Звуковая карта");
    click(&mut harness, "Транспорт");
    let record = |harness: &Window| {
        let button = |node: &egui_kittest::Node<'_>| {
            node.accesskit_node().role() == Role::Button
                && node
                    .accesskit_node()
                    .label()
                    .is_some_and(|label| label.contains("Ctrl+R"))
        };
        harness.get_all_by_role(Role::Button).any(|node| button(&node))
    };
    assert!(record(&harness), "в меню «Транспорт» есть команда записи");
}

/// Крестик окна во время записи: записанное ложится на дорожку, а окно спрашивает о проекте.
/// На низкой дорожке красной кнопке нет места: готовят её из меню или микшера, а кнопка стоит в
/// полосе входа.
#[test]
fn a_low_track_has_its_red_button_in_the_input_strip() {
    let (mut harness, mut card, mic, _) = studio("record-window-low");
    let track = add_track(&mut harness, "Вокал");
    add_track(&mut harness, "Гитара");
    harness.state_mut().editor.select_track(track);
    stretch_tracks(&mut harness, 30.0);
    let button = "Запись на дорожку 1";
    assert!(harness.query_by_label(button).is_none());

    click(&mut harness, "Дорожка");
    click(&mut harness, "Готова к записи");
    until(&mut harness, "вход открывается", opened);
    let strip = harness.get_by_label("Полоса входа дорожки 1").rect();
    let lane = harness.get_by_label("Лента дорожки 1").rect();
    assert!(lit(&harness, button));
    assert!(strip.contains_rect(harness.get_by_label(button).rect().shrink(1.0)));
    assert!(strip.top() >= lane.bottom() && lane.height() == 30.0);

    // пишут на неё как обычно
    click(&mut harness, "Запись");
    until(&mut harness, "запись идёт", |app| {
        app.editor.recording()
    });
    let heard = clock::now() + 40 * MS;
    let frames = RATE as usize / 2;
    card.play_heard_at(harness.state().editor.player(), frames, heard);
    mic.say(&sound(0.3, 500), heard);
    harness.run_steps(2);
    click(&mut harness, "Стоп");
    until(&mut harness, "запись легла", |app| {
        !app.editor.recording()
    });
    let items = &harness.state().editor.project().track(track).unwrap().items;
    assert_eq!(items.len(), 1);

    // той же кнопкой дорожку убирают из записи, и полоса входа закрывается вместе с ней
    click(&mut harness, button);
    assert_eq!(harness.state().editor.armed(track), None);
    assert!(harness.query_by_label(button).is_none());
}

#[test]
fn closing_the_window_keeps_the_recording() {
    let (mut harness, _card, mic, _) = studio("record-window-close");
    key(&mut harness, CTRL, Key::R);
    until(&mut harness, "запись идёт", |app| {
        app.editor.recording()
    });
    mic.say(&sound(0.4, 300), clock::now() + 30 * MS);
    harness
        .input_mut()
        .viewports
        .get_mut(&egui::ViewportId::ROOT)
        .expect("у окна есть главная область")
        .events
        .push(egui::ViewportEvent::Close);
    harness.run_steps(3);
    assert!(!harness.state().editor.recording());
    assert_eq!(harness.state().editor.project().tracks[0].items.len(), 1);
    assert!(harness.query_by_label("Сохранить изменения?").is_some());
}

#[test]
fn the_chosen_input_is_remembered_for_the_next_start() {
    let (mut harness, _card, _mic, dir) = studio("record-window-prefs");
    let file = dir.join("input.json");
    harness.state_mut().remember_input(Some(file.clone()));
    harness.run_steps(2);
    assert!(!file.exists(), "вход не меняли: записывать нечего");
    let card = InputChoice {
        id: "card".into(),
        name: "Звуковая карта".into(),
    };
    harness.state_mut().editor.choose_input(Some(card.clone()));
    harness.run_steps(2);
    assert_eq!(prefs::load_input(&file).choice, Some(card.clone()));

    let (mut again, _card, mic, _) = studio("record-window-prefs-again");
    again.state_mut().remember_input(Some(file.clone()));
    assert_eq!(again.state().editor.input_choice(), Some(&card));
    add_track(&mut again, "Вокал");
    click(&mut again, "Запись на дорожку 1");
    until(&mut again, "вход открывается", opened);
    assert_eq!(mic.opened(), [Some("card".to_string())]);
    // снова тот, что выбран в системе: это тоже запоминается
    again.state_mut().editor.choose_input(None);
    again.run_steps(2);
    assert_eq!(prefs::load_input(&file).choice, None);
}

#[test]
fn an_input_that_does_not_open_is_explained_under_the_track() {
    let (mut harness, _card, mic, _) = studio("record-window-refused");
    mic.refuse(Some(InputError::Denied));
    add_track(&mut harness, "Вокал");
    click(&mut harness, "Запись на дорожку 1");
    until(&mut harness, "вход отказал", |app| {
        matches!(app.editor.input_state(), InputState::Failed(_))
    });
    assert_eq!(notice(&harness).0, NoticeKind::Error);
    assert_eq!(words(&harness, 1), notice(&harness).1);
    assert!(lit(&harness, "Запись на дорожку 1"), "дорожка ждёт вход");
    // вход дали: он открывается сам
    mic.refuse(None);
    until(&mut harness, "вход открывается", opened);
    assert!(words(&harness, 1).starts_with("Скажите"));
}
