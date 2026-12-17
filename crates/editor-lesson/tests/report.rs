//! Отчёт занятия: сводка для MChat, страница для преподавателя, лог.

mod common;

use common::{in_work_dir, measure, teacher_project, Class, START_MS, WORK_DIR};
use mixpilot_editor_core::Action;
use mixpilot_editor_lesson::report::{self, ReportInfo};
use mixpilot_editor_lesson::session::{Places, Regime};
use mixpilot_editor_lesson::stamp::Civil;
use serde_json::{json, Value};
use std::path::Path;

/// Урок пройден целиком в режиме «Обучение»: с решением преподавателя, готовым файлом и тестами.
fn passed() -> Class {
    let mut class = Class::new(Regime::Learn);
    class.desk.session.note("play");
    class.look();
    class.hint().unwrap();
    class.answer_step(&[Some(0)]).unwrap();
    class.pass(95.0);
    class.next().unwrap();
    class.run.set_reference(Some(teacher_project()), Some(measure()));
    class.run.set_material_measure(Some(measure()));
    class.check(None);
    class.solve_cut();
    class.check(None);
    class.pass(240.0);
    class.next().unwrap();
    let mut built = measure();
    built.lufs_integrated = -15.4;
    built.clicks = 0;
    class.check(Some(built));
    class.pass(30.0);
    class.next().unwrap();
    class.answer(&[Some(0), Some(1)]).unwrap();
    class
}

fn places() -> Places {
    Places::new(
        Path::new("/students"),
        "Иван Петров",
        "probe-cut-01",
        "2026-11-28T19-05",
    )
}

/// Занятие началось в 19:05 по часам ученика (на семь часов впереди Гринвича).
fn started_local() -> Civil {
    Civil::from_unix_ms(START_MS + 7 * 3_600_000)
}

fn page(class: &Class, theory: &dyn Fn(&str) -> String) -> String {
    let places = places();
    let info = ReportInfo {
        places: &places,
        started_local: started_local(),
        reference_wav: Some(Path::new("/lessons/probe-cut-01/reference.wav")),
    };
    report::html(&class.run, &info, theory)
}

