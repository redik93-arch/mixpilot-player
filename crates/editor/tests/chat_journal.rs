//! Что чат пишет в журнал работы: просьбы, их цену и время, и всё, что поправлено после нарезки.

mod common;

use common::site::{cut, last_back, plan, planned, talks, Step, Talks};
use common::{deaf_player, editor, secs, wait};
use mixpilot_editor::chat::{Act, Busy, Chat};
use mixpilot_editor::editor::Editor;
use mixpilot_editor_core::{Action, ItemId, Time};
use mixpilot_mchat::ears::Ears;
use serde_json::{json, Value};
use std::sync::atomic::Ordering::SeqCst;
use std::sync::Arc;

/// Правка плана одной просьбой.
fn change(changes: Value) -> [Step; 2] {
    [
        Step::Ask("", vec![("edit_plan", json!({ "changes": changes }))]),
        Step::Say("Готово."),
    ]
}

/// Последнее, что записано о правках.
fn corrected(talks: &Talks) -> Value {
    let told = talks.site.noted("chat.corrected");
    told.last().cloned().expect("о правках ещё ничего не записано")
}

/// Элемент номера, который стоит на этой дорожке первым.
fn item(editor: &Editor, track: usize) -> (ItemId, Time, Time) {
    let item = &editor.project().tracks[track].items[0];
    (item.id, item.pos, item.end())
}

fn by_hand(editor: &mut Editor, action: Action) {
    assert!(editor.apply(action).is_some(), "{:?}", editor.notice());
}

/// Просьба без времени: оно каждый раз своё.
fn timeless(mut asked: Value) -> Value {
    for time in ["took", "ai", "first"] {
        let time = asked.as_object_mut().unwrap().remove(time);
        assert!(time.is_none_or(|time| time.as_f64().unwrap() >= 0.0));
    }
    asked
}

#[test]
fn a_wish_is_told_by_kinds_and_numbers() {
    let (mut editor, _card) = editor();
    let mut talks = planned("diary-wish", &mut editor);
    let asked = talks.site.noted("chat.asked");
    assert_eq!(asked.len(), 1);
    for time in ["took", "ai", "first"] {
        assert!(asked[0][time].is_f64(), "{time}: {}", asked[0]);
    }
    assert_eq!(
        timeless(asked[0].clone()),
        json!({ "did": ["listen", "plan"], "end": "done", "letters": 15, "steps": 3,
                "cents": 4.5, "model": "claude-test" })
    );

    // нарезали кнопкой: просьбы не было
    talks.act(&mut editor, Act::Cut);
    let cut = talks.site.noted("chat.cut").remove(0);
    assert_eq!(
        (&cut["numbers"], &cut["seconds"], &cut["kinds"]),
        (
            &json!(4),
            &json!(230.0),
            &json!({ "Ведущий": 1, "Общее пение": 1, "Хор": 1, "Слово": 1 })
        )
    );
    assert!(cut["took"].is_f64() && cut["cut"].as_str().unwrap().len() == 8);
    assert_eq!(talks.site.noted("chat.asked").len(), 1);

    // текст записывается, только когда это разрешено
    talks.site.words.store(true, SeqCst);
    talks.site.will(change(json!([
        { "do": "set", "number": 2, "title": "Первый снег", "end_shift": 2 },
    ])));
    talks.say(
        &mut editor,
        "  Песня называется «Первый снег», и добавь ей в конце 2 секунды ",
    );
    let asked = talks.site.noted("chat.asked").remove(1);
    assert_eq!(
        asked["text"],
        "Песня называется «Первый снег», и добавь ей в конце 2 секунды"
    );
    assert_eq!(asked["did"], json!(["edit.end", "edit.title"]));
    assert_eq!(asked["cut"], cut["cut"]);
    talks.site.will([Step::Say("Пожалуйста!")]);
    talks.say(&mut editor, "Спасибо");
    let asked = talks.site.noted("chat.asked").remove(2);
    assert_eq!(
        (&asked["did"], &asked["text"]),
        (&json!(["talk"]), &json!("Спасибо"))
    );
}

