//! Отчёт занятия: сводка `.summary.json`, страница `.html` и лог `.jsonl` в папке ученика.
//!
//! Сводка устроена так же, как у приложения MixPilot: её читает MChat и строит из неё страницу
//! отчёта на сайте. Страница `.html` — для преподавателя за этим же компьютером: что разобрать,
//! числа готового файла рядом с числами преподавателя и целью урока, прослушивание.

use crate::fmt;
use crate::session::{CheckState, LessonSession, Places, QuizState, Status, StepStatus};
use crate::stamp::{self, Civil};
use mixpilot_editor_audio::Measure;
use serde_json::{json, Map, Value};
use std::io::Write;
use std::path::{Path, PathBuf};

/// Главные числа измерения: для лога, сводки и таблицы отчёта.
pub fn measure_summary(measure: &Measure) -> Value {
    json!({
        "lufs": measure.lufs_integrated,
        "truePeak": measure.true_peak_db,
        "peak": measure.sample_peak_db,
        "clips": measure.clip_runs,
        "leadingSilence": measure.leading_silence,
        "trailingSilence": measure.trailing_silence,
        "duration": measure.duration(),
        "noiseFloor": measure.noise_floor_db,
        "lra": measure.loudness_range,
        "clicks": measure.clicks,
    })
}

fn count(checks: &[CheckState], status: Status) -> usize {
    checks.iter().filter(|check| check.status == status).count()
}

fn quiz_summary(quiz: &QuizState) -> Value {
    let items: Vec<Value> = if quiz.answered {
        quiz.items
            .iter()
            .map(|item| json!({ "q": item.q, "chosen": item.chosen, "answer": item.answer, "correct": item.correct }))
            .collect()
    } else {
        Vec::new()
    };
    json!({ "total": quiz.total(), "answered": quiz.answered, "correct": quiz.correct, "items": items })
}

/// Урок пройден до конца: до каждого шага дошли и ни одна проверка не осталась пропущенной.
pub fn completed(session: &LessonSession) -> bool {
    count(session.checks(), Status::Skipped) == 0
        && session
            .steps()
            .iter()
            .all(|step| step.passed || step.forced || step.attempts > 0)
}

/// Сводка занятия. Поля те же, что пишет приложение MixPilot; `unchecked` — проверки урока,
/// которые редактор пока не умеет считать.
pub fn summary(session: &LessonSession) -> Value {
    let lesson = session.lesson();
    let checks = session.checks();
    let steps: Vec<Value> = session
        .steps()
        .iter()
        .map(|step| {
            json!({
                "id": step.id,
                "title": step.title,
                "passed": step.passed,
                "forced": step.forced,
                "attempts": step.attempts,
                "failures": step.failures,
                "hints": step.hints_shown.len(),
                "seconds": step.seconds,
            })
        })
        .collect();
    let check_list: Vec<Value> = checks
        .iter()
        .map(|check| {
            let mut line = Map::new();
            line.insert("id".into(), json!(check.id));
            line.insert("step".into(), json!(check.step));
            line.insert("type".into(), json!(check.kind));
            line.insert("severity".into(), json!(check.severity.name()));
            line.insert("status".into(), json!(check.status.name()));
            line.insert("value".into(), json!(check.value));
            line.insert("detail".into(), json!(check.detail));
            line.insert("message".into(), json!(check.message));
            if let Some(theory) = &check.theory {
                line.insert("theory".into(), json!(theory));
            }
            Value::Object(line)
        })
        .collect();
    let result = session.last_result().map(|result| {
        json!({
            "file": result.file.to_string_lossy(),
            "measure": result.measure.as_ref().map(measure_summary),
        })
    });
    let target = lesson
        .render
        .as_ref()
        .and_then(|render| render.target)
        .map(|target| {
            let mut line = Map::new();
            if let Some(lufs) = target.lufs {
                line.insert("lufs".into(), json!(lufs));
            }
            if let Some(peak) = target.true_peak {
                line.insert("truePeak".into(), json!(peak));
            }
            Value::Object(line)
        });
    let step_quiz: Vec<Value> = session
        .steps()
        .iter()
        .filter_map(|step| step.quiz.as_ref().map(|quiz| (step, quiz)))
        .map(|(step, quiz)| {
            json!({ "id": step.id, "total": quiz.total(), "answered": quiz.answered, "correct": quiz.correct })
        })
        .collect();
    let step_quiz = if step_quiz.is_empty() {
        Value::Null
    } else {
        let sum = |key: &str, only_answered: bool| -> u64 {
            step_quiz
                .iter()
                .filter(|quiz| !only_answered || quiz["answered"] == json!(true))
                .map(|quiz| quiz[key].as_u64().unwrap_or(0))
                .sum()
        };
        json!({
            "total": sum("total", false),
            "answered": sum("total", true),
            "correct": sum("correct", false),
            "steps": step_quiz,
        })
    };
    let unchecked: Vec<Value> = session
        .unchecked()
        .iter()
        .map(
            |check| json!({ "id": check.id, "step": check.step, "message": check.message, "why": check.why }),
        )
        .collect();
    json!({
        "student": session.student(),
        "lesson": lesson.id,
        "title": lesson.title,
        "module": lesson.module,
        "mode": "editor",
        "regime": session.regime().name(),
        "startedAt": stamp::iso(session.started_ms()),
        "completed": completed(session),
        "counts": {
            "ok": count(checks, Status::Ok),
            "fail": count(checks, Status::Fail),
            "warn": count(checks, Status::Warn),
            "skipped": count(checks, Status::Skipped),
            "total": checks.len(),
        },
        "steps": steps,
        "result": result,
        "reference": session.reference_measure().map(measure_summary),
        "target": target,
        "solutionShown": session.steps().iter().any(|step| step.solution),
        "checks": check_list,
        "quiz": session.quiz().map(quiz_summary),
        "stepQuiz": step_quiz,
        "unchecked": unchecked,
    })
}

