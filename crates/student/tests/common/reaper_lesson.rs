//! Урок курса «Звукоредактор» в REAPER, как его присылает программа: состояние, урок, ход урока
//! и снимок проекта. Урок выдуманный: настоящие уроки в репозиторий не идут.

use super::status_with;
use serde_json::{json, Value};

/// Курс «Звукоредактор» в REAPER: REAPER отвечает, инспектор пишет снимки.
pub fn reaper(changes: Value) -> Value {
    let mut status = status_with(json!({
        "mode": "editor", "home": false, "editor": true, "audio": null, "player": true, "mixer": false,
        "editorApp": "reaper", "lesson": "edit-1", "session": "running",
        "inspector": { "file": "C:\\REAPER\\MixPilot\\state.json", "ageSeconds": 1.2, "alive": true, "seq": 42,
                       "reaper": "7.27", "buildMs": 12, "error": null },
    }));
    for (key, value) in changes.as_object().unwrap() {
        status[key] = value.clone();
    }
    status
}

/// Урок: три шага, эталон с рендером и «призраком» для ленты, запись урока.
pub fn lesson(changes: Value) -> Value {
    let mut lesson = json!({
        "kind": "editor", "id": "edit-1", "title": "Монтаж: склейка", "description": "Учимся резать речь.",
        "module": "1. Монтаж", "material": "speech.wav", "materialPath": "C:\\Уроки\\edit-1\\speech.wav",
        "template": false, "screencast": null,
        "reference": {
            "available": true, "rpp": true, "wav": "/media/edit-1/reference",
            "view": { "length": 20, "markers": [{ "name": "конец эталона", "pos": 6, "region": false }],
                      "tracks": [{ "index": 1, "name": "Речь", "items": [
                          { "pos": 0, "len": 5, "fadeIn": 0.01, "fadeOut": 0.2, "name": "speech", "file": "C:\\x\\speech.wav",
                            "offs": 3, "rate": 1 }] }] },
        },
        "render": { "format": "wav", "bounds": "project" }, "solutionAfter": 2, "ribbon": true,
        "steps": [
            { "id": "edges", "title": "Края записи", "text": "", "hints": 2, "checks": 2, "slides": 2, "quiz": 0 },
            { "id": "fade", "title": "Фейды", "text": "", "hints": 0, "checks": 1, "slides": 0, "quiz": 1 },
            { "id": "render", "title": "Готовый файл", "text": "", "hints": 0, "checks": 1, "slides": 0, "quiz": 0 },
        ],
    });
    for (key, value) in changes.as_object().unwrap() {
        lesson[key] = value.clone();
    }
    lesson
}

pub fn step(id: &str, title: &str, status: &str) -> Value {
    json!({ "id": id, "title": title, "text": "", "slides": [], "quiz": null, "status": status, "attempts": 0,
            "failures": 0, "hintsTotal": 0, "hintsShown": [], "passed": false, "forced": false, "seconds": 0 })
}

pub fn check(id: &str, step: &str, status: &str, message: &str) -> Value {
    json!({ "id": id, "stepId": step, "type": "item", "severity": "hard", "message": message, "when": "live",
            "target": "±50 мс от маркера", "tracks": [1], "status": status, "value": "", "detail": "" })
}

/// Мини-тест шага (или тест после урока) из одного вопроса.
pub fn quiz(answered: bool) -> Value {
    json!({ "total": 1, "answered": answered, "correct": if answered { 1 } else { 0 },
            "items": [{ "q": "Зачем фейд на краю?", "options": ["Чтобы не щёлкало", "Для громкости"],
                        "chosen": if answered { json!(0) } else { Value::Null },
                        "answer": if answered { json!(0) } else { Value::Null },
                        "correct": if answered { json!(true) } else { Value::Null },
                        "why": if answered { "Резкий край щёлкает." } else { "" } }] })
}

