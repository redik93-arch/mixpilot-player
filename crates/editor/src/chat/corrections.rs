//! Что человек поправил после нарезки — для журнала работы.
//!
//! Программа помнит, каким ИИ положил каждый номер, и сравнивает с тем, что на ленте теперь: на
//! сколько секунд сдвинут край, какие стали фейды, что убрано или склеено. Видно и то, руками это
//! сделано или словами в чате. По этим числам понятно, где ИИ ошибается чаще всего.
//!
//! Событие `chat.corrected` говорит о нарезке всё сразу, поэтому из нескольких верно последнее.
//! Пишется оно, когда человек закончил правку: заговорил с ИИ, сделал mp3, сохранил проект или закрыл
//! его. Названий и имён в нём нет, только места, виды и числа.

use super::Chat;
use crate::editor::Editor;
use mixpilot_assistant::cut::Laid;
use mixpilot_assistant::names::KINDS;
use mixpilot_assistant::plan::{Number, Plan};
use mixpilot_editor_core::{JournalEntry, JournalEvent, Project, Track};
use mixpilot_mchat::files;
use mixpilot_mchat::journal::{hundredths, seconds};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::time::Instant;

/// Края и фейды, которые разошлись не больше чем на столько, — те же самые, с.
const SAME: f64 = 0.005;
/// То же для громкости, дБ.
const AS_LOUD: f64 = 0.05;
/// Часть номера лежит внутри него с точностью до стольких секунд.
const ABOUT: f64 = 1.0;
/// Рассказ о номерах занимает не больше стольких байтов: событие длиннее 8 КБ журнал не примет.
const ROWS_BYTES: usize = 7 * 1024;
/// Действие, которым ленту меняет сам чат.
const OWN: &str = "arrange";
const REMOVED: &str = "remove";

/// Как номер лежит на ленте.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(super) struct Look {
    kind: String,
    title: String,
    performer: String,
    from: f64,
    to: f64,
    /// Сколько он звучит и из скольких кусков записи состоит.
    seconds: f64,
    pieces: usize,
    fade_in: f64,
    fade_out: f64,
    gain: f64,
    mute: bool,
}

/// Номера плана по порядку: `id` и как номер лежит.
type Looks = Vec<(u32, Look)>;

/// Номер с тех пор, как его положил ИИ.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Fate {
    id: u32,
    /// Место в плане, с единицы.
    place: usize,
    /// Каким его положил ИИ.
    born: Look,
    /// Каким он был сразу после последней правки словами: всё дальнейшее сделано руками.
    laid: Look,
    /// Что поправлено руками до неё и что словами.
    hand: Vec<String>,
    words: Vec<String>,
}

/// Нарезка вместе со всем, что с ней было с тех пор.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct History {
    /// Имя нарезки для журнала: случайное. Пустое у тех, что сделаны раньше, чем программа стала
    /// помнить правки.
    id: String,
    numbers: Vec<Fate>,
}

/// Что из правок уже записано в журнал и что ещё нет.
#[derive(Default)]
pub(super) struct Marks {
    cut: Option<Followed>,
    /// Нарезки, о которых записано, что их отменили или сделали заново.
    over: BTreeSet<String>,
    /// Сколько событий истории проекта уже посчитано.
    seen: usize,
    /// Сколько раз что сделано руками с тех пор, как за нарезкой следят.
    hands: BTreeMap<String, u32>,
}

/// Нарезка на ленте.
struct Followed {
    id: String,
    /// Состояние проекта сразу после неё или после последней правки словами.
    serial: u64,
    /// Что в ней поправлено и что об этом уже записано.
    now: Value,
    told: Value,
}

/// Как номера плана лежат на ленте.
pub(super) fn looks(plan: &Plan, laid: &Laid, project: &Project) -> Looks {
    let numbers = plan.numbers.iter().map(|number| {
        let track = laid.track(number.id).and_then(|id| project.track(id));
        (number.id, Look::of(number, track))
    });
    numbers.collect()
}

fn look_of(looks: &[(u32, Look)], id: u32) -> Option<&Look> {
    let found = looks.iter().find(|(own, _)| *own == id);
    found.map(|(_, look)| look)
}

/// Дописать к списку то, чего в нём ещё нет.
fn with(list: &[String], more: impl IntoIterator<Item = &'static str>) -> Vec<String> {
    let mut list = list.to_vec();
    for what in more {
        if !list.iter().any(|known| known == what) {
            list.push(what.to_string());
        }
    }
    list
}