#[test]
fn the_summary_has_what_mchat_reads() {
    let class = passed();
    let summary = report::summary(&class.run);
    assert_eq!(places().work_dir, Path::new(WORK_DIR));

    // поля, которые читает MChat, названы так же, как у приложения MixPilot
    let mut keys: Vec<&str> = summary.as_object().unwrap().keys().map(String::as_str).collect();
    keys.sort_unstable();
    assert_eq!(
        keys,
        [
            "checks",
            "completed",
            "counts",
            "lesson",
            "mode",
            "module",
            "quiz",
            "reference",
            "regime",
            "result",
            "solutionShown",
            "startedAt",
            "stepQuiz",
            "steps",
            "student",
            "target",
            "title",
            "unchecked",
        ]
    );
    assert_eq!(summary["student"], "Иван Петров");
    assert_eq!(summary["lesson"], "probe-cut-01");
    assert_eq!(summary["title"], "Пробный монтаж");
    assert_eq!(summary["module"], "Проба");
    assert_eq!(summary["mode"], "editor");
    assert_eq!(summary["regime"], "learn");
    assert_eq!(summary["startedAt"], "2026-11-28T12:05:00.000Z");
    assert_eq!(summary["completed"], true);
    assert_eq!(summary["solutionShown"], false);
    assert_eq!(
        summary["counts"],
        json!({ "ok": 24, "fail": 0, "warn": 2, "skipped": 0, "total": 26 })
    );
    assert_eq!(
        summary["steps"],
        json!([
            { "id": "listen", "title": "Послушай запись talk.wav", "passed": true, "forced": false,
              "attempts": 0, "failures": 0, "hints": 1, "seconds": 95 },
            { "id": "cut", "title": "Убери лишнее", "passed": true, "forced": false,
              "attempts": 2, "failures": 1, "hints": 0, "seconds": 240 },
            { "id": "export", "title": "Собери готовый файл", "passed": true, "forced": false,
              "attempts": 1, "failures": 0, "hints": 0, "seconds": 32 },
        ])
    );
    let numbers = json!({
        "lufs": -15.4, "truePeak": -2.9, "peak": -3.2, "clips": 0, "leadingSilence": 0.12,
        "trailingSilence": 0.3, "duration": 10.0, "noiseFloor": -62.0, "lra": 6.4, "clicks": 0,
    });
    assert_eq!(
        summary["result"],
        json!({ "file": in_work_dir("probe-cut-01_попытка-1.wav"), "measure": numbers })
    );
    assert_eq!(summary["reference"]["lufs"], -16.2);
    assert_eq!(summary["reference"].as_object().unwrap().len(), 10);
    assert_eq!(summary["target"], json!({ "lufs": -16.0, "truePeak": -1.0 }));

    // проверки: по строке на каждую посчитанную, теория названа там, где она есть
    let checks = summary["checks"].as_array().unwrap();
    assert_eq!(checks.len(), 26);
    assert_eq!(
        checks[1],
        json!({
            "id": "one-item", "step": "listen", "type": "item", "severity": "hard", "status": "ok",
            "value": "1", "detail": "= 1", "message": "На дорожке один элемент", "theory": "basics.md",
        })
    );
    assert!(checks[0].get("theory").is_none());
    assert_eq!(
        (
            checks[3]["id"].as_str(),
            checks[3]["status"].as_str(),
            checks[3]["severity"].as_str()
        ),
        (Some("cut-2"), Some("warn"), Some("soft"))
    );
    assert_eq!(checks[22]["value"], "−15,4 LUFS");

    // тесты: после урока и мини-тесты шагов
    assert_eq!(
        summary["quiz"],
        json!({
            "total": 2, "answered": true, "correct": 1,
            "items": [
                { "q": "Что показывает LUFS?", "chosen": 0, "answer": 0, "correct": true },
                { "q": "Сколько бит в записи talk.wav?", "chosen": 1, "answer": 0, "correct": false },
            ],
        })
    );
    assert_eq!(
        summary["stepQuiz"],
        json!({
            "total": 1, "answered": 1, "correct": 1,
            "steps": [{ "id": "listen", "total": 1, "answered": true, "correct": 1 }],
        })
    );
    // чего редактор не считает, в счёт не идёт, но в сводке названо
    assert_eq!(
        summary["unchecked"][0],
        json!({
            "id": "export-6", "step": "export", "message": "Посылов с дорожки нет",
            "why": "посылов в редакторе пока нет",
        })
    );
    assert_eq!(summary["unchecked"].as_array().unwrap().len(), 3);
}

