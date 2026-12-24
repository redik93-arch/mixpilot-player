//! Урок подсказками в окне: знакомство с окном самого редактора. Панели урока нет: подсказка
//! всплывает у того места окна, о котором говорит, объяснения листаются, задание следит за
//! проверками, подсказку можно убрать и вернуть. Первый экран и итог урока — карточкой.
//!
//! Урок выдуманный (`mixpilot_editor::probe::write_tour`). Настоящего окна нет: кадры считаются
//! в памяти, а щелчки приходят в них так же, как пришли бы от мыши.

mod common;

use common::scratch;
use common::window::{click, lesson_window_in, settle, LessonWindow, Window, LESSON_START_MS};
use egui::accesskit::Role;
use egui::{Pos2, Rect, Vec2};
use egui_kittest::kittest::{NodeT, Queryable};
use mixpilot_editor::anchor;
use mixpilot_editor::dialogs::Folders;
use mixpilot_editor::lesson::Stage;
use mixpilot_editor::pane::TourShown;
use mixpilot_editor::probe;
use mixpilot_editor_lesson::session::{LessonSession, Regime, Setup, Status};
use mixpilot_editor_lesson::{Anchor, View};

const SIZE: Vec2 = Vec2::new(1280.0, 760.0);

fn open(name: &str, regime: Regime) -> LessonWindow {
    let dir = scratch(name);
    let lesson_dir = probe::write_tour(&dir.join("lessons")).unwrap();
    lesson_window_in(&dir, &lesson_dir, Some(regime), None, SIZE, 1.0)
}

/// Тот же урок, но у шага с кнопкой M пара «нажми и верни как было», как в уроке знакомства с
/// окном: «нажимали» (что ученик делал за шаг) и «выключена обратно» (ждёт первую — поле `after`).
fn open_with_a_return(name: &str) -> LessonWindow {
    let dir = scratch(name);
    let lesson_dir = probe::write_tour(&dir.join("lessons")).unwrap();
    let file = lesson_dir.join("lesson.yaml");
    let text = std::fs::read_to_string(&file).unwrap();
    let state = "      - id: muted\n        type: track\n        track: 1\n        prop: mute\n        \
                 equals: true\n        message: Звук дорожки выключен\n";
    let pair = "      - id: pressed\n        type: seen\n        what: mute\n        track: 1\n        \
                message: Кнопку M нажимали\n      - id: released\n        type: track\n        track: 1\n        \
                prop: mute\n        equals: false\n        after: pressed\n        message: M выключена обратно\n";
    assert!(text.contains(state), "в пробном уроке нет проверки «muted»");
    std::fs::write(&file, text.replacen(state, pair, 1)).unwrap();
    lesson_window_in(&dir, &lesson_dir, Some(Regime::Learn), None, SIZE, 1.0)
}

fn stage(harness: &Window) -> Stage {
    harness.state().lesson().expect("в окне есть урок").stage()
}

/// Номер шага, на котором стоит урок, с нуля.
fn step(harness: &Window) -> usize {
    let lesson = harness.state().lesson().expect("в окне есть урок");
    lesson.session().expect("урок начат").active()
}

fn status(harness: &Window, id: &str) -> Status {
    let lesson = harness.state().lesson().expect("в окне есть урок");
    let session = lesson.session().expect("урок начат");
    let check = session.checks().iter().find(|check| check.id == id);
    check.unwrap_or_else(|| panic!("проверки {id} нет")).status
}

fn shown(harness: &Window, label: &str) -> bool {
    harness.query_by_label(label).is_some()
}

fn enabled(harness: &Window, label: &str) -> bool {
    !harness
        .get_by_role_and_label(Role::Button, label)
        .accesskit_node()
        .is_disabled()
}

/// Где подсказка шага стояла на последнем кадре.
#[track_caller]
fn bubble(harness: &Window) -> TourShown {
    harness
        .state()
        .pane()
        .tour_shown()
        .expect("подсказка шага на виду")
}