/// Сколько первых строк помещается в событие.
fn fitting(rows: &[Value]) -> usize {
    let mut bytes = 0;
    let fits = |row: &&Value| {
        bytes += row.to_string().len() + 1;
        bytes <= ROWS_BYTES
    };
    rows.iter().take_while(fits).count()
}

/// Вид номера для журнала. Свой вид человек мог назвать как угодно, хоть чьим-то именем.
fn kind_word(kind: &str) -> &'static str {
    let known = KINDS.into_iter().find(|known| *known == kind);
    known.unwrap_or("Другое")
}

impl Look {
    fn of(number: &Number, track: Option<&Track>) -> Look {
        let items = track.map(|track| track.items.as_slice()).unwrap_or_default();
        let (first, last) = (items.first(), items.last());
        let gain = |db: Option<f32>| db.map_or(0.0, f64::from);
        Look {
            kind: number.kind.clone(),
            title: number.title.clone(),
            performer: number.performer.clone(),
            from: number.from(),
            to: number.to(),
            seconds: number.seconds(),
            pieces: number.pieces.len(),
            fade_in: first.map_or(0.0, |item| item.fade_in.len.as_secs_f64()),
            fade_out: last.map_or(0.0, |item| item.fade_out.len.as_secs_f64()),
            gain: gain(track.map(|track| track.gain_db)) + gain(first.map(|item| item.gain_db)),
            mute: track.is_some_and(|track| track.mute),
        }
    }

    /// Чем номер теперь отличается.
    fn changed(&self, now: &Look) -> Vec<&'static str> {
        let moved = |a: f64, b: f64| (a - b).abs() > SAME;
        let all = [
            ("start", moved(self.from, now.from)),
            ("end", moved(self.to, now.to)),
            ("inside", self.pieces != now.pieces),
            ("kind", self.kind != now.kind),
            ("title", self.title != now.title),
            ("performer", self.performer != now.performer),
            ("fade_in", moved(self.fade_in, now.fade_in)),
            ("fade_out", moved(self.fade_out, now.fade_out)),
            ("gain", (self.gain - now.gain).abs() > AS_LOUD),
            ("mute", self.mute != now.mute),
        ];
        let changed = all.into_iter().filter(|(_, changed)| *changed);
        changed.map(|(what, _)| what).collect()
    }

    /// Звучит ли другой номер там же, внутри этого.
    fn holds(&self, other: &Look) -> bool {
        self.from - ABOUT <= other.from && other.to <= self.to + ABOUT
    }
}

impl Fate {
    fn new(id: u32, place: usize, look: Look) -> Fate {
        Fate {
            id,
            place,
            born: look.clone(),
            laid: look,
            hand: Vec::new(),
            words: Vec::new(),
        }
    }

    fn removed(&self) -> bool {
        self.words.iter().chain(&self.hand).any(|what| what == REMOVED)
    }

    /// Что с номером стало. `None` — он лежит, как его положил ИИ.
    fn row(&self, now: &[(u32, Look)]) -> Option<Value> {
        let look = look_of(now, self.id);
        let hand = match look {
            Some(look) => with(&self.hand, self.laid.changed(look)),
            None if self.removed() => self.hand.clone(),
            None => with(&self.hand, [REMOVED]),
        };
        if hand.is_empty() && self.words.is_empty() {
            return None;
        }
        let place = now.iter().position(|(id, _)| *id == self.id);
        let (born, look) = (&self.born, look.unwrap_or(&self.laid));
        let differ = |a: f64, b: f64, least: f64| (a - b).abs() > least;
        let shift = |a: f64, b: f64| differ(a, b, SAME).then(|| hundredths(b - a));
        Some(json!({
            "n": place.map_or(self.place, |at| at + 1),
            "kind": kind_word(&born.kind),
            "became": (born.kind != look.kind).then(|| kind_word(&look.kind)),
            "seconds": look.seconds.round(),
            "start": shift(born.from, look.from),
            "end": shift(born.to, look.to),
            "fadeIn": differ(born.fade_in, look.fade_in, SAME).then(|| hundredths(look.fade_in)),
            "fadeOut": differ(born.fade_out, look.fade_out, SAME).then(|| hundredths(look.fade_out)),
            "gain": differ(born.gain, look.gain, AS_LOUD).then(|| hundredths(look.gain - born.gain)),
            "hand": hand.join(" "),
            "words": self.words.join(" "),
        }))
    }
}

