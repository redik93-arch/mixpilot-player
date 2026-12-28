//! Самостоятельная Studio целиком: вход через MChat, уроки, свои проекты, записи, обновление и
//! обращения. Сайт подставной, уроки выдуманные, всё остальное — как у человека за компьютером.

mod common;
#[path = "common/studio.rs"]
mod studio;

use common::mic::Mic;
use common::window::{click, key, type_text, CTRL};
use common::{tone, RATE};
use egui::accesskit::{Role, Toggled};
use egui::{Key, Modifiers};
use egui_kittest::kittest::{NodeT, Queryable};
use mixpilot_editor::editor::TRACK_HEIGHT;
use mixpilot_editor::lesson::Stage;
use mixpilot_editor::probe;
use mixpilot_editor::studio::shell::Screen;
use mixpilot_editor_audio::{clock, InputError};
use mixpilot_editor_core::{Action, TrackId};
use mixpilot_editor_lesson::ReferenceFiles;
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};
use studio::{
    says, settle, shown, wait, words, Studio, World, ANNA, BORIS, FAR_ID, RECORDING, SETUP, VERSION,
};

const TOUR: &str = "Пробное знакомство";
const TRIM: &str = "Пробная обрезка";
const FAR: &str = "Урок с большой записью";

/// Раскрыт ли урок в списке.
fn unfolded(harness: &Studio, title: &str) -> bool {
    harness
        .query_all_by_role_and_label(Role::Button, title)
        .any(|node| node.accesskit_node().toggled() == Some(Toggled::True))
}

fn enabled(harness: &Studio, label: &str) -> bool {
    !harness
        .get_by_role_and_label(Role::Button, label)
        .accesskit_node()
        .is_disabled()
}

/// Раскрыть в списке урок `title`, если он ещё свёрнут.
fn unfold(harness: &mut Studio, title: &str) {
    if !unfolded(harness, title) {
        harness.get_by_role_and_label(Role::Button, title).click();
        harness.run_steps(3);
    }
    assert!(unfolded(harness, title), "урок «{title}» не раскрылся");
}

/// Уйти из начатого урока на начальный экран и сказать, что урок закончен.
fn finish(harness: &mut Studio) {
    click(harness, "На начальный экран");
    harness
        .get_all_by_role_and_label(Role::Button, "Закончить урок")
        .last()
        .unwrap()
        .click();
    harness.run_steps(4);
    wait(harness, "начальный экран", |harness| {
        harness.state().screen() == Screen::Home
    });
}

/// Пройти пробный урок подсказками от первого шага до отчёта. `muted` — нажать ли M, как просят.
fn walk_the_tour(harness: &mut Studio, answer: &str) {
    settle(harness);
    for _ in 0..4 {
        click(harness, "Дальше");
    }
    harness.get_by_role_and_label(Role::Button, "M").click();
    harness.run_steps(3);
    click(harness, "Дальше");
    click(harness, answer);
    click(harness, "Ответить");
    click(harness, "Дальше");
    click(harness, "Дальше");
    click(harness, "Закончить урок");
    settle(harness);
}

/// Открыть пункт меню `item` в меню `menu` верхней строки.
fn menu(harness: &mut Studio, menu: &str, item: &str) {
    click(harness, menu);
    click(harness, item);
}