// ---------------------------------------------------------------- страница отчёта

fn esc(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            other => out.push(other),
        }
    }
    out
}

fn icon(status: Status) -> &'static str {
    match status {
        Status::Ok => "✔",
        Status::Fail => "✖",
        Status::Warn => "⚠",
        Status::Skipped => "–",
        Status::Pending | Status::Watching => "·",
    }
}

/// Ссылка из страницы отчёта на файл: рядом с отчётом — относительная, иначе полный адрес файла.
fn link(from_dir: &Path, file: &Path) -> String {
    let quote = |text: &str| -> String {
        text.replace('\\', "/")
            .replace('%', "%25")
            .replace(' ', "%20")
            .replace('#', "%23")
            .replace('?', "%3F")
    };
    match file.strip_prefix(from_dir) {
        Ok(inside) => quote(&inside.to_string_lossy()),
        Err(_) => {
            let full = quote(&file.to_string_lossy());
            if full.starts_with('/') {
                format!("file://{full}")
            } else {
                format!("file:///{full}")
            }
        }
    }
}

/// Что странице отчёта нужно знать сверх самого занятия.
pub struct ReportInfo<'a> {
    pub places: &'a Places,
    /// Когда занятие началось, по часам этого компьютера.
    pub started_local: Civil,
    /// Готовый файл преподавателя, если он записан: для прослушивания рядом с файлом ученика.
    pub reference_wav: Option<&'a Path>,
}

struct Row {
    title: &'static str,
    show: fn(f64) -> String,
    value: fn(&Measure) -> f64,
}

const ROWS: [Row; 10] = [
    Row {
        title: "Громкость, LUFS",
        show: |v| fmt::level(v, "LUFS"),
        value: |m| m.lufs_integrated,
    },
    Row {
        title: "Истинный пик, dBTP",
        show: |v| fmt::level(v, "dBTP"),
        value: |m| m.true_peak_db,
    },
    Row {
        title: "Пик по сэмплам, дБFS",
        show: |v| fmt::level(v, "дБFS"),
        value: |m| m.sample_peak_db,
    },
    Row {
        title: "Перегрузов",
        show: fmt::whole,
        value: |m| m.clip_runs as f64,
    },
    Row {
        title: "Щелчков на стыках",
        show: fmt::whole,
        value: |m| m.clicks as f64,
    },
    Row {
        title: "Тишина в начале",
        show: fmt::seconds,
        value: |m| m.leading_silence,
    },
    Row {
        title: "Тишина в конце",
        show: fmt::seconds,
        value: |m| m.trailing_silence,
    },
    Row {
        title: "Длина",
        show: fmt::seconds,
        value: |m| m.duration(),
    },
    Row {
        title: "Уровень фона, дБFS",
        show: |v| fmt::level(v, "дБFS"),
        value: |m| m.noise_floor_db,
    },
    Row {
        title: "Диапазон громкости, LU",
        show: |v| format!("{} LU", fmt::fixed(v, 1)),
        value: |m| m.loudness_range,
    },
];