impl History {
    /// ИИ только что нарезал запись.
    pub(super) fn new(looks: Looks) -> History {
        let numbers = (1..).zip(looks);
        History {
            id: files::random_hex(4),
            numbers: numbers
                .map(|(place, (id, look))| Fate::new(id, place, look))
                .collect(),
        }
    }

    /// План поправлен словами. `before` — каким он лежал до этого, вместе с правками руками, `after` —
    /// каким лёг теперь.
    pub(super) fn said(&self, before: &[(u32, Look)], after: &[(u32, Look)]) -> History {
        if self.id.is_empty() {
            return History::default();
        }
        let gone = |id: u32| look_of(after, id).is_none();
        let fresh = |id: u32| look_of(before, id).is_none();
        let mut numbers = Vec::with_capacity(self.numbers.len());
        for (place, (id, look)) in (1..).zip(after) {
            let was = look_of(before, *id);
            // номер вобрал в себя другой или отдал часть себя новому: его края теперь не те, что
            // называл ИИ, и сравнивать их не с чем
            let merged = before.iter().any(|(id, part)| gone(*id) && look.holds(part));
            let split = was.is_some_and(|was| after.iter().any(|(id, part)| fresh(*id) && was.holds(part)));
            let fate = self.numbers.iter().find(|fate| fate.id == *id);
            numbers.push(match (fate, was) {
                (Some(fate), Some(was)) if !merged && !split => Fate {
                    laid: look.clone(),
                    hand: with(&fate.hand, fate.laid.changed(was)),
                    words: with(&fate.words, was.changed(look)),
                    ..fate.clone()
                },
                (_, was) => {
                    let part = before.iter().any(|(_, whole)| whole.holds(look));
                    let how = match was {
                        Some(_) if merged => "merge",
                        Some(_) => "split",
                        None if part => "split",
                        None => "add",
                    };
                    Fate {
                        words: vec![how.to_string()],
                        ..Fate::new(*id, place, look.clone())
                    }
                }
            });
        }
        for fate in self.numbers.iter().filter(|fate| gone(fate.id)) {
            match look_of(before, fate.id) {
                // склеен: он звучит в другом номере
                Some(was) if after.iter().any(|(_, whole)| whole.holds(was)) => {}
                Some(was) => numbers.push(Fate {
                    hand: with(&fate.hand, fate.laid.changed(was)),
                    words: with(&fate.words, [REMOVED]),
                    ..fate.clone()
                }),
                // его не было уже до этой правки
                None if fate.removed() => numbers.push(fate.clone()),
                None => numbers.push(Fate {
                    hand: with(&fate.hand, [REMOVED]),
                    ..fate.clone()
                }),
            }
        }
        History {
            id: self.id.clone(),
            numbers,
        }
    }

    /// Сколько номеров каких видов положил ИИ.
    fn kinds(&self) -> BTreeMap<&'static str, u32> {
        let mut kinds = BTreeMap::new();
        for fate in &self.numbers {
            *kinds.entry(kind_word(&fate.born.kind)).or_default() += 1;
        }
        kinds
    }
}

impl Marks {
    /// Имя нарезки, которая сейчас на ленте.
    pub fn cut(&self) -> Option<&str> {
        self.cut.as_ref().map(|cut| cut.id.as_str())
    }

    /// Посчитать, что сделано руками с прошлого раза.
    fn count(&mut self, journal: &[JournalEntry]) {
        for entry in journal.iter().skip(self.seen) {
            let code = match &entry.event {
                JournalEvent::Do {
                    code, error: None, ..
                } if code != OWN => code,
                JournalEvent::Undo { code } if code != OWN => "undo",
                _ => continue,
            };
            *self.hands.entry(code.to_string()).or_default() += 1;
        }
        self.seen = journal.len();
    }
}

impl Chat {
    /// Запись нарезана: сколько в ней номеров, каких видов и сколько это заняло.
    pub(super) fn note_cut(&self, editor: &Editor, since: Instant) {
        let work = self.work.as_ref();
        let Some((work, cut)) = work.and_then(|work| Some((work, work.cut(editor)?))) else {
            return;
        };
        let event = json!({
            "cut": cut.history.id,
            "numbers": cut.history.numbers.len(),
            "kinds": cut.history.kinds(),
            "seconds": work.map.seconds().round(),
            "took": seconds(since.elapsed()),
        });
        self.world.note("chat.cut", event);
    }

