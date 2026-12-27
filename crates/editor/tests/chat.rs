//! Чат с ИИ без окна: от просьбы до нарезанной ленты, правки словами, остановка и память. ИИ в
//! проверках играет сценарий, а услышанное называет тест.

mod common;

use common::site::{cut, last_back, plan, planned, talks, tracks_of, Step, Talks};
use common::{deaf_player, editor, scratch, secs, wait};
use mixpilot_assistant::cut::REMOVED;
use mixpilot_editor::autosave::Autosave;
use mixpilot_editor::chat::{Act, Busy, Chat};
use mixpilot_editor::editor::Editor;
use mixpilot_mchat::ears::Ears;
use serde_json::json;
use std::sync::atomic::Ordering::SeqCst;
use std::sync::Arc;
use std::time::Duration;

#[test]
fn a_wish_becomes_a_plan_and_tracks() {
    let (mut editor, _card) = editor();
    let mut talks = planned("chat-plan", &mut editor);
    assert_eq!(
        talks.shown(),
        [
            "Вы: Нарежь служение",
            "ИИ: Слушаю запись.",
            "· Запись послушана: 03:50, 155 слов",
            "[план]",
            "ИИ: Вот план. Делать?",
        ]
    );
    // первый шаг: ИИ видит ленту, но не путь к файлу
    let first = talks.site.asked.lock().unwrap()[0].clone();
    let state = first["messages"][0]["state"].as_str().unwrap();
    assert!(
        state.contains("Дорожка 1 «Запись»: Запись.wav, с 00:00 до 03:50."),
        "{state}"
    );
    assert!(state.contains("Запись ещё не послушана."), "{state}");
    assert!(
        !state.contains("Данные") && !state.contains(&*talks.dir.to_string_lossy()),
        "{state}"
    );
    // второй шаг: расшифровка по строкам, третий — план, каким его поняла программа
    let second = talks.site.asked.lock().unwrap()[1].clone();
    let heard = second["messages"].as_array().unwrap().last().unwrap()["text"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(
        heard.starts_with("Запись послушана: длина 03:50, строк"),
        "{heard}"
    );
    assert!(heard.contains("Добрый день, дорогие друзья."), "{heard}");
    let result = &talks.results()[0];
    assert!(
        result.starts_with("План показан человеку: 4 номера.\n1. Ведущий"),
        "{result}"
    );
    assert!(!result.contains("Посмотри"), "{result}");
    // пока человек не сказал «да», лента прежняя
    let card = talks.chat.card().expect("карточка плана").clone();
    assert_eq!(
        (card.rows.len(), card.cut, card.album.as_str()),
        (4, false, "Служение 1 января 2026")
    );
    assert_eq!(tracks_of(&editor), ["Запись"]);
    assert!((talks.chat.cents() - 4.5).abs() < 1e-9);

    talks.act(&mut editor, Act::Cut);
    assert_eq!(
        tracks_of(&editor),
        ["01 Ведущий", "02 Общее пение", "03 Хор", "04 Слово", REMOVED]
    );
    assert!(editor.project().tracks[4].mute);
    assert!(talks.chat.card().unwrap().cut);
    let shown = talks.shown();
    assert_eq!(
        shown[shown.len() - 2..],
        [
            "· Нарезано: 4 номера, каждый на своей дорожке. Остальное — на дорожке «Убрано»".to_string(),
            "[план]".to_string()
        ]
    );
    assert_eq!(
        talks.site.noted("chat.cut"),
        [json!({ "numbers": 4, "seconds": 230.0 })]
    );

    // одна отмена возвращает всё, и план остаётся
    let back = last_back(&talks.chat);
    assert!(talks.chat.can_go_back(&editor, back));
    talks.act(&mut editor, Act::Back(back));
    assert_eq!(tracks_of(&editor), ["Запись"]);
    assert!(!talks.chat.card().unwrap().cut);
    assert!(!talks.chat.can_go_back(&editor, back));
}

#[test]
fn words_change_what_is_cut() {
    let (mut editor, _card) = editor();
    let mut talks = cut("chat-edit", &mut editor);
    // человек сам подвинул край хора: правка словами этого не теряет
    let choir = editor.project().tracks[2].items[0].clone();
    let to = choir.pos + secs(1.5);
    assert!(editor
        .apply(mixpilot_editor_core::Action::TrimStart { item: choir.id, to })
        .is_some());

    talks.site.will([
        Step::Ask(
            "",
            vec![(
                "edit_plan",
                json!({ "changes": [
            { "do": "remove", "number": 1 },
            { "do": "set", "number": 2, "title": "Первый снег" },
        ] }),
            )],
        ),
        Step::Say("Ведущего убрал, песню переименовал."),
    ]);
    talks.say(&mut editor, "Ведущего убери, а песня называется «Первый снег»");
    assert_eq!(
        tracks_of(&editor),
        ["01 Общее пение", "02 Хор", "03 Слово", REMOVED]
    );
    assert_eq!(editor.project().tracks[1].items[0].pos, to);
    let rows = talks.chat.card().unwrap().rows.clone();
    assert_eq!(rows[0].title, "Первый снег");
    // сведения о ленте: план и правка рукой видны ИИ
    let record = talks.site.last_asked();
    let states: Vec<&str> = record["messages"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|m| m["state"].as_str())
        .collect();
    assert_eq!(
        states.len(),
        1,
        "сведения о ленте уходят только с последней репликой"
    );
    assert!(states[0].contains("План (лежит на ленте):"), "{}", states[0]);
    // расшифровка второй раз не уходит
    let text = record.to_string();
    assert!(
        !text.contains("Добрый день, дорогие друзья") && text.contains("Здесь была расшифровка"),
        "{text}"
    );

    // отменяется правка, потом рука человека — своим Ctrl+Z, а «undo» чата её не трогает
    let back = last_back(&talks.chat);
    talks.act(&mut editor, Act::Back(back));
    assert_eq!(tracks_of(&editor).len(), 5);
    talks.site.will([
        Step::Ask("", vec![("undo", json!({}))]),
        Step::Say("Последним правили вы."),
    ]);
    talks.say(&mut editor, "Отмени");
    let result = &talks.results()[0];
    assert!(
        result.starts_with("Ошибка: последнее изменение на ленте человек сделал сам"),
        "{result}"
    );
}

#[test]
fn a_performer_does_not_touch_the_tape() {
    let (mut editor, _card) = editor();
    let mut talks = cut("chat-performer", &mut editor);
    let serial = editor.session().serial();
    talks.site.will([
        Step::Ask(
            "",
            vec![(
                "edit_plan",
                json!({ "changes": [
            { "do": "set", "number": 4, "performer": "Гость" },
        ] }),
            )],
        ),
        Step::Say("Записал."),
    ]);
    talks.say(&mut editor, "Проповедовал гость");
    assert_eq!(editor.session().serial(), serial);
    let card = talks.chat.card().unwrap();
    assert_eq!((card.rows[3].performer.as_str(), card.cut), ("Гость", true));
}

#[test]
fn a_wrong_wish_is_explained_to_the_ai() {
    let (mut editor, _card) = editor();
    let mut talks = talks("chat-wrong", &mut editor);
    talks.site.will([
        Step::Ask(
            "",
            vec![
                ("apply_plan", json!({})),
                ("propose_plan", json!({ "numbers": [] })),
                ("make_files", json!({})),
                ("listen_recording", json!({ "track": 7 })),
                ("sing", json!({})),
            ],
        ),
        Step::Say("Сначала послушаю."),
    ]);
    talks.say(&mut editor, "Сделай");
    let results = talks.results();
    assert_eq!(results.len(), 5);
    assert!(
        results.iter().all(|text| text.starts_with("Ошибка: ")),
        "{results:#?}"
    );
    assert!(results[3].contains("дорожки 7 нет, всего их 1"), "{}", results[3]);
    assert_eq!(tracks_of(&editor), ["Запись"]);
}

#[test]
fn a_person_can_stop_the_ai_and_the_listening() {
    let (mut editor, _card) = editor();
    let mut talks = talks("chat-stop", &mut editor);
    talks.site.will([Step::Hang("Думаю над этим")]);
    talks.chat.tick(&mut editor);
    talks.chat.act(&mut editor, Act::Say("Нарежь служение".into()));
    talks.wait(
        &mut editor,
        |busy| matches!(busy, Some(Busy::Thinking { text, .. }) if text == "Думаю над этим"),
    );
    talks.act(&mut editor, Act::Stop);
    assert_eq!(
        talks.shown(),
        ["Вы: Нарежь служение", "ИИ: Думаю над этим…", "· Остановлено"]
    );

    // остановлено прослушивание: просьба получает ответ, иначе сайт не примет разговор
    talks.site.slow.store(true, SeqCst);
    talks.site.will([Step::Ask(
        "",
        vec![("listen_recording", json!({})), ("undo", json!({}))],
    )]);
    talks.chat.act(&mut editor, Act::Say("Слушай".into()));
    talks.wait(&mut editor, |busy| {
        matches!(busy, Some(Busy::Listening(hears)) if hears.words == "споём первую песню" && hears.share() == 0.5)
    });
    talks.act(&mut editor, Act::Stop);
    talks.site.slow.store(false, SeqCst);
    talks.site.will([Step::Say("Хорошо.")]);
    talks.say(&mut editor, "Подожди");
    let record = talks.site.last_asked();
    let messages = record["messages"].as_array().unwrap();
    let stopped: Vec<&str> = messages
        .iter()
        .filter(|m| m["role"] == "tool")
        .map(|m| m["text"].as_str().unwrap())
        .collect();
    assert_eq!(stopped, ["Человек остановил это."; 2]);
    assert_eq!(messages.last().unwrap()["text"], "Подожди");
}

#[test]
fn ears_are_downloaded_only_with_consent() {
    let (mut editor, _card) = editor();
    let mut talks = talks("chat-ears", &mut editor);
    talks.site.set_ears(Ears {
        need: 243_000_000,
        ..Ears::default()
    });
    talks.site.will([
        Step::Ask("", vec![("listen_recording", json!({}))]),
        Step::Say("Без слуха не смогу."),
    ]);
    talks.chat.tick(&mut editor);
    talks.chat.act(&mut editor, Act::Say("Нарежь".into()));
    talks.wait(
        &mut editor,
        |busy| matches!(busy, Some(Busy::Ears(ears)) if ears.need == 243_000_000),
    );
    talks.act(&mut editor, Act::NotNow);
    assert!(talks.results()[0].starts_with("Человек пока не хочет скачивать слух."));
    assert!(talks.site.listened.lock().unwrap().is_empty());

    // согласился: после закачки запись слушается сама
    talks.site.will([
        Step::Ask("", vec![("listen_recording", json!({}))]),
        Step::Say("Послушал."),
    ]);
    talks.chat.act(&mut editor, Act::Say("Нарежь".into()));
    talks.wait(&mut editor, |busy| matches!(busy, Some(Busy::Ears(_))));
    talks.act(&mut editor, Act::Download);
    assert_eq!(
        talks.site.listened.lock().unwrap().as_slice(),
        std::slice::from_ref(&talks.wav)
    );
    assert_eq!(talks.shown().last().unwrap(), "ИИ: Послушал.");
}

#[test]
fn an_answer_that_did_not_come_is_asked_again() {
    let (mut editor, _card) = editor();
    let mut talks = talks("chat-again", &mut editor);
    talks.site.will([Step::Fail("Нет связи с сайтом MChat.")]);
    talks.say(&mut editor, "Привет");
    assert_eq!(talks.shown(), ["Вы: Привет", "! Нет связи с сайтом MChat."]);
    assert_eq!(
        talks.site.noted("chat.failed"),
        [json!({ "why": "Нет связи с сайтом MChat." })]
    );
    assert!(talks.chat.can_ask_again());
    talks.site.will([Step::Say("Здравствуйте!")]);
    talks.act(&mut editor, Act::Again);
    assert_eq!(talks.shown(), ["Вы: Привет", "ИИ: Здравствуйте!"]);
    assert!(!talks.chat.can_ask_again());
}

#[test]
fn an_ai_going_in_circles_is_stopped() {
    let (mut editor, _card) = editor();
    let mut talks = talks("chat-circle", &mut editor);
    talks
        .site
        .will((0..24).map(|_| Step::Ask("", vec![("undo", json!({}))])));
    talks.say(&mut editor, "Сделай");
    assert!(talks.shown().last().unwrap().starts_with("! ИИ не справился"));
    assert_eq!(talks.site.asked.lock().unwrap().len(), 24);
    assert!(!talks.chat.can_ask_again() || talks.chat.busy().is_none());
}

#[test]
fn the_talk_comes_back_with_the_project() {
    let (mut editor, _card) = editor();
    let mut talks = cut("chat-back", &mut editor);
    let file = talks.dir.join("Служение.mixproj");
    assert!(editor.save_as(&file));
    talks.settle(&mut editor);
    let beside = talks.dir.join("Расшифровка");
    let kept = std::fs::read_to_string(beside.join("Служение.chat.json")).expect("разговор рядом с проектом");
    assert!(!kept.contains("\"raw\":[{"), "размышления ИИ в файл не пишутся");
    let heard = std::fs::read_dir(&beside).unwrap().count();
    assert_eq!(heard, 2, "рядом с проектом разговор и услышанное");
    let (shown, card) = (talks.shown(), talks.chat.card().cloned());

    // другой запуск программы, а данные Studio стёрты: всё, что нужно, лежит у проекта
    let site = talks.site.clone();
    let dir = talks.dir.clone();
    drop(talks);
    std::fs::remove_dir_all(dir.join("Данные")).unwrap();
    let mut editor = Editor::new(deaf_player());
    assert!(editor.open_project(&file));
    wait(&mut editor, "проект открылся", |editor| {
        editor.session().file().is_some()
    });
    let chat = Chat::new(site.clone(), Arc::new(|| ()));
    let mut talks = Talks {
        site,
        chat,
        dir: dir.clone(),
        wav: dir.join("Запись.wav"),
    };
    talks.settle(&mut editor);
    assert_eq!(talks.shown(), shown);
    assert_eq!(talks.chat.card().cloned(), card);
    talks.site.will([
        Step::Ask(
            "",
            vec![(
                "edit_plan",
                json!({ "changes": [{ "do": "merge", "numbers": [2, 3] }] }),
            )],
        ),
        Step::Say("Склеил."),
    ]);
    talks.say(&mut editor, "Склей песню и хор");
    assert_eq!(tracks_of(&editor).len(), 4, "{:?}", talks.results());
    assert_eq!(
        talks.site.listened.lock().unwrap().len(),
        1,
        "второй раз запись не слушали"
    );
}

#[test]
fn a_talk_about_an_unsaved_project_survives_a_crash() {
    let copies = scratch("chat-crash-copies");
    // разговор о проекте, который закрыли и не сохранили: копии уже нет, и он уходит следом
    std::fs::write(copies.join("1-1.mixproj.chat"), "{}").unwrap();
    let (mut editor, _card) = editor();
    editor.set_autosave(Autosave::new(Some(copies.clone()), Duration::ZERO));
    let mut talks = planned("chat-crash", &mut editor);
    assert!(!copies.join("1-1.mixproj.chat").exists());
    let (shown, card) = (talks.shown(), talks.chat.card().cloned());
    let site = talks.site.clone();
    talks.until(
        &mut editor,
        "разговор записан рядом с копией",
        |editor| {
            let copy = editor
                .autosave()
                .copy()
                .map(|copy| copy.to_string_lossy().into_owned());
            copy.is_some_and(|copy| {
                let kept = std::fs::read_to_string(format!("{copy}.chat"));
                kept.is_ok_and(|kept| kept.contains("Вот план. Делать?"))
            })
        },
    );
    let (dir, wav) = (talks.dir.clone(), talks.wav.clone());
    drop(talks);
    // программа упала: копия и разговор остались
    drop(editor);

    let mut editor = Editor::new(deaf_player());
    editor.set_autosave(Autosave::new(Some(copies), Duration::ZERO));
    let leftover = editor.leftovers().remove(0);
    let chat = Chat::new(site.clone(), Arc::new(|| ()));
    let mut talks = Talks { site, chat, dir, wav };
    talks.settle(&mut editor);
    assert!(talks.shown().is_empty());
    assert!(editor.restore(&leftover));
    talks.settle(&mut editor);
    assert_eq!(talks.shown(), shown);
    assert_eq!(talks.chat.card().cloned(), card);
}

#[test]
fn a_fresh_talk_does_not_bring_the_old_one_back() {
    let (mut editor, _card) = editor();
    let mut talks = talks("chat-fresh", &mut editor);
    let file = talks.dir.join("Служение.mixproj");
    assert!(editor.save_as(&file));
    talks.site.will([Step::Say("Здравствуйте!")]);
    talks.say(&mut editor, "Привет");
    let beside = talks.dir.join("Расшифровка").join("Служение.chat.json");
    let kept = |word: &str| std::fs::read_to_string(&beside).is_ok_and(|kept| kept.contains(word));
    talks.until(&mut editor, "разговор записан", |_| {
        kept("Здравствуйте!")
    });
    talks.chat.act(&mut editor, Act::Fresh);
    talks.until(&mut editor, "записан пустой", |_| {
        !kept("Здравствуйте!")
    });
    editor.new_project();
    talks.settle(&mut editor);
    assert!(editor.open_project(&file));
    talks.settle(&mut editor);
    assert!(talks.shown().is_empty());
}

#[test]
fn another_project_is_another_talk() {
    let (mut editor, _card) = editor();
    let mut talks = planned("chat-other", &mut editor);
    editor.new_project();
    talks.settle(&mut editor);
    assert!(talks.shown().is_empty() && talks.chat.card().is_none());
    talks.site.will([Step::Say("Здравствуйте!")]);
    talks.say(&mut editor, "Привет");
    let record = talks.site.last_asked();
    assert_eq!(record["messages"].as_array().unwrap().len(), 1);
    assert!(record["messages"][0]["state"]
        .as_str()
        .unwrap()
        .contains("На ленте пусто"));
}

#[test]
fn a_recording_moved_by_hand_is_not_cut_blindly() {
    let (mut editor, _card) = editor();
    let mut talks = planned("chat-moved", &mut editor);
    let item = editor.project().tracks[0].items[0].id;
    assert!(editor
        .apply(mixpilot_editor_core::Action::TrimStart { item, to: secs(30.0) })
        .is_some());
    talks.act(&mut editor, Act::Cut);
    let shown = talks.shown();
    assert!(
        shown
            .last()
            .unwrap()
            .starts_with("! Дорожка с записью изменилась"),
        "{shown:#?}"
    );
    assert_eq!(tracks_of(&editor), ["Запись"]);
    // второй раз запись не слушают: слова известны, новая только карта
    let plan = {
        let mut plan = plan(&talks.site);
        plan["numbers"] = json!([{ "kind": "Хор", "title": "Утро наступает", "from_line": 1, "to_line": 2 }]);
        plan["removed"] = json!([]);
        plan
    };
    talks.site.will([
        Step::Ask("", vec![("listen_recording", json!({}))]),
        Step::Ask("", vec![("propose_plan", plan)]),
        Step::Say("Готово."),
    ]);
    talks.say(&mut editor, "Нарежь заново");
    assert_eq!(talks.site.listened.lock().unwrap().len(), 1);
    assert_eq!(talks.chat.card().unwrap().rows.len(), 1);
}

#[test]
fn the_site_knows_what_this_program_can_do() {
    let (mut editor, _card) = editor();
    let mut talks = talks("chat-record", &mut editor);
    talks.site.will([Step::Say("Здравствуйте!")]);
    talks.say(&mut editor, "Привет");
    let record = talks.site.last_asked();
    assert_eq!(record["schema"], "mixpilot.agent");
    assert_eq!(record["app"]["name"], "mixpilot-editor");
    assert_eq!(record["can"].as_array().unwrap().len(), 8);
    assert!(record["about"].as_str().unwrap().contains("MixPilot Studio"));
}
