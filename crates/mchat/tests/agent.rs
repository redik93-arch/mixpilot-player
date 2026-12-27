//! Чат с ИИ: ответ потоком, «Стоп», обрыв и отказы сайта.

#[path = "common/site.rs"]
mod site;

use mixpilot_mchat::agent::{
    self, SAYS_BROKEN, SAYS_NOT_YET, SAYS_NO_SITE, SAYS_SIGN_IN, SAYS_SITE_DOWN, SAYS_TOO_LONG,
};
use mixpilot_mchat::api::{self, Api};
use mixpilot_mchat::log::Log;
use serde_json::{json, Value};
use site::{clean, scratch, Answer, Asked, Site};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

const TOKEN: &str = "mx_abcdefghijklmnop";

/// Один шаг: события, итог и что осталось в логе.
fn step(
    site: Option<&str>,
    token: Option<&str>,
    stop: &AtomicBool,
    on: impl FnMut(&Value) + Send,
) -> (Vec<Value>, Result<(), String>, String) {
    static RUN: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let dir = scratch(&format!("agent-{}", RUN.fetch_add(1, Ordering::SeqCst)));
    let log = Log::new(&dir);
    let api = Api::new(api::client(), site.map(String::from), "install-1", "0.4.0");
    let record = json!({ "schema": "mixpilot.agent", "v": 1, "messages": [{ "role": "user", "text": "тайные слова" }] });
    let (mut on, mut heard) = (on, Vec::new());
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let mut keep = |event: Value| {
        on(&event);
        heard.push(event);
    };
    let token = token.map(String::from);
    let result = runtime.block_on(agent::step(&api, token, &record, stop, &log, &mut keep));
    let mut written = String::new();
    for name in std::fs::read_dir(&dir).unwrap().flatten() {
        written.push_str(&std::fs::read_to_string(name.path()).unwrap_or_default());
    }
    clean(dir);
    (heard, result, written)
}

fn events() -> Vec<Value> {
    vec![
        json!({ "t": "text", "d": "Слу" }),
        json!({ "t": "ping" }),
        json!({ "t": "text", "d": "шаю" }),
        json!({ "t": "end", "stop": "done", "text": "Слушаю", "calls": [], "model": "x", "cents": 1 }),
    ]
}

#[test]
fn an_answer_comes_piece_by_piece() {
    let site = Site::new(|_: &Asked| Answer::stream(Duration::from_millis(60), &events()));
    let started = Instant::now();
    let mut first = None;
    let (heard, result, log) = step(Some(&site.url), Some(TOKEN), &AtomicBool::new(false), |_| {
        first.get_or_insert_with(|| started.elapsed());
    });
    assert_eq!(result, Ok(()));
    assert_eq!(heard, events());
    let (first, all) = (first.unwrap(), started.elapsed());
    assert!(
        first + Duration::from_millis(100) < all,
        "первое слово — раньше конца: {first:?} из {all:?}"
    );

    let asked = site.asked("/agent");
    assert_eq!(asked.len(), 1);
    assert_eq!((asked[0].method.as_str(), asked[0].token()), ("POST", TOKEN));
    assert_eq!(asked[0].path, "/api/mixpilot/v1/agent");
    assert_eq!(asked[0].json()["messages"][0]["text"], "тайные слова");
    assert!(log.contains("чат ИИ: шаг за"), "{log}");
    assert!(
        !log.contains("тайные") && !log.contains("Слушаю"),
        "разговора в логе нет: {log}"
    );
}

#[test]
fn an_event_may_come_in_several_pieces() {
    let whole = format!(
        "{}\n{}\n",
        json!({ "t": "text", "d": "да" }),
        json!({ "t": "end", "stop": "done" })
    );
    // куски режут и строку, и букву из двух байтов
    let pieces = whole
        .as_bytes()
        .chunks(7)
        .map(|piece| (Duration::ZERO, piece.to_vec()))
        .collect();
    let answer = Answer {
        pieces,
        ..Answer::bytes(Vec::new())
    };
    let site = Site::new(move |_: &Asked| answer.clone());
    let (heard, result, _) = step(Some(&site.url), Some(TOKEN), &AtomicBool::new(false), |_| {});
    assert_eq!(result, Ok(()));
    assert_eq!(heard[0]["d"], "да");
    assert_eq!(heard.len(), 2);
}