#[test]
fn a_lesson_counts_as_done_only_when_every_step_was_reached_and_tried() {
    // закрыт раньше: до шагов не дошли
    let mut class = Class::new(Regime::Learn);
    class.finish("урок закрыт");
    let summary = report::summary(&class.run);
    assert_eq!(summary["completed"], false);
    assert_eq!(
        summary["counts"],
        json!({ "ok": 1, "fail": 0, "warn": 1, "skipped": 24, "total": 26 })
    );
    assert_eq!(summary["result"], Value::Null);
    assert_eq!(summary["reference"], Value::Null);
    assert_eq!(
        summary["quiz"],
        json!({ "total": 2, "answered": false, "correct": 0, "items": [] })
    );
    assert_eq!(summary["stepQuiz"]["answered"], 0);
    assert!(!report::completed(&class.run));

    // практика без единого «Проверить»: шаги пролистаны, а не сделаны
    let mut class = Class::new(Regime::Practice);
    class.answer_step(&[Some(0)]).unwrap();
    class.next().unwrap();
    class.next().unwrap();
    class.next().unwrap();
    let summary = report::summary(&class.run);
    assert_eq!(summary["counts"]["skipped"], 0);
    assert_eq!(
        summary["completed"], false,
        "первый шаг зачтён, остальные не пробовали"
    );

    // практика с ошибками, но каждый шаг проверяли: урок пройден до конца, ошибки видны в счёте
    let mut class = Class::new(Regime::Practice);
    class.answer_step(&[Some(0)]).unwrap();
    class.next().unwrap();
    class.check(None);
    class.next().unwrap();
    class.check(None);
    class.next().unwrap();
    let summary = report::summary(&class.run);
    assert_eq!(summary["completed"], true);
    assert_eq!(summary["regime"], "practice");
    assert_eq!(summary["counts"]["fail"], 8);
    assert_eq!(summary["steps"][1]["passed"], false);
    // готовый файл не получился: в сводке он есть, чисел у него нет
    assert_eq!(summary["result"]["measure"], Value::Null);

    // обучение: последний шаг проверяли, не справились и закрыли урок — его проверки пропущены, урок не пройден
    let mut class = Class::new(Regime::Learn);
    class.answer_step(&[Some(0)]).unwrap();
    class.next().unwrap();
    class.run.set_reference(Some(teacher_project()), None);
    class.solve_cut();
    class.next().unwrap();
    class.check(None);
    class.finish("урок закрыт");
    let summary = report::summary(&class.run);
    assert_eq!(summary["steps"][2]["attempts"], 1);
    assert_eq!(summary["counts"]["skipped"], 5);
    assert_eq!(summary["completed"], false);

    // преподаватель пропустил шаги: урок доведён до конца
    let mut class = Class::new(Regime::Learn);
    class.skip();
    class.skip();
    class.skip();
    let summary = report::summary(&class.run);
    assert_eq!(summary["completed"], true);
    assert_eq!(
        (
            summary["steps"][1]["forced"].as_bool(),
            summary["steps"][1]["passed"].as_bool()
        ),
        (Some(true), Some(false))
    );
    // урок без модуля, цели и тестов
    let mut lesson = common::lesson();
    lesson.module = String::new();
    lesson.render = None;
    lesson.quiz.clear();
    lesson.steps[0].quiz.clear();
    let class = Class::with_lesson(lesson, Regime::Exam);
    let summary = report::summary(&class.run);
    assert_eq!(summary["module"], "");
    assert_eq!(
        (&summary["target"], &summary["quiz"], &summary["stepQuiz"]),
        (&Value::Null, &Value::Null, &Value::Null)
    );
}

#[test]
fn the_report_says_that_the_solution_was_looked_at() {
    let mut class = Class::new(Regime::Learn);
    class.answer_step(&[Some(0)]).unwrap();
    class.next().unwrap();
    class.run.set_reference(Some(teacher_project()), None);
    for _ in 0..3 {
        class.check(None);
    }
    assert_eq!(report::summary(&class.run)["solutionShown"], false);
    class.show_solution(false).unwrap();
    assert_eq!(report::summary(&class.run)["solutionShown"], true);

    // решение убрали с ленты, шаг доделали и ушли дальше: в отчёте оно остаётся
    class.run.hide_solution();
    class.solve_cut();
    class.check(None);
    class.pass(60.0);
    class.next().unwrap();
    class.finish("урок закрыт");
    let summary = report::summary(&class.run);
    assert_eq!(summary["solutionShown"], true);
    // шаги сводки те же, что у приложения MixPilot: своей отметки о решении у шага нет
    let mut keys: Vec<&str> = summary["steps"][1]
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    keys.sort_unstable();
    assert_eq!(
        keys,
        ["attempts", "failures", "forced", "hints", "id", "passed", "seconds", "title"]
    );

    // на странице преподавателя видно, на каком шаге решение смотрели
    let html = page(&class, &|_| String::new());
    assert!(html.contains(
        "<h2>2. Убери лишнее <span class=\"muted\">зачтён · нажатий «Проверить»: 4 (неудачных 3) · смотрел решение преподавателя · 1 мин 0 с</span></h2>"
    ));
    assert_eq!(html.matches("смотрел решение преподавателя").count(), 1);
}

