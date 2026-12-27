//! Задержка записи: программа играет щелчки, слышит их и дальше сама ставит записи под музыку. Путь
//! от колонки до микрофона здесь придуман, и его длина известна заранее.

mod common;

use common::mic::Mic;
use common::room::carry;
use common::{cardless, happened, plugged, scratch, secs, tone, wait, Card, Fault, RATE};
use mixpilot_editor::editor::{
    Correction, DelayState, DelayTrouble, Editor, Happened, InputState, Reminder, Route,
};
use mixpilot_editor_audio::{Access, WavFile};
use mixpilot_editor_core::{Time, TrackId};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

const MS: u64 = 1_000_000;
const HEARD: u64 = 5_000_000_000;
const SPEAKERS: &str = "Колонки";

/// Тесты идут по одному: после каждого видно, не осталось ли на диске звука с микрофона.
static QUEUE: Mutex<()> = Mutex::new(());

/// Папки измерений этой программы, которые ещё не удалены.
fn leftovers() -> Vec<PathBuf> {
    let ours = format!("mixpilot-studio-delay-{}-", std::process::id());
    let folder = std::fs::read_dir(std::env::temp_dir()).unwrap();
    let paths = folder.flatten().map(|entry| entry.path());
    paths
        .filter(|path| path.file_name().unwrap().to_string_lossy().starts_with(&ours))
        .collect()
}

struct Studio {
    editor: Editor,
    card: Card,
    fault: Fault,
    mic: Arc<Mic>,
    dir: PathBuf,
    _turn: MutexGuard<'static, ()>,
}

/// Редактор, который играет в колонки и пишет с микрофона ноутбука. О задержке, которую ещё не
/// измеряли, он не напоминает.
fn studio(name: &str) -> Studio {
    let turn = QUEUE.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let dir = scratch(name);
    let (player, card, fault) = plugged(SPEAKERS);
    let mut editor = Editor::new(player);
    let mic = Mic::new(RATE, 2);
    editor.use_inputs(mic.clone(), Some(dir.join("Музыка")));
    editor.input_retry = Duration::from_millis(5);
    editor.remind_of_delay(false);
    Studio {
        editor,
        card,
        fault,
        mic,
        dir,
        _turn: turn,
    }
}

fn opened(editor: &Editor) -> bool {
    matches!(editor.input_state(), InputState::Open { .. })
}

impl Studio {
    fn open(&mut self) {
        self.editor.open_delay();
        wait(&mut self.editor, "вход открывается", opened);
    }

    /// Измерить задержку, когда звук доходит до микрофона на `late` мс позже, чем знает система.
    fn measure(&mut self, late: f64, loud: f32) -> DelayState {
        self.editor.measure_delay();
        assert_eq!(self.editor.delay_state(), DelayState::Listening(0.0));
        carry(&mut self.card, &self.mic, late, loud);
        wait(&mut self.editor, "щелчки разобраны", |editor| {
            !editor.measuring_delay()
        });
        assert_eq!(leftovers(), [] as [PathBuf; 0], "звук с микрофона удалён");
        self.editor.delay_state()
    }

    fn track(&mut self, name: &str) -> TrackId {
        let track = self.editor.add_track(true).unwrap();
        self.editor.rename_track(track, name);
        track
    }

    /// Записать на дорожку щелчок, сыгранный под место `at` мс: до программы он доходит на `late` мс
    /// позже. Возвращает, на каком месте ленты он оказался.
    fn record_a_click(&mut self, track: TrackId, at: u64, late: u64) -> Time {
        let editor = &mut self.editor;
        editor.set_cursor(Time::ZERO);
        editor.toggle_record();
        assert!(editor.recording());
        // музыка слышна с момента HEARD
        self.card.play_heard_at(editor.player(), 48_000, HEARD);
        let frames = |ms: u64| (u64::from(RATE) * ms / 1000) as usize;
        let mut sound = vec![0.0f32; frames(100 + 1200) * 2];
        sound[frames(100 + at + late) * 2] = 0.5;
        self.mic.say(&sound, HEARD - 100 * MS);
        editor.toggle_record();
        let item = editor.project().track(track).unwrap().items.last().unwrap();
        let source = editor.project().source(item.source).unwrap();
        let file = WavFile::open(Path::new(&source.path)).unwrap();
        let mut samples = vec![0.0; file.info().frames as usize];
        file.read(0, &mut samples, &mut Vec::new()).unwrap();
        let click = samples.iter().position(|sample| *sample > 0.4).expect("щелчок");
        item.pos + Time::from_frames(click as i64, RATE) - item.offset
    }
}