/// Где место окна нарисовано на последнем кадре.
#[track_caller]
fn place(harness: &Window, anchor: Anchor) -> Rect {
    anchor::drawn(&harness.ctx, anchor).unwrap_or_else(|| panic!("место {} не нарисовано", anchor.name()))
}

/// Подсказка стоит у места `at`: в окне, рядом с местом и не закрывая его.
#[track_caller]
fn beside(harness: &Window, at: Anchor) -> TourShown {
    let shown = bubble(harness);
    let target = place(harness, at);
    assert_eq!(shown.place, Some(target), "подсказка не у места {}", at.name());
    let window = Rect::from_min_size(Pos2::ZERO, SIZE);
    assert!(
        window.contains_rect(shown.bubble),
        "подсказка вышла за окно: {:?}",
        shown.bubble
    );
    assert!(
        !shown.bubble.intersects(target),
        "подсказка закрыла место {}: {:?} и {target:?}",
        at.name(),
        shown.bubble
    );
    // рядом: между подсказкой и местом только зазор со стрелкой
    let (a, b) = (shown.bubble, target);
    let dx = (a.left() - b.right()).max(b.left() - a.right()).max(0.0);
    let dy = (a.top() - b.bottom()).max(b.top() - a.bottom()).max(0.0);
    assert!(
        dx.hypot(dy) < 40.0,
        "подсказка далеко от места {}: {:?} и {target:?}",
        at.name(),
        shown.bubble
    );
    shown
}

fn start(harness: &mut Window) {
    click(harness, "Начать урок");
    settle(harness);
    assert_eq!(stage(harness), Stage::Running);
}

/// Пролистать объяснения первого шага: он только объясняет, и последнее «Дальше» ведёт ко второму.
fn pass_first_step(harness: &mut Window) {
    for _ in 0..3 {
        click(harness, "Дальше");
    }
    assert_eq!(step(harness), 1);
}

/// Заглушить первую дорожку её кнопкой M на ленте.
fn mute_by_hand(harness: &mut Window) {
    harness.get_by_role_and_label(Role::Button, "M").click();
    harness.run_steps(3);
    assert!(harness.state().editor.project().tracks[0].mute);
}

/// Снять заглушение той же кнопкой.
fn unmute_by_hand(harness: &mut Window) {
    harness.get_by_role_and_label(Role::Button, "M").click();
    harness.run_steps(3);
    assert!(!harness.state().editor.project().tracks[0].mute);
}

/// Задание активного шага уже перед учеником: занятие считает сделанное на шаге.
fn task_open(harness: &Window) -> bool {
    let lesson = harness.state().lesson().expect("в окне есть урок");
    lesson.session().expect("урок начат").task_open()
}

/// Виды записей лога занятия с начала активного шага.
fn log_of_the_step(harness: &Window) -> Vec<String> {
    let lesson = harness.state().lesson().expect("в окне есть урок");
    let events = lesson.session().expect("урок начат").events();
    let kinds: Vec<String> = events
        .iter()
        .map(|event| event["type"].as_str().unwrap_or("?").to_string())
        .collect();
    let from = kinds.iter().rposition(|kind| kind == "step_start").unwrap();
    kinds[from..].to_vec()
}

/// В каком порядке на экране стоят варианты мини-теста шага с кнопкой M: номера вариантов урока.
fn quiz_order(session: &LessonSession) -> Vec<usize> {
    session.steps()[1]
        .quiz
        .as_ref()
        .expect("у шага есть мини-тест")
        .items[0]
        .order
        .clone()
}

