//! Разговор с ИИ: что уходит на сайт и что из ответа читается.

use mixpilot_assistant::talk::{Answer, Call, Event, Message, Reply, Stop, Talk};
use serde_json::{json, Value};

fn listened() -> Answer {
    let said = json!({
        "t": "end", "stop": "tool_use", "text": "Слушаю.",
        "calls": [{ "id": "a", "name": "listen_recording", "input": {} }],
        "raw": [{ "type": "thinking", "thinking": "…", "signature": "s" }],
        "model": "claude-opus-5-5", "usage": { "in": 3000, "out": 40 }, "cents": 1.5,
    });
    match Event::read(&said) {
        Some(Event::End(answer)) => answer,
        other => panic!("{other:?}"),
    }
}

/// Разговор, в котором запись послушана и план предложен.
fn planned() -> Talk {
    let mut talk = Talk::default();
    talk.say("Нарежь служение", "Дорожка 1: запись, 1:02:08".into(), false);
    let answer = listened();
    talk.answer(&answer);
    talk.result(
        &answer.calls[0],
        Reply {
            text: "1 00:00 тишина -72\n2 00:04 речь -30: Мир вам".into(),
            heard: true,
            ..Reply::default()
        },
    );
    let call = Call {
        id: "b".into(),
        name: "propose_plan".into(),
        input: json!({ "numbers": [{ "kind": "Хор" }] }),
    };
    let plan = Answer {
        text: String::new(),
        calls: vec![call.clone()],
        raw: vec![json!({ "type": "tool_use", "id": "b" })],
        ..answer
    };
    talk.answer(&plan);
    talk.result(
        &call,
        Reply {
            text: "План показан человеку: 1 номер.\n1. Хор | без названия".into(),
            later: "План показан человеку: 1 номер.".into(),
            ..Reply::default()
        },
    );
    talk.answer(&Answer {
        text: "Вышел один номер. Резать?".into(),
        calls: vec![],
        raw: vec![],
        ..plan
    });
    talk
}

#[test]
fn events_of_the_site_are_read() {
    let read = |line: Value| Event::read(&line);
    assert_eq!(
        read(json!({ "t": "text", "d": "Да" })),
        Some(Event::Text("Да".into()))
    );
    assert_eq!(
        read(json!({ "t": "tool", "name": "undo" })),
        Some(Event::Tool("undo".into()))
    );
    assert_eq!(read(json!({ "t": "ping" })), Some(Event::Alive));
    assert_eq!(
        read(json!({ "t": "error", "error": "503" })),
        Some(Event::Failed("503".into()))
    );
    // чего программа не знает, то пропускает
    assert_eq!(read(json!({ "t": "news" })), None);
    assert_eq!(read(json!([])), None);
    let answer = listened();
    assert_eq!(
        (answer.stop, answer.cents, answer.raw.len()),
        (Stop::Calls, 1.5, 1)
    );
    assert_eq!(answer.calls[0].name, "listen_recording");
    // вызов без номера исполнить нельзя: ответить на него нечем
    let broken = json!({ "t": "end", "stop": "end_turn", "calls": [{ "name": "undo" }, { "id": "c", "name": "undo" }] });
    let Some(Event::End(answer)) = read(broken) else {
        panic!()
    };
    assert_eq!(
        answer.calls,
        [Call {
            id: "c".into(),
            name: "undo".into(),
            input: json!({})
        }]
    );
}

#[test]
fn the_record_carries_the_talk_as_the_site_reads_it() {
    let talk = planned();
    let record = talk.record("Справка", &["undo", "propose_plan"], "0.4.0", None);
    assert_eq!(
        (&record["schema"], &record["v"]),
        (&json!("mixpilot.agent"), &json!(1))
    );
    assert_eq!(
        record["app"],
        json!({ "name": "mixpilot-editor", "version": "0.4.0" })
    );
    assert_eq!(
        (&record["about"], &record["can"]),
        (&json!("Справка"), &json!(["undo", "propose_plan"]))
    );
    assert!(record.get("model").is_none());
    let messages = record["messages"].as_array().unwrap();
    assert_eq!(
        messages[0],
        json!({
            "role": "user", "text": "Нарежь служение", "state": "Дорожка 1: запись, 1:02:08"
        })
    );
    assert_eq!(
        messages[1],
        json!({
            "role": "assistant", "text": "Слушаю.",
            "calls": [{ "id": "a", "name": "listen_recording", "input": {} }],
            "raw": [{ "type": "thinking", "thinking": "…", "signature": "s" }],
        })
    );
    assert_eq!(
        messages[2],
        json!({
            "role": "tool", "id": "a", "name": "listen_recording",
            "text": "1 00:00 тишина -72\n2 00:04 речь -30: Мир вам",
        })
    );
    assert_eq!(
        messages[5],
        json!({ "role": "assistant", "text": "Вышел один номер. Резать?" })
    );
    assert_eq!(
        talk.record("", &["undo"], "0.4.0", Some("claude-sonnet-5-5"))["model"],
        "claude-sonnet-5-5"
    );
    assert!(!talk.waits());
}