fn off_by(place: Time, wanted: Time) -> i64 {
    (place - wanted).to_frames_round(RATE).abs()
}

#[test]
fn a_measured_delay_puts_the_recording_right_under_the_music() {
    let mut studio = studio("delay-take");
    let music = studio.dir.join("музыка.wav");
    tone(&music, RATE, 2, 2.0);
    assert_eq!(studio.editor.import_files(&[music]), 1);
    let voice = studio.track("Вокал");
    studio.editor.arm(voice);
    wait(&mut studio.editor, "вход открывается", opened);

    // пока задержку не измерили, запись отстаёт
    let place = studio.record_a_click(voice, 500, 42);
    assert_eq!(place, secs(0.542));
    let shift = |editor: &mut Editor| {
        happened(editor).into_iter().find_map(|what| match what {
            Happened::Recorded { shift, .. } => Some(shift),
            _ => None,
        })
    };
    assert_eq!(shift(&mut studio.editor), Some(0.0));
    studio.editor.undo();

    studio.open();
    let DelayState::Done(ms) = studio.measure(42.0, 0.4) else {
        panic!("{:?}", studio.editor.delay_state());
    };
    assert!((ms - 42.0).abs() < 0.02, "{ms}");
    assert_eq!(happened(&mut studio.editor), [Happened::DelayMeasured(ms)]);
    studio.editor.close_delay();
    assert!(opened(&studio.editor), "вход по-прежнему ждёт дорожка");

    let place = studio.record_a_click(voice, 500, 42);
    assert!(off_by(place, secs(0.5)) <= 1, "{place:?}");
    let kept = studio.editor.delay_correction().unwrap();
    assert!((kept - 42.0).abs() < 0.02, "{kept}");
    assert_eq!(shift(&mut studio.editor), Some(kept));
}

/// Редактор с музыкой и дорожкой, готовой к записи, который о задержке напоминает.
fn reminding(name: &str) -> (Studio, TrackId) {
    let mut studio = studio(name);
    studio.editor.remind_of_delay(true);
    let music = studio.dir.join("музыка.wav");
    tone(&music, RATE, 2, 2.0);
    assert_eq!(studio.editor.import_files(&[music]), 1);
    let voice = studio.track("Вокал");
    studio.editor.arm(voice);
    wait(&mut studio.editor, "вход открывается", opened);
    (studio, voice)
}

/// Записать `ms` миллисекунд музыки, которая уже идёт, и закончить.
fn finish(studio: &mut Studio, ms: u64) {
    let editor = &mut studio.editor;
    assert!(editor.recording());
    let frames = (u64::from(RATE) * ms / 1000) as usize;
    studio.card.play_heard_at(editor.player(), frames, HEARD);
    studio.mic.say(&vec![0.25; frames * 2], HEARD);
    editor.toggle_record();
    assert!(!editor.recording());
}

#[test]
fn a_recording_waits_for_the_answer_about_the_delay() {
    let (mut studio, voice) = reminding("delay-reminder");
    studio.editor.toggle_record();
    assert_eq!(studio.editor.delay_reminder(), Some(Reminder::Before));
    let editor = &studio.editor;
    assert!(!editor.recording() && !editor.playing() && editor.record_waits());
    studio.editor.tick();
    assert!(!studio.editor.recording(), "без ответа запись не начинается");

    // «Позже»: запись, которую включили, начинается
    studio.editor.delay_later();
    assert_eq!(studio.editor.delay_reminder(), None);
    finish(&mut studio, 300);
    assert_eq!(
        studio.editor.delay_reminder(),
        None,
        "второй раз об этом же не напоминаем"
    );
    assert_eq!(studio.editor.project().track(voice).unwrap().items.len(), 1);

    // в следующий раз напоминание появляется снова, а повторный Ctrl+R отменяет запись вместе с ним
    studio.editor.toggle_record();
    assert_eq!(studio.editor.delay_reminder(), Some(Reminder::Before));
    studio.editor.toggle_record();
    assert_eq!(studio.editor.delay_reminder(), None);
    let editor = &studio.editor;
    assert!(!editor.recording() && !editor.record_waits());
    assert_eq!(editor.notice().unwrap().text, "Запись отменена");
    studio.editor.delay_later();
    assert!(!studio.editor.recording(), "отменённая запись уже не начнётся");

    // больше не напоминать
    studio.editor.remind_of_delay(false);
    studio.editor.toggle_record();
    assert_eq!(studio.editor.delay_reminder(), None);
    finish(&mut studio, 300);
}