#[test]
fn the_editor_takes_its_own_text_of_the_lesson_and_starts_it_on_a_card() {
    let mut window = open("tour-card", Regime::Learn);
    let harness = &mut window.harness;
    let lesson = harness.state().lesson().expect("в окне есть урок").lesson();
    // рядом лежат два текста урока: редактор взял свой
    assert_eq!(
        (lesson.title.as_str(), lesson.view),
        ("Пробное знакомство", View::Tour)
    );
    assert_eq!(stage(harness), Stage::Ready);
    for label in [
        "Проба",
        "Пробное знакомство",
        "Выдуманный урок подсказками, по которому редактор проверяет сам себя.",
        "Шагов: 3 · проверок: 1",
        "Иван Петров",
    ] {
        harness.get_by_label(label);
    }
    assert!(!shown(harness, "Пробное знакомство с другой программой"));
    assert_eq!(
        harness.state().pane().tour_shown(),
        None,
        "до начала — карточка, а не подсказка"
    );
    // панели урока справа нет: дорожки во всю ширину окна
    assert!(place(harness, Anchor::Ruler).right() > SIZE.x - 1.0);
    harness.check_accessibility();

    start(harness);
    // проект урока собран из записи: одна дорожка, на ней элемент
    assert_eq!(harness.state().editor.project().item_count(), 1);
    assert!(place(harness, Anchor::Ruler).right() > SIZE.x - 1.0);
}

#[test]
fn explanations_show_up_one_by_one_at_their_places() {
    let mut window = open("tour-slides", Regime::Learn);
    let harness = &mut window.harness;
    start(harness);
    for label in [
        "Шаг 1 из 3",
        "Окно редактора",
        "Вверху — меню, в нём все команды.",
        "Подсказка 1 из 3",
    ] {
        harness.get_by_label(label);
    }
    // объяснение у меню, а окно вокруг притемнено
    let first = beside(harness, Anchor::Menu);
    assert!(first.dimmed);
    assert!(
        first.bubble.top() > place(harness, Anchor::Menu).bottom(),
        "подсказка под меню"
    );
    assert!(!shown(harness, "Назад"), "на первом объяснении назад некуда");
    assert!(!shown(harness, "Проверить"), "объяснение ничего не проверяет");
    harness.check_accessibility();

    // второе объяснение — у кнопок, со схемой, которая открывается крупно
    click(harness, "Дальше");
    harness.get_by_label("Под меню — кнопки частых команд.");
    harness.get_by_label("Подсказка 2 из 3");
    beside(harness, Anchor::Toolbar);
    click(harness, "Схема шага");
    assert!(harness.query_by_role_and_label(Role::Window, "Схема").is_some());
    click(harness, "Close window");

    // назад и снова вперёд
    click(harness, "Назад");
    harness.get_by_label("Вверху — меню, в нём все команды.");
    beside(harness, Anchor::Menu);
    click(harness, "Дальше");
    click(harness, "Дальше");

    // место во всю ленту: подсказка в его углу, а не рядом
    harness.get_by_label("Посередине — дорожки с записями.");
    let tracks = place(harness, Anchor::Tracks);
    let inside = bubble(harness);
    assert_eq!(inside.place, Some(tracks));
    assert!(
        tracks.contains_rect(inside.bubble),
        "{:?} в {tracks:?}",
        inside.bubble
    );
    assert!(inside.bubble.right() > tracks.right() - 40.0 && inside.bubble.bottom() > tracks.bottom() - 40.0);

    // у шага нет задания: последнее «Дальше» ведёт к следующему шагу
    assert!(enabled(harness, "Дальше"));
    click(harness, "Дальше");
    assert_eq!(step(harness), 1);
    harness.get_by_label("Шаг 2 из 3");
    harness.get_by_label("Слева у дорожки — её панель.");
    beside(harness, Anchor::Track);
}