#[test]
fn a_new_request_drops_what_is_out_of_date() {
    let mut talk = planned();
    talk.say("  7 и 8 склей ", "План: …".into(), true);
    assert!(talk.waits());
    let record = talk.record("", &["undo"], "0.4.0", None);
    let messages = record["messages"].as_array().unwrap();
    // прежние сведения о ленте, размышления и расшифровка больше не уходят
    assert_eq!(messages[0], json!({ "role": "user", "text": "Нарежь служение" }));
    assert!(messages.iter().all(|message| message.get("raw").is_none()));
    assert!(messages[2]["text"].as_str().unwrap().contains("read_lines"));
    // от ответа с планом осталось, что он сделан: нынешний план — в новых сведениях о ленте
    assert_eq!(messages[4]["text"], "План показан человеку: 1 номер.");
    assert_eq!(messages[3]["calls"][0]["name"], "propose_plan");
    assert_eq!(
        messages[6],
        json!({ "role": "user", "text": "7 и 8 склей", "state": "План: …" })
    );

    // плана ещё нет: расшифровка нужна и дальше
    let mut early = planned();
    early.say("А проповедь где?", String::new(), false);
    let kept =
        matches!(&early.messages()[2], Message::Tool { text, heard: true, .. } if text.contains("Мир вам"));
    assert!(kept);

    // сказанное до прошлой просьбы больше не меняется: по нему ИИ и узнаёт разговор в кеше
    let start = |talk: &Talk| {
        talk.record("", &["undo"], "0.4.0", None)["messages"]
            .as_array()
            .unwrap()[..6]
            .to_vec()
    };
    let before = start(&talk);
    talk.result(&listened().calls[0], "готово");
    talk.say("ещё", "План: другой".into(), true);
    assert_eq!(start(&talk), before);
}

#[test]
fn a_long_talk_loses_its_oldest_turns_whole() {
    let mut talk = Talk::default();
    let mut starts = Vec::new();
    for n in 0..30 {
        talk.say(&format!("просьба {n}"), String::new(), true);
        starts.push(talk.messages()[0].clone());
        let answer = listened();
        talk.answer(&answer);
        talk.result(&answer.calls[0], "готово");
        talk.answer(&Answer {
            calls: vec![],
            ..answer
        });
    }
    talk.say("последняя", String::new(), true);
    let messages = talk.messages();
    assert!((30..=80).contains(&messages.len()), "{}", messages.len());
    assert!(matches!(&messages[0], Message::User { .. }));
    // начало меняется редко: пока оно прежнее, ИИ читает разговор из кеша
    starts.dedup();
    assert_eq!(starts.len(), 2, "{starts:?}");
    assert!(matches!(messages.last(), Some(Message::User { text, .. }) if text == "последняя"));
    // длинная вставка обрезается до того, что принимает сайт
    talk.say(&"я".repeat(30_000), String::new(), true);
    let Some(Message::User { text, .. }) = talk.messages().last() else {
        panic!()
    };
    assert_eq!(text.chars().count(), 20_001);
}

#[test]
fn the_talk_is_kept_in_a_file() {
    let talk = planned();
    let kept = talk.to_keep();
    let text = serde_json::to_string(&kept).unwrap();
    assert!(!text.contains("\"raw\""), "{text}");
    assert_eq!(serde_json::from_str::<Talk>(&text).unwrap(), kept);
    assert_eq!(kept.messages().len(), talk.messages().len());
}

#[test]
fn calls_left_open_are_closed() {
    let mut talk = Talk::default();
    talk.say("Нарежь служение", String::new(), false);
    let call = |id: &str| Call {
        id: id.into(),
        ..listened().calls[0].clone()
    };
    talk.answer(&Answer {
        calls: vec![call("a"), call("b")],
        ..listened()
    });
    talk.result(&call("a"), "готово");
    talk.close_calls("Программу закрыли.");
    let told: Vec<(&str, &str)> = talk.messages()[2..]
        .iter()
        .map(|message| match message {
            Message::Tool { id, text, .. } => (id.as_str(), text.as_str()),
            other => panic!("{other:?}"),
        })
        .collect();
    assert_eq!(told, [("a", "готово"), ("b", "Программу закрыли.")]);
    // второй раз закрывать нечего, и в законченном разговоре тоже
    let before = talk.clone();
    talk.close_calls("Программу закрыли.");
    assert_eq!(talk, before);
    let mut done = planned();
    done.close_calls("Программу закрыли.");
    assert_eq!(done, planned());
}