#[test]
fn a_new_person_signs_in_with_the_phone_and_sees_the_course() {
    let world = World::new("sign-in");
    let mut window = world.open(Vec::new());
    let harness = &mut window.harness;
    assert_eq!(harness.state().screen(), Screen::SignIn);
    harness.get_by_label("Вход");
    harness.get_by_label("Кто занимается");
    assert!(!says(harness, "Уже входили на этом компьютере"));
    harness.check_accessibility();

    // код можно убрать и попросить снова
    click(harness, "Войти через MChat");
    wait(harness, "код на экране", |harness| {
        shown(harness, "Код входа 1234-5678")
    });
    harness.get_by_label("QR-код для входа через MChat");
    assert!(says(harness, "Код действует ещё"));
    harness.check_accessibility();
    click(harness, "mchat.test/link");
    assert_eq!(
        window.opened.borrow().as_slice(),
        [PathBuf::from("https://mchat.test/link")]
    );
    click(harness, "Отмена");
    assert!(shown(harness, "Войти через MChat"));
    assert_eq!(harness.state().screen(), Screen::SignIn);

    world.sign_in(&mut window, ANNA);
    let harness = &mut window.harness;
    harness.get_by_label("Здравствуйте, Анна!");
    harness.get_by_label("Курс «Звукоредактор»");
    harness.get_by_label("Пройдено 0 из 3 уроков");
    // первый урок раскрыт, у него свой режим и описание
    assert!(unfolded(harness, TOUR));
    assert!(!unfolded(harness, TRIM) && !unfolded(harness, FAR));
    harness.get_by_label("Шагов: 3");
    assert!(shown(harness, "Начать урок"));
    assert!(says(harness, "Выдуманный урок подсказками"));
    let asked = world.site.asked("link/start");
    assert_eq!(asked.last().unwrap().json()["app"], "mixpilot-editor");
    assert_eq!(asked.last().unwrap().json()["appVersion"], VERSION);

    // задания курса приходят с сайта; щелчок по заданию раскрывает урок
    wait(harness, "курсы пришли", |harness| {
        shown(harness, "Задания из курсов MChat")
    });
    harness.get_by_label("Звук с нуля");
    harness.get_by_label("Пройдено 1 из 4 уроков курса. ");
    click(harness, "Открыть курс");
    assert_eq!(
        window.opened.borrow().last().unwrap(),
        &PathBuf::from("https://mchat.test/courses/c1")
    );
    click(harness, "Пробная обрезка: урок курса ещё закрыт");
    assert!(unfolded(harness, TRIM) && !unfolded(harness, TOUR));
    harness.check_accessibility();

    // каталог уроков ушёл на сайт: преподаватель привязывает по нему практику
    wait(harness, "каталог ушёл", |_| {
        !world.site.asked("catalog").is_empty()
    });
    let catalog = world.site.asked("catalog")[0].json();
    let ids: Vec<&str> = catalog["lessons"]
        .as_array()
        .unwrap()
        .iter()
        .map(|lesson| lesson["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, [probe::TOUR_ID, probe::ID, FAR_ID]);
}

#[test]
fn a_lesson_goes_from_the_list_to_the_course_in_mchat() {
    let world = World::new("lesson");
    let mut window = world.home(ANNA);
    let harness = &mut window.harness;
    click(harness, "Начать урок");
    assert_eq!(harness.state().screen(), Screen::Editor);
    assert_eq!(harness.state().app.lesson().unwrap().stage(), Stage::Running);
    walk_the_tour(harness, "Выключает звук дорожки");

    // итог ушёл от имени вошедшего, и сайт закрыл урок курса
    harness.get_by_label("Урок закончен");
    wait(harness, "итог дошёл", |harness| {
        shown(harness, "Итог урока отправлен в MChat. Урок в курсе закрыт.")
    });
    let results = world.site.asked_with("results/");
    assert_eq!(results[0].token(), ANNA.token());
    let body = results[0].json();
    assert_eq!(
        (body["lesson"]["id"].as_str(), body["finished"].as_bool()),
        (Some(probe::TOUR_ID), Some(true))
    );
    assert_eq!(body["app"]["version"], VERSION);
    let report = world.data().join("students").join("Анна Петрова");
    let reports = std::fs::read_dir(&report)
        .unwrap()
        .flatten()
        .filter(|file| file.file_name().to_string_lossy().ends_with(".html"))
        .count();
    assert_eq!(reports, 1, "отчёт лежит в папке ученика");

    // на начальном экране урок отмечен, раскрыт следующий
    click(harness, "К урокам");
    assert_eq!(harness.state().screen(), Screen::Home);
    harness.get_by_label("Пройдено 1 из 3 уроков");
    assert!(unfolded(harness, TRIM));
    assert!(harness.state().app.lesson().is_none());
    assert_eq!(harness.state().app.editor.project().item_count(), 0);
    wait(harness, "сайт сказал о зачёте", |harness| {
        shown(harness, "Пробное знакомство: сдано")
    });
    // у пройденного урока есть отчёт
    unfold(harness, TOUR);
    assert!(says(harness, "пройден, проверок выполнено 1 из 1"));
    click(harness, "Открыть отчёт");
    let opened = window.opened.borrow().last().unwrap().clone();
    assert!(
        opened.starts_with(&report) && opened.is_file(),
        "{}",
        opened.display()
    );

    // об уроке знает журнал: без имени и без оценки
    let journal = world.journal();
    for code in ["lesson.start", "lesson.end", "\"completed\""] {
        assert!(journal.contains(code), "{code}: {journal}");
    }
    assert!(!journal.contains("Анна"), "{journal}");
}

/// До отдельной Studio уроки «Звукоредактора» открывал MixPilot.
#[test]
fn a_lesson_passed_in_mixpilot_stays_passed() {
    let world = World::new("earlier");
    let mixpilot = world.mixpilot();
    let folder = mixpilot.join("students").join("Аня");
    std::fs::create_dir_all(mixpilot.join("account")).unwrap();
    std::fs::create_dir_all(&folder).unwrap();
    let people = format!(
        r#"{{"v":1,"active":null,"profiles":[{{"userId":"{}","displayName":"Аня","folder":"Аня"}}]}}"#,
        ANNA.id
    );
    std::fs::write(mixpilot.join("account").join("account.json"), people).unwrap();
    let summary = format!(
        r#"{{"lesson":"{}","startedAt":"2026-12-20T10:00:00.000Z","completed":true,"regime":"learn",
            "counts":{{"ok":3,"fail":0,"warn":0,"skipped":0,"total":3}}}}"#,
        probe::TOUR_ID
    );
    let work = format!("2026-12-20T17-00_{}_editor", probe::TOUR_ID);
    std::fs::write(folder.join(format!("{work}.summary.json")), summary).unwrap();
    std::fs::write(folder.join(format!("{work}.html")), "отчёт").unwrap();

    let mut window = world.home(ANNA);
    let harness = &mut window.harness;
    harness.get_by_label("Пройдено 1 из 3 уроков");
    assert!(unfolded(harness, TRIM), "раскрыт следующий урок");
    unfold(harness, TOUR);
    assert!(says(harness, "пройден, проверок выполнено 3 из 3"));
    click(harness, "Открыть отчёт");
    assert_eq!(
        window.opened.borrow().last(),
        Some(&folder.join(format!("{work}.html")))
    );
    // своё Studio пишет к себе, в папку MixPilot ничего не попадает
    assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 2);

    // другой человек на том же компьютере чужих занятий не видит
    let other = World::new("earlier-other");
    std::fs::create_dir_all(other.mixpilot().parent().unwrap()).unwrap();
    std::fs::rename(&mixpilot, other.mixpilot()).unwrap();
    let window = other.home(BORIS);
    window.harness.get_by_label("Пройдено 0 из 3 уроков");
}