#[test]
fn the_page_shows_what_to_go_over() {
    let class = passed();
    let html = page(&class, &|_| String::new());
    assert!(html.starts_with("<!doctype html><html lang=\"ru\">"));
    assert!(html.contains("<title>MixPilot — Иван Петров — Пробный монтаж</title>"));
    assert!(html.contains("<h1>Проба · Пробный монтаж</h1>"));
    assert!(html.contains("Иван Петров · курс «Звукоредактор» · Обучение · 28.11.2026, 19:05"));
    assert!(html.contains("шагов зачтено 3 из 3"));
    assert!(html
        .contains("<span class=\"k\">✔ 24</span><span class=\"k\">✖ 0</span><span class=\"k\">⚠ 2</span>"));
    assert!(html.contains("из 26 проверок · нажатий «Проверить»: 3 · подсказок 1 · 6 мин 7 с"));
    assert!(html.contains("<span class=\"k\">тест 1 из 2</span><span class=\"k\">мини-тесты 1 из 1</span>"));
    // что разобрать: два замечания
    assert!(html.contains(
        "<li>⚠ Второй элемент из записи урока <span class=\"muted\">(talk: по образцу «talk.wav»)</span></li>"
    ));
    assert!(html.contains("<li>⚠ Дорожки звучат вровень"));
    // готовый файл: числа ученика, преподавателя и цель урока; послушать можно оба
    assert!(html.contains(
        "<tr><td>Громкость, LUFS</td><td>−15,4 LUFS</td><td>−16,2 LUFS</td><td>−16,0 LUFS</td></tr>"
    ));
    assert!(html.contains(
        "<tr><td>Истинный пик, dBTP</td><td>−2,9 dBTP</td><td>−2,9 dBTP</td><td>−1,0 dBTP</td></tr>"
    ));
    assert!(html.contains("<tr><td>Длина</td><td>10,00 с</td><td>10,00 с</td><td></td></tr>"));
    assert!(html.contains(
        "<b>Готовый файл ученика</b> · probe-cut-01_попытка-1.wav<br><audio controls preload=\"none\" src=\"probe-cut-01_2026-11-28T19-05/probe-cut-01_попытка-1.wav\"></audio>"
    ));
    assert!(html.contains(
        "<b>Готовый файл преподавателя</b><br><audio controls preload=\"none\" src=\"file:///lessons/probe-cut-01/reference.wav\"></audio>"
    ));
    // шаги: чем кончились, сколько раз проверяли, подсказки, мини-тест
    assert!(html.contains(
        "<h2>1. Послушай запись talk.wav <span class=\"muted\">зачтён · подсказок 1 · 1 мин 35 с</span></h2>"
    ));
    assert!(html.contains(
        "<h2>2. Убери лишнее <span class=\"muted\">зачтён · нажатий «Проверить»: 2 (неудачных 1) · 4 мин 0 с</span></h2>"
    ));
    assert!(html.contains("<p class=\"muted small\">Подсказки: Пробел включает воспроизведение.</p>"));
    assert!(html.contains("<p class=\"small\"><b>Мини-тест: 1 из 1</b></p>"));
    assert!(html.contains(
        "<tr class=\"ok\"><td>✔</td><td>На дорожке один элемент<div class=\"muted\">дорожка 1</div></td><td>1<div class=\"muted\">= 1</div></td><td><a href=\"#t-basics.md\">теория</a></td></tr>"
    ));
    assert!(html.contains("<div class=\"muted\">дорожка 1, элемент 2 · мягкая</div>"));
    // чего редактор не считает
    assert!(html.contains(
        "<tr class=\"skipped\"><td>–</td><td>Дорожка готова к записи</td><td><div class=\"muted\">редактор пока не проверяет: записи со входов в редакторе пока нет</div></td><td></td></tr>"
    ));
    // тест после урока: неверный ответ с верным вариантом
    assert!(html.contains("<h2>Тест <span class=\"muted\">1 из 2</span></h2>"));
    assert!(html.contains(
        "<tr class=\"fail\"><td>✖</td><td>2. Сколько бит в записи talk.wav?<div class=\"muted\">ответ: 8 · верно: 24</div></td><td></td></tr>"
    ));
    assert!(html.contains(&format!(
        "Проект ученика: {} · полный лог: 2026-11-28T19-05_probe-cut-01_editor.jsonl",
        in_work_dir("probe-cut-01.mixproj")
    )));
    // ошибок с теорией нет: текста теории на странице тоже нет
    assert!(!html.contains("<section id=\"t-"));
}

