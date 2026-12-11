//! Панель урока в окне: первый экран, шаг с подсказками и мини-тестом, готовый файл, итог, меню
//! «Урок» и вопросы урока. Ход самого занятия проверяется без окна, в `lesson.rs`.
//!
//! Урок здесь выдуманный (`mixpilot_editor::probe`). Настоящего окна нет: кадры считаются в
//! памяти, а щелчки и клавиши приходят в них так же, как пришли бы от мыши и клавиатуры.

mod common;

use common::window::{
    click, key, lesson_window, lesson_window_in, settle, settle_lesson, stroke, type_text, LessonWindow,
    Window,
};
use common::{scratch, secs, write_solution};
use egui::accesskit::{Role, Toggled};
use egui::{Key, Modifiers, Vec2};
use egui_kittest::kittest::{NodeT, Queryable};
use mixpilot_editor::editor::{NoticeKind, Saved};
use mixpilot_editor::lesson::{Stage, REFERENCE_BUSY};
use mixpilot_editor::pane::PaneAction;
use mixpilot_editor::prefs::{self, Prefs};
use mixpilot_editor::probe;
use mixpilot_editor_core::{file, Action, FadeShape, Time};
use mixpilot_editor_lesson::session::{Regime, Status};
use std::path::{Path, PathBuf};

const SIZE: Vec2 = Vec2::new(1500.0, 820.0);

fn open(name: &str, regime: Option<Regime>) -> LessonWindow {
    lesson_window(name, regime, SIZE, 1.0)
}