#[test]
fn without_a_connection_the_result_waits_and_leaves_later() {
    let world = World::new("offline");
    let mut window = world.home(ANNA);
    let harness = &mut window.harness;
    world.site.set_down(true);
    click(harness, "Начать урок");
    walk_the_tour(harness, "Ставит маркер");
    wait(harness, "связи нет", |harness| {
        says(harness, "Связи с MChat нет")
    });
    click(harness, "К урокам");
    wait(harness, "итог ждёт", |harness| {
        shown(harness, "Ждёт отправки: 1")
    });
    world.site.set_down(false);
    wait(harness, "итог ушёл", |harness| {
        !says(harness, "Ждёт отправки")
    });
    assert_eq!(world.site.asked_with("results/").len(), 1);
}

#[test]
fn a_lesson_without_the_teachers_solution_says_so_before_it_starts() {
    let world = World::new("solution");
    let mut window = world.home(ANNA);
    let harness = &mut window.harness;
    assert!(!says(harness, "решения преподавателя"));
    unfold(harness, TRIM);
    harness.get_by_label_contains("У урока ещё нет решения преподавателя");

    // преподаватель записывает его в этой же Studio: оно ложится в папку данных, а не к урокам
    click(harness, "Практика");
    click(harness, "Начать урок");
    settle(harness);
    click(harness, "Урок");
    click(harness, "Преподавателю: записать решение…");
    wait(harness, "решение записано", |harness| {
        let app = &harness.state().app;
        !app.editor.busy() && app.lesson().is_some_and(|run| run.awaiting().is_none())
    });
    let shipped = ReferenceFiles::in_dir(&world.dir.join("lessons").join(probe::ID));
    let own = ReferenceFiles::in_dir(&world.data().join("solutions").join(probe::ID));
    assert!(own.recorded() && own.measure.is_file() && own.wav.is_file());
    assert!(!shipped.recorded());
    finish(harness);
    harness.get_by_label("Решение преподавателя записано на этом компьютере.");
    assert!(!says(harness, "ещё нет решения преподавателя"));

    // решение пришло с уроком: говорить не о чем
    std::fs::copy(&own.project, &shipped.project).unwrap();
    std::fs::remove_file(&own.project).unwrap();
    harness.run_steps(2);
    assert!(!says(harness, "решения преподавателя") && !says(harness, "Решение преподавателя"));
}

#[test]
fn leaving_a_running_lesson_asks_first() {
    let world = World::new("leave");
    let mut window = world.home(ANNA);
    let harness = &mut window.harness;
    unfold(harness, TRIM);
    // режим урока выбирают в списке
    click(harness, "Экзамен");
    click(harness, "Начать урок");
    settle(harness);
    let run = harness.state().app.lesson().unwrap();
    assert_eq!(run.lesson().id, probe::ID);
    assert_eq!(run.regime().name(), "exam");

    click(harness, "На начальный экран");
    harness.get_by_label("Закончить урок?");
    click(harness, "Продолжить урок");
    assert_eq!(harness.state().screen(), Screen::Editor);
    assert_eq!(harness.state().app.lesson().unwrap().stage(), Stage::Running);

    finish(harness);
    // недоделанный урок остаётся раскрытым, и режим у него снова обычный
    assert!(unfolded(harness, TRIM));
    assert!(says(harness, "пройден не до конца"));
    click(harness, "Начать урок");
    settle(harness);
    assert_eq!(harness.state().app.lesson().unwrap().regime().name(), "learn");
}

/// Урок показывает на кнопки панели дорожки, а на низкой дорожке их нет: в уроке дорожки обычной
/// высоты, а после него снова такие, какие были.
#[test]
fn a_lesson_runs_on_tracks_of_the_normal_height() {
    let world = World::new("heights");
    let mut window = world.home(ANNA);
    let harness = &mut window.harness;
    let height = |harness: &Studio| harness.state().app.editor.heights().all();
    click(harness, "Новый проект");
    harness.state_mut().app.editor.add_track(true);
    harness.run_steps(2);
    for _ in 0..3 {
        key(harness, CTRL, Key::ArrowDown);
    }
    let low = height(harness);
    assert!(low < 60.0, "{low}");
    click(harness, "На начальный экран");
    click(harness, "Не сохранять");
    assert_eq!(harness.state().screen(), Screen::Home);

    unfold(harness, TOUR);
    click(harness, "Начать урок");
    settle(harness);
    assert_eq!(height(harness), TRACK_HEIGHT);
    // поменять её можно и в уроке, но только до его конца
    key(harness, CTRL, Key::ArrowUp);
    assert_eq!(height(harness), TRACK_HEIGHT * 1.25);
    finish(harness);
    click(harness, "Новый проект");
    assert_eq!(height(harness), low);
}