#[test]
fn a_wish_is_told_with_its_end() {
    let (mut editor, _card) = editor();
    let mut talks = talks("diary-ends", &mut editor);
    let last = |talks: &Talks| talks.site.noted("chat.asked").pop().unwrap();
    // ответа не было, спросили ещё раз
    talks.site.will([Step::Fail("Нет связи с сайтом MChat.")]);
    talks.say(&mut editor, "Привет");
    assert_eq!(
        timeless(last(&talks)),
        json!({ "did": ["talk"], "end": "failed", "letters": 6, "steps": 1, "cents": 0.0 })
    );
    talks.site.will([Step::Say("Здравствуйте!")]);
    talks.act(&mut editor, Act::Again);
    let again = last(&talks);
    assert_eq!(
        (&again["again"], &again["end"], &again["letters"]),
        (&json!(true), &json!("done"), &json!(6))
    );

    // ИИ ошибся, и программа отказала
    talks.site.will([
        Step::Ask("", vec![("apply_plan", json!({})), ("sing", json!({}))]),
        Step::Say("Сначала послушаю."),
    ]);
    talks.say(&mut editor, "Нарежь");
    let refused = last(&talks);
    assert_eq!(refused["did"], json!(["cut", "other"]));
    assert_eq!(refused["refused"], 2);
    assert!(
        refused["why"].as_str().unwrap().starts_with("плана ещё нет"),
        "{refused}"
    );

    // остановили на полуслове
    talks.site.will([Step::Hang("Думаю")]);
    talks.chat.act(&mut editor, Act::Say("Подумай".into()));
    talks.wait(
        &mut editor,
        |busy| matches!(busy, Some(Busy::Thinking { text, .. }) if text == "Думаю"),
    );
    talks.act(&mut editor, Act::Stop);
    assert_eq!(
        (&last(&talks)["end"], &last(&talks)["steps"]),
        (&json!("stopped"), &json!(1))
    );

    // ждали человека: такое время ничего не говорит о программе
    talks.site.set_ears(Ears::default());
    talks.site.will([
        Step::Ask("", vec![("listen_recording", json!({}))]),
        Step::Say("Без слуха не смогу."),
    ]);
    talks.chat.act(&mut editor, Act::Say("Послушай".into()));
    talks.wait(&mut editor, |busy| matches!(busy, Some(Busy::Ears(_))));
    talks.act(&mut editor, Act::NotNow);
    assert!(last(&talks)["took"].is_null() && last(&talks)["ai"].is_f64());

    // ходил по кругу
    talks
        .site
        .will((0..24).map(|_| Step::Ask("", vec![("undo", json!({}))])));
    talks.say(&mut editor, "Сделай");
    assert_eq!(
        (&last(&talks)["end"], &last(&talks)["steps"]),
        (&json!("failed"), &json!(24))
    );

    // закрыли проект, не дождавшись ответа
    talks.site.will([Step::Hang("Думаю")]);
    talks.chat.act(&mut editor, Act::Say("Думай".into()));
    editor.new_project();
    talks.settle(&mut editor);
    assert_eq!(
        (&last(&talks)["end"], &last(&talks)["letters"]),
        (&json!("stopped"), &json!(5))
    );
    let count = talks.site.noted("chat.asked").len();
    // и программу
    talks.site.will([Step::Hang("Думаю")]);
    talks.chat.act(&mut editor, Act::Say("Думай".into()));
    let site = talks.site.clone();
    drop(talks);
    assert_eq!(site.noted("chat.asked").len(), count + 1);
}