#[test]
fn a_task_follows_its_check_live_while_the_window_works_under_it() {
    let mut window = open("tour-task", Regime::Learn);
    let harness = &mut window.harness;
    start(harness);
    pass_first_step(harness);

    // после объяснения — задание у кнопки M; окно уже не притемнено
    click(harness, "Дальше");
    for label in [
        "Выключи звук дорожки",
        "Нажми M на панели первой дорожки.",
        "Проверки",
        "Звук дорожки выключен",
    ] {
        harness.get_by_label(label);
    }
    let task = beside(harness, Anchor::Mute);
    assert!(!task.dimmed);
    assert_eq!(status(harness, "muted"), Status::Watching);
    assert!(
        !enabled(harness, "Дальше"),
        "в обучении дальше не пускают, пока шаг не сделан"
    );
    assert!(enabled(harness, "Проверить"));
    harness.check_accessibility();

    // подсказка шага, потом его теория
    click(harness, "Подсказка (1)");
    harness.get_by_label("Кнопка M — на панели дорожки.");
    click(harness, "Подсказка");
    assert_eq!(harness.state().pane().theory_open(), Some("basics.md"));
    click(harness, "Close window");
    click(harness, "Теория шага");
    assert_eq!(harness.state().pane().theory_open(), Some("basics.md"));
    click(harness, "Close window");

    // объяснение можно посмотреть ещё раз
    click(harness, "Объяснение ещё раз");
    harness.get_by_label("Слева у дорожки — её панель.");
    beside(harness, Anchor::Track);
    click(harness, "Дальше");
    beside(harness, Anchor::Mute);

    // кнопка M в окне нажимается сквозь урок, и проверка видит это сразу, без «Проверить»
    mute_by_hand(harness);
    assert_eq!(status(harness, "muted"), Status::Ok);
    assert!(enabled(harness, "Дальше"));

    // «Дальше» сначала открывает мини-тест шага
    click(harness, "Дальше");
    assert_eq!(step(harness), 1);
    harness.get_by_label("Мини-тест");
    harness.get_by_label("1. Что делает кнопка M?");
    click(harness, "Выключает звук дорожки");
    click(harness, "Ответить");
    harness.get_by_label("Верных ответов: 1 из 1");
    beside(harness, Anchor::Mute);
    click(harness, "Дальше");
    assert_eq!(step(harness), 2);
    harness.get_by_label("Эта кнопка запускает запись.");
    beside(harness, Anchor::Play);
}

#[test]
fn what_was_pressed_while_reading_the_explanation_is_not_counted_for_the_task() {
    let mut window = open_with_a_return("tour-early");
    let harness = &mut window.harness;
    start(harness);
    pass_first_step(harness);

    // на экране объяснение шага, задания ещё нет. Окно под подсказкой работает, и ученик пробует
    // кнопку M, пока читает: нажал и отпустил
    harness.get_by_label("Слева у дорожки — её панель.");
    assert!(bubble(harness).dimmed);
    assert!(!task_open(harness));
    mute_by_hand(harness);
    unmute_by_hand(harness);
    assert_eq!(status(harness, "pressed"), Status::Watching);

    // задание появилось: ни одной галочки. «Нажимали» считают с этой минуты, а «выключена
    // обратно» ждёт, пока кнопку нажмут, хотя дорожка и так звучит
    click(harness, "Дальше");
    for label in ["Кнопку M нажимали", "M выключена обратно"] {
        harness.get_by_label(label);
    }
    assert!(!bubble(harness).dimmed);
    assert!(task_open(harness));
    assert_eq!(
        (status(harness, "pressed"), status(harness, "released")),
        (Status::Watching, Status::Watching)
    );
    assert!(!enabled(harness, "Дальше"));
    // в логе нажатия за объяснением есть, и стоят они до появления задания
    assert_eq!(
        log_of_the_step(harness),
        ["step_start", "action", "action", "task_start"]
    );

    // то же самое при задании засчитано
    mute_by_hand(harness);
    assert_eq!(
        (status(harness, "pressed"), status(harness, "released")),
        (Status::Ok, Status::Watching)
    );
    unmute_by_hand(harness);
    assert_eq!(
        (status(harness, "pressed"), status(harness, "released")),
        (Status::Ok, Status::Ok)
    );
    assert!(enabled(harness, "Дальше"));

    // «Объяснение ещё раз» сделанное не сбрасывает
    click(harness, "Объяснение ещё раз");
    harness.get_by_label("Слева у дорожки — её панель.");
    click(harness, "Дальше");
    assert_eq!(
        (status(harness, "pressed"), status(harness, "released")),
        (Status::Ok, Status::Ok)
    );
    assert_eq!(
        log_of_the_step(harness),
        ["step_start", "action", "action", "task_start", "action", "action"]
    );
}