#[test]
fn the_editor_says_who_has_signed_in() {
    let world = World::new("who");
    let mut window = world.home(ANNA);
    let harness = &mut window.harness;
    click(harness, "Новый проект");
    click(harness, "Справка");
    assert!(shown(harness, "Вход через MChat: Анна Петрова"));
    assert!(shown(harness, "MixPilot Studio 0.2.0"));
}

#[test]
fn an_own_project_is_kept_in_the_recents() {
    let world = World::new("recents");
    let file = world.dir.join("Интервью.mixproj");
    let wav = world.dir.join("голос.wav");
    tone(&wav, RATE, 1, 0.5);
    let mut window = world.home_with(ANNA, vec![file.clone()]);
    let harness = &mut window.harness;
    assert!(!shown(harness, "Недавние"));
    click(harness, "Новый проект");
    assert_eq!(harness.state().screen(), Screen::Editor);
    assert_eq!(harness.state_mut().app.editor.import_files(&[wav]), 1);
    settle(harness);

    // несохранённое: сначала вопрос
    click(harness, "На начальный экран");
    harness.get_by_label("Сохранить изменения?");
    click(harness, "Отмена");
    assert_eq!(harness.state().screen(), Screen::Editor);
    key(harness, CTRL, Key::S);
    assert!(file.is_file(), "проект не сохранился");
    assert_eq!(window.asked.borrow().len(), 1);
    click(harness, "На начальный экран");
    assert_eq!(harness.state().screen(), Screen::Home);

    // проект в списке, открывается щелчком
    harness.get_by_label("Недавние");
    click(harness, "Открыть проект «Интервью»");
    assert_eq!(harness.state().screen(), Screen::Editor);
    assert_eq!(harness.state().app.editor.session().file(), Some(file.as_path()));
    assert_eq!(harness.state().app.editor.project().item_count(), 1);
    click(harness, "На начальный экран");

    // у другого человека список свой
    menu(harness, ANNA.name, "Сменить человека");
    world.sign_in(&mut window, BORIS);
    let harness = &mut window.harness;
    assert!(!shown(harness, "Недавние"));
    menu(harness, BORIS.name, "Сменить человека");
    click(harness, "Это я: Анна Петрова");
    harness.get_by_label("Недавние");

    // крестик убирает из списка, файл остаётся
    click(harness, "Убрать «Интервью» из недавних");
    assert!(!shown(harness, "Недавние"));
    assert!(file.is_file());
}

#[test]
fn the_journal_knows_of_recordings_but_not_what_they_are_called() {
    let world = World::new("record");
    let mut window = world.home(ANNA);
    let harness = &mut window.harness;
    let mic = Mic::new(RATE, 1);
    let folder = world.dir.join("Музыка");
    let editor = &mut harness.state_mut().app.editor;
    editor.use_inputs(mic.clone(), Some(folder.clone()));
    click(harness, "Новый проект");
    let track = harness.state_mut().app.editor.add_track(true).unwrap();
    harness.state_mut().app.editor.rename_track(track, "Голос Анны");

    key(harness, CTRL, Key::R);
    wait(harness, "запись идёт", |harness| {
        harness.state().app.editor.recording()
    });
    mic.say(&vec![0.25; 2 * RATE as usize], clock::now());
    key(harness, CTRL, Key::R);
    assert!(folder.join("Голос Анны, запись 1.wav").is_file());
    // запись, которая не началась: вход занят
    mic.refuse(Some(InputError::Busy));
    key(harness, CTRL, Key::R);
    wait(harness, "ответ входа", |harness| {
        !harness.state().app.editor.record_waits()
    });

    let journal = world.journal();
    for line in [
        "\"record.done\"",
        "\"tracks\":1",
        "\"record.failed\"",
        "вход занят другой программой",
    ] {
        assert!(journal.contains(line), "{line}: {journal}");
    }
    assert!(!journal.contains("Анны"), "{journal}");
}