#[test]
fn hands_and_words_are_told_apart() {
    let (mut editor, _card) = editor();
    let mut talks = cut("diary-hands", &mut editor);
    let id = talks.site.noted("chat.cut")[0]["cut"].clone();
    // конец хора дальше на 2,5 с, начало раньше на полсекунды, уход длиннее, громче
    let (choir, start, end) = item(&editor, 2);
    by_hand(
        &mut editor,
        Action::TrimEnd {
            item: choir,
            to: end + secs(2.5),
        },
    );
    by_hand(
        &mut editor,
        Action::TrimStart {
            item: choir,
            to: start - secs(0.5),
        },
    );
    let shape = editor.project().tracks[2].items[0].fade_out.shape;
    by_hand(
        &mut editor,
        Action::SetFadeOut {
            item: choir,
            len: secs(4.0),
            shape,
        },
    );
    by_hand(
        &mut editor,
        Action::SetItemGain {
            item: choir,
            gain_db: -1.5,
        },
    );
    talks.settle(&mut editor);
    assert!(
        talks.site.noted("chat.corrected").is_empty(),
        "человек ещё правит"
    );

    talks.site.will(change(json!([
        { "do": "set", "number": 1, "end_shift": 2 },
        { "do": "set", "number": 3, "title": "Другое название" },
        { "do": "remove", "number": 4 },
    ])));
    talks.say(&mut editor, "Поправь");
    let told = talks.site.noted("chat.corrected");
    assert_eq!(told.len(), 1, "что поправлено руками, записано до просьбы");
    assert_eq!(
        told[0],
        json!({ "cut": id, "numbers": 4, "touched": 1,
                "hands": { "trim-end": 1, "trim-start": 1, "fade-out": 1, "item-gain": 1 },
                "rows": [{ "n": 3, "kind": "Хор", "seconds": 57.0, "start": -0.5, "end": 2.5, "fadeOut": 4.0,
                           "gain": -1.5, "hand": "start end fade_out gain", "words": "" }] })
    );

    let (host, _, end) = item(&editor, 0);
    by_hand(
        &mut editor,
        Action::TrimEnd {
            item: host,
            to: end + secs(1.0),
        },
    );
    assert!(editor.save_as(&talks.dir.join("Служение.mixproj")));
    talks.chat.tick(&mut editor);
    talks.chat.saved(&editor);
    let told = corrected(&talks);
    assert_eq!(
        (&told["cut"], &told["numbers"], &told["touched"]),
        (&id, &json!(4), &json!(3))
    );
    assert_eq!(told["hands"]["trim-end"], 2);
    let rows = told["rows"].as_array().unwrap();
    assert_eq!(
        (&rows[0]["end"], &rows[0]["hand"], &rows[0]["words"]),
        (&json!(3.0), &json!("end"), &json!("end"))
    );
    assert_eq!(
        (
            &rows[1]["n"],
            &rows[1]["end"],
            &rows[1]["hand"],
            &rows[1]["words"]
        ),
        (
            &json!(3),
            &json!(2.5),
            &json!("start end fade_out gain"),
            &json!("title")
        )
    );
    assert_eq!(
        (
            &rows[2]["n"],
            &rows[2]["kind"],
            &rows[2]["hand"],
            &rows[2]["words"]
        ),
        (&json!(4), &json!("Слово"), &json!(""), &json!("remove"))
    );
    // названий, имён и альбома в событиях нет
    let all = serde_json::to_string(&*talks.site.notes.lock().unwrap()).unwrap();
    for private in ["Утро", "название", "Проповедник", "Служение 1", "Запись"]
    {
        assert!(!all.contains(private), "{private}: {all}");
    }

    // второй раз о том же не пишется
    let count = talks.site.noted("chat.corrected").len();
    talks.chat.saved(&editor);
    assert_eq!(talks.site.noted("chat.corrected").len(), count);
}