#[test]
fn the_page_brings_theory_for_what_went_wrong() {
    let mut class = Class::new(Regime::Practice);
    class.run = {
        let mut lesson = common::lesson();
        lesson.steps[0].title = "Послушай <запись> & \"оцени\"".into();
        let (mut desk, _) = common::Desk::with_talk();
        desk.session.mark_saved(Class::project_file());
        let setup = mixpilot_editor_lesson::session::Setup {
            student: "<Иван> & Ко".into(),
            regime: Regime::Practice,
            work_dir: WORK_DIR.into(),
            project_file: Some(Class::project_file()),
            shuffle: None,
        };
        let mut run = mixpilot_editor_lesson::session::LessonSession::new(lesson, setup);
        run.start(&desk.world());
        class.desk = desk;
        run
    };
    // на первом шаге ученик разрезал запись: элементов стало два
    let item = class.desk.items(0)[0];
    class.act(Action::Split {
        items: vec![item],
        at: common::secs(30.0),
    });
    class.check(None);
    class.answer_step(&[None]).unwrap();
    class.next().unwrap();
    class.finish("урок закрыт");

    let asked = std::cell::RefCell::new(Vec::new());
    let html = page(&class, &|file| {
        asked.borrow_mut().push(file.to_string());
        "# Основы\n\nОдин <элемент> на дорожке.".to_string()
    });
    assert_eq!(*asked.borrow(), ["basics.md"], "теорию берём один раз на файл");
    assert!(html.contains("<title>MixPilot — &lt;Иван&gt; &amp; Ко — Пробный монтаж</title>"));
    assert!(html.contains("<h2>1. Послушай &lt;запись&gt; &amp; &quot;оцени&quot; <span class=\"muted\">не зачтён · нажатий «Проверить»: 1 (неудачных 1)</span></h2>"));
    assert!(html.contains("<li>✖ На дорожке один элемент <span class=\"muted\">(2: = 1)</span></li>"));
    assert!(html.contains(
        "<section id=\"t-basics.md\"><h3>Теория: basics</h3><pre># Основы\n\nОдин &lt;элемент&gt; на дорожке.</pre></section>"
    ));
    // у брошенного второго шага выполненное остаётся выполненным, остальное пропущено
    assert!(html.contains("<span class=\"k\">✔ 9</span><span class=\"k\">✖ 1</span><span class=\"k\">⚠ 1</span><span class=\"k muted\">– 15 пропущено</span>"));
    // мини-тест без ответа, тест после урока не отвечен
    assert!(html.contains("<div class=\"muted\">без ответа · верно: Пробелом</div>"));
    assert!(html.contains("<h2>Тест</h2><p class=\"muted\">на тест не отвечали (вопросов: 2)</p>"));
    // до шага не дошли
    assert!(html.contains("<h2>3. Собери готовый файл <span class=\"muted\">не начат</span></h2>"));
    assert!(html.contains("<div class=\"muted\">до шага не дошли</div>"));
    // готового файла и решения преподавателя нет: таблицы измерений тоже
    assert!(!html.contains("<h2>Готовый файл</h2>"));
    assert!(!html.contains("<audio"));
}