#[test]
fn what_is_still_on_when_the_task_shows_up_is_counted() {
    let mut window = open_with_a_return("tour-still-on");
    let harness = &mut window.harness;
    start(harness);
    pass_first_step(harness);
    // кнопку M зажгли за объяснением и так оставили: при задании она горит
    mute_by_hand(harness);
    assert_eq!(status(harness, "pressed"), Status::Watching);
    click(harness, "Дальше");
    assert_eq!(
        (status(harness, "pressed"), status(harness, "released")),
        (Status::Ok, Status::Watching)
    );
    unmute_by_hand(harness);
    assert_eq!(status(harness, "released"), Status::Ok);
}

#[test]
fn answer_options_stand_in_the_order_of_this_run() {
    let mut window = open("tour-order", Regime::Learn);
    // занятие, начатое в эту миллисекунду, ставит верный вариант мини-теста вторым
    let lesson = window
        .harness
        .state()
        .lesson()
        .expect("в окне есть урок")
        .lesson()
        .clone();
    let order_at = |start_ms: i64| {
        let setup = Setup {
            student: "Иван Петров".into(),
            regime: Regime::Learn,
            work_dir: window.dir.join("students"),
            project_file: None,
            shuffle: Some(start_ms as u64),
        };
        quiz_order(&LessonSession::new(lesson.clone(), setup))
    };
    let start_ms = (LESSON_START_MS..)
        .find(|start_ms| order_at(*start_ms) == [1, 0])
        .unwrap();
    // а начатое в другую — первым: порядок у каждого занятия свой
    assert!((LESSON_START_MS..LESSON_START_MS + 40).any(|start_ms| order_at(start_ms) == [0, 1]));
    window.now.set(start_ms);

    let harness = &mut window.harness;
    start(harness);
    let session = harness
        .state()
        .lesson()
        .and_then(|lesson| lesson.session())
        .unwrap();
    assert_eq!(quiz_order(session), [1, 0]);
    pass_first_step(harness);
    click(harness, "Дальше");
    mute_by_hand(harness);
    click(harness, "Дальше");
    harness.get_by_label("1. Что делает кнопка M?");

    // на экране варианты стоят в порядке занятия: неверный выше верного
    let right = harness.get_by_label("Выключает звук дорожки").rect();
    let wrong = harness.get_by_label("Ставит маркер").rect();
    assert!(
        wrong.bottom() <= right.top(),
        "«Ставит маркер» ({wrong:?}) должен стоять выше «Выключает звук дорожки» ({right:?})"
    );
    // ответ засчитывается по самому варианту, где бы он ни стоял
    click(harness, "Выключает звук дорожки");
    click(harness, "Ответить");
    harness.get_by_label("Верных ответов: 1 из 1");
    // после ответа варианты стоят так же
    let right = harness.get_by_label("Выключает звук дорожки").rect();
    let wrong = harness.get_by_label("Ставит маркер").rect();
    assert!(wrong.bottom() <= right.top());
}

#[test]
fn the_hint_can_be_put_away_and_brought_back() {
    let mut window = open("tour-hide", Regime::Learn);
    let harness = &mut window.harness;
    start(harness);
    click(harness, "Дальше");
    harness.get_by_label("Под меню — кнопки частых команд.");

    click(harness, "Скрыть подсказку");
    assert_eq!(harness.state().pane().tour_shown(), None);
    assert!(!shown(harness, "Под меню — кнопки частых команд."));
    harness.get_by_label("Шаг 1 из 3 · Окно редактора");
    // убранная подсказка ничего не закрывает: окно работает как обычно
    harness.get_by_role_and_label(Role::Button, "M").click();
    harness.run_steps(3);
    assert!(harness.state().editor.project().tracks[0].mute);

    // подсказка возвращается на то же объяснение
    click(harness, "Показать подсказку");
    harness.get_by_label("Под меню — кнопки частых команд.");
    beside(harness, Anchor::Toolbar);
    assert!(!shown(harness, "Показать подсказку"));
}