#[test]
fn a_cut_can_be_undone_and_made_anew() {
    let (mut editor, _card) = editor();
    let mut talks = cut("diary-undone", &mut editor);
    let first = talks.site.noted("chat.cut")[0]["cut"].clone();
    let back = last_back(&talks.chat);
    talks.act(&mut editor, Act::Back(back));
    talks.settle(&mut editor);
    assert_eq!(corrected(&talks), json!({ "cut": first, "end": "undone" }));
    // отмену отменили: нарезка снова на ленте, и это тоже видно
    editor.redo();
    talks.settle(&mut editor);
    editor.redo();
    talks.site.will([Step::Say("Хорошо.")]);
    talks.say(&mut editor, "Оставь так");
    let told = corrected(&talks);
    assert_eq!(
        (&told["cut"], &told["touched"], &told["end"]),
        (&first, &json!(0), &Value::Null)
    );

    // ИИ предложил иначе, и нарезали заново
    let mut other = plan(&talks.site);
    other["numbers"].as_array_mut().unwrap().remove(0);
    talks
        .site
        .will([Step::Ask("", vec![("propose_plan", other)]), Step::Say("Так?")]);
    talks.say(&mut editor, "Предложи иначе");
    assert_eq!(corrected(&talks), told);
    talks.act(&mut editor, Act::Cut);
    talks.settle(&mut editor);
    assert_eq!(corrected(&talks), json!({ "cut": first, "end": "replaced" }));
    let second = talks.site.noted("chat.cut")[1].clone();
    assert_eq!(second["numbers"], 3);
    assert_ne!(second["cut"], first);
}

#[test]
fn joined_and_divided_numbers_start_afresh() {
    let (mut editor, _card) = editor();
    let mut talks = cut("diary-joined", &mut editor);
    talks
        .site
        .will(change(json!([{ "do": "merge", "numbers": [2, 3] }])));
    talks.say(&mut editor, "Склей песню и хор");
    talks.site.will([Step::Say("Пожалуйста.")]);
    talks.say(&mut editor, "Спасибо");
    let told = corrected(&talks);
    assert_eq!((&told["numbers"], &told["touched"]), (&json!(3), &json!(1)));
    let row = &told["rows"][0];
    assert_eq!(
        (&row["n"], &row["words"], &row["hand"]),
        (&json!(2), &json!("merge"), &json!(""))
    );
    assert!(row["start"].is_null() && row["end"].is_null(), "{row}");

    // отменили: снова как было
    let back = last_back(&talks.chat);
    talks.act(&mut editor, Act::Back(back));
    drop(talks.chat);
    let told = talks.site.noted("chat.corrected").pop().unwrap();
    assert_eq!((&told["numbers"], &told["touched"]), (&json!(4), &json!(0)));
}

#[test]
fn corrections_are_remembered_with_the_project() {
    let (mut editor, _card) = editor();
    let mut talks = cut("diary-kept", &mut editor);
    let id = talks.site.noted("chat.cut")[0]["cut"].clone();
    let (host, _, end) = item(&editor, 0);
    by_hand(
        &mut editor,
        Action::TrimEnd {
            item: host,
            to: end + secs(2.0),
        },
    );
    let file = talks.dir.join("Служение.mixproj");
    assert!(editor.save_as(&file));
    talks.settle(&mut editor);
    talks.chat.saved(&editor);
    assert_eq!(corrected(&talks)["rows"][0]["end"], 2.0);

    let (site, dir, wav) = (talks.site.clone(), talks.dir.clone(), talks.wav.clone());
    drop(talks);
    let mut editor = Editor::new(deaf_player());
    assert!(editor.open_project(&file));
    wait(&mut editor, "проект открылся", |editor| {
        editor.session().file().is_some()
    });
    let chat = Chat::new(site.clone(), Arc::new(|| ()));
    let mut talks = Talks { site, chat, dir, wav };
    talks.settle(&mut editor);
    let count = talks.site.noted("chat.corrected").len();
    let track = editor.project().tracks[3].id;
    by_hand(&mut editor, Action::RemoveTrack { track });
    talks.settle(&mut editor);
    assert_eq!(talks.site.noted("chat.corrected").len(), count);
    // программу закрыли
    drop(talks.chat);
    let told = talks.site.noted("chat.corrected");
    assert_eq!(told.len(), count + 1);
    let told = &told[count];
    assert_eq!((&told["cut"], &told["touched"]), (&id, &json!(2)));
    assert_eq!(
        (&told["rows"][0]["end"], &told["rows"][0]["hand"]),
        (&json!(2.0), &json!("end"))
    );
    assert_eq!(
        (&told["rows"][1]["n"], &told["rows"][1]["hand"]),
        (&json!(4), &json!("remove"))
    );
}