/// Окно с пробным уроком, для которого преподаватель уже записал решение: от записи оставлено
/// с 0,6 по 3,2 с. `pin` — PIN преподавателя, если он задан в MixPilot.
fn open_with_solution(name: &str, regime: Regime, pin: Option<&str>) -> LessonWindow {
    let dir = scratch(name);
    let lesson_dir = probe::write(&dir.join("lessons")).unwrap();
    write_solution(&lesson_dir, 0.6, 3.2);
    let data = pin.map(|pin| {
        let data = dir.join("data");
        std::fs::create_dir_all(&data).unwrap();
        std::fs::write(
            data.join("config.json"),
            format!(r#"{{ "teacherPin": "{pin}" }}"#),
        )
        .unwrap();
        data
    });
    lesson_window_in(&dir, &lesson_dir, Some(regime), data, SIZE, 1.0)
}

/// Где на ленте стоит первый элемент решения преподавателя: начало и длина в секундах.
fn solution_at(harness: &Window) -> Option<(f64, f64)> {
    let ghost = harness.state().solution_on_tape()?;
    let item = ghost.items.first()?;
    Some((item.pos.as_secs_f64(), item.len.as_secs_f64()))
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

/// Выбран ли кружок с такой подписью.
fn chosen(harness: &Window, label: &str) -> bool {
    harness
        .get_by_role_and_label(Role::RadioButton, label)
        .accesskit_node()
        .toggled()
        == Some(Toggled::True)
}

fn window_open(harness: &Window, title: &str) -> bool {
    harness.query_by_role_and_label(Role::Window, title).is_some()
}

fn markers(harness: &Window) -> usize {
    harness.state().editor.project().markers.len()
}

fn start(harness: &mut Window) {
    click(harness, "Начать урок");
    settle(harness);
    assert_eq!(stage(harness), Stage::Running);
}

/// Маркер «начало» на первой секунде: то, чего ждёт первый шаг.
fn mark_start(harness: &mut Window) {
    let editor = &mut harness.state_mut().editor;
    editor.set_cursor(secs(1.0));
    let marker = editor.add_marker().expect("маркер встал");
    assert!(editor.rename_marker(marker, "начало"));
    harness.run_steps(2);
}

/// Подрезать начало элемента ещё на `seconds` и подвинуть его к началу проекта: то, чего ждёт
/// второй шаг.
fn trim_start(harness: &mut Window, seconds: f64) {
    let editor = &mut harness.state_mut().editor;
    let item = editor.project().tracks[0].items[0].id;
    assert!(editor
        .apply(Action::TrimStart {
            item,
            to: secs(seconds),
        })
        .is_some());
    let delta = Time::ZERO - editor.project().tracks[0].items[0].pos;
    if delta != Time::ZERO {
        assert!(editor
            .apply(Action::Move {
                items: vec![item],
                delta,
                track_delta: 0,
            })
            .is_some());
    }
    harness.run_steps(2);
}

/// Ответить на мини-тест первого шага и перейти на второй.
fn pass_first_step(harness: &mut Window) {
    mark_start(harness);
    click(harness, "Дальше");
    click(harness, "Клавишей M");
    click(harness, "Ответить");
    click(harness, "Дальше");
    assert_eq!(step(harness), 1);
}

/// Система просит окно закрыться: человек нажал на крестик.
fn close_window(harness: &mut Window) {
    close_cancelled(harness);
}

/// Система просит окно закрыться. Возвращает, отменило ли окно своё закрытие.
fn close_cancelled(harness: &mut Window) -> bool {
    harness
        .input_mut()
        .viewports
        .get_mut(&egui::ViewportId::ROOT)
        .expect("у окна есть главная область")
        .events
        .push(egui::ViewportEvent::Close);
    harness.step();
    let cancelled = harness
        .output()
        .viewport_output
        .get(&egui::ViewportId::ROOT)
        .is_some_and(|output| {
            let cancel =
                |command: &egui::ViewportCommand| matches!(command, egui::ViewportCommand::CancelClose);
            output.commands.iter().any(cancel)
        });
    harness.step();
    cancelled
}

/// Папка ученика в папке теста `dir`.
fn student_dir(dir: &Path) -> PathBuf {
    dir.join("students").join("Иван Петров")
}

#[test]
fn the_first_screen_names_the_lesson_and_lets_choose_the_regime() {
    let mut window = open("pane-first", None);
    let harness = &mut window.harness;
    assert_eq!(stage(harness), Stage::Ready);
    harness.get_by_label("Урок");
    for label in [
        "Проба",
        "Пробная обрезка",
        "Выдуманный урок, по которому редактор проверяет сам себя.",
        "Шагов: 3 · проверок: 8",
        "Иван Петров",
    ] {
        harness.get_by_label(label);
    }
    // решения преподавателя у урока ещё нет, а режим пробный: об этом сказано до начала
    harness.get_by_label_contains("У урока ещё нет решения преподавателя");
    harness.get_by_label_contains("Пробный режим");
    harness.check_accessibility();

    // режим выбирают здесь, пока урок не начат
    assert!(chosen(harness, "Обучение") && !chosen(harness, "Экзамен"));
    click(harness, "Экзамен");
    assert!(chosen(harness, "Экзамен") && !chosen(harness, "Обучение"));
    assert_eq!(harness.state().lesson().unwrap().regime(), Regime::Exam);
    click(harness, "Практика");
    start(harness);
    let lesson = harness.state().lesson().unwrap();
    assert_eq!(lesson.session().unwrap().regime(), Regime::Practice);
    // на шаге режим только назван: выбирать его уже поздно
    harness.get_by_label("Практика");
    assert!(harness
        .query_by_role_and_label(Role::RadioButton, "Практика")
        .is_none());
}

#[test]
fn a_regime_named_at_launch_is_not_asked_again() {
    let window = open("pane-regime", Some(Regime::Exam));
    let harness = &window.harness;
    harness.get_by_label("Экзамен");
    harness.get_by_label("Без остановок и без подсказок.");
    for label in ["Обучение", "Практика", "Экзамен"] {
        assert!(
            harness
                .query_by_role_and_label(Role::RadioButton, label)
                .is_none(),
            "{label}"
        );
    }
}

#[test]
fn starting_a_lesson_asks_about_unsaved_changes_first() {
    let mut window = open("pane-unsaved", Some(Regime::Learn));
    let harness = &mut window.harness;
    harness.state_mut().editor.add_marker();
    harness.run_steps(2);

    click(harness, "Начать урок");
    assert!(harness.state().asking());
    assert_eq!(stage(harness), Stage::Ready, "пока не ответили, урок не начат");
    click(harness, "Отмена");
    assert_eq!(stage(harness), Stage::Ready);
    assert_eq!(markers(harness), 1, "«Отмена» оставляет проект как был");

    click(harness, "Начать урок");
    click(harness, "Не сохранять");
    settle(harness);
    assert_eq!(stage(harness), Stage::Running);
    let editor = &harness.state().editor;
    assert_eq!((editor.project().item_count(), markers(harness)), (1, 0));
    assert!(!editor.session().is_dirty() && !editor.session().can_undo());
}

#[test]
fn a_step_shows_the_task_and_answers_hints_checks_and_the_quiz() {
    let mut window = open("pane-step", Some(Regime::Learn));
    let harness = &mut window.harness;
    start(harness);
    for label in [
        "Проба · Пробная обрезка",
        "Обучение",
        "Шаг 1 из 3",
        "Поставь маркер",
        "Объяснение",
        "Задание",
        "Проверки",
        "Есть маркер «начало»",
        "Запись слушали",
        "Ученик: Иван Петров",
    ] {
        harness.get_by_label(label);
    }
    harness.check_accessibility();

    // объяснение листается; схема открывается крупно
    harness.get_by_label("Так запись выглядит на ленте.");
    assert!(!enabled(harness, "Назад") && enabled(harness, "Ещё"));
    click(harness, "Ещё");
    harness.get_by_label("Маркер ставится клавишей M, имя ему даёт Shift+M.");
    harness.get_by_label("2 из 2");
    assert!(enabled(harness, "Назад") && !enabled(harness, "Ещё"));
    assert!(!shown(harness, "Схема шага"), "у второго слайда схемы нет");
    click(harness, "Назад");
    click(harness, "Схема шага");
    assert!(window_open(harness, "Схема"));
    click(harness, "Close window");
    assert!(!window_open(harness, "Схема"));

    // теория шага открывается в своём окне
    click(harness, "Теория шага");
    assert!(window_open(harness, "Теория · basics.md"));
    harness.get_by_label("Маркеры и края");
    click(harness, "Close window");
    assert_eq!(harness.state().pane().theory_open(), None);

    // подсказки идут по одной, а когда кончаются — открывается теория
    click(harness, "Подсказка (2)");
    harness.get_by_label("Маркер ставится клавишей M.");
    click(harness, "Подсказка (1)");
    harness.get_by_label("Имя маркеру даёт двойной щелчок по его флажку.");
    click(harness, "Подсказка");
    assert_eq!(harness.state().pane().theory_open(), Some("basics.md"));
    click(harness, "Close window");

    // «Проверить» говорит, что не так; рядом с невыполненной проверкой — её теория
    assert!(
        !enabled(harness, "Дальше"),
        "в обучении дальше не пускают, пока шаг не сделан"
    );
    assert_eq!(status(harness, "m-start"), Status::Watching);
    click(harness, "Проверить");
    assert_eq!(status(harness, "m-start"), Status::Fail);
    harness.get_by_label_contains("Пока не всё: выполнено 0 из 2.");
    click(harness, "теория");
    assert_eq!(harness.state().pane().theory_open(), Some("basics.md"));
    click(harness, "Close window");

    // клавиша редактора работает и при открытой панели, а живая проверка видит маркер сразу
    harness.state_mut().editor.set_cursor(secs(1.0));
    key(harness, Modifiers::NONE, Key::M);
    assert_eq!(markers(harness), 1);
    assert_eq!(status(harness, "m-start"), Status::Fail, "маркер ещё без имени");
    let marker = harness.state().editor.project().markers[0].id;
    assert!(harness.state_mut().editor.rename_marker(marker, "начало"));
    harness.run_steps(2);
    assert_eq!(status(harness, "m-start"), Status::Ok);
    assert!(
        !shown(harness, "теория"),
        "у выполненной проверки ссылки на теорию нет"
    );

    // «Дальше» сначала показывает мини-тест шага
    assert!(!shown(harness, "Мини-тест"));
    click(harness, "Дальше");
    assert_eq!(step(harness), 0);
    harness.get_by_label("Мини-тест");
    harness.get_by_label("1. Чем ставится маркер?");
    assert!(!enabled(harness, "Ответить") && !enabled(harness, "Дальше"));
    click(harness, "Клавишей M");
    assert!(chosen(harness, "Клавишей M") && !chosen(harness, "Пробелом"));
    click(harness, "Ответить");
    harness.get_by_label("Верных ответов: 1 из 1");
    harness.get_by_label("Клавиша M ставит маркер там, где курсор.");
    assert!(harness
        .query_by_role_and_label(Role::RadioButton, "Пробелом")
        .is_none());
    harness.check_accessibility();

    click(harness, "Дальше");
    assert_eq!(step(harness), 1);
    harness.get_by_label("Шаг 2 из 3");
    harness.get_by_label("Обрежь начало");
    assert!(!shown(harness, "Мини-тест") && !shown(harness, "Объяснение"));
    // запись не слушали: необязательная проверка первого шага осталась замечанием
    assert_eq!(status(harness, "played"), Status::Warn);
}

/// Задание, проверки и кнопки шага закреплены внизу панели: длинное объяснение прокручивается
/// над ними, а задание и «Проверить» видны при любой высоте окна. Подсказка встаёт под
/// проверками и тоже видна.
#[test]
fn the_task_and_the_buttons_stay_under_a_long_explanation() {
    for (size, scale) in [
        (Vec2::new(1280.0, 800.0), 1.0),
        (Vec2::new(1280.0, 720.0), 1.0),
        (Vec2::new(853.0, 533.0), 1.5),
    ] {
        let dir = scratch(&format!("pane-pinned-{}", size.y));
        let lesson_dir = probe::write(&dir.join("lessons")).unwrap();
        let file = lesson_dir.join("lesson.yaml");
        let long = "Длинное объяснение. ".repeat(300);
        let text = std::fs::read_to_string(&file)
            .unwrap()
            .replace("Так запись выглядит на **ленте**.", long.trim());
        std::fs::write(&file, text).unwrap();
        let mut window = lesson_window_in(&dir, &lesson_dir, Some(Regime::Learn), None, size, scale);
        let harness = &mut window.harness;
        start(harness);
        let rect = |harness: &Window, label: &str| harness.get_by_label(label).rect();
        let inside = |harness: &Window, label: &str| {
            let rect = rect(harness, label);
            assert!(
                rect.top() >= 0.0 && rect.bottom() <= size.y,
                "«{label}» за краем окна {size:?}: {rect:?}"
            );
            rect
        };
        let heading = inside(harness, "Поставь маркер");
        let task = inside(harness, "Задание");
        assert!(task.top() > heading.bottom());
        for label in [
            "Есть маркер «начало»",
            "Проверить",
            "Подсказка (2)",
            "Дальше",
            "Ученик: Иван Петров",
            "Закончить раньше…",
        ] {
            let button = inside(harness, label);
            assert!(button.top() > task.top(), "«{label}» выше задания при {size:?}");
        }
        // объяснение начинается над заданием, не влезает и уходит под него: его прокручивают, а
        // задание стоит на месте
        let caption = inside(harness, "Объяснение");
        assert!(
            caption.bottom() <= task.top(),
            "{caption:?} и задание {task:?} при {size:?}"
        );
        let explanation = harness.get_by_label_contains("Длинное объяснение.").rect();
        assert!(explanation.bottom() > task.top(), "{explanation:?} при {size:?}");
        // «Назад» и «Ещё» закреплены под объяснением: их не надо искать в конце длинного текста
        for label in ["Назад", "1 из 2", "Ещё"] {
            let button = inside(harness, label);
            assert!(
                button.top() > caption.bottom() && button.bottom() <= task.top(),
                "«{label}» {button:?} не между объяснением {caption:?} и заданием {task:?} при {size:?}"
            );
        }
        // «Дальше» в одной строке с «Проверить» и на ноутбуке: кнопки поджимаются
        let (check, next) = (rect(harness, "Проверить"), rect(harness, "Дальше"));
        assert!(
            (check.center().y - next.center().y).abs() < 2.0,
            "«Дальше» {next:?} ушла со строки «Проверить» {check:?} при {size:?}"
        );
        // строка транспорта: кнопка микшера не заезжает на часы, сообщение — ни на то ни на
        // другое (в узкой строке оно стоит строкой ниже)
        let mixer = inside(harness, "Микшер");
        let clock = inside(harness, "0:00.000");
        assert!(
            mixer.left() >= clock.right(),
            "микшер {mixer:?} на часах {clock:?} при {size:?}"
        );
        let notice = harness.get_by_label_contains("Открыт проект").rect();
        assert!(
            notice.bottom() <= size.y
                && (notice.top() >= clock.bottom() - 0.5
                    || (notice.left() >= clock.right() && notice.right() <= mixer.left())),
            "сообщение {notice:?} заезжает на часы {clock:?} или микшер {mixer:?} при {size:?}"
        );

        click(harness, "Ещё");
        harness.get_by_label("2 из 2");
        // другой слайд — объяснение с начала
        inside(harness, "Объяснение");
        click(harness, "Назад");
        harness.get_by_label("1 из 2");

        click(harness, "Подсказка (2)");
        // задание прокручивается к новой подсказке: до места она доходит за пару кадров
        harness.run_steps(3);
        let hint = inside(harness, "Маркер ставится клавишей M.");
        let check = inside(harness, "Проверить");
        assert!(
            hint.bottom() <= check.top(),
            "подсказка {hint:?} спряталась под кнопки {check:?} при {size:?}"
        );
    }
}

#[test]
fn the_last_step_builds_the_file_and_the_result_screen_opens_the_report() {
    let mut window = open("pane-result", Some(Regime::Learn));
    let harness = &mut window.harness;
    start(harness);
    pass_first_step(harness);
    trim_start(harness, 0.7);
    click(harness, "Дальше");
    assert_eq!(step(harness), 2);
    // на последнем шаге «Дальше» называется по-другому, а «Закончить раньше» уже ни к чему
    assert!(!enabled(harness, "Закончить урок"));
    assert!(!shown(harness, "Закончить раньше…") && !shown(harness, "Дальше"));

    window.now.set(window.now.get() + 95_000);
    click(harness, "Проверить");
    settle_lesson(harness);
    for id in ["built", "length", "no-clips"] {
        assert_eq!(status(harness, id), Status::Ok, "{id}");
    }
    harness.get_by_label("Готовый файл");
    harness.get_by_label("probe-trim-01_попытка-1.wav");
    assert!(
        !window_open(harness, "Готовый файл"),
        "числа этого файла показывает панель урока: окно измерений само не открывается"
    );
    harness.get_by_label_contains("1 проверить нельзя");

    click(harness, "Закончить урок");
    assert_eq!(stage(harness), Stage::Finished);
    for label in [
        "Урок закончен",
        "Пройден до конца.",
        "Проверок выполнено: 5 из 8",
        "Замечаний: 3",
        "Шаги",
        "1. Поставь маркер",
        "2. Обрежь начало",
        "3. Собери готовый файл",
        "probe-trim-01_попытка-1.wav",
        "Тест по уроку",
        "Отчёт",
        "Пробный режим: итог урока в MChat не отправляется.",
    ] {
        harness.get_by_label(label);
    }
    harness.check_accessibility();

    // отчёт и папка ученика открываются тем, чем их открывает система
    let folder = student_dir(&window.dir);
    let report = folder.join("2026-11-28T19-05_probe-trim-01_editor.html");
    click(harness, "Открыть отчёт");
    click(harness, "Открыть папку");
    assert_eq!(*window.opened.borrow(), [report.clone(), folder.clone()]);
    let page = std::fs::read_to_string(&report).unwrap();
    assert!(page.contains("Пробная обрезка") && !page.contains("ответ: Ничего"));

    // тест после урока: ответ попадает в отчёт
    assert!(!enabled(harness, "Ответить"));
    click(harness, "Ничего");
    click(harness, "Ответить");
    harness.get_by_label("Верных ответов: 1 из 1");
    let page = std::fs::read_to_string(&report).unwrap();
    assert!(page.contains("ответ: Ничего"), "{page}");

    // «Пройти ещё раз» возвращает первый экран; новое занятие ложится в свою папку
    window.now.set(window.now.get() + 120_000);
    click(harness, "Пройти ещё раз");
    assert_eq!(stage(harness), Stage::Ready);
    harness.get_by_label("Начать урок");
    start(harness);
    let lesson = harness.state().lesson().unwrap();
    assert_eq!(
        lesson.places().unwrap().work_dir,
        folder.join("probe-trim-01_2026-11-28T19-08")
    );
    assert_eq!(markers(harness), 0, "проект собран заново");
    harness.get_by_label("Шаг 1 из 3");
    assert!(
        !shown(harness, "Мини-тест"),
        "ответы прошлого занятия к новому не относятся"
    );
}

#[test]
fn finishing_early_asks_first_and_the_lesson_can_be_closed() {
    let mut window = open("pane-early", Some(Regime::Practice));
    let harness = &mut window.harness;
    start(harness);
    click(harness, "Закончить раньше…");
    assert!(harness.state().lesson_asking());
    harness.get_by_label("Закончить урок?");
    click(harness, "Продолжить урок");
    assert!(!harness.state().lesson_asking());
    assert_eq!(stage(harness), Stage::Running);

    // то же из меню
    click(harness, "Урок");
    click(harness, "Закончить урок…");
    click(harness, "Закончить урок");
    assert_eq!(stage(harness), Stage::Finished);
    harness.get_by_label_contains("Пройден не до конца");
    harness.get_by_label("Проверок выполнено: 0 из 8");
    harness.get_by_label("Пропущено: 8");
    let report = student_dir(&window.dir).join("2026-11-28T19-05_probe-trim-01_editor.html");
    assert!(report.is_file());

    // «Закрыть урок» убирает панель и меню урока; проект остаётся открытым
    click(harness, "Закрыть урок");
    assert!(harness.state().lesson().is_none());
    assert!(!shown(harness, "Урок") && !shown(harness, "Урок закончен"));
    assert_eq!(harness.state().editor.project().item_count(), 1);
}

#[test]
fn the_exam_gives_no_hints_and_no_theory() {
    let mut window = open("pane-exam", Some(Regime::Exam));
    let harness = &mut window.harness;
    start(harness);
    harness.get_by_label("Экзамен");
    assert!(!shown(harness, "Подсказка (2)") && !shown(harness, "Подсказка"));
    assert!(!shown(harness, "Теория шага"));
    // на экзамене остановок нет: дальше можно и с невыполненным шагом
    click(harness, "Проверить");
    assert_eq!(status(harness, "m-start"), Status::Fail);
    assert!(!shown(harness, "теория"));
    assert!(enabled(harness, "Дальше"));
}

#[test]
fn another_project_pauses_the_lesson_until_its_project_is_back() {
    let mut window = open("pane-other", Some(Regime::Learn));
    let harness = &mut window.harness;
    start(harness);
    let own = harness.state().editor.session().file().unwrap().to_path_buf();
    assert!(!shown(harness, "Открыть проект урока"));

    harness.state_mut().editor.new_project();
    harness.run_steps(2);
    harness.get_by_label("Открыт не проект урока. Пока он не открыт, проверки не считаются.");
    // решение преподавателя из чужого проекта не записывается
    click(harness, "Урок");
    assert!(!enabled(harness, "Преподавателю: записать решение…"));
    click(harness, "Урок");

    click(harness, "Открыть проект урока");
    settle(harness);
    assert_eq!(harness.state().editor.session().file(), Some(own.as_path()));
    assert!(!shown(harness, "Открыть проект урока"));
}

#[test]
fn the_lesson_menu_serves_the_teacher_behind_the_pin() {
    let dir = scratch("pane-teacher");
    let lesson_dir = probe::write(&dir.join("lessons")).unwrap();
    let data = dir.join("data");
    std::fs::create_dir_all(&data).unwrap();
    std::fs::write(data.join("config.json"), r#"{ "teacherPin": "2580" }"#).unwrap();
    let mut window = lesson_window_in(&dir, &lesson_dir, Some(Regime::Learn), Some(data), SIZE, 1.0);
    let harness = &mut window.harness;

    // до начала урока в меню делать нечего
    click(harness, "Урок");
    for label in [
        "Открыть отчёт",
        "Открыть папку ученика",
        "Преподавателю: записать решение…",
        "Преподавателю: пропустить шаг",
        "Преподавателю: показать решение",
        "Закончить урок…",
    ] {
        assert!(!enabled(harness, label), "{label}");
    }
    click(harness, "Урок");
    start(harness);

    // пропуск шага — действие преподавателя: сначала PIN
    click(harness, "Урок");
    assert!(!enabled(harness, "Открыть отчёт"), "отчёта нет, пока урок идёт");
    assert!(
        !enabled(harness, "Преподавателю: показать решение"),
        "решение ещё не записано"
    );
    click(harness, "Преподавателю: пропустить шаг");
    assert!(harness.state().lesson_asking());
    harness.get_by_label("PIN преподавателя");
    harness.check_accessibility();
    // набранное идёт в поле, а не в команды редактора: «M» маркер не ставит
    stroke(harness, Modifiers::NONE, Key::M, "m");
    type_text(harness, "1");
    assert_eq!(markers(harness), 0);
    click(harness, "Готово");
    harness.get_by_label("PIN не подошёл.");
    assert_eq!(step(harness), 0);
    type_text(harness, "2580");
    key(harness, Modifiers::NONE, Key::Enter);
    assert!(!harness.state().lesson_asking());
    assert_eq!(step(harness), 1, "шаг пропущен");

    // PIN назван: второй раз его не спрашивают
    click(harness, "Урок");
    click(harness, "Преподавателю: пропустить шаг");
    assert!(!harness.state().lesson_asking());
    assert_eq!(step(harness), 2);

    // папка ученика открывается из меню
    click(harness, "Урок");
    click(harness, "Открыть папку ученика");
    assert_eq!(
        *window.opened.borrow(),
        [dir.join("students").join("Иван Петров")]
    );

    // решение преподавателя: открытый проект и его готовый файл ложатся в папку урока
    let (project, wav) = (
        lesson_dir.join("reference.mixproj"),
        lesson_dir.join("reference.wav"),
    );
    trim_start(harness, 0.6);
    click(harness, "Урок");
    click(harness, "Преподавателю: записать решение…");
    assert!(!harness.state().lesson_asking());
    settle_lesson(harness);
    assert!(project.is_file() && wav.is_file());
    let notice = harness
        .state()
        .editor
        .notice()
        .expect("редактор сказал, что решение записано");
    assert_eq!(notice.kind, NoticeKind::Info, "{}", notice.text);
    assert!(
        notice
            .text
            .starts_with("Решение преподавателя записано в папку урока: "),
        "{}",
        notice.text
    );
    assert!(!window_open(harness, "Готовый файл"));
    assert!(harness.state().lesson().unwrap().has_reference());
    assert_eq!(file::load(&project).unwrap().tracks[0].items[0].offset, secs(0.6));

    // записанное решение преподаватель показывает на ленте из того же меню; PIN уже назван
    assert_eq!(solution_at(harness), None);
    click(harness, "Урок");
    click(harness, "Преподавателю: показать решение");
    assert!(!harness.state().lesson_asking());
    assert_eq!(solution_at(harness), Some((0.0, 3.4)));
    let notice = harness
        .state()
        .editor
        .notice()
        .expect("редактор сказал о решении");
    assert_eq!(
        (notice.kind, notice.text.as_str()),
        (NoticeKind::Info, "Решение преподавателя показано на ленте")
    );
    // показанное второй раз не показывают
    click(harness, "Урок");
    assert!(!enabled(harness, "Преподавателю: показать решение"));
    click(harness, "Урок");

    // решение уже есть: перед заменой вопрос
    trim_start(harness, 0.3);
    click(harness, "Урок");
    click(harness, "Преподавателю: записать решение…");
    harness.get_by_label("Заменить решение?");
    click(harness, "Отмена");
    settle_lesson(harness);
    assert_eq!(file::load(&project).unwrap().tracks[0].items[0].offset, secs(0.6));
    click(harness, "Урок");
    click(harness, "Преподавателю: записать решение…");
    click(harness, "Заменить");
    settle_lesson(harness);
    assert_eq!(file::load(&project).unwrap().tracks[0].items[0].offset, secs(0.9));
}

#[test]
fn closing_the_window_during_a_lesson_asks_to_finish_it() {
    let mut window = open("pane-close", Some(Regime::Learn));
    let harness = &mut window.harness;
    start(harness);
    mark_start(harness);

    close_window(harness);
    assert!(harness.state().lesson_asking() && !harness.state().closing());
    harness.get_by_label("Закончить урок?");
    // пока вопрос на экране, клавиши редактора не работают
    key(harness, Modifiers::NONE, Key::M);
    assert_eq!(markers(harness), 1);
    click(harness, "Продолжить урок");
    assert_eq!(stage(harness), Stage::Running);
    assert!(!harness.state().closing());

    // урок заканчивается и попадает в отчёт, работа ученика сохраняется в его проект: больше
    // спрашивать не о чем, окно закрывается
    let own = harness.state().editor.session().file().unwrap().to_path_buf();
    close_window(harness);
    click(harness, "Закончить урок");
    assert_eq!(stage(harness), Stage::Finished);
    let report = student_dir(&window.dir).join("2026-11-28T19-05_probe-trim-01_editor.html");
    assert!(report.is_file());
    assert_eq!(file::load(&own).unwrap().markers.len(), 1);
    assert!(!harness.state().asking() && harness.state().closing());
}

#[test]
fn work_done_after_the_lesson_is_asked_about_like_any_other() {
    let mut window = open("pane-close-after", Some(Regime::Practice));
    let harness = &mut window.harness;
    start(harness);
    click(harness, "Закончить раньше…");
    click(harness, "Закончить урок");
    // урок кончился, а правка сделана после: её урок уже не сохранит
    harness.state_mut().editor.add_marker();
    harness.run_steps(2);
    close_window(harness);
    assert!(!harness.state().lesson_asking());
    assert!(harness.state().asking() && !harness.state().closing());
    click(harness, "Не сохранять");
    assert!(harness.state().closing());
}

#[test]
fn a_finished_lesson_does_not_hold_the_window() {
    let mut window = open("pane-close-finished", Some(Regime::Practice));
    let harness = &mut window.harness;
    start(harness);
    click(harness, "Закончить раньше…");
    click(harness, "Закончить урок");
    assert_eq!(stage(harness), Stage::Finished);
    // урок кончился, правок в проекте нет: окно закрывается без вопросов
    close_window(harness);
    assert!(!harness.state().lesson_asking() && !harness.state().asking());
    assert!(
        !harness.state().closing(),
        "без вопросов окно закрывает сама система"
    );
}

#[test]
fn the_lesson_and_the_window_stay_while_the_solution_is_recorded() {
    // запись длиннее пробной: её готовый файл собирается заметное время, и окно видно в те
    // секунды, когда решение ещё записывается
    let dir = scratch("pane-recording");
    let lesson_dir = probe::write(&dir.join("lessons")).unwrap();
    probe::write_tone(&lesson_dir.join("media").join("talk.wav"), 30).unwrap();
    let mut window = lesson_window_in(&dir, &lesson_dir, Some(Regime::Practice), None, SIZE, 1.0);
    let harness = &mut window.harness;
    start(harness);
    click(harness, "Закончить раньше…");
    click(harness, "Закончить урок");
    assert_eq!(stage(harness), Stage::Finished);
    assert!(enabled(harness, "Пройти ещё раз") && enabled(harness, "Закрыть урок"));

    click(harness, "Урок");
    click(harness, "Преподавателю: записать решение…");
    let lesson = harness.state().lesson().expect("в окне есть урок");
    assert!(
        lesson.recording_reference(),
        "готовый файл решения ещё собирается"
    );
    // проект решения сохраняется вслед за готовым файлом: уберут занятие или окно сейчас — в папке
    // урока останется готовый файл без проекта
    assert!(!enabled(harness, "Пройти ещё раз") && !enabled(harness, "Закрыть урок"));
    // и мимо кнопок занятие не убрать
    let ctx = harness.ctx.clone();
    for action in [PaneAction::Again, PaneAction::Close] {
        harness.state_mut().act(action, &ctx);
        assert_eq!(stage(harness), Stage::Finished);
    }
    assert!(close_cancelled(harness), "окно остаётся");
    assert!(!harness.state().closing() && !harness.state().asking());
    let notice = harness
        .state()
        .editor
        .notice()
        .expect("редактор сказал, почему окно осталось");
    assert_eq!(
        (notice.kind, notice.text.as_str()),
        (NoticeKind::Warning, REFERENCE_BUSY)
    );

    settle_lesson(harness);
    assert!(lesson_dir.join("reference.mixproj").is_file() && lesson_dir.join("reference.wav").is_file());
    assert!(enabled(harness, "Пройти ещё раз") && enabled(harness, "Закрыть урок"));
    assert!(!close_cancelled(harness), "решение записано: окно закрывается");
}

#[test]
fn a_lesson_that_needs_the_solution_says_so_and_waits_for_the_teacher() {
    // тот же пробный урок, но сравнение с преподавателем на втором шаге обязательное
    let dir = scratch("pane-needs-solution");
    let lesson_dir = probe::write(&dir.join("lessons")).unwrap();
    let file = lesson_dir.join("lesson.yaml");
    let text = std::fs::read_to_string(&file).unwrap();
    let hard = text.replace(
        "        tolerance: 0.3\n        severity: soft\n",
        "        tolerance: 0.3\n",
    );
    assert_ne!(hard, text);
    std::fs::write(&file, hard).unwrap();
    let mut window = lesson_window_in(&dir, &lesson_dir, None, None, SIZE, 1.0);
    let harness = &mut window.harness;
    harness.get_by_label_contains("в режиме «Обучение» урок дальше них не пойдёт");
    harness.get_by_label_contains("Преподаватель проходит урок в режиме «Практика»");

    // обучение: шаг сделан, но сравнить не с чем, и дальше не пускают
    start(harness);
    pass_first_step(harness);
    trim_start(harness, 0.7);
    click(harness, "Проверить");
    assert_eq!(status(harness, "src-start"), Status::Ok);
    assert_eq!(status(harness, "like-teacher"), Status::Pending);
    harness.get_by_label_contains("нет решения преподавателя для сравнения");
    assert!(!enabled(harness, "Дальше"));

    // преподаватель записывает решение из этого же проекта: проверка считается сразу
    click(harness, "Урок");
    click(harness, "Преподавателю: записать решение…");
    settle_lesson(harness);
    assert_eq!(status(harness, "like-teacher"), Status::Ok);
    assert!(enabled(harness, "Дальше"));
}

#[test]
fn the_solution_opens_after_two_failed_checks_and_is_drawn_on_the_tape() {
    let mut window = open_with_solution("pane-solution", Regime::Learn, None);
    let harness = &mut window.harness;
    assert!(!shown(harness, "Показать решение"), "урок ещё не начат");
    start(harness);

    // решение записано, но ученик ещё не пробовал сам: кнопка есть и закрыта, рядом написано,
    // когда она откроется
    assert!(!enabled(harness, "Показать решение"));
    harness.get_by_label("после 2 неудачных проверок");
    assert_eq!(solution_at(harness), None);
    // и мимо кнопки решение раньше времени не показать
    let ctx = harness.ctx.clone();
    harness.state_mut().act(PaneAction::Solution(true), &ctx);
    harness.run_steps(2);
    assert_eq!(solution_at(harness), None);
    harness.get_by_label("Решение откроется после 2 неудачных проверок шага, пока неудачных 0");
    click(harness, "Проверить");
    assert!(!enabled(harness, "Показать решение"));
    click(harness, "Проверить");
    assert!(enabled(harness, "Показать решение"));
    assert!(!shown(harness, "после 2 неудачных проверок"));

    // «Показать решение»: оно на ленте и словами на панели
    click(harness, "Показать решение");
    for label in [
        "Решение преподавателя",
        "Из записи взято с 0:00,6 по 0:03,2. На ленте стоит с 0:00,0. Фейд в начале 200 мс, в конце 500 мс (форма «Плавная»).",
        "Маркер «начало» на 0:01,0.",
    ] {
        harness.get_by_label(label);
    }
    harness.get_by_label_contains("нарисовано пунктиром");
    assert!(!shown(harness, "Показать решение") && enabled(harness, "Скрыть решение"));
    harness.check_accessibility();
    // панель сама доехала до описания решения: его последняя строка стоит над кнопками шага
    harness.run_steps(3);
    let last = harness.get_by_label("Маркер «начало» на 0:01,0.").rect();
    let footer = harness.get_by_label_contains("Пока не всё").rect();
    assert!(
        last.bottom() <= footer.top(),
        "описание решения кончается на {}, кнопки шага начинаются с {}",
        last.bottom(),
        footer.top()
    );
    // ученик ещё не резал: решение стоит там, где в его записи лежит кусок преподавателя
    assert_eq!(solution_at(harness), Some((0.6, 2.6)));
    let ghost = harness.state().solution_on_tape().expect("решение на ленте");
    let item = &ghost.items[0];
    assert_eq!((ghost.items.len(), item.track, item.mapped), (1, 0, true));
    assert_eq!(
        (item.fade_in.len, item.fade_out.len, item.fade_out.shape),
        (secs(0.2), secs(0.5), FadeShape::Smooth)
    );
    let marks: Vec<(&str, Time)> = ghost
        .markers
        .iter()
        .map(|marker| (marker.name.as_str(), marker.pos))
        .collect();
    assert_eq!(marks, [("начало", secs(1.0))]);

    // край подрезан и элемент подвинут к началу: решение едет вместе с записью
    trim_start(harness, 0.3);
    assert_eq!(solution_at(harness), Some((0.3, 2.6)));

    // «Скрыть решение» убирает его с ленты и с панели; показать можно снова
    click(harness, "Скрыть решение");
    assert_eq!(solution_at(harness), None);
    assert!(!shown(harness, "Решение преподавателя") && !shown(harness, "Скрыть решение"));
    click(harness, "Показать решение");
    assert_eq!(solution_at(harness), Some((0.3, 2.6)));

    // открыт другой проект: над ним решения нет; проект урока вернулся — и оно вернулось
    assert_eq!(harness.state_mut().editor.save(), Saved::Done);
    harness.state_mut().editor.new_project();
    harness.run_steps(2);
    assert_eq!(solution_at(harness), None);
    click(harness, "Урок");
    assert!(
        !enabled(harness, "Преподавателю: показать решение"),
        "над чужим проектом решение не показывают"
    );
    click(harness, "Урок");
    click(harness, "Открыть проект урока");
    settle(harness);
    assert_eq!(solution_at(harness), Some((0.3, 2.6)));

    // следующий шаг: решения на ленте нет, и кнопка снова закрыта
    pass_first_step(harness);
    assert_eq!(solution_at(harness), None);
    assert!(!shown(harness, "Решение преподавателя"));
    assert!(!enabled(harness, "Показать решение"));

    // урок закончен: решения больше не показать ни ученику, ни преподавателю
    click(harness, "Закончить раньше…");
    click(harness, "Закончить урок");
    assert_eq!(stage(harness), Stage::Finished);
    assert!(!shown(harness, "Показать решение"));
    click(harness, "Урок");
    assert!(!enabled(harness, "Преподавателю: показать решение"));
}

#[test]
fn the_exam_has_no_solution_button_and_the_teacher_shows_it_behind_the_pin() {
    let mut window = open_with_solution("pane-solution-exam", Regime::Exam, Some("2580"));
    let harness = &mut window.harness;
    start(harness);
    // на экзамене кнопки нет, сколько бы проверок ни было неудачных
    for _ in 0..3 {
        click(harness, "Проверить");
    }
    assert_eq!(status(harness, "m-start"), Status::Fail);
    assert!(!shown(harness, "Показать решение"));
    let ctx = harness.ctx.clone();
    harness.state_mut().act(PaneAction::Solution(true), &ctx);
    harness.run_steps(2);
    assert_eq!(solution_at(harness), None);
    harness.get_by_label("На экзамене решение не показывается");

    // преподаватель показывает решение из меню: сначала PIN
    click(harness, "Урок");
    click(harness, "Преподавателю: показать решение");
    assert!(harness.state().lesson_asking());
    assert_eq!(solution_at(harness), None);
    type_text(harness, "2580");
    key(harness, Modifiers::NONE, Key::Enter);
    assert!(!harness.state().lesson_asking());
    assert_eq!(solution_at(harness), Some((0.6, 2.6)));
    harness.get_by_label("Решение преподавателя");
    // убрать его с ленты может и ученик, а показать снова на экзамене — только преподаватель
    click(harness, "Скрыть решение");
    assert_eq!(solution_at(harness), None);
    assert!(!shown(harness, "Показать решение"));
    click(harness, "Урок");
    assert!(enabled(harness, "Преподавателю: показать решение"));
}

#[test]
fn a_lesson_without_a_solution_does_not_offer_it() {
    let mut window = open("pane-no-solution", Some(Regime::Learn));
    let harness = &mut window.harness;
    start(harness);
    for _ in 0..3 {
        click(harness, "Проверить");
    }
    assert!(!shown(harness, "Показать решение"));
    assert_eq!(solution_at(harness), None);
    click(harness, "Урок");
    assert!(!enabled(harness, "Преподавателю: показать решение"));
}

/// Панель инструментов стоит в левом верхнем углу двумя рядами по восемь значков, а кнопки
/// масштаба — у правого конца полосы прокрутки ленты. При любой ширине окна они не заходят в
/// панель урока и не ложатся друг на друга.
#[test]
fn the_toolbar_keeps_every_button_beside_the_lesson_pane() {
    let rows = [
        [
            "Новый проект",
            "Открыть проект",
            "Сохранить проект",
            "Параметры проекта",
            "Отменить",
            "Вернуть",
            "Импорт",
            "Экспорт",
        ],
        [
            "Привязка",
            "Кроссфейд",
            "Разрезать",
            "Удалить",
            "Удалить область",
            "Маркер",
            "Регион",
            "Огибающая",
        ],
    ];
    let zoom = ["Мельче", "Крупнее", "Весь проект"];
    let labels: Vec<&str> = rows.iter().flatten().chain(&zoom).copied().collect();
    for width in [2560.0, 1920.0, 1600.0, 1500.0, 1024.0, 820.0] {
        let name = format!("pane-toolbar-{width}");
        let window = lesson_window(&name, Some(Regime::Learn), Vec2::new(width, 700.0), 1.0);
        let harness = &window.harness;
        let rect = |label: &str| harness.get_by_role_and_label(Role::Button, label).rect();
        // панель урока начинается левее своей кнопки: кнопки команд в неё не заходят
        let pane = rect("Начать урок").left();
        for (index, label) in labels.iter().enumerate() {
            assert!(rect(label).right() < pane, "{label} при ширине {width}");
            for other in &labels[index + 1..] {
                assert!(
                    !rect(label).intersects(rect(other)),
                    "«{label}» и «{other}» лежат друг на друге при ширине {width}"
                );
            }
        }
        // значки идут слева направо двумя рядами, второй ряд под первым
        for row in &rows {
            for pair in row.windows(2) {
                let (left, right) = (rect(pair[0]), rect(pair[1]));
                assert_eq!(left.top(), right.top(), "{pair:?} при ширине {width}");
                assert!(left.right() < right.left(), "{pair:?} при ширине {width}");
            }
        }
        assert_eq!(rect(rows[0][0]).left(), rect(rows[1][0]).left());
        assert!(rect(rows[1][0]).top() > rect(rows[0][0]).bottom());
        // масштаб — одной строкой внизу ленты, у её правого края
        assert_eq!(rect("Мельче").top(), rect("Весь проект").top());
        assert!(rect("Мельче").top() > rect("Огибающая").bottom());
        assert!(
            pane - rect("Весь проект").right() < 30.0,
            "при ширине {width}: «Весь проект» {:?}, панель урока с {pane}",
            rect("Весь проект")
        );
    }
}

/// Кнопки «A−» и «A+» вверху панели меняют размер текста урока, а окно его помнит: в файле вида и
/// после «Пройти ещё раз».
#[test]
fn the_lesson_text_grows_and_shrinks_and_is_remembered() {
    let mut window = open("pane-text-size", Some(Regime::Learn));
    let file = window.dir.join("editor").join("view.json");
    let harness = &mut window.harness;
    let ctx = harness.ctx.clone();
    harness.state_mut().remember_view(Some(file.clone()), &ctx);
    harness.run_steps(2);
    let text = |harness: &Window| harness.state().view_prefs(&harness.ctx).lesson_text;
    // по умолчанию текст урока крупнее текста окна
    assert_eq!(text(harness), prefs::LESSON_TEXT_DEFAULT);
    assert_eq!(text(harness), 1.3);
    // файла ещё нет: вид окна не менялся, писать нечего
    assert!(!file.exists());

    start(harness);
    let heading = |harness: &Window| harness.get_by_label("Поставь маркер").rect().height();
    let normal = heading(harness);
    // название урока стоит вверху панели, рядом с кнопками размера
    harness.get_by_label("Проба · Пробная обрезка");
    click(harness, "Текст урока крупнее");
    assert_eq!(text(harness), 1.5);
    assert!(
        heading(harness) > normal * 1.1,
        "{} после {normal}",
        heading(harness)
    );
    assert_eq!(Prefs::load(&file).lesson_text, 1.5);

    for _ in 0..3 {
        click(harness, "Текст урока мельче");
    }
    assert_eq!(text(harness), 1.0);
    assert!(heading(harness) < normal);
    // мельче текста окна не бывает: кнопка гаснет
    assert!(!enabled(harness, "Текст урока мельче"));
    assert_eq!(Prefs::load(&file).lesson_text, 1.0);

    // на самом крупном гаснет «A+»
    for _ in 1..prefs::LESSON_TEXT.len() {
        click(harness, "Текст урока крупнее");
    }
    assert!(!enabled(harness, "Текст урока крупнее"));
    assert_eq!(text(harness), *prefs::LESSON_TEXT.last().unwrap());

    // новое занятие того же урока — тот же размер
    click(harness, "Текст урока мельче");
    let chosen = text(harness);
    click(harness, "Закончить раньше…");
    click(harness, "Закончить урок");
    click(harness, "Пройти ещё раз");
    assert_eq!(stage(harness), Stage::Ready);
    assert_eq!(text(harness), chosen);

    // окно, открытое заново, берёт размер из файла
    let mut again = open("pane-text-size-again", Some(Regime::Learn));
    let ctx = again.harness.ctx.clone();
    again.harness.state_mut().remember_view(Some(file.clone()), &ctx);
    assert_eq!(text(&again.harness), chosen);
}