#[test]
fn the_journal_knows_what_was_slow_and_what_failed() {
    let world = World::new("pace");
    let (voice, letter) = (world.dir.join("голос.wav"), world.dir.join("письмо.wav"));
    tone(&voice, RATE, 2, 1.0);
    std::fs::write(&letter, "это не звук").unwrap();
    let mut window = world.home(ANNA);
    let harness = &mut window.harness;
    let events = |code: &str| -> Vec<Value> {
        let lines: Vec<Value> = world
            .journal()
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        let own = lines.into_iter().filter(|event| event["code"] == code);
        own.map(|event| event["data"].clone()).collect()
    };
    // когда программу запустили, никто не говорил
    assert_eq!(events("app.shown"), [] as [Value; 0]);

    let known = events("app.slow").len();
    let studio = harness.state_mut();
    studio.set_started(Instant::now() - Duration::from_secs(2));
    studio.slow = Duration::ZERO;
    harness.run_steps(1);
    harness.state_mut().slow = Duration::from_secs(60);
    harness.run_steps(2);
    let shown = events("app.shown");
    assert_eq!(shown.len(), 1);
    assert!(
        (2.0..20.0).contains(&shown[0]["took"].as_f64().unwrap()),
        "{shown:?}"
    );
    let slow = events("app.slow").split_off(known);
    assert!(slow
        .iter()
        .all(|event| event["doing"] == "home" && event["took"].is_f64()));
    assert!(!slow.is_empty());

    // своё дело, на котором окно замерло, названо
    click(harness, "Новый проект");
    let known = events("app.slow").len();
    window.second_start(vec![voice, letter], None);
    let harness = &mut window.harness;
    wait(harness, "запись на ленте", |harness| {
        let editor = &harness.state().app.editor;
        !editor.project().is_empty() && !editor.busy()
    });
    harness.state_mut().slow = Duration::ZERO;
    key(harness, CTRL, Key::Z);
    harness.state_mut().slow = Duration::from_secs(60);
    let slow = events("app.slow").split_off(known);
    assert!(slow.iter().any(|event| event["doing"] == "undo"), "{slow:?}");
    let failed = events("import.failed");
    assert_eq!((failed.len(), &failed[0]["type"]), (1, &json!("wav")));
    let drawn = events("source.drawn");
    assert_eq!(
        (&drawn[0]["files"], &drawn[0]["seconds"]),
        (&json!(1), &json!(1.0))
    );
    assert!(drawn[0]["took"].is_f64());

    let editor = &mut harness.state_mut().app.editor;
    assert!(editor.apply(Action::RemoveTrack { track: TrackId(77) }).is_none());
    editor.redo();
    let file = world.dir.join("Служение.mixproj");
    assert!(editor.save_as(&file) && editor.open_project(&file));
    harness.run_steps(2);
    assert_eq!(events("action.failed")[0]["action"], "remove-track");
    let opened = events("project.opened").remove(0);
    assert!(opened["took"].is_f64(), "{opened}");
    assert_eq!(
        (
            &opened["seconds"],
            &opened["tracks"],
            &opened["items"],
            &opened["missing"],
            &opened["lesson"]
        ),
        (&json!(1.0), &json!(1), &json!(1), &json!(0), &json!(false))
    );
    let journal = world.journal();
    for name in ["письмо", "голос", "Служение"] {
        assert!(!journal.contains(name), "{name}: {journal}");
    }
}

#[test]
fn a_project_that_does_not_open_says_why() {
    let world = World::new("broken");
    let broken = world.dir.join("сломан.mixproj");
    std::fs::write(&broken, "это не проект").unwrap();
    let mut window = world.home_with(ANNA, vec![broken]);
    let harness = &mut window.harness;
    click(harness, "Открыть проект…");
    assert_eq!(harness.state().screen(), Screen::Home);
    assert!(
        says(harness, "Проект «сломан.mixproj» не открылся"),
        "{}",
        words(harness)
    );
    // в окне выбора файла нажали «Отмена»: сообщение на месте, ничего нового не случилось
    click(harness, "Открыть проект…");
    assert_eq!(harness.state().screen(), Screen::Home);
    click(harness, "Убрать сообщение");
    assert!(!says(harness, "сломан.mixproj"));
    let journal = world.journal();
    assert!(journal.contains("project.open_failed"), "{journal}");
    assert!(!journal.contains("сломан"), "{journal}");
}

#[test]
fn what_was_left_after_a_crash_is_offered_at_home() {
    let world = World::new("crash");
    let wav = world.dir.join("голос.wav");
    tone(&wav, RATE, 1, 0.5);
    let mut window = world.home(ANNA);
    let harness = &mut window.harness;
    click(harness, "Новый проект");
    harness.state_mut().app.editor.import_files(&[wav]);
    settle(harness);
    // прошла минута, и программа пропала вместе с окном
    let editor = &mut harness.state_mut().app.editor;
    let now = std::time::Instant::now();
    editor.autosave_tick(now);
    editor.autosave_tick(now + std::time::Duration::from_secs(61));
    let copy = editor.autosave().copy().unwrap().to_path_buf();
    assert!(copy.is_file());
    let bytes = std::fs::read(&copy).unwrap();
    drop(window);
    std::fs::write(&copy, bytes).unwrap();

    let mut window = world.open(Vec::new());
    let harness = &mut window.harness;
    // человек на этом компьютере один: он уже выбран
    wait(harness, "начальный экран", |harness| {
        harness.state().screen() == Screen::Home
    });
    assert!(says(harness, "Studio в прошлый раз закрылась сама"));
    click(harness, "Вернуть проект");
    assert_eq!(harness.state().screen(), Screen::Editor);
    let session = harness.state().app.editor.session();
    assert_eq!(session.project().item_count(), 1);
    assert!(session.is_dirty() && session.file().is_none());
}