#[test]
fn stop_ends_the_step_at_once() {
    let mut long = vec![json!({ "t": "text", "d": "Начинаю" })];
    long.extend((0..40).map(|_| json!({ "t": "ping" })));
    let site = Site::new(move |_: &Asked| Answer::stream(Duration::from_millis(250), &long));
    let stop = AtomicBool::new(false);
    let started = Instant::now();
    let (heard, result, log) = step(Some(&site.url), Some(TOKEN), &stop, |event| {
        if event["t"] == "text" {
            stop.store(true, Ordering::SeqCst);
        }
    });
    assert_eq!(result, Ok(()));
    assert_eq!(heard.len(), 1, "после «Стоп» событий нет");
    assert!(
        started.elapsed() < Duration::from_secs(3),
        "{:?}",
        started.elapsed()
    );
    assert!(log.contains("остановлен"), "{log}");
}

#[test]
fn a_broken_stream_is_told_apart_from_an_end() {
    // соединение оборвалось посреди ответа
    let site = Site::new(|_: &Asked| Answer::stream(Duration::from_millis(10), &events()).cut(2));
    let (heard, result, _) = step(Some(&site.url), Some(TOKEN), &AtomicBool::new(false), |_| {});
    assert_eq!(result, Err(SAYS_BROKEN.into()));
    assert_eq!(heard.len(), 2);
    // поток кончился, а последнего события не было
    let some = events()[..2].to_vec();
    let site = Site::new(move |_: &Asked| Answer::stream(Duration::ZERO, &some));
    let (_, result, log) = step(Some(&site.url), Some(TOKEN), &AtomicBool::new(false), |_| {});
    assert_eq!(result, Err(SAYS_BROKEN.into()));
    assert!(log.contains("без последнего события"), "{log}");
}

#[test]
fn refusals_are_told_in_words() {
    let never = AtomicBool::new(false);
    let ask = |answer: Answer| {
        let site = Site::new(move |_: &Asked| answer.clone());
        step(Some(&site.url), Some(TOKEN), &never, |_| {}).1.unwrap_err()
    };
    let says = |status: u16, error: &str| ask(Answer::json(status, json!({ "error": error })));
    assert_eq!(says(401, "Токен не подходит"), SAYS_SIGN_IN);
    assert_eq!(says(403, "Чат пока закрыт"), "Чат пока закрыт.");
    assert_eq!(ask(Answer::status(404)), SAYS_NOT_YET);
    assert_eq!(says(413, "Слишком большой запрос"), SAYS_TOO_LONG);
    assert_eq!(
        says(400, "Нет сообщений"),
        "Сайт не принял просьбу: Нет сообщений"
    );
    assert_eq!(says(500, "Сломалось"), SAYS_SITE_DOWN);
    assert_eq!(ask(Answer::status(502)), SAYS_SITE_DOWN, "сайт перезапускается");
    let busy = Answer::json(429, json!({ "error": "Много" })).header("Retry-After", "120");
    assert_eq!(
        ask(busy),
        "Слишком много просьб подряд. Продолжить можно через 2 мин."
    );

    // не вошли или сайта нет в настройках: запрос не уходит
    assert_eq!(
        step(Some("http://127.0.0.1:9"), None, &never, |_| {}).1,
        Err(SAYS_SIGN_IN.into())
    );
    assert_eq!(
        step(None, Some(TOKEN), &never, |_| {}).1,
        Err(SAYS_SIGN_IN.into())
    );
    // до сайта не достучаться: дело не в ИИ
    let (heard, result, log) = step(Some("http://127.0.0.1:9"), Some(TOKEN), &never, |_| {});
    assert!(heard.is_empty());
    assert_eq!(result, Err(SAYS_NO_SITE.into()));
    assert!(
        log.contains("сайт отказал") && log.contains("соединение отклонено"),
        "{log}"
    );
}