#[test]
fn a_measured_delay_is_not_reminded_of() {
    let (mut studio, _) = reminding("delay-reminder-measured");
    studio.editor.toggle_record();
    studio.editor.delay_now();
    let editor = &studio.editor;
    assert!(editor.delay_open() && editor.delay_reminder().is_none());
    assert!(
        !editor.recording() && !editor.record_waits(),
        "запись включат заново"
    );
    assert!(matches!(studio.measure(42.0, 0.5), DelayState::Done(_)));
    studio.editor.close_delay();

    studio.editor.toggle_record();
    assert_eq!(studio.editor.delay_reminder(), None);
    finish(&mut studio, 300);
    assert_eq!(studio.editor.delay_reminder(), None);

    // другой вход: его ещё не измеряли
    let card = studio.editor.input_devices()[1].clone();
    studio
        .editor
        .choose_input(Some(mixpilot_editor::editor::InputChoice {
            id: card.id,
            name: card.name,
        }));
    wait(&mut studio.editor, "другой вход открывается", opened);
    studio.editor.toggle_record();
    assert_eq!(studio.editor.delay_reminder(), Some(Reminder::Before));
}

#[test]
fn a_recording_joined_to_the_music_is_reminded_of_afterwards() {
    let (mut studio, voice) = reminding("delay-reminder-joined");
    studio.editor.toggle_play();
    studio.card.play_heard_at(studio.editor.player(), 4_800, HEARD);
    studio.editor.toggle_record();
    assert!(
        studio.editor.recording(),
        "под музыку, которая играет, ждать нельзя"
    );
    assert_eq!(studio.editor.delay_reminder(), None);
    finish(&mut studio, 300);
    assert_eq!(studio.editor.delay_reminder(), Some(Reminder::After));
    assert_eq!(studio.editor.project().track(voice).unwrap().items.len(), 1);
    // ответ эту запись не меняет и новую не начинает
    studio.editor.delay_later();
    assert_eq!(studio.editor.delay_reminder(), None);
    assert!(!studio.editor.recording() && !studio.editor.record_waits());
}

#[test]
fn a_reminder_goes_away_with_the_recording_it_holds() {
    let (mut studio, _) = reminding("delay-reminder-gone");
    // вход пропал, пока человек читает
    studio.editor.toggle_record();
    assert_eq!(studio.editor.delay_reminder(), Some(Reminder::Before));
    studio.mic.unplug();
    studio.editor.tick();
    assert_eq!(studio.editor.delay_reminder(), None);
    assert!(!studio.editor.record_waits());
    wait(&mut studio.editor, "вход снова открывается", opened);
    assert!(!studio.editor.recording(), "сама запись не начинается");

    // вход, который закрыт: сначала он открывается, потом появляется напоминание
    let voice = studio.editor.project().tracks[1].id;
    studio.editor.disarm(voice);
    assert_eq!(studio.editor.input_state(), InputState::Closed);
    studio.editor.select_track(voice);
    studio.editor.toggle_record();
    assert_eq!(studio.editor.delay_reminder(), None);
    wait(&mut studio.editor, "вход открывается", opened);
    assert_eq!(studio.editor.delay_reminder(), Some(Reminder::Before));
    // открыли другой проект
    studio.editor.new_project();
    assert_eq!(studio.editor.delay_reminder(), None);
    assert!(!studio.editor.recording() && !studio.editor.record_waits());
}