#[test]
fn a_new_version_is_downloaded_and_started() {
    let world = World::new("update");
    world.tell(|knows| knows.release = Some("0.3.0"));
    let mut window = world.home(ANNA);
    let harness = &mut window.harness;
    wait(harness, "новая версия", |harness| {
        shown(harness, "Обновить до 0.3.0")
    });
    // из редактора с несохранённым: сначала вопрос о нём
    click(harness, "Новый проект");
    let wav = world.dir.join("голос.wav");
    tone(&wav, RATE, 1, 0.5);
    harness.state_mut().app.editor.import_files(&[wav]);
    settle(harness);
    click(harness, "Обновить до 0.3.0");
    harness.get_by_label("Вышла новая версия Studio 0.3.0");
    harness.get_by_label_contains("Уроки открываются быстрее");
    harness.check_accessibility();
    click(harness, "Обновить сейчас");
    wait(harness, "вопрос о несохранённом", |harness| {
        shown(harness, "Сохранить изменения?")
    });
    assert!(window.installed.borrow().is_empty());
    click(harness, "Отмена");
    assert_eq!(harness.state().screen(), Screen::Editor);
    assert!(!window.updating.load(Ordering::SeqCst));

    // передумал: теперь без сохранения
    click(harness, "Установить 0.3.0");
    click(harness, "Обновить сейчас");
    wait(harness, "вопрос о несохранённом", |harness| {
        shown(harness, "Сохранить изменения?")
    });
    click(harness, "Не сохранять");
    wait(harness, "установщик запущен", |_| {
        !window.installed.borrow().is_empty()
    });
    let setup = window.installed.borrow()[0].clone();
    assert_eq!(std::fs::read(&setup).unwrap(), SETUP);
    let name = if cfg!(target_os = "macos") {
        "MixPilot-Studio-0.3.0.dmg"
    } else {
        "MixPilot-Studio-Setup-0.3.0.exe"
    };
    assert_eq!(setup.file_name().unwrap(), name);
    assert!(window.updating.load(Ordering::SeqCst));
    assert!(harness.state().app.closing(), "окно закрывается само");
}

#[test]
fn the_update_window_tells_about_the_last_version_and_about_a_failure() {
    let world = World::new("update-none");
    let mut window = world.home(ANNA);
    let harness = &mut window.harness;
    menu(harness, "Справка", "Обновление…");
    // открытое окно само спрашивает сайт, и пока он не ответил, на кнопке стоит «Проверяю…»
    wait(harness, "окно проверило версию", |harness| {
        shown(harness, "Проверить ещё раз")
    });
    assert!(shown(harness, "Стоит последняя версия, 0.2.0."));
    assert!(says(harness, "Проверено сегодня"));
    // вышла новая: окно узнаёт о ней по кнопке
    world.tell(|knows| knows.release = Some("0.3.0"));
    click(harness, "Проверить ещё раз");
    wait(harness, "новая версия", |harness| {
        shown(harness, "Обновить сейчас")
    });
    click(harness, "Страница загрузки");
    assert_eq!(
        window.opened.borrow().last().unwrap(),
        &PathBuf::from(format!("{}/downloads/", world.site.url))
    );
    // связь пропала: почему не вышло, видно в окне, и попробовать можно снова
    world.site.set_down(true);
    click(harness, "Обновить сейчас");
    wait(harness, "причина на экране", |harness| {
        says(harness, "не удалось скачать")
    });
    assert!(enabled(harness, "Обновить сейчас"));
    world.site.set_down(false);
    click(harness, "Обновить сейчас");
    wait(harness, "установщик запущен", |_| {
        !window.installed.borrow().is_empty()
    });
}

#[test]
fn an_update_that_did_not_install_is_told_about_at_the_next_start() {
    const FAILED: &str = "Обновление до 0.3.0 не установилось";
    let world = World::new("update-failed");
    // отметка, с которой прошлый запуск закрылся ради установщика
    let started = || {
        let dir = world.data().join("update");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("started.json"), r#"{"version":"0.3.0","from":"0.2.0"}"#).unwrap();
    };
    started();
    let mut window = world.open(Vec::new());
    assert!(says(&window.harness, FAILED));
    window.harness.check_accessibility();
    world.sign_in(&mut window, ANNA);
    let harness = &mut window.harness;
    assert!(says(harness, FAILED));
    click(harness, "Убрать сообщение");
    assert!(!says(harness, FAILED));
    drop(window);

    // за программой уже есть человек: сразу открывается начальный экран, и сообщение на нём
    started();
    let mut window = world.open(Vec::new());
    let harness = &mut window.harness;
    wait(harness, "начальный экран", |harness| {
        harness.state().screen() == Screen::Home
    });
    assert!(says(harness, FAILED));
    menu(harness, ANNA.name, "Сменить человека");
    assert!(!says(harness, FAILED));
}

#[test]
fn a_problem_is_reported_from_the_window() {
    let world = World::new("issue");
    let mut window = world.home(ANNA);
    let harness = &mut window.harness;
    menu(harness, "Справка", "Сообщить о проблеме…");
    assert!(!enabled(harness, "Отправить"));
    // ввод уже стоит в поле «Что случилось»
    type_text(harness, "Не слышно записи");
    assert!(enabled(harness, "Отправить"));
    harness.check_accessibility();
    click(harness, "Отправить");
    wait(harness, "номер обращения", |harness| {
        shown(harness, "Обращение № 17 принято")
    });
    click(harness, "Закрыть");
    assert!(!says(harness, "Обращение"));
    let asked = world.site.asked_with("issues/");
    let body = asked[0].json();
    // обращение уходит без токена нарочно: оно должно дойти и тогда, когда сломан сам вход
    assert_eq!(asked[0].token(), "");
    assert_eq!(body["text"], "Не слышно записи");
    assert_eq!(body["context"]["signIn"]["chosen"], true);
    assert_eq!(body["context"]["screen"], "home");
    assert_eq!(body["context"]["course"]["lessons"], 3);
    assert_eq!(body["context"]["lesson"], serde_json::Value::Null);
}