#[test]
fn questions_of_the_window_go_over_the_hint() {
    let mut window = open("tour-ask", Regime::Practice);
    let harness = &mut window.harness;
    start(harness);
    pass_first_step(harness);
    click(harness, "Дальше");
    harness.get_by_label("Шаг 2 из 3 · Практика");

    // пока окно спрашивает, подсказки нет: вопрос ей не перекрыть
    click(harness, "Закончить раньше…");
    assert!(harness.state().lesson_asking());
    harness.get_by_label("Закончить урок?");
    assert_eq!(harness.state().pane().tour_shown(), None);
    click(harness, "Продолжить урок");
    assert!(!harness.state().lesson_asking());
    beside(harness, Anchor::Mute);

    // в практике дальше пускают и с невыполненным шагом
    assert!(enabled(harness, "Дальше"));
}

#[test]
fn the_exam_names_itself_and_gives_no_hints_and_no_theory() {
    let mut window = open("tour-exam", Regime::Exam);
    let harness = &mut window.harness;
    start(harness);
    harness.get_by_label("Шаг 1 из 3 · Экзамен");
    pass_first_step(harness);
    click(harness, "Дальше");
    beside(harness, Anchor::Mute);
    assert!(!shown(harness, "Подсказка (1)") && !shown(harness, "Подсказка"));
    assert!(!shown(harness, "Теория шага"));
    click(harness, "Проверить");
    assert_eq!(status(harness, "muted"), Status::Fail);
    assert!(!shown(harness, "теория"));
    assert!(enabled(harness, "Дальше"));
}

#[test]
fn the_last_explanation_finishes_the_lesson_and_the_result_is_a_card() {
    let mut window = open("tour-finish", Regime::Learn);
    let harness = &mut window.harness;
    start(harness);
    pass_first_step(harness);
    click(harness, "Дальше");
    mute_by_hand(harness);
    click(harness, "Дальше");
    click(harness, "Выключает звук дорожки");
    click(harness, "Ответить");
    click(harness, "Дальше");
    assert_eq!(step(harness), 2);

    beside(harness, Anchor::Play);
    assert!(
        !shown(harness, "Закончить урок"),
        "до последнего объяснения урок не кончается"
    );
    click(harness, "Дальше");
    harness.get_by_label("Здесь видно, где курсор.");
    beside(harness, Anchor::Clock);
    assert!(!shown(harness, "Дальше"));
    click(harness, "Закончить урок");
    settle(harness);

    assert_eq!(stage(harness), Stage::Finished);
    assert_eq!(harness.state().pane().tour_shown(), None);
    for label in ["Урок закончен", "Пройден до конца.", "Проверок выполнено: 1 из 1"]
    {
        harness.get_by_label(label);
    }
    let report = window
        .dir
        .join("students")
        .join("Иван Петров")
        .join("2026-11-28T19-05_probe-tour-01_editor.html");
    assert!(report.is_file(), "нет отчёта {}", report.display());
    harness.check_accessibility();

    // «Закрыть урок» убирает карточку; проект остаётся открытым
    click(harness, "Закрыть урок");
    assert!(harness.state().lesson().is_none());
    assert!(!shown(harness, "Урок закончен"));
    assert_eq!(harness.state().editor.project().item_count(), 1);
}

