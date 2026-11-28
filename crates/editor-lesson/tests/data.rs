//! Папка данных MixPilot: кто вошёл, номер установки, настройки, итог урока в очереди отправки.

mod common;

use common::{measure, teacher_project, Class, WORK_DIR};
use mixpilot_editor_lesson::data::{
    enqueue, find_data_root, outbox_item, parse_account, parse_config, parse_install, read_account,
    read_config, read_install, result_record, ResultContext, ResultTrack, Sender, Student,
};
use mixpilot_editor_lesson::report;
use mixpilot_editor_lesson::session::Regime;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

const ACCOUNT: &str = r#"{
  "v": 1,
  "active": "cm4x1a2b3c",
  "activeBy": "link",
  "profiles": [
    { "userId": "cm4x1a2b3c", "displayName": "Анна Петрова", "username": "anna",
      "linkedAt": "2026-11-28T19:05:12.000Z", "lastUsedAt": "2026-11-29T03:10:00.000Z",
      "deviceId": "cm4y9z8w7v", "folder": "Анна Петрова" },
    { "userId": "cm5q7r8s9t", "displayName": "Анна Петрова", "username": null,
      "linkedAt": "2026-11-28T20:00:00.000Z", "lastUsedAt": "2026-11-28T20:00:00.000Z",
      "deviceId": null, "folder": "Анна Петрова cm5q7r" }
  ]
}"#;

fn no_env(_: &str) -> Option<String> {
    None
}

/// Пустая папка под тест; старая с тем же именем убирается.
fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("mixpilot-lesson-data-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn account(active: &str, by: &str, profiles: Value) -> String {
    json!({ "v": 1, "active": active, "activeBy": by, "profiles": profiles }).to_string()
}