#[test]
fn the_page_says_when_the_finished_file_failed_or_went_stale() {
    // файл не получился
    let mut class = Class::new(Regime::Practice);
    class.run.set_reference(None, Some(measure()));
    class.answer_step(&[Some(0)]).unwrap();
    class.next().unwrap();
    class.next().unwrap();
    class.check(None);
    class.finish("урок закрыт");
    let html = page(&class, &|_| String::new());
    assert!(html.contains("<p class=\"warn\">Готовый файл не получился: диск переполнен</p>"));
    assert!(
        html.contains("<tr><td>Громкость, LUFS</td><td>—</td><td>−16,2 LUFS</td><td>−16,0 LUFS</td></tr>")
    );

    // файл собран, а потом проект меняли
    let mut class = Class::new(Regime::Practice);
    class.answer_step(&[Some(0)]).unwrap();
    class.next().unwrap();
    class.next().unwrap();
    class.check(Some(measure()));
    let track = class.desk.track(0);
    class.act(Action::SetTrackGain { track, gain_db: 2.0 });
    class.finish("урок закрыт");
    let places = places();
    let info = ReportInfo {
        places: &places,
        started_local: started_local(),
        reference_wav: None,
    };
    let html = report::html(&class.run, &info, &|_| String::new());
    assert!(html.contains(
        "probe-cut-01_попытка-1.wav <span class=\"warn\">(проект менялся после этого файла)</span>"
    ));
    assert!(
        html.contains("<tr><td>Громкость, LUFS</td><td>−16,2 LUFS</td><td>—</td><td>−16,0 LUFS</td></tr>")
    );
    assert!(!html.contains("Готовый файл преподавателя"));
}

#[test]
fn the_report_is_written_to_the_student_folder() {
    let root = std::env::temp_dir().join(format!("mixpilot-lesson-report-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let places = Places::new(
        &root.join("students"),
        "Иван Петров",
        "probe-cut-01",
        "2026-11-28T19-05",
    );
    let mut class = passed();

    // лог дописывается кусками по мере занятия
    let total = class.run.events().len();
    let first: Vec<Value> = class.run.take_events()[..5].to_vec();
    report::append_log(&places.log(), &first).unwrap();
    report::append_log(&places.log(), &[]).unwrap();
    report::append_log(&places.log(), &class.run.events()[5..]).unwrap();
    let log = std::fs::read_to_string(places.log()).unwrap();
    let lines: Vec<Value> = log
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(lines.len(), total);
    assert_eq!(lines[0]["type"], "session_start");
    assert_eq!(lines.last().unwrap()["type"], "quiz");
    assert!(log.ends_with('\n'));

    let info = ReportInfo {
        places: &places,
        started_local: started_local(),
        reference_wav: None,
    };
    let file = report::write(&class.run, &info).unwrap();
    assert_eq!(file, places.report());
    assert_eq!(
        file,
        root.join("students/Иван Петров/2026-11-28T19-05_probe-cut-01_editor.html")
    );
    let page = std::fs::read_to_string(&file).unwrap();
    assert!(page.starts_with("<!doctype html>") && page.ends_with("</body></html>\n"));
    let summary: Value = serde_json::from_str(&std::fs::read_to_string(places.summary()).unwrap()).unwrap();
    assert_eq!(summary, report::summary(&class.run));

    // переписать отчёт можно (после теста он пишется второй раз); половинок и временных файлов не остаётся
    report::write(&class.run, &info).unwrap();
    let mut names: Vec<String> = std::fs::read_dir(&places.student_dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    assert_eq!(
        names,
        [
            "2026-11-28T19-05_probe-cut-01_editor.html",
            "2026-11-28T19-05_probe-cut-01_editor.jsonl",
            "2026-11-28T19-05_probe-cut-01_editor.summary.json",
        ]
    );
    std::fs::remove_dir_all(&root).unwrap();
}