#[test]
fn a_second_start_hands_over_its_files_and_lesson() {
    let world = World::new("second");
    let file = world.dir.join("Песня.mixproj");
    let project = mixpilot_editor_core::Project::new(RATE);
    mixpilot_editor_core::file::save(&file, &project).unwrap();
    let mut window = world.open(Vec::new());
    // никто не вошёл: файл подождёт
    window.second_start(vec![file.clone()], None);
    assert!(shown(&window.harness, "После входа откроется «Песня.mixproj»."));
    world.sign_in_to(&mut window, ANNA, Screen::Editor);
    let session = window.harness.state().app.editor.session();
    assert_eq!(session.file(), Some(file.as_path()));

    // урок из карточки MixPilot: открытый проект сохранён, и окно уходит к урокам
    window.second_start(Vec::new(), Some(probe::ID));
    let harness = &mut window.harness;
    assert_eq!(harness.state().screen(), Screen::Home);
    assert!(unfolded(harness, TRIM));

    // идёт урок: файл откроется после него
    click(harness, "Начать урок");
    settle(harness);
    window.second_start(vec![file.clone()], None);
    let harness = &mut window.harness;
    assert_eq!(harness.state().app.lesson().unwrap().stage(), Stage::Running);
    assert!(says(harness, "Откроется, когда вы закончите урок"));
    click(harness, "На начальный экран");
    harness
        .get_all_by_role_and_label(Role::Button, "Закончить урок")
        .last()
        .unwrap()
        .click();
    wait(harness, "проект открыт", |harness| {
        harness.state().app.editor.session().file() == Some(file.as_path())
    });
    assert_eq!(harness.state().screen(), Screen::Editor);
    assert!(harness.state().app.lesson().is_none());
}

#[test]
fn a_computer_taken_off_the_account_asks_to_sign_in_again() {
    let world = World::new("revoked");
    let mut window = world.home(ANNA);
    let harness = &mut window.harness;
    let revoke = |world: &World| {
        world.tell(|knows| {
            knows.revoked.insert(ANNA.id);
        });
    };
    // отключили, пока человек занят своим проектом: работать ему ничто не мешает
    click(harness, "Новый проект");
    revoke(&world);
    harness.run_steps(5);
    assert_eq!(harness.state().screen(), Screen::Editor);
    // на начальном экране Studio спрашивает сайт заново
    click(harness, "На начальный экран");
    wait(harness, "вход", |harness| {
        says(
            harness,
            "Анна Петрова, MChat отключил этот компьютер от вашего аккаунта",
        )
    });
    assert_eq!(harness.state().screen(), Screen::SignIn);
    // имя в списке осталось, но войти нужно заново
    assert!(!shown(harness, "Это я: Анна Петрова"));
    click(harness, "Войти заново: Анна Петрова");
    wait(harness, "код на экране", |harness| {
        shown(harness, "Код входа 1234-5678")
    });
    world.tell(|knows| knows.confirmed = Some(ANNA));
    wait(harness, "начальный экран", |harness| {
        shown(harness, "Здравствуйте, Анна!")
    });

    // отключили, пока Studio была закрыта: на экране входа это видно у имени
    drop(window);
    revoke(&world);
    let mut window = world.open(Vec::new());
    let harness = &mut window.harness;
    wait(harness, "вход", |harness| {
        shown(harness, "нужно войти заново")
    });
    assert_eq!(harness.state().screen(), Screen::SignIn);
}

#[test]
fn known_people_enter_without_the_internet_and_can_be_removed() {
    let world = World::new("known");
    let mut window = world.home(ANNA);
    menu(&mut window.harness, ANNA.name, "Сменить человека");
    world.sign_in(&mut window, BORIS);
    drop(window);

    world.site.set_down(true);
    let mut window = world.open(Vec::new());
    let harness = &mut window.harness;
    // людей двое: Studio спрашивает, кто занимается
    assert_eq!(harness.state().screen(), Screen::SignIn);
    harness.get_by_label("Это я: Борис Орлов");
    click(harness, "Это я: Анна Петрова");
    assert_eq!(harness.state().screen(), Screen::Home);
    harness.get_by_label("Здравствуйте, Анна!");
    click(harness, "Начать урок");
    settle(harness);
    assert_eq!(harness.state().app.lesson().unwrap().stage(), Stage::Running);
    drop(window);
    world.site.set_down(false);

    let mut window = world.open(Vec::new());
    let harness = &mut window.harness;
    click(harness, "Это я: Борис Орлов");
    menu(harness, BORIS.name, "Выйти и забыть на этом компьютере…");
    harness.get_by_label("Убрать «Борис Орлов» с этого компьютера?");
    harness.check_accessibility();
    click(harness, "Убрать");
    assert_eq!(harness.state().screen(), Screen::SignIn);
    wait(harness, "Бориса в списке нет", |harness| {
        !says(harness, "Борис")
    });
    harness.get_by_label("Это я: Анна Петрова");
    wait(harness, "сайт знает", |_| {
        !world.site.asked("unlink").is_empty()
    });
}