fn quiz_rows(quiz: &QuizState) -> String {
    let rows: String = quiz
        .items
        .iter()
        .enumerate()
        .map(|(k, item)| {
            let correct = item.correct == Some(true);
            let chosen = match item.chosen.and_then(|chosen| item.options.get(chosen)) {
                Some(option) => format!("ответ: {}", esc(option)),
                None => "без ответа".into(),
            };
            let right = match item.answer.and_then(|answer| item.options.get(answer)) {
                Some(option) if !correct => format!(" · верно: {}", esc(option)),
                _ => String::new(),
            };
            let why = if item.why.is_empty() {
                String::new()
            } else {
                format!("<div class=\"small\">{}</div>", esc(&item.why))
            };
            let theory = item
                .theory
                .as_ref()
                .map(|file| format!("<a href=\"#t-{}\">теория</a>", esc(file)))
                .unwrap_or_default();
            format!(
                "<tr class=\"{}\"><td>{}</td><td>{}. {}<div class=\"muted\">{chosen}{right}</div>{why}</td><td>{theory}</td></tr>",
                if correct { "ok" } else { "fail" },
                if correct { "✔" } else { "✖" },
                k + 1,
                esc(&item.q)
            )
        })
        .collect();
    format!("<table><tbody>{rows}</tbody></table>")
}

const STYLE: &str = "body{font:16px/1.45 system-ui,sans-serif;margin:0;padding:16px;background:#fff;color:#222;max-width:820px}\
h1{font-size:22px;margin:0 0 4px}h2{font-size:18px;margin:24px 0 8px}h2 .muted{font-size:13px;font-weight:normal}\
h3{font-size:16px}table{border-collapse:collapse;width:100%}td{padding:8px 6px;border-top:1px solid #e5e5e5;vertical-align:top}\
th{text-align:left;font-weight:600;font-size:13px;color:#777;padding:4px 6px}tr.fail td{background:#fff3f2}\
tr.warn td{background:#fff8e6}tr.ok td{background:#f3fbf4}tr.skipped td{color:#888}.muted{color:#777;font-size:13px}\
.small{font-size:13px}.warn{color:#9a6700}.k{display:inline-block;margin-right:16px}\
pre{white-space:pre-wrap;background:#f6f6f6;padding:12px;border-radius:8px;font:14px/1.4 system-ui,sans-serif}\
audio{width:100%;max-width:520px}\
table.c{table-layout:fixed}table.c td:first-child{width:22px}table.c td:nth-child(2){width:40%}\
table.c td:nth-child(4){width:64px}";