    /// Нарезка на ленте и всё, что в ней поправлено.
    fn corrections(&self, editor: &Editor) -> Option<Followed> {
        let work = self.work.as_ref()?;
        let cut = work.cut(editor).filter(|cut| !cut.history.id.is_empty())?;
        let (project, history) = (editor.project(), &cut.history);
        let plan = work.tape.follow(project, &cut.plan, &cut.laid);
        let now = looks(&plan, &cut.laid, project);
        let mut rows: Vec<Value> = history.numbers.iter().filter_map(|fate| fate.row(&now)).collect();
        rows.sort_by_key(|row| row["n"].as_u64());
        let touched = rows.len();
        rows.truncate(fitting(&rows));
        let event = json!({
            "cut": history.id,
            "numbers": history.numbers.len(),
            "touched": touched,
            "rows": rows,
        });
        Some(Followed {
            id: history.id.clone(),
            serial: cut.serial,
            now: event,
            told: Value::Null,
        })
    }

    /// Лента или план стали другими: что теперь поправлено.
    pub(super) fn watch_corrections(&mut self, editor: &Editor) {
        self.marks.count(editor.session().journal());
        let mut now = self.corrections(editor);
        if self.marks.cut() != now.as_ref().map(|cut| cut.id.as_str()) {
            self.tell_corrections();
            if let Some(gone) = self.marks.cut.take() {
                let end = match editor.session().came_through(gone.serial) {
                    false => Some("undone"),
                    true => now.is_some().then_some("replaced"),
                };
                if let Some(end) = end {
                    let event = json!({ "cut": gone.id, "end": end });
                    self.world.note("chat.corrected", event);
                    self.marks.over.insert(gone.id);
                }
            }
            self.marks.hands.clear();
        }
        let Some(cut) = &mut now else {
            return;
        };
        cut.now["hands"] = json!(self.marks.hands);
        cut.told = match self.marks.cut.take() {
            Some(before) => before.told,
            // отмену отменили: последнее, что записано о нарезке, уже неверно
            None if self.marks.over.remove(&cut.id) => Value::Null,
            // только что нарезано; поправленное до того, как открыли проект, будет записано ещё раз:
            // в прошлый раз могли не успеть
            None if cut.now["touched"] == 0 => cut.now.clone(),
            None => Value::Null,
        };
        self.marks.cut = now;
    }

    /// Человек закончил правку: записать, что получилось.
    pub(super) fn tell_corrections(&mut self) {
        let Some(cut) = &mut self.marks.cut else {
            return;
        };
        if cut.told != cut.now {
            cut.told.clone_from(&cut.now);
            self.world.note("chat.corrected", cut.now.clone());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_story_is_cut_to_what_the_journal_takes() {
        let look = |kind: &str, at: f64| Look {
            kind: kind.into(),
            title: String::new(),
            performer: String::new(),
            from: at,
            to: at + 60.0,
            seconds: 60.0,
            pieces: 1,
            fade_in: 1.0,
            fade_out: 3.0,
            gain: 0.0,
            mute: false,
        };
        let all = |kind: &str, shift: f64| -> Looks {
            let numbers = (1u32..=100).map(|id| (id, look(kind, f64::from(id) * 100.0 + shift)));
            numbers.collect()
        };
        // всё служение поправили словами, а потом руками
        let (laid, said) = (all("Детская страничка", 0.0), all("Общее пение", -1.25));
        let history = History::new(laid.clone()).said(&laid, &said);
        let now = all("Общее пение", 12.5);
        let rows: Vec<Value> = history.numbers.iter().filter_map(|fate| fate.row(&now)).collect();
        assert_eq!(rows.len(), 100);
        assert_eq!(
            rows[0],
            json!({ "n": 1, "kind": "Детская страничка", "became": "Общее пение", "seconds": 60.0, "start": 12.5,
                    "end": 12.5, "fadeIn": null, "fadeOut": null, "gain": null, "hand": "start end",
                    "words": "start end kind" })
        );
        let told = &rows[..fitting(&rows)];
        assert!(told.len() > 25, "{}", told.len());
        assert!(json!(told).to_string().len() <= ROWS_BYTES);
        assert_eq!(fitting(&rows[..3]), 3);
    }
}