#[test]
fn the_correction_belongs_to_the_output_and_the_input() {
    let mut studio = studio("delay-routes");
    studio.open();
    let route = studio.editor.delay_route().unwrap();
    let wanted = Route {
        output: SPEAKERS.into(),
        output_rate: RATE,
        input: "Микрофон ноутбука".into(),
        input_rate: RATE,
    };
    assert_eq!(route, wanted);
    assert_eq!(studio.editor.delay_correction(), None);
    // звук приходит и раньше, чем говорит система
    let DelayState::Done(ms) = studio.measure(-3.0, 1.0) else {
        panic!("{:?}", studio.editor.delay_state());
    };
    assert!((ms + 3.0).abs() < 0.02, "{ms}");
    assert!((studio.editor.delay_correction().unwrap() + 3.0).abs() < 0.02);

    // другой вход: у него задержка своя
    let card = studio.editor.input_devices()[1].clone();
    let choice = mixpilot_editor::editor::InputChoice {
        id: card.id,
        name: card.name,
    };
    studio.editor.choose_input(Some(choice));
    wait(&mut studio.editor, "другой вход открывается", opened);
    assert_eq!(studio.editor.delay_correction(), None);
    studio.editor.set_delay_correction(Some(12.345));
    assert_eq!(studio.editor.delay_correction(), Some(12.35));
    studio.editor.choose_input(None);
    wait(&mut studio.editor, "прежний вход открывается", opened);
    assert!((studio.editor.delay_correction().unwrap() + 3.0).abs() < 0.02);

    // измерили ещё раз: новая поправка вместо прежней
    assert!(matches!(studio.measure(5.0, 1.0), DelayState::Done(_)));
    assert_eq!(studio.editor.delay_corrections().len(), 2);
    studio.editor.set_delay_correction(None);
    assert_eq!(studio.editor.delay_correction(), None);
    assert_eq!(studio.editor.delay_corrections().len(), 1);
    // вход закрыт — говорить не о чем
    studio.editor.close_delay();
    assert_eq!(studio.editor.input_state(), InputState::Closed);
    assert_eq!(studio.editor.delay_route(), None);
    studio.editor.set_delay_correction(Some(1.0));
    assert_eq!(studio.editor.delay_corrections().len(), 1);
}

#[test]
fn remembered_corrections_come_back_in_their_order() {
    let mut studio = studio("delay-memory");
    let correction = |output: &str, ms: f64| Correction {
        route: Route {
            output: output.into(),
            output_rate: RATE,
            input: "Микрофон ноутбука".into(),
            input_rate: RATE,
        },
        ms,
    };
    let known = vec![
        correction(SPEAKERS, 41.95),
        correction("Наушники", 7.0),
        // такого не бывает: число испорчено, поправка прижата к краю
        correction("Пульт", 5000.0),
        correction("Пустота", f64::NAN),
    ];
    studio.editor.set_delay_corrections(known.clone());
    let mut expected = known;
    expected.pop();
    expected[2].ms = 1000.0;
    assert_eq!(studio.editor.delay_corrections(), expected);
    studio.open();
    assert_eq!(studio.editor.delay_correction(), Some(41.95));
}

#[test]
fn the_clicks_go_through_the_same_player_and_give_it_back() {
    let mut studio = studio("delay-player");
    let music = studio.dir.join("музыка.wav");
    tone(&music, RATE, 2, 2.0);
    studio.editor.import_files(&[music]);
    studio.editor.select_time(secs(0.5), secs(1.0));
    studio.editor.set_repeat(true);
    studio.editor.set_cursor(secs(0.75));
    studio.open();
    studio.editor.measure_delay();
    // для программы карта прежняя, и на ней ничего не играет
    assert_eq!(studio.editor.player().output_name(), Some(SPEAKERS));
    assert!(!studio.editor.playing());
    carry(&mut studio.card, &studio.mic, 7.0, 1.0);
    wait(&mut studio.editor, "щелчки разобраны", |editor| {
        !editor.measuring_delay()
    });
    assert!(matches!(studio.editor.delay_state(), DelayState::Done(_)));
    assert_eq!(studio.editor.now(), secs(0.75), "курсор на месте");
    let silent = studio.editor.meters().master().map(|channel| channel.peak);
    assert_eq!(silent, [0.0; 2], "индикаторы щелчков не видели");

    // и дальше в ту же карту идёт проект, по кругу, как шёл
    studio.editor.close_delay();
    studio.editor.toggle_play();
    let player = studio.editor.player();
    studio.card.play(player, RATE as usize);
    assert!(studio.card.peak > 0.1, "музыка звучит");
    let state = player.state();
    assert!(
        state.playing && state.position < secs(1.0),
        "повтор на месте: {state:?}"
    );
}

