//! Просьбы к ИИ в журнале работы: о чём попросили, что для этого понадобилось сделать, сколько ждали
//! и чем кончилось.
//!
//! Одна просьба — одно событие `chat.asked`, и пишется оно, когда на просьбу ответили. В нём виды
//! работы и числа. Сам текст идёт туда, только если сайт разрешил это о вошедшем человеке
//! ([`super::World::keeps_words`]): в просьбах бывают имена.

use super::{Asking, Chat, Entry};
use mixpilot_assistant::talk::{Answer, Call};
use mixpilot_mchat::journal::{hundredths, seconds, WORDS};
use serde_json::{json, Value};
use std::time::{Duration, Instant};

/// Просьба, которую ИИ ещё выполняет.
pub(super) struct Asked {
    text: String,
    /// В прошлый раз ответа не было, и ИИ спросили ещё раз.
    again: bool,
    since: Instant,
    /// Сколько за это время ждали ИИ и через сколько он отозвался.
    ai: Duration,
    first: Option<Duration>,
    steps: usize,
    cents: f64,
    model: String,
    /// Что понадобилось сделать, по порядку и без повторов.
    did: Vec<&'static str>,
    /// Сколько раз программа не смогла сделать, что просил ИИ, и почему в первый.
    refused: usize,
    why: Option<String>,
    /// Ждали не программу, а человека: он решал, качать ли слух.
    paused: bool,
}

impl Chat {
    /// Человек попросил. `again` — спросил ещё раз о том, на что ответа не было.
    pub(super) fn asked(&mut self, again: bool) {
        let said = self.entries.iter().rev().find_map(|entry| match entry {
            Entry::Person { text } => Some(text.clone()),
            _ => None,
        });
        self.asked = Some(Asked {
            text: said.unwrap_or_default(),
            again,
            since: Instant::now(),
            ai: Duration::ZERO,
            first: None,
            steps: 0,
            cents: 0.0,
            model: String::new(),
            did: Vec::new(),
            refused: 0,
            why: None,
            paused: false,
        });
    }

    /// ИИ сделал шаг: ответил или нет.
    pub(super) fn ai_was_awaited(&mut self, asking: &Asking) {
        let Some(asked) = &mut self.asked else {
            return;
        };
        asked.steps += 1;
        asked.ai += asking.since.elapsed();
        asked.first = asked.first.or(asking.first);
        if let Some(Answer { cents, model, .. }) = &asking.answer {
            asked.cents += cents;
            asked.model.clone_from(model);
        }
    }

    /// Программа берётся за просьбу ИИ.
    pub(super) fn does(&mut self, call: &Call) {
        if let Some(asked) = &mut self.asked {
            for work in kinds(call) {
                if !asked.did.contains(&work) {
                    asked.did.push(work);
                }
            }
        }
    }

    /// Просьба ИИ не исполнена.
    pub(super) fn refused(&mut self, why: &str) {
        if let Some(asked) = &mut self.asked {
            asked.refused += 1;
            asked.why.get_or_insert_with(|| why.to_string());
        }
    }

    /// Дальше ждём не программу, а человека.
    pub(super) fn waits_for_person(&mut self) {
        if let Some(asked) = &mut self.asked {
            asked.paused = true;
        }
    }

    /// Просьба кончилась: `done`, `stopped` или `failed`.
    pub(super) fn asked_over(&mut self, end: &str) {
        let Some(asked) = self.asked.take() else {
            return;
        };
        let did: &[&str] = if asked.did.is_empty() {
            &["talk"]
        } else {
            &asked.did
        };
        let mut event = json!({
            "did": did,
            "end": end,
            "again": asked.again.then_some(true),
            "letters": asked.text.chars().count(),
            "steps": asked.steps,
            "refused": (asked.refused > 0).then_some(asked.refused),
            "why": asked.why,
            "took": (!asked.paused).then(|| seconds(asked.since.elapsed())),
            "ai": seconds(asked.ai),
            "first": asked.first.map(seconds),
            "cents": hundredths(asked.cents),
            "model": Some(asked.model).filter(|model| !model.is_empty()),
            "cut": self.marks.cut(),
        });
        if self.world.keeps_words() {
            event[WORDS] = Value::String(asked.text);
        }
        self.world.note("chat.asked", event);
    }
}

/// Какая это работа. По этим словам в журнале видно, о чём просят чаще всего.
fn kinds(call: &Call) -> Vec<&'static str> {
    match call.name.as_str() {
        "listen_recording" => vec!["listen"],
        "read_lines" => vec!["read"],
        "propose_plan" => vec!["plan"],
        "edit_plan" => edits(&call.input),
        "apply_plan" => vec!["cut"],
        "make_files" => vec!["files"],
        "show_number" => vec!["show"],
        "undo" => vec!["undo"],
        _ => vec!["other"],
    }
}

/// Что именно правят в плане.
fn edits(input: &Value) -> Vec<&'static str> {
    const SET: [(&str, &[&str]); 5] = [
        ("edit.start", &["start_shift", "from_line", "first_words"]),
        ("edit.end", &["end_shift", "to_line", "last_words", "no_amen"]),
        ("edit.kind", &["kind"]),
        ("edit.title", &["title"]),
        ("edit.performer", &["performer"]),
    ];
    let mut kinds = Vec::new();
    let changes = input.get("changes").and_then(Value::as_array);
    for change in changes.into_iter().flatten() {
        let named = |key: &&str| !matches!(change.get(key), None | Some(Value::Null | Value::Bool(false)));
        match change.get("do").and_then(Value::as_str) {
            Some("set") => {
                let set = SET.iter().filter(|(_, keys)| keys.iter().any(named));
                kinds.extend(set.map(|(kind, _)| *kind));
            }
            Some("merge") => kinds.push("edit.merge"),
            Some("split") => kinds.push("edit.split"),
            Some("remove") => kinds.push("edit.remove"),
            Some("add") => kinds.push("edit.add"),
            _ => kinds.push("edit.other"),
        }
    }
    if input.get("album").is_some_and(Value::is_string) {
        kinds.push("edit.album");
    }
    kinds
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_wish_of_the_ai_is_told_by_its_kinds() {
        let call = |name: &str, input: Value| {
            kinds(&Call {
                id: "1".into(),
                name: name.into(),
                input,
            })
        };
        assert_eq!(call("listen_recording", json!({})), ["listen"]);
        assert_eq!(call("sing", json!({})), ["other"]);
        let short = json!({ "changes": [{ "do": "set", "number": 5, "no_amen": true }] });
        assert_eq!(call("edit_plan", short), ["edit.end"]);
        let changes = json!({ "album": "Служение", "changes": [
            { "do": "set", "number": 1, "end_shift": 2, "title": "Название", "kind": null },
            { "do": "set", "number": 2, "first_words": "слава", "performer": "Гость", "no_amen": false },
            { "do": "merge", "numbers": [3, 4] },
            { "do": "split", "number": 5, "at_line": 7 },
            { "do": "sing" },
        ] });
        assert_eq!(
            call("edit_plan", changes),
            [
                "edit.end",
                "edit.title",
                "edit.start",
                "edit.performer",
                "edit.merge",
                "edit.split",
                "edit.other",
                "edit.album"
            ]
        );
    }
}