/// Ход урока: шаг `active`, режим `regime`; `changes` — поверх.
pub fn session(regime: &str, active: usize, changes: Value) -> Value {
    let mut steps = vec![
        step("edges", "Края записи", "active"),
        step("fade", "Фейды", "pending"),
        step("render", "Готовый файл", "pending"),
    ];
    steps[0]["text"] = json!("Руками:\n\n1. Найди **начало** речи.\n2. Подрежь левый край.");
    steps[0]["theory"] = json!("edges.md");
    steps[0]["hintsTotal"] = json!(2);
    steps[0]["slides"] = json!([
        { "image": "img/edges.png", "text": "Край элемента — окно в файл." },
        { "text": "Второй слайд: правый край." },
    ]);
    steps[1]["quiz"] = quiz(false);
    for (k, step) in steps.iter_mut().enumerate() {
        if k < active {
            step["status"] = json!("done");
            step["passed"] = json!(true);
        } else if k == active {
            step["status"] = json!("active");
        } else {
            step["status"] = json!("pending");
        }
    }
    let mut session = json!({
        "mode": "editor", "regime": regime, "student": "Аня", "lessonId": "edit-1", "lessonTitle": "Монтаж: склейка",
        "status": "running", "activeStep": active, "steps": steps,
        "checks": [
            check("c1", "edges", "watching", "Начало у маркера «начало»"),
            { "id": "c2", "stepId": "edges", "type": "gap", "severity": "soft", "message": "Без тишины в конце",
              "when": "live", "target": "меньше 1 с", "tracks": ["Речь"], "status": "pending", "value": "", "detail": "",
              "theory": "edges.md" },
            check("c3", "fade", "ok", "Фейд на входе"),
            { "id": "c4", "stepId": "render", "type": "result", "severity": "hard", "message": "Громкость −16 LUFS",
              "when": "check", "target": "−16 ± 1 LUFS", "tracks": [], "status": "pending", "value": "", "detail": "" },
        ],
        "project": { "file": "C:\\Ученики\\Аня\\edit-1.rpp", "dir": "C:\\Ученики\\Аня", "active": true,
                     "openName": "edit-1", "alive": true },
        "canAdvance": false, "canShowSolution": false, "solutionShown": false, "checking": false,
        "result": null, "reference": { "available": true, "wav": true, "measure": null }, "target": null,
        "lastMessage": "", "quiz": null,
    });
    for (key, value) in changes.as_object().unwrap() {
        session[key] = value.clone();
    }
    session
}

/// Снимок проекта от инспектора: дорожка «Речь» с одним элементом, маркер.
pub fn project() -> Value {
    json!({ "type": "project", "state": {
        "v": 1, "seq": 43, "reaper": "7.27",
        "project": { "name": "edit-1", "file": "C:\\Ученики\\Аня\\edit-1.rpp", "dirty": true, "srate": 48000,
                     "srateUse": true, "length": 12, "lastAction": "Подрезка края", "tabs": 1 },
        "transport": { "playing": false, "recording": false, "playPos": 0, "cursor": 2, "timeSel": [0, 0] },
        "master": { "vol": 0, "mute": false, "fx": [] },
        "tracks": [{ "index": 1, "name": "Речь", "vol": -3, "pan": 0, "mute": false, "solo": 0, "armed": false,
                     "folderDepth": 0, "recInput": 0, "recMon": 0,
                     "fx": [{ "index": 0, "name": "VST: ReaEQ (Cockos)", "enabled": true, "offline": false }],
                     "envelopes": [], "sends": [],
                     "items": [{ "pos": 1, "len": 10, "fadeIn": 0, "fadeOut": 0, "vol": 0, "mute": false,
                                 "selected": true, "take": { "name": "speech.wav", "offs": 0, "rate": 1,
                                                             "chanMode": 0, "file": "C:\\x\\speech.wav" } }] }],
        "markers": [{ "idx": 1, "name": "начало", "pos": 4, "region": false, "color": 0 }],
        "render": { "file": "C:\\Ученики\\Аня", "pattern": "$project", "format": "ZXZh", "srate": 48000,
                    "channels": 2, "bounds": 1 },
    }})
}

