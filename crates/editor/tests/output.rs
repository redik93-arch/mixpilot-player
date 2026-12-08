//! Звуковая карта пропадает, меняется и появляется, пока редактор открыт: воткнули наушники,
//! отключили колонки, сел беспроводной наушник. Урок из-за этого прерываться не должен.

mod common;

use common::{cardless, plugged, scratch, secs, tone, wait, Card, Fault, RATE};
use mixpilot_editor::editor::{Editor, NoticeKind};
use mixpilot_editor_audio::output::NULL_NAME;
use mixpilot_editor_audio::Player;
use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::rc::Rc;
use std::time::Duration;

const NO_CARD: &str = "в системе не выбрано устройство вывода звука";

/// Карты, которые система отдаст редактору дальше, по порядку. Когда они кончились, карты нет.
#[derive(Clone, Default)]
struct System {
    cards: Rc<RefCell<VecDeque<Player>>>,
    asked: Rc<Cell<u32>>,
}

impl System {
    fn add(&self, player: Player) {
        self.cards.borrow_mut().push_back(player);
    }

    /// Сколько раз редактор открывал выход заново.
    fn asked(&self) -> u32 {
        self.asked.get()
    }

    fn serve(&self, editor: &mut Editor) {
        let system = self.clone();
        editor.follow_output(move || {
            system.asked.set(system.asked.get() + 1);
            let next = system.cards.borrow_mut().pop_front();
            next.unwrap_or_else(|| cardless(NO_CARD))
        });
    }
}

fn pull_out(fault: &Fault) {
    *fault.lock().unwrap() = Some("устройство отключено".into());
}

fn notice_of(editor: &Editor) -> (NoticeKind, String) {
    let notice = editor.notice().expect("редактор что-то сообщил");
    (notice.kind, notice.text.clone())
}

/// Редактор с записью в десять секунд, который играет в карту «Колонки».
fn desk(name: &str) -> (Editor, Card, Fault, System) {
    let dir = scratch(name);
    let wav = dir.join("a.wav");
    tone(&wav, RATE, 2, 10.0);
    let (player, card, fault) = plugged("Колонки");
    let mut editor = Editor::new(player);
    let system = System::default();
    system.serve(&mut editor);
    assert_eq!(editor.import_files(&[wav]), 1);
    (editor, card, fault, system)
}

#[test]
fn sound_moves_to_the_new_card_and_goes_on_from_the_same_place() {
    let (mut editor, mut speakers, fault, system) = desk("output-switch");
    let (player, mut phones, _phones_fault) = plugged("Наушники");
    system.add(player);
    editor.toggle_play();
    assert_eq!(speakers.play(editor.player(), 24_000), 24_000);
    assert_eq!(editor.playhead(), Some(secs(0.5)));
    editor.tick();
    assert_eq!(system.asked(), 0, "пока карта работает, выход никто не трогает");

    pull_out(&fault);
    editor.tick();

    assert_eq!(editor.player().output_name(), Some("Наушники"));
    assert_eq!(editor.player().output_problem(), None);
    assert_eq!(
        notice_of(&editor),
        (NoticeKind::Info, "Звук теперь идёт в «Наушники»".to_string())
    );
    assert!(editor.playing(), "звук не остановился");
    assert_eq!(phones.play(editor.player(), 4_800), 4_800);
    assert_eq!(editor.playhead(), Some(secs(0.6)), "и идёт с того же места");
    assert!(
        phones.peak > 0.1,
        "в новую карту идёт запись, а не тишина: {}",
        phones.peak
    );
    assert_eq!(editor.player().state().underruns, 0);

    // стоп и пуск работают на новой карте как обычно
    editor.toggle_play();
    assert_eq!(editor.cursor(), secs(0.6));
    editor.toggle_play();
    phones.play(editor.player(), 4_800);
    assert_eq!(editor.playhead(), Some(secs(0.7)));
    assert_eq!(system.asked(), 1);
}

#[test]
fn repeat_goes_on_on_the_new_card() {
    let (mut editor, mut speakers, fault, system) = desk("output-switch-repeat");
    let (player, mut phones, _phones_fault) = plugged("Наушники");
    system.add(player);
    editor.select_time(secs(0.5), secs(1.0));
    editor.set_repeat(true);
    editor.set_cursor(secs(0.5));
    editor.toggle_play();
    assert_eq!(speakers.play(editor.player(), 12_000), 12_000);

    pull_out(&fault);
    editor.tick();

    assert_eq!(editor.player().output_name(), Some("Наушники"));
    assert_eq!(
        editor.player().loop_range(),
        Some((secs(0.5), secs(1.0))),
        "новая карта знает, что повторять"
    );
    // секунда на новой карте: звук прошёл два круга и всё ещё внутри выделения
    assert_eq!(phones.play(editor.player(), 48_000), 48_000);
    editor.tick();
    let at = editor.playhead().expect("звук идёт");
    assert!((secs(0.5)..=secs(1.0)).contains(&at), "{} с", at.as_secs_f64());
}

#[test]
fn a_stopped_editor_stays_stopped_on_the_new_card() {
    let (mut editor, mut speakers, fault, system) = desk("output-switch-stopped");
    let (player, mut phones, _phones_fault) = plugged("Наушники");
    system.add(player);
    editor.set_cursor(secs(2.0));
    speakers.settle(editor.player());

    pull_out(&fault);
    editor.tick();

    assert_eq!(editor.player().output_name(), Some("Наушники"));
    assert!(!editor.playing());
    assert_eq!(editor.cursor(), secs(2.0));
    // запись на новой карте та же: пуск играет её с курсора
    editor.toggle_play();
    assert_eq!(phones.play(editor.player(), 4_800), 4_800);
    assert_eq!(editor.playhead(), Some(secs(2.1)));
    assert!(
        phones.peak > 0.1,
        "в новую карту идёт запись, а не тишина: {}",
        phones.peak
    );
}