#[test]
fn every_place_of_the_window_is_marked_where_it_is_drawn() {
    let mut window = open("tour-places", Regime::Learn);
    let harness = &mut window.harness;
    start(harness);
    let screen = Rect::from_min_size(Pos2::ZERO, SIZE);
    for at in Anchor::ALL {
        if at == Anchor::Mixer {
            assert_eq!(anchor::drawn(&harness.ctx, at), None, "микшер закрыт");
            continue;
        }
        let rect = place(harness, at);
        assert!(
            screen.contains_rect(rect),
            "место {} за окном: {rect:?}",
            at.name()
        );
    }
    // части стоят внутри своего целого
    let parts = [
        (
            Anchor::Track,
            vec![
                Anchor::TrackName,
                Anchor::Mute,
                Anchor::Solo,
                Anchor::Fx,
                Anchor::Arm,
                Anchor::Volume,
                Anchor::Pan,
                Anchor::Envelope,
                Anchor::Meter,
            ],
        ),
        (
            Anchor::Master,
            vec![
                Anchor::MasterMute,
                Anchor::MasterFx,
                Anchor::MasterVolume,
                Anchor::MasterMeter,
            ],
        ),
        (
            Anchor::Toolbar,
            vec![
                Anchor::ToolNew,
                Anchor::ToolOpen,
                Anchor::ToolSave,
                Anchor::ToolSettings,
                Anchor::ToolUndo,
                Anchor::ToolRedo,
                Anchor::ToolImport,
                Anchor::ToolExport,
                Anchor::ToolSnap,
                Anchor::ToolCrossfade,
                Anchor::ToolSplit,
                Anchor::ToolDelete,
                Anchor::ToolDeleteArea,
                Anchor::ToolMarker,
                Anchor::ToolRegion,
                Anchor::ToolEnvelope,
            ],
        ),
        (
            Anchor::Transport,
            vec![
                Anchor::Home,
                Anchor::Stop,
                Anchor::Play,
                Anchor::Pause,
                Anchor::Record,
                Anchor::Repeat,
                Anchor::End,
            ],
        ),
        (
            Anchor::Menu,
            vec![
                Anchor::MenuFile,
                Anchor::MenuEdit,
                Anchor::MenuView,
                Anchor::MenuInsert,
                Anchor::MenuItem,
                Anchor::MenuTrack,
                Anchor::MenuTransport,
                Anchor::MenuLesson,
                Anchor::ProjectInfo,
            ],
        ),
        (
            Anchor::Tracks,
            vec![Anchor::Track, Anchor::Lane, Anchor::NewTrack],
        ),
    ];
    for (whole, inside) in parts {
        let outer = place(harness, whole).expand(1.0);
        for part in inside {
            let rect = place(harness, part);
            assert!(
                outer.contains_rect(rect),
                "{} не внутри {}: {rect:?} и {outer:?}",
                part.name(),
                whole.name()
            );
        }
    }

    // открытый микшер находится
    click(harness, "Микшер");
    assert!(harness.state().editor.mixer_open());
    assert!(place(harness, Anchor::Mixer).height() > 100.0);
}

#[test]
fn file_dialogs_open_in_the_folders_of_the_lesson() {
    let mut window = open("tour-folders", Regime::Learn);
    let media = window.lesson_dir.join("media");
    // до начала урока папки ученика ещё нет, а записи берут рядом с записью урока
    assert_eq!(
        *window.folders.borrow(),
        Folders {
            project: None,
            audio: Some(media.clone()),
        }
    );
    let harness = &mut window.harness;
    start(harness);
    let work = harness
        .state()
        .lesson()
        .and_then(|lesson| lesson.places())
        .map(|places| places.work_dir.clone())
        .expect("у начатого урока есть папка ученика");
    assert!(work.starts_with(window.dir.join("students")));
    assert_eq!(
        *window.folders.borrow(),
        Folders {
            project: Some(work),
            audio: Some(media),
        }
    );

    // урок закрыли — окна открываются где обычно
    pass_first_step(harness);
    click(harness, "Дальше");
    click(harness, "Закончить раньше…");
    click(harness, "Закончить урок");
    settle(harness);
    click(harness, "Закрыть урок");
    assert!(harness.state().lesson().is_none());
    assert_eq!(*window.folders.borrow(), Folders::default());
}