#[test]
fn the_signed_in_student_is_read_from_the_account_file() {
    let anna = parse_account(ACCOUNT).unwrap().expect("ученик вошёл");
    assert_eq!(
        anna,
        Student {
            user_id: "cm4x1a2b3c".into(),
            display_name: "Анна Петрова".into(),
            folder: "Анна Петрова".into(),
            fresh: true,
        }
    );
    assert_eq!(anna.identity(), "fresh");

    // выбрана из списка тёзка: у неё своя папка, пометка «remembered»
    let other = parse_account(
        &ACCOUNT
            .replace("\"active\": \"cm4x1a2b3c\"", "\"active\": \"cm5q7r8s9t\"")
            .replace("\"link\"", "\"select\""),
    )
    .unwrap()
    .unwrap();
    assert_eq!(
        (other.folder.as_str(), other.identity()),
        ("Анна Петрова cm5q7r", "remembered")
    );
    // пометка, которой редактор не знает, не делает вход подтверждённым
    let odd = parse_account(&ACCOUNT.replace("\"link\"", "\"qr\""))
        .unwrap()
        .unwrap();
    assert!(!odd.fresh);

    // никто не вошёл: урок не начинать
    assert_eq!(
        parse_account(&ACCOUNT.replace("\"cm4x1a2b3c\",", "null,")).unwrap(),
        None
    );
    assert_eq!(parse_account(r#"{"v":1,"profiles":[]}"#).unwrap(), None);
    // активный назван, а в списке его нет
    assert_eq!(
        parse_account(&account("cm0000", "link", json!([]))).unwrap(),
        None
    );
    // метка UTF-8 в начале файла не мешает
    assert!(parse_account(&format!("\u{feff}{ACCOUNT}")).unwrap().is_some());

    // файл испорчен: это ошибка, а не «никто не вошёл» — ученику скажут, что делать
    assert!(parse_account("{")
        .unwrap_err()
        .starts_with("файл входа не читается: "));
    assert_eq!(
        parse_account(r#"{"v":1,"active":"a"}"#).unwrap_err(),
        "файл входа не читается: в нём нет списка учеников"
    );
}

#[test]
fn profiles_get_the_same_folders_as_in_the_app() {
    let folder_of = |active: &str, profiles: Value| -> String {
        parse_account(&account(active, "select", profiles))
            .unwrap()
            .unwrap()
            .folder
    };
    // папки в файле нет: она берётся из имени
    assert_eq!(
        folder_of(
            "u1",
            json!([{ "userId": "u1", "displayName": "  Иван   Петров. " }])
        ),
        "Иван Петров"
    );
    // имени тоже нет
    let nameless = parse_account(&account("u1", "select", json!([{ "userId": "u1" }])))
        .unwrap()
        .unwrap();
    assert_eq!(
        (nameless.display_name.as_str(), nameless.folder.as_str()),
        ("Без имени", "Без имени")
    );
    // тёзка без своей папки получает хвост из своего номера; номер короче шести знаков идёт целиком
    let twins = json!([
        { "userId": "cm4x1a2b3c", "displayName": "Анна" },
        { "userId": "cm5q-7r_8s9t", "displayName": "АННА" },
        { "userId": "z9", "displayName": "анна" },
    ]);
    assert_eq!(folder_of("cm4x1a2b3c", twins.clone()), "Анна");
    assert_eq!(folder_of("cm5q-7r_8s9t", twins.clone()), "АННА cm5q7r");
    assert_eq!(folder_of("z9", twins), "анна z9");
    // папка, названная в файле, занята тем, кто стоит раньше: подбирается заново
    let clash = json!([
        { "userId": "u1", "displayName": "Анна", "folder": "Общая" },
        { "userId": "u2abcdef", "displayName": "Борис", "folder": "общая" },
    ]);
    assert_eq!(folder_of("u2abcdef", clash), "Борис");
    // папка с путём наружу папкой ученика не становится
    let sneaky = json!([{ "userId": "u1", "displayName": "Анна", "folder": "..\\..\\Windows" }]);
    assert_eq!(folder_of("u1", sneaky), "_.._Windows");
    let dots = json!([{ "userId": "u1", "displayName": "Анна", "folder": ".." }]);
    assert_eq!(folder_of("u1", dots), "Анна");
    // управляющие знаки в имени — пробелы; длинное имя обрезано
    let long = json!([{ "userId": "u1", "displayName": format!("Анна\n\tПетрова {}", "я".repeat(100)) }]);
    let student = parse_account(&account("u1", "select", long)).unwrap().unwrap();
    assert!(student.display_name.starts_with("Анна Петрова яяя"));
    assert_eq!(student.display_name.chars().count(), 80);
    assert_eq!(student.folder.chars().count(), 60);

    // профили с негодным номером и повторы пропускаются
    let odd = json!([
        { "userId": "../x", "displayName": "Чужой" },
        { "displayName": "Без номера" },
        "строка",
        { "userId": "u1", "displayName": "Первый" },
        { "userId": "u1", "displayName": "Второй" },
    ]);
    let student = parse_account(&account("u1", "select", odd.clone()))
        .unwrap()
        .unwrap();
    assert_eq!(student.display_name, "Первый");
    assert_eq!(parse_account(&account("../x", "select", odd)).unwrap(), None);
    // повтор папку не занимает: следующий ученик с тем же именем получает её целиком
    let repeated = json!([
        { "userId": "u1", "displayName": "Первый" },
        { "userId": "u1", "displayName": "Второй" },
        { "userId": "u2abcdef", "displayName": "Второй" },
    ]);
    assert_eq!(folder_of("u2abcdef", repeated), "Второй");
}

#[test]
fn the_account_install_and_config_are_read_from_the_data_folder() {
    let data = scratch("read");
    // MixPilot ещё не запускали: никто не вошёл, номера установки нет, настройки по умолчанию
    assert_eq!(read_account(&data).unwrap(), None);
    assert_eq!(read_install(&data), None);
    let config = read_config(&data, &no_env).unwrap();
    assert_eq!(
        (config.teacher_pin, config.students_dir),
        (None, data.join("students"))
    );

    std::fs::create_dir_all(data.join("account")).unwrap();
    std::fs::write(data.join("account/account.json"), ACCOUNT).unwrap();
    // токен лежит рядом; редактор его не читает и не трогает
    std::fs::write(data.join("account/cm4x1a2b3c.token"), "секрет").unwrap();
    assert_eq!(read_account(&data).unwrap().unwrap().display_name, "Анна Петрова");

    std::fs::write(
        data.join("install.json"),
        "\u{feff}{ \"v\": 1, \"id\": \"3F2A6C1E-8F0B-4D57-9A3E-0C1D2E3F4A5B\", \"createdAt\": \"2026-11-28T19:00:00.000Z\" }",
    )
    .unwrap();
    assert_eq!(
        read_install(&data).as_deref(),
        Some("3f2a6c1e-8f0b-4d57-9a3e-0c1d2e3f4a5b")
    );
    assert_eq!(parse_install(r#"{"v":1,"id":"не номер"}"#), None);
    assert_eq!(parse_install(r#"{"v":1}"#), None);
    assert_eq!(parse_install("не JSON"), None);

    std::fs::write(
        data.join("config.json"),
        "\u{feff}{ \"mode\": \"editor\", \"teacherPin\": 2580, \"studentsDir\": \"..\\\\Ученики\" }",
    )
    .unwrap();
    let config = read_config(&data, &no_env).unwrap();
    assert_eq!(config.teacher_pin.as_deref(), Some("2580"));
    assert_eq!(config.students_dir, data.join("..\\Ученики"));
    // испорченные настройки — ошибка: иначе PIN преподавателя молча пропал бы
    std::fs::write(data.join("config.json"), "{ \"teacherPin\": ").unwrap();
    assert!(read_config(&data, &no_env)
        .unwrap_err()
        .starts_with("config.json не читается: "));
    std::fs::write(data.join("account/account.json"), "[]").unwrap();
    assert!(read_account(&data).is_err());
    std::fs::remove_dir_all(&data).unwrap();
}

#[test]
fn the_teacher_pin_and_students_folder_follow_the_app_rules() {
    let data = Path::new("/data/MixPilot");
    let pin = |text: &str| parse_config(data, Some(text), &no_env).map(|config| config.teacher_pin);
    assert_eq!(
        pin(r#"{"teacherPin":"  12 34 "}"#).unwrap().as_deref(),
        Some("12 34")
    );
    assert_eq!(pin(r#"{"teacherPin":1234}"#).unwrap().as_deref(), Some("1234"));
    assert_eq!(pin(r#"{"teacherPin":1234.0}"#).unwrap().as_deref(), Some("1234"));
    assert_eq!(pin(r#"{"teacherPin":""}"#).unwrap(), None);
    assert_eq!(pin(r#"{"teacherPin":"   "}"#).unwrap(), None);
    assert_eq!(pin(r#"{"teacherPin":null}"#).unwrap(), None);
    assert_eq!(pin("{}").unwrap(), None);
    assert_eq!(
        pin(r#"{"teacherPin":true}"#).unwrap_err(),
        "config.json: teacherPin должен быть строкой или числом"
    );

    // переменные окружения действуют поверх файла, пустой PIN в них — «без PIN»
    let env = |name: &str| match name {
        "MIXPILOT_TEACHER_PIN" => Some(" 777 ".to_string()),
        "MIXPILOT_STUDENTS" => Some("/mnt/students".to_string()),
        _ => None,
    };
    let config = parse_config(data, Some(r#"{"teacherPin":"1","studentsDir":"s"}"#), &env).unwrap();
    // путь из переменной считается от текущей папки, если он не полный (в Windows «/mnt» — путь без диска)
    let named = std::path::absolute("/mnt/students").unwrap();
    assert_eq!(
        (config.teacher_pin.as_deref(), config.students_dir),
        (Some("777"), named)
    );
    let unset = |name: &str| (name == "MIXPILOT_TEACHER_PIN").then(String::new);
    let config = parse_config(
        data,
        Some(r#"{"teacherPin":"1","studentsDir":"/abs/students"}"#),
        &unset,
    )
    .unwrap();
    assert_eq!(
        (config.teacher_pin, config.students_dir.as_path()),
        (None, Path::new("/abs/students"))
    );
    // папка учеников в файле считается от папки с настройками
    let config = parse_config(data, Some(r#"{"studentsDir":"my/students"}"#), &no_env).unwrap();
    assert_eq!(config.students_dir, Path::new("/data/MixPilot/my/students"));
    let config = parse_config(data, None, &no_env).unwrap();
    assert_eq!(config.students_dir, Path::new("/data/MixPilot/students"));
}

#[test]
fn the_data_folder_is_found_like_the_app_finds_it() {
    let root = scratch("root");
    let program = root.join("MixPilot/tools/editor");
    std::fs::create_dir_all(&program).unwrap();
    // редактор запущен сам по себе: папки данных нет
    assert_eq!(find_data_root(None, &no_env, Some(&program)), None);
    assert_eq!(find_data_root(None, &no_env, None), None);

    // установщик кладёт MixPilot.data рядом с MixPilot.cmd, редактор лежит двумя папками глубже
    std::fs::write(
        root.join("MixPilot/MixPilot.data"),
        "\u{feff}%ProgramData%\\MixPilot\r\n",
    )
    .unwrap();
    let env = |name: &str| match name {
        "ProgramData" => Some("C:\\ProgramData".to_string()),
        _ => None,
    };
    assert_eq!(
        find_data_root(None, &env, Some(&program)),
        Some(PathBuf::from("C:\\ProgramData\\MixPilot"))
    );
    // пустой файл ничего не называет
    std::fs::write(root.join("MixPilot/tools/MixPilot.data"), "  \n").unwrap();
    assert_eq!(
        find_data_root(None, &env, Some(&program)),
        Some(PathBuf::from("C:\\ProgramData\\MixPilot"))
    );
    // переменная окружения главнее файла, ключ запуска главнее переменной
    let with_var = |name: &str| match name {
        "MIXPILOT_DATA" => Some(" %ProgramData%\\Другая ".to_string()),
        other => env(other),
    };
    assert_eq!(
        find_data_root(None, &with_var, Some(&program)),
        Some(PathBuf::from("C:\\ProgramData\\Другая"))
    );
    assert_eq!(
        find_data_root(Some(Path::new("/explicit")), &with_var, Some(&program)),
        Some(PathBuf::from("/explicit"))
    );
    std::fs::remove_dir_all(&root).unwrap();
}

/// Урок пройден: два шага сделаны, готовый файл собран, тест отвечен.
fn passed() -> Class {
    let mut class = Class::new(Regime::Learn);
    class.answer_step(&[Some(0)]).unwrap();
    class.pass(60.0);
    class.next().unwrap();
    class.run.set_reference(Some(teacher_project()), Some(measure()));
    class.run.set_material_measure(Some(measure()));
    class.solve_cut();
    class.next().unwrap();
    class.check(Some(measure()));
    class.pass(30.0);
    class.next().unwrap();
    class
}

const RESULT_ID: &str = "5D1C2B3A-4F5E-4A6B-8C7D-9E0F1A2B3C4D";
const INSTALL_ID: &str = "3f2a6c1e-8f0b-4d57-9a3e-0c1d2e3f4a5b";

fn context(seq: u32) -> ResultContext<'static> {
    ResultContext {
        id: RESULT_ID,
        seq,
        install_id: INSTALL_ID,
        app_version: "0.1.0-alpha.1",
        identity: "fresh",
        lesson_rev: "0123456789abcdef",
        finished_ms: common::START_MS + 92_000,
    }
}

#[test]
fn the_result_record_is_what_mchat_expects() {
    let class = passed();
    let summary = report::summary(&class.run);
    let record = result_record(&summary, &context(1)).unwrap();

    let mut keys: Vec<&str> = record.as_object().unwrap().keys().map(String::as_str).collect();
    keys.sort_unstable();
    assert_eq!(
        keys,
        [
            "app",
            "counts",
            "course",
            "finished",
            "finishedAt",
            "id",
            "identity",
            "installId",
            "lesson",
            "mode",
            "regime",
            "schema",
            "seq",
            "setup",
            "startedAt",
            "summary",
            "v",
        ]
    );
    assert_eq!(record["schema"], "mixpilot.result");
    assert_eq!(record["v"], 1);
    assert_eq!(
        record["id"], "5d1c2b3a-4f5e-4a6b-8c7d-9e0f1a2b3c4d",
        "номер итога — строчными"
    );
    assert_eq!(record["seq"], 1);
    assert_eq!(record["installId"], INSTALL_ID);
    assert_eq!(
        record["app"],
        json!({ "name": "mixpilot-editor", "version": "0.1.0-alpha.1" })
    );
    assert_eq!(record["identity"], "fresh");
    assert_eq!(
        (record["course"].as_str(), record["setup"].as_str()),
        (Some("editor"), Some("editor"))
    );
    assert_eq!(
        record["lesson"],
        json!({ "id": "probe-cut-01", "title": "Пробный монтаж", "module": "Проба", "rev": "0123456789abcdef" })
    );
    assert_eq!(
        (record["mode"].as_str(), record["regime"].as_str()),
        (Some("editor"), Some("learn"))
    );
    assert_eq!(record["startedAt"], "2026-11-28T12:05:00.000Z");
    assert_eq!(record["finishedAt"], "2026-11-28T12:06:32.000Z");
    assert_eq!(record["finished"], true);
    assert_eq!(record["counts"], summary["counts"]);
    assert_eq!(record["counts"]["total"], 26);

    // сводка идёт без имени ученика и без путей этого компьютера, остальное как есть
    let public = record["summary"].as_object().unwrap();
    assert!(!public.contains_key("student"));
    assert_eq!(public["result"]["file"], "probe-cut-01_попытка-1.wav");
    assert_eq!(public["result"]["measure"], summary["result"]["measure"]);
    assert_eq!(public.len(), summary.as_object().unwrap().len() - 1);
    for key in [
        "checks",
        "steps",
        "quiz",
        "stepQuiz",
        "unchecked",
        "completed",
        "reference",
        "target",
    ] {
        assert_eq!(public[key], summary[key], "{key}");
    }
    let text = record.to_string();
    assert!(!text.contains("Иван Петров"), "имени ученика в итоге нет");
    assert!(!text.contains(WORK_DIR), "путей этого компьютера в итоге нет");
    assert!(
        summary.to_string().contains(WORK_DIR),
        "а в сводке на диске они есть"
    );

    // выбран из списка; урок без модуля; неизвестная пометка входа не становится «fresh»
    let mut bare = summary.clone();
    bare["module"] = json!("");
    bare["result"] = Value::Null;
    let record = result_record(
        &bare,
        &ResultContext {
            identity: "select",
            lesson_rev: " ",
            app_version: " ",
            ..context(2)
        },
    )
    .unwrap();
    assert_eq!(record["identity"], "remembered");
    assert_eq!(
        (&record["lesson"]["module"], &record["lesson"]["rev"]),
        (&Value::Null, &Value::Null)
    );
    assert_eq!(record["app"]["version"], "?");
    assert_eq!(
        (record["seq"].as_u64(), &record["summary"]["result"]),
        (Some(2), &Value::Null)
    );

    // урок брошен
    let mut class = Class::new(Regime::Practice);
    class.finish("урок закрыт");
    let record = result_record(&report::summary(&class.run), &context(1)).unwrap();
    assert_eq!(
        (record["finished"].as_bool(), record["regime"].as_str()),
        (Some(false), Some("practice"))
    );
    assert_eq!(
        record["counts"],
        json!({ "ok": 1, "fail": 0, "warn": 0, "skipped": 25, "total": 26 })
    );
}

#[test]
fn a_record_that_cannot_be_trusted_is_not_built() {
    let class = passed();
    let summary = report::summary(&class.run);
    let refused = |ctx: ResultContext| result_record(&summary, &ctx).unwrap_err();
    assert_eq!(
        refused(ResultContext {
            id: "не номер",
            ..context(1)
        }),
        "итог урока: номер итога должен быть UUID"
    );
    assert_eq!(refused(context(0)), "итог урока: записи нумеруются с единицы");
    assert_eq!(
        refused(ResultContext {
            install_id: "  ",
            ..context(1)
        }),
        "итог урока: нет номера установки MixPilot"
    );
    assert_eq!(
        result_record(&json!([]), &context(1)).unwrap_err(),
        "итог урока: сводка не читается"
    );
    assert_eq!(
        result_record(&json!({ "counts": {} }), &context(1)).unwrap_err(),
        "итог урока: в сводке нет урока"
    );
    assert_eq!(
        result_record(&json!({ "lesson": "x" }), &context(1)).unwrap_err(),
        "итог урока: в сводке нет счёта проверок"
    );
    // счёт с мусором читается нулями, а не роняет запись
    let odd = json!({ "lesson": "x", "counts": { "ok": 2.4, "fail": -1, "warn": "три" } });
    let record = result_record(&odd, &context(1)).unwrap();
    assert_eq!(
        record["counts"],
        json!({ "ok": 2, "fail": 0, "warn": 0, "skipped": 0, "total": 0 })
    );
    assert_eq!(
        (record["lesson"]["title"].as_str(), record["finished"].as_bool()),
        (Some("x"), Some(false))
    );
    assert_eq!(
        (&record["startedAt"], &record["regime"]),
        (&Value::Null, &Value::Null)
    );
}

#[test]
fn the_result_is_put_into_the_outbox_whole() {
    let data = scratch("outbox");
    let class = passed();
    let summary = report::summary(&class.run);
    let record = result_record(&summary, &context(1)).unwrap();
    let item = outbox_item(
        &record,
        "cm4x1a2b3c",
        "0b7c1f0e-6a54-4c0e-9d0a-2f3b8a1c9e77",
        common::START_MS + 93_500,
    )
    .unwrap();
    assert_eq!(
        item,
        json!({
            "v": 1,
            "id": "0b7c1f0e-6a54-4c0e-9d0a-2f3b8a1c9e77",
            "kind": "result",
            "createdAt": "2026-11-28T12:06:33.500Z",
            "userId": "cm4x1a2b3c",
            "method": "PUT",
            "path": "/api/mixpilot/v1/results/5d1c2b3a-4f5e-4a6b-8c7d-9e0f1a2b3c4d",
            "body": record,
            "files": [],
        })
    );
    // папки очереди ещё нет: она создаётся
    let file = enqueue(&data, &item).unwrap();
    assert_eq!(
        file,
        data.join("outbox/0b7c1f0e-6a54-4c0e-9d0a-2f3b8a1c9e77.json")
    );
    let stored: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    assert_eq!(stored, item);
    let names = |dir: &Path| -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    };
    assert_eq!(
        names(&data.join("outbox")),
        ["0b7c1f0e-6a54-4c0e-9d0a-2f3b8a1c9e77.json"],
        "временных файлов не осталось"
    );

    // негодное в очередь не кладётся
    let refused = |user: &str, id: &str| outbox_item(&record, user, id, 0).unwrap_err();
    assert_eq!(
        refused("имя ученика", "0b7c1f0e"),
        "очередь отправки: номер ученика в MChat не годится"
    );
    assert_eq!(
        refused("cm4x1a2b3c", "../../x"),
        "очередь отправки: номер элемента — от 8 до 64 латинских букв, цифр, «-» и «_»"
    );
    assert_eq!(
        refused("cm4x1a2b3c", "short"),
        refused("cm4x1a2b3c", "-leading-dash")
    );
    assert_eq!(
        outbox_item(&json!({ "id": 5 }), "cm4x1a2b3c", "0b7c1f0e", 0).unwrap_err(),
        "очередь отправки: у итога нет номера"
    );
    assert_eq!(
        enqueue(&data, &json!({ "id": "..\\..\\evil" })).unwrap_err(),
        "очередь отправки: номер элемента не годится для имени файла"
    );
    assert_eq!(
        enqueue(&data, &json!({})).unwrap_err(),
        "очередь отправки: у элемента нет номера"
    );
    assert_eq!(names(&data.join("outbox")).len(), 1);

    // занятие целиком: итог после урока и ещё раз после теста — тот же номер итога, запись 2, новый элемент
    let sender = Sender {
        data: data.clone(),
        user_id: "cm4x1a2b3c".into(),
        identity: "remembered",
        install_id: INSTALL_ID.into(),
        app_version: "0.1.0-alpha.1".into(),
    };
    let mut class = passed();
    let mut track = ResultTrack::new();
    assert_eq!(track.seq, 0);
    let finished = class.run.finished_ms();
    let first = sender
        .send(
            &report::summary(&class.run),
            "0123456789abcdef",
            finished,
            &mut track,
            finished + 400,
        )
        .unwrap();
    class.answer(&[Some(0), Some(0)]).unwrap();
    let second = sender
        .send(
            &report::summary(&class.run),
            "0123456789abcdef",
            finished,
            &mut track,
            finished + 45_000,
        )
        .unwrap();
    assert_eq!(track.seq, 2);
    assert_ne!(first, second);
    let read =
        |file: &Path| -> Value { serde_json::from_str(&std::fs::read_to_string(file).unwrap()).unwrap() };
    let (first, second) = (read(&first), read(&second));
    assert_eq!(first["body"]["id"], track.id.as_str());
    assert_eq!(second["body"]["id"], track.id.as_str());
    assert_eq!(
        (first["body"]["seq"].as_u64(), second["body"]["seq"].as_u64()),
        (Some(1), Some(2))
    );
    assert_eq!(first["path"], second["path"]);
    assert_ne!(first["id"], second["id"]);
    assert_eq!(first["body"]["identity"], "remembered");
    assert_eq!(first["body"]["summary"]["quiz"]["answered"], false);
    assert_eq!(second["body"]["summary"]["quiz"]["correct"], 2);
    assert_eq!(first["body"]["finishedAt"], second["body"]["finishedAt"]);
    assert_eq!(names(&data.join("outbox")).len(), 3);

    // номер установки потерялся (MixPilot не запускали): итог не уходит, номер записи не тратится
    let lost = Sender {
        install_id: String::new(),
        ..sender
    };
    let error = lost
        .send(
            &report::summary(&class.run),
            "0123456789abcdef",
            finished,
            &mut track,
            finished,
        )
        .unwrap_err();
    assert_eq!(error, "итог урока: нет номера установки MixPilot");
    assert_eq!(track.seq, 2);
    assert_eq!(names(&data.join("outbox")).len(), 3);
    std::fs::remove_dir_all(&data).unwrap();
}
