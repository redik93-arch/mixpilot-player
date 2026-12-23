//! Вопрос ИИ: что увидит ученик, когда ответа нет.

#[path = "common/site.rs"]
mod site;

use mixpilot_mchat::api::{self, Api};
use mixpilot_mchat::ask::{self, ask, Answer};
use mixpilot_mchat::log::Log;
use serde_json::json;
use site::{Answer as Said, Asked, Site};

fn api(site: Option<String>) -> Api {
    Api::new(
        api::client(),
        site,
        "3f2a6c1e-8f0b-4d57-9a3e-0c1d2e3f4a5b",
        "0.2.0",
    )
}

#[tokio::test]
async fn every_refusal_has_its_words() {
    let question = json!({ "schema": "mixpilot.ask", "messages": [] });
    let token = || Some(format!("mxp_{}", "a".repeat(43)));
    let site = Site::new(|_: &Asked| Said::json(200, json!({ "answer": "Да", "offTopic": true })));
    let asked = |site: Option<String>, token: Option<String>| {
        let (api, question) = (api(site), question.clone());
        async move { ask(&api, token, &question, &Log::nowhere()).await }
    };
    let url = || Some(site.url.clone());
    assert_eq!(
        asked(url(), token()).await,
        Answer::Text {
            text: "Да".into(),
            off_topic: true
        }
    );
    assert_eq!(site.asked("ask")[0].json(), question);
    let failed = |words: &str| Answer::Failed(words.to_string());
    // не вошёл — сайт даже не спрашиваем
    assert_eq!(asked(url(), None).await, failed(ask::SAYS_SIGN_IN));
    assert_eq!(asked(None, token()).await, failed(ask::SAYS_SIGN_IN));
    assert_eq!(site.count(), 1);
    let cases = [
        (Said::json(200, json!({ "answer": " " })), ask::SAYS_NO_ANSWER),
        (Said::json(401, json!({})), ask::SAYS_SIGN_IN),
        (Said::json(403, json!({})), ask::SAYS_CLOSED),
        (Said::json(404, json!({})), ask::SAYS_NO_ANSWER),
        (Said::json(502, json!({})), ask::SAYS_NO_ANSWER),
        (
            Said::json(400, json!({ "error": "пустой вопрос" })),
            "Вопрос не отправился: пустой вопрос",
        ),
        (
            Said::json(429, json!({})).header("Retry-After", "150"),
            "Слишком много вопросов подряд. Спросите снова через 3 мин.",
        ),
    ];
    for (said, words) in cases {
        let status = said.status;
        site.answer(move |_| said.clone());
        assert_eq!(asked(url(), token()).await, failed(words), "HTTP {status}");
    }
    // сайт есть, но не отвечает; имени нет вовсе — нет интернета
    site.set_down(true);
    assert_eq!(asked(url(), token()).await, failed(ask::SAYS_NO_ANSWER));
    let nowhere = Some("http://mchat.invalid".to_string());
    assert_eq!(asked(nowhere, token()).await, failed(ask::SAYS_OFFLINE));
}