#[test]
fn a_lesson_waits_for_its_recording() {
    let world = World::new("recording");
    let mut window = world.home(ANNA);
    let harness = &mut window.harness;
    unfold(harness, FAR);
    wait(harness, "размер записи", |harness| {
        shown(harness, "Скачать запись")
    });
    assert!(!shown(harness, "Начать урок"));
    assert!(says(harness, "Не скачано: 1 запись"));
    click(harness, "Скачать запись");
    wait(harness, "запись скачана", |harness| {
        shown(harness, "Начать урок")
    });
    assert!(world.data().join(RECORDING).is_file());
    assert!(!says(harness, "Не скачано"));
    click(harness, "Начать урок");
    settle(harness);
    let run = harness.state().app.lesson().unwrap();
    assert_eq!((run.lesson().id.as_str(), run.stage()), (FAR_ID, Stage::Running));
    assert_eq!(harness.state().app.editor.project().item_count(), 1);
}

#[test]
fn the_journal_is_explained_and_can_be_switched_off() {
    let world = World::new("journal");
    let mut window = world.home(ANNA);
    let harness = &mut window.harness;
    assert!(shown(harness, "Studio отправляет в MChat журнал своей работы"));
    click(harness, "Не отправлять");
    assert!(!says(harness, "Studio отправляет в MChat"));
    menu(harness, "Справка", "Журнал работы…");
    harness.get_by_label("Журнал остаётся на этом компьютере.");
    click(harness, "Отправлять журнал в MChat");
    click(harness, "Готово");
    drop(window);
    // выбор помнится, предупреждение второй раз не показывается
    let mut window = world.open(Vec::new());
    let harness = &mut window.harness;
    wait(harness, "начальный экран", |harness| {
        harness.state().screen() == Screen::Home
    });
    assert!(!says(harness, "Studio отправляет в MChat"));
    assert!(harness.state().cloud().sending().on);
    drop(window);

    // о чате с ИИ сказано тем, кому он открыт, и сказано, записываются ли сами слова
    const COUNTED: &str = "Самих слов, ваших и с записи, в журнале нет";
    const KEPT: &str = "ваши просьбы записываются дословно";
    for (chat, counted, kept) in [
        (None, false, false),
        (Some((true, false)), true, false),
        (Some((true, true)), false, true),
        (Some((false, true)), false, false),
    ] {
        world.tell(|knows| knows.chat = chat);
        let mut window = world.open(Vec::new());
        let harness = &mut window.harness;
        wait(harness, "сайт ответил о человеке", |harness| {
            harness.state().cloud().courses().is_some()
        });
        menu(harness, "Справка", "Журнал работы…");
        harness.get_by_label_contains("Имён, оценок, названий проектов и файлов");
        assert_eq!(
            (says(harness, COUNTED), says(harness, KEPT)),
            (counted, kept),
            "{chat:?}"
        );
    }
}

#[test]
fn what_was_asked_of_the_chat_is_in_mchat_at_once() {
    let world = World::new("journal-soon");
    world.tell(|knows| knows.chat = Some((true, true)));
    let mut window = world.home(ANNA);
    let harness = &mut window.harness;
    click(harness, "Новый проект");
    wait(harness, "чат", |harness| {
        shown(harness, "Напишите, что сделать")
    });
    harness.get_by_label("Напишите, что сделать").click();
    harness.run_steps(2);
    type_text(harness, "Нарежь служение");
    key(harness, Modifiers::NONE, Key::Enter);
    // ИИ за этим сайтом нет, просьба кончится неудачей; в журнале она есть всё равно
    let told = || -> Vec<Value> {
        let batches = world.site.asked("events").into_iter().map(|asked| asked.json());
        let events = batches.flat_map(|batch| batch["events"].as_array().cloned().unwrap_or_default());
        events.filter(|event| event["code"] == "chat.asked").collect()
    };
    wait(harness, "просьба дошла до сайта", |_| {
        !told().is_empty()
    });
    assert_eq!(told()[0]["data"]["text"], "Нарежь служение");
}

#[test]
fn the_sign_in_screen_says_where_the_journal_goes() {
    let world = World::new("journal-line");
    let window = world.open(Vec::new());
    assert!(says(&window.harness, "пишет журнал и отправляет его в MChat"));
    drop(window);
    // в установщике галочку сняли
    std::fs::write(world.data().join("config.json"), r#"{"sendJournal": false}"#).unwrap();
    let window = world.open(Vec::new());
    assert!(says(
        &window.harness,
        "пишет журнал, он остаётся на этом компьютере"
    ));
}

#[test]
fn a_closed_section_and_a_missing_course_are_told_about() {
    let world = World::new("closed");
    drop(world.home(ANNA));
    world.tell(|knows| {
        knows.closed.insert(ANNA.id);
    });
    let mut settings = world.settings();
    settings.lessons = world.dir.join("нет-такой");
    let mut window = world.build(settings, Vec::new(), egui::vec2(1280.0, 760.0), 1.0);
    let harness = &mut window.harness;
    wait(harness, "раздел закрыт", |harness| {
        says(harness, "В MChat вам закрыт раздел «Обучение»")
    });
    assert!(says(harness, "Установите Studio заново"));
    assert!(!shown(harness, "Начать урок"));
    // свои проекты при этом работают
    click(harness, "Новый проект");
    assert_eq!(harness.state().screen(), Screen::Editor);
}