#[test]
fn silence_and_a_missing_card_are_told_apart() {
    let mut studio = studio("delay-trouble");
    studio.open();
    // колонка выключена: в записи только шум комнаты
    assert_eq!(studio.measure(0.0, 0.0), DelayState::Failed(DelayTrouble::Quiet));
    assert_eq!(happened(&mut studio.editor), [Happened::DelayFailed("quiet")]);
    assert_eq!(studio.editor.delay_correction(), None);
    // включили и измерили ещё раз
    assert!(matches!(studio.measure(10.0, 1.0), DelayState::Done(_)));
    let known = studio.editor.delay_correction();
    // неудача прежнюю поправку не стирает
    assert!(matches!(studio.measure(0.0, 0.0), DelayState::Failed(_)));
    assert_eq!(studio.editor.delay_correction(), known);

    // карту вынули посреди измерения, а другой нет
    studio.editor.output_retry = Duration::ZERO;
    studio.editor.follow_output(|| cardless("карты нет"));
    studio.editor.measure_delay();
    *studio.fault.lock().unwrap() = Some("карту вынули".into());
    let failed = DelayState::Failed(DelayTrouble::NoOutput);
    wait(
        &mut studio.editor,
        "измерение сорвалось",
        |editor| editor.delay_state() == failed,
    );
    assert!(leftovers().is_empty());
    studio.editor.tick();
    assert_eq!(
        studio.editor.player().output_problem().as_deref(),
        Some("карты нет")
    );
    studio.editor.measure_delay();
    assert_eq!(studio.editor.delay_state(), failed, "играть щелчки не во что");
    assert_eq!(studio.editor.delay_correction(), None);
}

#[test]
fn an_input_pulled_out_ends_the_measurement() {
    let mut studio = studio("delay-unplugged");
    studio.open();
    studio.editor.measure_delay();
    studio.mic.unplug();
    studio.editor.tick();
    assert_eq!(
        studio.editor.delay_state(),
        DelayState::Failed(DelayTrouble::NoInput)
    );
    assert!(leftovers().is_empty());
    // окно открыто, и вход пробуют открыть снова, хотя ни одна дорожка его не ждёт
    wait(&mut studio.editor, "вход снова открывается", opened);
    assert!(matches!(studio.measure(10.0, 1.0), DelayState::Done(_)));
}

#[test]
fn closing_the_window_drops_the_measurement_and_the_input() {
    let mut studio = studio("delay-close");
    studio.mic.count();
    let dir = studio.dir.clone();
    tone(&dir.join("музыка.wav"), RATE, 2, 2.0);
    studio.editor.import_files(&[dir.join("музыка.wav")]);
    studio.editor.toggle_play();
    assert!(studio.editor.playing());
    studio.open();
    assert!(!studio.editor.playing(), "музыка измерению не мешает");
    studio.editor.measure_delay();
    assert!(studio.editor.measuring_delay());
    // последнего звука вход ждёт недолго: пусть он придёт
    studio.mic.say(&[0.0; 960], u64::MAX / 2);
    studio.editor.close_delay();
    assert!(!studio.editor.delay_open() && !studio.editor.measuring_delay());
    assert!(leftovers().is_empty());
    let mic = studio.mic.clone();
    wait(&mut studio.editor, "вход закрывается", |_| {
        mic.open_now() == 0
    });
    assert_eq!(happened(&mut studio.editor), []);

    // пока идёт запись, окна не открыть
    studio.editor.toggle_record();
    wait(&mut studio.editor, "запись началась", Editor::recording);
    studio.editor.open_delay();
    assert!(!studio.editor.delay_open() && studio.editor.recording());
    studio.mic.say(&[0.0; 9600], u64::MAX / 2);
    studio.editor.toggle_record();

    // а запись, которая ждала входа, под окном не начинается
    studio.mic.stall(true);
    studio.editor.toggle_record();
    assert!(studio.editor.record_waits());
    studio.editor.open_delay();
    studio.mic.stall(false);
    wait(&mut studio.editor, "вход открывается", opened);
    assert!(!studio.editor.recording() && !studio.editor.record_waits());

    // открыли другой проект: окно закрыто, вход тоже
    studio.editor.new_project();
    assert!(!studio.editor.delay_open());
    assert_eq!(studio.editor.input_state(), InputState::Closed);
}

#[test]
fn on_a_mac_the_window_waits_for_the_permission() {
    let mut studio = studio("delay-permission");
    studio.mic.permit(Access::NotAsked);
    studio.editor.open_delay();
    assert_eq!(studio.editor.input_state(), InputState::Asking);
    assert_eq!(studio.mic.asked(), 1);
    studio.mic.permit(Access::Granted);
    wait(&mut studio.editor, "вход открывается", opened);
    assert!(matches!(studio.measure(20.0, 1.0), DelayState::Done(_)));
}