/// Страница отчёта. `theory` отдаёт текст файла теории по его имени (пустой, если файла нет).
pub fn html(session: &LessonSession, info: &ReportInfo, theory: &dyn Fn(&str) -> String) -> String {
    let lesson = session.lesson();
    let checks = session.checks();
    let steps = session.steps();
    let passed = steps.iter().filter(|step| step.passed).count();
    let attempts: u32 = steps.iter().map(|step| step.attempts).sum();
    let hints: usize = steps.iter().map(|step| step.hints_shown.len()).sum();
    let seconds: u64 = steps.iter().map(|step| step.seconds).sum();

    let steps_html: String = steps
        .iter()
        .enumerate()
        .map(|(k, step)| {
            let rows: String = session
                .checks_of(&step.id)
                .map(|check| {
                    let soft = if check.severity == crate::lesson::Severity::Soft { " · мягкая" } else { "" };
                    let theory = check
                        .theory
                        .as_ref()
                        .map(|file| format!("<a href=\"#t-{}\">теория</a>", esc(file)))
                        .unwrap_or_default();
                    format!(
                        "<tr class=\"{}\"><td>{}</td><td>{}<div class=\"muted\">{}{soft}</div></td><td>{}<div class=\"muted\">{}</div></td><td>{theory}</td></tr>",
                        check.status.name(),
                        icon(check.status),
                        esc(&check.message),
                        esc(&check.target),
                        esc(&check.value),
                        esc(&check.detail)
                    )
                })
                .collect();
            let unchecked: String = session
                .unchecked()
                .iter()
                .filter(|check| check.step == step.id)
                .map(|check| {
                    format!(
                        "<tr class=\"skipped\"><td>–</td><td>{}</td><td><div class=\"muted\">редактор пока не проверяет: {}</div></td><td></td></tr>",
                        esc(&check.message),
                        esc(&check.why)
                    )
                })
                .collect();
            let verdict = if step.passed {
                "зачтён"
            } else if step.forced {
                "пропущен преподавателем"
            } else if step.status == StepStatus::Done && step.attempts == 0 && session.checks_of(&step.id).all(|c| c.status == Status::Skipped) {
                "не начат"
            } else {
                "не зачтён"
            };
            let mut meta = vec![verdict.to_string()];
            if step.attempts > 0 {
                let failed = match step.failures {
                    0 => String::new(),
                    n => format!(" (неудачных {n})"),
                };
                meta.push(format!("нажатий «Проверить»: {}{failed}", step.attempts));
            }
            if !step.hints_shown.is_empty() {
                meta.push(format!("подсказок {}", step.hints_shown.len()));
            }
            if step.solution {
                meta.push("смотрел решение преподавателя".to_string());
            }
            if step.seconds > 0 {
                meta.push(fmt::minutes(step.seconds));
            }
            let hints = if step.hints_shown.is_empty() {
                String::new()
            } else {
                let shown: Vec<String> = step.hints_shown.iter().map(|hint| esc(hint)).collect();
                format!("<p class=\"muted small\">Подсказки: {}</p>", shown.join(" → "))
            };
            let quiz = match &step.quiz {
                Some(quiz) if quiz.answered => format!(
                    "<p class=\"small\"><b>Мини-тест: {} из {}</b></p>{}",
                    quiz.correct,
                    quiz.total(),
                    quiz_rows(quiz)
                ),
                Some(quiz) => format!(
                    "<p class=\"muted small\">мини-тест шага (вопросов: {}): не отвечали</p>",
                    quiz.total()
                ),
                None => String::new(),
            };
            let table = if rows.is_empty() && unchecked.is_empty() {
                "<p class=\"muted\">без проверок</p>".to_string()
            } else {
                format!("<table class=\"c\"><tbody>{rows}{unchecked}</tbody></table>")
            };
            format!(
                "<h2>{}. {} <span class=\"muted\">{}</span></h2>{table}{hints}{quiz}",
                k + 1,
                esc(&step.title),
                meta.join(" · ")
            )
        })
        .collect();

    let failures: Vec<&CheckState> = checks
        .iter()
        .filter(|check| matches!(check.status, Status::Fail | Status::Warn))
        .collect();
    let fail_html = if failures.is_empty() {
        "<p>Ошибок нет.</p>".to_string()
    } else {
        let items: String = failures
            .iter()
            .map(|check| {
                let detail = if check.detail.is_empty() {
                    String::new()
                } else {
                    format!(": {}", esc(&check.detail))
                };
                format!(
                    "<li>{} {} <span class=\"muted\">({}{detail})</span></li>",
                    icon(check.status),
                    esc(&check.message),
                    esc(&check.value)
                )
            })
            .collect();
        format!("<ol>{items}</ol>")
    };
    let mut theories: Vec<&str> = Vec::new();
    for check in &failures {
        if let Some(file) = &check.theory {
            if !theories.contains(&file.as_str()) {
                theories.push(file);
            }
        }
    }
    let theory_html: String = theories
        .iter()
        .map(|file| {
            format!(
                "<section id=\"t-{}\"><h3>Теория: {}</h3><pre>{}</pre></section>",
                esc(file),
                esc(file.strip_suffix(".md").unwrap_or(file)),
                esc(&theory(file))
            )
        })
        .collect();

    // готовый файл: таблица измерений и прослушивание
    let result = session.last_result();
    let measure = result.and_then(|result| result.measure.as_ref());
    let reference = session.reference_measure();
    let target = lesson.render.as_ref().and_then(|render| render.target);
    let mut result_html = String::new();
    if measure.is_some() || reference.is_some() {
        let cell = |measure: Option<&Measure>, row: &Row| match measure.map(row.value) {
            Some(v) if !v.is_nan() => (row.show)(v),
            _ => "—".to_string(),
        };
        let rows: String = ROWS
            .iter()
            .enumerate()
            .map(|(k, row)| {
                let goal = match (k, target) {
                    (0, Some(target)) => target.lufs.map(row.show),
                    (1, Some(target)) => target.true_peak.map(row.show),
                    _ => None,
                };
                format!(
                    "<tr><td>{}</td><td>{}</td><td>{}</td><td>{}</td></tr>",
                    row.title,
                    cell(measure, row),
                    cell(reference, row),
                    goal.unwrap_or_default()
                )
            })
            .collect();
        let student = match result {
            Some(result) if result.exists => {
                let name = result
                    .file
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned());
                let stale = if result.stale {
                    " <span class=\"warn\">(проект менялся после этого файла)</span>"
                } else {
                    ""
                };
                format!(
                    "<p><b>Готовый файл ученика</b> · {}{stale}<br><audio controls preload=\"none\" src=\"{}\"></audio></p>",
                    esc(&name.unwrap_or_default()),
                    esc(&link(&info.places.student_dir, &result.file))
                )
            }
            Some(result) => match &result.error {
                Some(error) => format!("<p class=\"warn\">Готовый файл не получился: {}</p>", esc(error)),
                None => String::new(),
            },
            None => String::new(),
        };
        let teacher = match info.reference_wav {
            Some(wav) => format!(
                "<p><b>Готовый файл преподавателя</b><br><audio controls preload=\"none\" src=\"{}\"></audio></p>",
                esc(&link(&info.places.student_dir, wav))
            ),
            None => String::new(),
        };
        result_html = format!(
            "<h2>Готовый файл</h2><table><thead><tr><th></th><th>ученик</th><th>преподаватель</th><th>цель</th></tr></thead><tbody>{rows}</tbody></table>{student}{teacher}"
        );
    }

    let quiz_html = match session.quiz() {
        Some(quiz) if quiz.answered => format!(
            "<h2>Тест <span class=\"muted\">{} из {}</span></h2>{}",
            quiz.correct,
            quiz.total(),
            quiz_rows(quiz)
        ),
        Some(quiz) => format!(
            "<h2>Тест</h2><p class=\"muted\">на тест не отвечали (вопросов: {})</p>",
            quiz.total()
        ),
        None => String::new(),
    };

    let skipped = match count(checks, Status::Skipped) {
        0 => String::new(),
        n => format!("<span class=\"k muted\">– {n} пропущено</span>"),
    };
    let time = if seconds > 0 {
        format!(" · {}", fmt::minutes(seconds))
    } else {
        String::new()
    };
    let quiz_score = match session.quiz() {
        Some(quiz) if quiz.answered => format!(
            "<span class=\"k\">тест {} из {}</span>",
            quiz.correct,
            quiz.total()
        ),
        _ => String::new(),
    };
    let (mini_correct, mini_answered) = steps
        .iter()
        .filter_map(|step| step.quiz.as_ref())
        .filter(|quiz| quiz.answered)
        .fold((0, 0), |(correct, total), quiz| {
            (correct + quiz.correct, total + quiz.total())
        });
    let mini_score = if mini_answered > 0 {
        format!("<span class=\"k\">мини-тесты {mini_correct} из {mini_answered}</span>")
    } else {
        String::new()
    };
    let when = info.started_local;
    let project = session
        .project_file()
        .map(|path| path.to_string_lossy().into_owned())
        .unwrap_or_else(|| "—".into());

    format!(
        "<!doctype html><html lang=\"ru\"><head><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width,initial-scale=1\">\
<title>MixPilot — {student} — {title}</title>\n<style>{STYLE}</style></head><body>\n\
<h1>{full_title}</h1><div class=\"muted\">{student} · курс «Звукоредактор» · {regime} · {day:02}.{month:02}.{year}, {hour:02}:{minute:02}</div>\n\
<p><span class=\"k\">шагов зачтено {passed} из {step_count}</span><span class=\"k\">✔ {ok}</span><span class=\"k\">✖ {fail}</span><span class=\"k\">⚠ {warn}</span>{skipped}\
<span class=\"k muted\">из {total} проверок · нажатий «Проверить»: {attempts} · подсказок {hints}{time}</span>{quiz_score}{mini_score}</p>\n\
<h2>Что разобрать</h2>{fail_html}\n{quiz_html}\n{result_html}\n{steps_html}\n{theory_html}\n\
<p class=\"muted\">Проект ученика: {project} · полный лог: {base}.jsonl</p></body></html>\n",
        student = esc(session.student()),
        title = esc(&lesson.title),
        full_title = esc(&lesson.full_title()),
        regime = session.regime().title(),
        day = when.day,
        month = when.month,
        year = when.year,
        hour = when.hour,
        minute = when.minute,
        step_count = steps.len(),
        ok = count(checks, Status::Ok),
        fail = count(checks, Status::Fail),
        warn = count(checks, Status::Warn),
        total = checks.len(),
        project = esc(&project),
        base = esc(&info.places.base),
    )
}