#[test]
fn without_any_card_the_editor_keeps_time_and_looks_for_one() {
    let (mut editor, mut speakers, fault, system) = desk("output-lost");
    // ждать настоящие секунды тест не будет: срок следующей попытки он двигает сам
    editor.output_retry = Duration::from_secs(3600);
    editor.toggle_play();
    speakers.play(editor.player(), 24_000);

    pull_out(&fault);
    editor.tick();

    assert_eq!(editor.player().output_name(), Some(NULL_NAME));
    assert_eq!(
        notice_of(&editor),
        (
            NoticeKind::Warning,
            format!("Звуковая карта отключилась, звука нет: {NO_CARD}")
        )
    );
    assert!(editor.playing());
    // «карта без звука» забирает звук сама, в настоящем времени: курсор едет дальше
    wait(
        &mut editor,
        "место воспроизведения ушло вперёд",
        |editor| editor.playhead().is_some_and(|at| at > secs(0.6)),
    );
    assert_eq!(system.asked(), 1, "до срока редактор карту не ищет");

    // срок вышел, а карты всё нет: редактор спросил, ничего не поменял и ничего не сказал
    editor.notify(NoticeKind::Info, "своё сообщение");
    editor.output_retry = Duration::ZERO;
    editor.tick();
    assert_eq!(system.asked(), 2);
    assert_eq!(editor.player().output_name(), Some(NULL_NAME));
    assert_eq!(
        notice_of(&editor),
        (NoticeKind::Info, "своё сообщение".to_string())
    );

    // карта появилась: звук идёт в неё с того места, до которого дошёл курсор
    let (player, mut phones, phones_fault) = plugged("Наушники");
    system.add(player);
    let before = editor.playhead().expect("звук идёт");
    editor.tick();
    assert_eq!(editor.player().output_name(), Some("Наушники"));
    assert_eq!(
        notice_of(&editor),
        (NoticeKind::Info, "Звук теперь идёт в «Наушники»".to_string())
    );
    assert!(editor.playing());
    phones.play(editor.player(), 480);
    let after = editor.playhead().expect("звук идёт");
    assert!(
        after >= before + secs(0.01) && after < before + secs(1.0),
        "звук продолжился с прежнего места: было {before:?}, стало {after:?}"
    );

    // и эта карта пропала, а другой нет: снова «карта без звука», и редактор об этом говорит
    pull_out(&phones_fault);
    editor.tick();
    assert_eq!(editor.player().output_name(), Some(NULL_NAME));
    assert_eq!(
        notice_of(&editor),
        (
            NoticeKind::Warning,
            format!("Звуковая карта отключилась, звука нет: {NO_CARD}")
        )
    );
    assert!(editor.playing());
}

#[test]
fn an_editor_started_without_a_card_finds_one_later() {
    let dir = scratch("output-late");
    let wav = dir.join("a.wav");
    tone(&wav, RATE, 2, 2.0);
    let mut editor = Editor::new(cardless(NO_CARD));
    assert_eq!(
        notice_of(&editor),
        (NoticeKind::Warning, format!("Звука не будет: {NO_CARD}"))
    );
    let system = System::default();
    system.serve(&mut editor);
    editor.import_files(&[wav]);
    editor.notify(NoticeKind::Info, "своё сообщение");

    // карты нет: редактор спросил и остался как был
    editor.tick();
    assert_eq!(system.asked(), 1);
    assert_eq!(
        notice_of(&editor),
        (NoticeKind::Info, "своё сообщение".to_string())
    );

    let (player, mut speakers, _fault) = plugged("Колонки");
    system.add(player);
    editor.output_retry = Duration::ZERO;
    editor.tick();
    assert_eq!(editor.player().output_name(), Some("Колонки"));
    assert_eq!(
        notice_of(&editor),
        (NoticeKind::Info, "Звук теперь идёт в «Колонки»".to_string())
    );
    assert!(!editor.playing());
    editor.toggle_play();
    assert_eq!(speakers.play(editor.player(), 4_800), 4_800);
    assert_eq!(editor.playhead(), Some(secs(0.1)));
}

#[test]
fn a_card_that_keeps_failing_is_not_reopened_every_frame() {
    let (mut editor, _speakers, fault, system) = desk("output-flapping");
    editor.output_retry = Duration::from_secs(3600);
    let (second, _second_card, second_fault) = plugged("Наушники");
    let (third, _third_card, _third_fault) = plugged("Наушники");
    system.add(second);
    system.add(third);

    pull_out(&fault);
    editor.tick();
    assert_eq!(system.asked(), 1);
    // новая карта отказала сразу же
    pull_out(&second_fault);
    for _ in 0..50 {
        editor.tick();
    }
    assert_eq!(system.asked(), 1, "до срока редактор выход не открывает");
    assert!(editor.player().output_problem().is_some());

    editor.output_retry = Duration::ZERO;
    editor.tick();
    assert_eq!(system.asked(), 2);
    assert_eq!(editor.player().output_problem(), None);
}

#[test]
fn an_editor_that_does_not_follow_the_output_leaves_it_alone() {
    let dir = scratch("output-unfollowed");
    let wav = dir.join("a.wav");
    tone(&wav, RATE, 2, 2.0);
    let (player, _card, fault) = plugged("Колонки");
    let mut editor = Editor::new(player);
    editor.import_files(&[wav]);

    pull_out(&fault);
    editor.tick();

    assert_eq!(editor.player().output_name(), Some("Колонки"));
    assert_eq!(
        editor.player().output_problem().as_deref(),
        Some("устройство отключено")
    );
}