/// Записать файл так, чтобы на его месте никогда не лежала половина: сначала рядом, потом
/// переименовать.
///
/// В Windows только что записанный файл на миг держит антивирус, и переименование получает отказ:
/// тогда оно повторяется, до девяти раз с паузой в 25 мс.
pub fn write_whole(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(".tmp");
    let temp = path.with_file_name(name);
    std::fs::write(&temp, bytes)?;
    let mut tries = 0;
    loop {
        match std::fs::rename(&temp, path) {
            Ok(()) => return Ok(()),
            // 32 и 33 — «файл занят другим процессом» и «часть файла заблокирована» в Windows
            Err(e)
                if tries < 8
                    && (e.kind() == std::io::ErrorKind::PermissionDenied
                        || (cfg!(windows) && matches!(e.raw_os_error(), Some(32 | 33)))) =>
            {
                tries += 1;
                std::thread::sleep(std::time::Duration::from_millis(25));
            }
            Err(e) => {
                let _ = std::fs::remove_file(&temp);
                return Err(e);
            }
        }
    }
}

/// Записать сводку и страницу отчёта в папку ученика. Возвращает путь страницы.
pub fn write(session: &LessonSession, info: &ReportInfo) -> std::io::Result<PathBuf> {
    std::fs::create_dir_all(&info.places.student_dir)?;
    let summary = serde_json::to_string_pretty(&summary(session)).map_err(std::io::Error::other)?;
    write_whole(&info.places.summary(), summary.as_bytes())?;
    let theory_dir = &session.lesson().theory_dir;
    let theory = |file: &str| std::fs::read_to_string(theory_dir.join(file)).unwrap_or_default();
    let page = html(session, info, &theory);
    let file = info.places.report();
    write_whole(&file, page.as_bytes())?;
    Ok(file)
}

/// Дописать события в лог занятия: по строке JSON на событие.
pub fn append_log(path: &Path, events: &[Value]) -> std::io::Result<()> {
    if events.is_empty() {
        return Ok(());
    }
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut text = String::new();
    for event in events {
        text.push_str(&event.to_string());
        text.push('\n');
    }
    let mut file = std::fs::OpenOptions::new().create(true).append(true).open(path)?;
    file.write_all(text.as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_stay_inside_the_student_folder_when_they_can() {
        let dir = Path::new("/data/students/Анна Петрова");
        assert_eq!(
            link(dir, &dir.join("edit-trim-01_2026-11-28T19-05/файл №1.wav")),
            "edit-trim-01_2026-11-28T19-05/файл%20№1.wav"
        );
        assert_eq!(
            link(dir, Path::new("/data/lessons/edit-trim-01/reference.wav")),
            "file:///data/lessons/edit-trim-01/reference.wav"
        );
        assert_eq!(
            link(dir, Path::new(r"D:\Курс\100% звук\reference.wav")),
            "file:///D:/Курс/100%25%20звук/reference.wav"
        );
    }

    #[test]
    fn text_is_escaped_for_the_page() {
        assert_eq!(
            esc("<b>\"Том & Джерри\"</b>"),
            "&lt;b&gt;&quot;Том &amp; Джерри&quot;&lt;/b&gt;"
        );
    }
}
