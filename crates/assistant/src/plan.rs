//! План нарезки: какие номера получатся и что уходит в «Убрано».
//!
//! ИИ называет номера строками расшифровки, а точные края здесь ищет [`crate::edges`]. План можно
//! править и до нарезки, и после: каждая правка — новый план, прежний остаётся для отмены.

use crate::edges::{self, Rough, FADE_IN, SPEECH_OUT};
use crate::map::{clock, Line, Map, Sound};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::fmt::Write as _;

/// Номер короче этого — ошибка, с, и если звука в нём меньше этого, тоже.
const LEAST: f64 = 2.0;
const LEAST_SOUND: f64 = 1.0;
/// Звук соседних номеров заходит друг на друга не дальше, с: дальше в одном из них слышно другой…
const OVERLAP: f64 = 0.5;
/// …а слова поверх вступления следующей песни — не дальше этого, с.
const TALKS_OVER: f64 = 10.0;
/// Между склеенными номерами пауза короче этой остаётся как была, с…
const KEPT_PAUSE: f64 = 3.0;
/// …а где между ними что-то вырезано, с каждой стороны остаётся столько тишины, с.
const JOINT_REST: f64 = 0.5;
/// Край, который подвинули туда, где ещё звучит, получает такой фейд, с.
const MOVED_FADE: f64 = 0.3;
/// Короче этого остаток между номерами в список убранного не попадает, с.
const LEAST_REST: f64 = 0.05;
/// Строка принадлежит куску, если в нём больше стольких её секунд.
const LINE_SHARE: f64 = 1.0;
/// Как называется убранное, в котором ничего не звучало, и то, про которое ИИ ничего не сказал.
pub const PAUSE: &str = "Пауза";
pub const OTHER: &str = "Остальное";

/// Кусок записи, время ленты до нарезки, с.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Span {
    pub from: f64,
    pub to: f64,
}

impl Span {
    /// Кусок с краями на целых миллисекундах: такие числа одинаковы и в памяти, и в файле.
    pub fn new(from: f64, to: f64) -> Span {
        let whole = |seconds: f64| (seconds * 1000.0).round() / 1000.0;
        Span {
            from: whole(from),
            to: whole(to),
        }
    }

    pub fn len(&self) -> f64 {
        self.to - self.from
    }

    pub fn is_empty(&self) -> bool {
        self.to <= self.from
    }

    fn common(&self, other: &Span) -> f64 {
        (self.to.min(other.to) - self.from.max(other.from)).max(0.0)
    }
}

/// Номер.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Number {
    /// Свой номер на всё время разговора: место в списке меняется, он — нет.
    pub id: u32,
    pub kind: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub performer: String,
    /// Из чего номер состоит, по порядку. Обычно это один кусок, у склеенного больше.
    pub pieces: Vec<Span>,
    /// Фейды, с. Первый кончается на первом звуке номера, второй начинается после последнего.
    #[serde(default = "old_fade_in")]
    pub fade_in: f64,
    #[serde(default = "old_fade_out")]
    pub fade_out: f64,
    /// Когда договорили последние слова, если номер кончается речью.
    #[serde(default)]
    pub spoken_to: Option<f64>,
}

/// Такие фейды ложились на номера раньше: в планах того времени этих чисел нет.
fn old_fade_in() -> f64 {
    1.3
}

fn old_fade_out() -> f64 {
    2.0
}

impl Number {
    pub fn from(&self) -> f64 {
        self.pieces.first().map_or(0.0, |piece| piece.from)
    }

    pub fn to(&self) -> f64 {
        self.pieces.last().map_or(0.0, |piece| piece.to)
    }

    /// От первого звука номера до последнего.
    fn sound(&self) -> Span {
        Span::new(self.from() + self.fade_in, self.to() - self.fade_out)
    }

    /// Сколько номер звучит, с.
    pub fn seconds(&self) -> f64 {
        self.pieces.iter().map(Span::len).sum()
    }
}

/// Что ИИ сказал об убранном: например «Молитва».
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Note {
    pub what: String,
    pub span: Span,
}

/// Убранный кусок записи.
#[derive(Debug, Clone, PartialEq)]
pub struct Rest {
    pub what: String,
    pub span: Span,
}

/// План нарезки одной записи.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Plan {
    /// Номера по порядку времени.
    pub numbers: Vec<Number>,
    #[serde(default)]
    pub notes: Vec<Note>,
    /// Название всего набора: альбом в тегах и имя папки.
    #[serde(default)]
    pub album: String,
    /// Какой номер `id` свободен.
    next: u32,
}

/// План принят или исправлен: сам план и что сказать об этом ИИ.
#[derive(Debug, Clone, PartialEq)]
pub struct Made {
    pub plan: Plan,
    /// На что ИИ стоит посмотреть.
    pub remarks: Vec<String>,
    /// Что изменилось, словами для человека: «7 и 8 склеены».
    pub changes: Vec<String>,
}

impl Plan {
    /// План из слов ИИ. Ошибка — текст для ИИ: что поправить.
    pub fn propose(map: &Map, said: &Value) -> Result<Made, String> {
        let list = said.get("numbers").and_then(Value::as_array);
        let list = list
            .filter(|list| !list.is_empty())
            .ok_or("в плане нет ни одного номера")?;
        let mut plan = Plan {
            album: text(said, "album"),
            next: 1,
            ..Plan::default()
        };
        let mut remarks = Vec::new();
        for (n, said) in list.iter().enumerate() {
            let number = plan
                .number(map, said, &mut remarks)
                .map_err(|why| format!("номер {}: {why}", n + 1))?;
            plan.numbers.push(number);
        }
        for said in said
            .get("removed")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let span = lines(map, said)?.ok_or("у убранного куска нет from_line и to_line")?;
            plan.notes.push(Note {
                what: capital(&text(said, "what")),
                span,
            });
        }
        plan.settle(None, &mut remarks);
        Ok(Made {
            plan,
            remarks,
            changes: Vec::new(),
        })
    }

    fn number(&mut self, map: &Map, said: &Value, remarks: &mut Vec<String>) -> Result<Number, String> {
        let kind = capital(&text(said, "kind"));
        if kind.is_empty() {
            return Err("не назван вид (kind)".into());
        }
        let span = lines(map, said)?.ok_or("не названы строки from_line и to_line")?;
        let place = find(map, said, span, remarks)?;
        let number = Number {
            id: self.next,
            kind,
            title: text(said, "title"),
            performer: text(said, "performer"),
            pieces: vec![place.span],
            fade_in: place.fade_in,
            fade_out: place.fade_out,
            spoken_to: place.spoken_to,
        };
        self.next += 1;
        Ok(number)
    }

    /// Поставить номера по порядку и развести соседей, которые зашли друг на друга. Номера, которые
    /// в прежнем плане `before` стояли так же, остаются как есть: их мог поставить человек.
    fn settle(&mut self, before: Option<&Plan>, remarks: &mut Vec<String>) {
        self.numbers.sort_by(|a, b| a.from().total_cmp(&b.from()));
        let stood = |number: &Number| {
            let old = before.map(|plan| plan.numbers.as_slice()).unwrap_or_default();
            old.iter()
                .any(|old| old.id == number.id && old.pieces == number.pieces)
        };
        for n in 1..self.numbers.len() {
            if stood(&self.numbers[n - 1]) && stood(&self.numbers[n]) {
                continue;
            }
            let (left, right) = self.numbers.split_at_mut(n);
            let (Some(before), Some(after)) = (left.last_mut(), right.first()) else {
                continue;
            };
            // тишину между ними могут делить оба: чужого звука в ней нет
            let starts = after.sound().from;
            if before.sound().to - starts <= OVERLAP {
                continue;
            }
            let over = before.spoken_to.unwrap_or(before.sound().to) - starts;
            if over > TALKS_OVER {
                remarks.push(format!(
                    "номера {n} и {} пересекались на {over:.0} с: конец {n} сдвинут к началу следующего",
                    n + 1
                ));
            }
            // следующая песня нередко вступает ещё под словами: договорить надо дать
            let spoken = before.spoken_to.filter(|_| over <= TALKS_OVER && !stood(before));
            let ends = spoken.map_or(starts, |spoken| starts.max(spoken + MOVED_FADE));
            let quiet = spoken.map_or(MOVED_FADE, |spoken| ends - spoken);
            let least = before.pieces.last().map_or(0.0, |piece| piece.from + LEAST);
            before.cut_after(ends.max(least));
            before.fade_out = before.fade_out.min(quiet.max(MOVED_FADE));
        }
    }

    /// Тот же план для записи, которая лежит на ленте на `by` секунд позже.
    pub fn shifted(mut self, by: f64) -> Plan {
        let shift = |span: &mut Span| *span = Span::new(span.from + by, span.to + by);
        for number in &mut self.numbers {
            number.pieces.iter_mut().for_each(shift);
            number.spoken_to = number.spoken_to.map(|at| at + by);
        }
        self.notes.iter_mut().for_each(|note| shift(&mut note.span));
        self
    }

    /// План составлен заново: номера, которые звучат там же, где номера прежнего плана, получают их
    /// `id`. Так дорожка и готовый файл номера остаются его, хотя весь список назван снова.
    pub fn keep_ids(&mut self, before: &Plan) {
        let mut free: Vec<&Number> = before.numbers.iter().collect();
        self.next = before.next;
        for number in &mut self.numbers {
            let common = |old: &Number| -> f64 {
                let pieces = |new: &Span| old.pieces.iter().map(|piece| piece.common(new)).sum::<f64>();
                number.pieces.iter().map(pieces).sum()
            };
            let closest = (0..free.len()).max_by(|a, b| common(free[*a]).total_cmp(&common(free[*b])));
            let same =
                closest.filter(|at| common(free[*at]) > 0.5 * free[*at].seconds().max(number.seconds()));
            number.id = match same {
                Some(at) => free.remove(at).id,
                None => {
                    self.next += 1;
                    self.next - 1
                }
            };
        }
    }

    /// Исправить план по словам ИИ. Номера в словах — места в списке до правки.
    pub fn edit(&self, map: &Map, said: &Value) -> Result<Made, String> {
        let list = said.get("changes").and_then(Value::as_array);
        let list = list
            .filter(|list| !list.is_empty())
            .ok_or("нет ни одной правки (changes)")?;
        let ids: Vec<u32> = self.numbers.iter().map(|number| number.id).collect();
        let mut plan = self.clone();
        let (mut remarks, mut changes) = (Vec::new(), Vec::new());
        if let Some(album) = said.get("album").and_then(Value::as_str) {
            plan.album = album.trim().to_string();
        }
        for (n, said) in list.iter().enumerate() {
            let change = plan
                .change(map, &ids, said, &mut remarks)
                .map_err(|why| format!("правка {}: {why}", n + 1))?;
            changes.push(change);
        }
        if plan.numbers.is_empty() {
            return Err("после правок не останется ни одного номера".into());
        }
        plan.settle(Some(self), &mut remarks);
        Ok(Made {
            plan,
            remarks,
            changes,
        })
    }

    /// Убрать номер: его звук уйдёт в «Убрано» под именем `what`, без имени — под своим видом.
    pub(crate) fn take_out(&mut self, id: u32, what: &str) {
        let Some(at) = self.numbers.iter().position(|number| number.id == id) else {
            return;
        };
        let number = self.numbers.remove(at);
        let what = if what.is_empty() {
            number.kind
        } else {
            capital(what)
        };
        self.notes.extend(number.pieces.into_iter().map(|span| Note {
            what: what.clone(),
            span,
        }));
    }

    fn change(
        &mut self,
        map: &Map,
        ids: &[u32],
        said: &Value,
        remarks: &mut Vec<String>,
    ) -> Result<String, String> {
        let place = |plan: &Plan, value: Option<&Value>| -> Result<(usize, usize), String> {
            let place = value.and_then(whole).ok_or("не назван номер (number)")?;
            let id = place.checked_sub(1).and_then(|n| ids.get(n));
            let id = id.ok_or_else(|| format!("номера {place} в плане нет, всего их {}", ids.len()))?;
            let at = plan.numbers.iter().position(|number| number.id == *id);
            Ok((place, at.ok_or_else(|| format!("номера {place} уже нет"))?))
        };
        match text(said, "do").as_str() {
            "set" => {
                let (place, at) = place(self, said.get("number"))?;
                self.set(map, place, at, said, remarks)
            }
            "merge" => {
                let list = said.get("numbers").and_then(Value::as_array);
                let mut places = Vec::new();
                for value in list.into_iter().flatten() {
                    places.push(place(self, Some(value))?);
                }
                self.merge(&mut places, said)
            }
            "split" => {
                let (place, at) = place(self, said.get("number"))?;
                self.split(map, place, at, said, remarks)
            }
            "remove" => {
                let (place, at) = place(self, said.get("number"))?;
                let id = self.numbers[at].id;
                self.take_out(id, &text(said, "what"));
                Ok(format!("Номер {place} убран"))
            }
            "add" => {
                let number = self.number(map, said, remarks)?;
                let text = format!("Добавлен номер «{}»", number.label());
                self.numbers.push(number);
                Ok(text)
            }
            other => Err(format!("незнакомая правка do = «{other}»")),
        }
    }

    fn set(
        &mut self,
        map: &Map,
        place: usize,
        at: usize,
        said: &Value,
        remarks: &mut Vec<String>,
    ) -> Result<String, String> {
        let number = &mut self.numbers[at];
        let mut done = Vec::new();
        for (key, field) in [
            ("kind", &mut number.kind),
            ("title", &mut number.title),
            ("performer", &mut number.performer),
        ] {
            let Some(value) = said.get(key).and_then(Value::as_str) else {
                continue;
            };
            let value = if key == "kind" {
                capital(value)
            } else {
                value.trim().to_string()
            };
            if key == "kind" && value.is_empty() || *field == value {
                continue;
            }
            done.push(match key {
                "kind" => format!("теперь «{value}»"),
                "title" if value.is_empty() => "без названия".to_string(),
                "title" => format!("называется «{value}»"),
                _ if value.is_empty() => "без исполнителя".to_string(),
                _ => format!("исполнитель {value}"),
            });
            *field = value;
        }
        let named = |keys: [&str; 2]| keys.iter().any(|key| said.get(key).is_some_and(|v| !v.is_null()));
        let start = named(["from_line", "first_words"]);
        let end = named(["to_line", "last_words"]);
        let no_amen = without_amen(said);
        if start || end || no_amen {
            let (from, to) = (number.from(), number.to());
            let mut span = Span {
                from: line(map, said, "from_line")?.map_or(from, |line| line.from),
                to: line(map, said, "to_line")?.map_or(to, |line| line.to),
            };
            let mut said = said.clone();
            if no_amen && !end {
                // попросили только убрать «аминь»: номер кончается словами, которые были перед ним
                let (spoken, words) = edges::before_amen(map, from, to)
                    .ok_or_else(|| format!("номер {place} кончается не на «аминь»"))?;
                span.to = spoken;
                said["last_words"] = words.into();
            }
            let found = find(map, &said, span, remarks)?;
            if start {
                number.cut_before(found.span.from);
                number.fade_in = found.fade_in;
            }
            if end || no_amen {
                number.cut_after(found.span.to);
                number.fade_out = found.fade_out;
                number.spoken_to = found.spoken_to;
            }
            if number.from() != from {
                done.push(format!("начало {}", clock(number.from())));
            }
            if number.to() != to {
                done.push(format!("конец {}", clock(number.to())));
            }
        }
        for (key, start) in [("start_shift", true), ("end_shift", false)] {
            let shift = said.get(key).and_then(number_of).unwrap_or(0.0);
            if shift == 0.0 {
                continue;
            }
            let end = map.seconds();
            // звук номера на месте, меняется тишина у края: фейд остаётся в ней
            if start {
                number.cut_before((number.from() + shift).clamp(0.0, end));
                let most = number.fade_in.max(FADE_IN);
                number.fade_in = (number.fade_in - shift).clamp(MOVED_FADE, most);
            } else {
                number.cut_after((number.to() + shift).clamp(0.0, end));
                let most = number.fade_out.max(SPEECH_OUT);
                number.fade_out = (number.fade_out + shift).clamp(MOVED_FADE, most);
            }
            let edge = if start { "начало" } else { "конец" };
            let way = if shift < 0.0 { "раньше" } else { "позже" };
            done.push(format!("{edge} на {} с {way}", short(shift.abs())));
        }
        if number.seconds() < LEAST {
            return Err(format!("номер {place} стал бы короче {LEAST} с"));
        }
        if done.is_empty() {
            return Err(format!("для номера {place} не названо ничего нового"));
        }
        Ok(format!("Номер {place}: {}", done.join(", ")))
    }

    fn merge(&mut self, places: &mut Vec<(usize, usize)>, said: &Value) -> Result<String, String> {
        places.sort_unstable();
        places.dedup();
        if places.len() < 2 {
            return Err("для склейки нужны хотя бы два номера (numbers)".into());
        }
        let mut pieces: Vec<Span> = Vec::new();
        let mut parts: Vec<Number> = places.iter().map(|&(_, at)| self.numbers[at].clone()).collect();
        parts.sort_by(|a, b| a.from().total_cmp(&b.from()));
        for (n, part) in parts.iter().enumerate() {
            let mut next = part.pieces.iter().copied();
            if let Some((before, last)) = n.checked_sub(1).map(|n| &parts[n]).zip(pieces.last_mut()) {
                let (ended, starts) = (before.sound().to, part.sound().from);
                if starts - ended <= KEPT_PAUSE {
                    // короткая пауза между ними остаётся: вырезать нечего
                    last.to = next.next().map_or(last.to, |first| last.to.max(first.to));
                } else if let Some(first) = next.next() {
                    *last = Span::new(last.from, last.to.min(ended + JOINT_REST));
                    pieces.push(Span::new(first.from.max(starts - JOINT_REST), first.to));
                }
            }
            pieces.extend(next);
        }
        let mut joined = parts[0].clone();
        joined.pieces = pieces;
        let last = &parts[parts.len() - 1];
        (joined.fade_out, joined.spoken_to) = (last.fade_out, last.spoken_to);
        for (key, field) in [
            ("kind", &mut joined.kind),
            ("title", &mut joined.title),
            ("performer", &mut joined.performer),
        ] {
            let value = text(said, key);
            if !value.is_empty() {
                *field = if key == "kind" { capital(&value) } else { value };
            }
        }
        let gone: Vec<u32> = parts[1..].iter().map(|number| number.id).collect();
        self.numbers.retain(|number| !gone.contains(&number.id));
        if let Some(first) = self.numbers.iter_mut().find(|number| number.id == joined.id) {
            *first = joined;
        }
        let named: Vec<String> = places.iter().map(|(place, _)| place.to_string()).collect();
        let (last, rest) = named.split_last().ok_or("нечего склеивать")?;
        Ok(format!("Номера {} и {last} склеены", rest.join(", ")))
    }

    fn split(
        &mut self,
        map: &Map,
        place: usize,
        at: usize,
        said: &Value,
        remarks: &mut Vec<String>,
    ) -> Result<String, String> {
        let number = &self.numbers[at];
        let start = line(map, said, "at_line")?.ok_or("не названа строка разреза at_line")?;
        // вторая половина начинается со слов или со строки, первая кончается перед ней
        let whole = Span {
            from: start.from,
            to: number.to(),
        };
        if whole.from <= number.from() || whole.from >= number.to() {
            return Err(format!("строка разреза лежит вне номера {place}"));
        }
        let found = find(map, said, whole, remarks)?;
        // разрез только делит куски: убранное между ними остаётся убранным. Тишина и чужие слова
        // перед второй половиной остаются за первой: её конец ИИ назовёт сам
        let starts = found.span.from + found.fade_in;
        let (mut left, mut right) = (number.clone(), number.clone());
        left.pieces = number.within(number.from(), starts);
        right.pieces = number.within(found.span.from, number.to());
        // край, который лёг на вырезанное между кусками, остаётся там, где был стык
        let fade = |at: f64, edge: f64| {
            if (at - edge).abs() < 0.01 {
                found.fade_in
            } else {
                JOINT_REST
            }
        };
        left.fade_out = fade(left.to(), starts);
        left.spoken_to = None;
        right.fade_in = fade(right.from(), found.span.from);
        right.id = self.next;
        self.next += 1;
        (right.kind, right.title, right.performer) = (
            Some(capital(&text(said, "kind")))
                .filter(|kind| !kind.is_empty())
                .unwrap_or(right.kind),
            text(said, "title"),
            text(said, "performer"),
        );
        if left.seconds() < LEAST || right.seconds() < LEAST {
            return Err(format!("половина номера {place} вышла бы короче {LEAST} с"));
        }
        self.numbers[at] = left;
        self.numbers.insert(at + 1, right);
        Ok(format!("Номер {place} разделён на {}", clock(starts)))
    }

    /// Всё, что в номера не вошло: `seconds` — длина записи.
    pub fn rest(&self, map: &Map) -> Vec<Rest> {
        let mut kept: Vec<Span> = self
            .numbers
            .iter()
            .flat_map(|number| number.pieces.clone())
            .collect();
        kept.sort_by(|a, b| a.from.total_cmp(&b.from));
        let mut rest = Vec::new();
        let mut from = 0.0;
        for span in kept.iter().copied().chain([Span {
            from: map.seconds(),
            to: map.seconds(),
        }]) {
            if span.from - from > LEAST_REST {
                rest.extend(self.name_rest(map, Span { from, to: span.from }));
            }
            from = span.to.max(from);
        }
        rest
    }

    /// Назвать убранный кусок. Если ИИ назвал в нём несколько мест, кусок делится по ним.
    fn name_rest(&self, map: &Map, span: Span) -> Vec<Rest> {
        let mut notes: Vec<&Note> = self
            .notes
            .iter()
            .filter(|note| note.span.common(&span) > 0.5 * note.span.len().min(span.len()))
            .collect();
        notes.sort_by(|a, b| a.span.from.total_cmp(&b.span.from));
        let quiet = |from: f64, to: f64| {
            let sounds: f64 = map
                .runs()
                .iter()
                .filter(|run| run.sound != Sound::Silence)
                .map(|run| (run.to.min(to) - run.from.max(from)).max(0.0))
                .sum();
            sounds < 0.3 * (to - from) || to - from < 3.0
        };
        let unnamed = |from: f64, to: f64| Rest {
            what: if quiet(from, to) { PAUSE } else { OTHER }.to_string(),
            span: Span { from, to },
        };
        if notes.is_empty() {
            return vec![unnamed(span.from, span.to)];
        }
        // граница между двумя названными местами — начало второго
        let mut rest = Vec::new();
        for (n, note) in notes.iter().enumerate() {
            let from = if n == 0 {
                span.from
            } else {
                note.span.from.max(span.from)
            };
            let to = notes
                .get(n + 1)
                .map_or(span.to, |next| next.span.from.min(span.to));
            if to - from > LEAST_REST {
                rest.push(Rest {
                    what: note.what.clone(),
                    span: Span { from, to },
                });
            }
        }
        rest
    }

    /// Что убрано, одной строкой: «молитва × 4 (09:12), пауза × 3 (00:40)».
    pub fn rest_in_words(&self, map: &Map) -> String {
        let mut sums: BTreeMap<String, (usize, f64)> = BTreeMap::new();
        for rest in self.rest(map) {
            let mut letters = rest.what.chars();
            let what = letters
                .next()
                .map(|first| first.to_lowercase().chain(letters).collect());
            let sum = sums.entry(what.unwrap_or_default()).or_default();
            sum.0 += 1;
            sum.1 += rest.span.len();
        }
        let mut sums: Vec<_> = sums.into_iter().collect();
        sums.sort_by(|a, b| b.1 .1.total_cmp(&a.1 .1));
        let words: Vec<String> = sums
            .iter()
            .map(|(what, (count, seconds))| match count {
                1 => format!("{what} ({})", clock(*seconds)),
                _ => format!("{what} × {count} ({})", clock(*seconds)),
            })
            .collect();
        words.join(", ")
    }

    /// План словами для ИИ: места, виды, названия, точное время, строки расшифровки и что убрано.
    pub fn tell(&self, map: &Map) -> String {
        let mut text = String::new();
        for (n, number) in self.numbers.iter().enumerate() {
            let _ = write!(
                text,
                "{}. {} | {} | {}–{} | {}",
                n + 1,
                number.kind,
                if number.title.is_empty() {
                    "без названия"
                } else {
                    &number.title
                },
                clock(number.from()),
                clock(number.to()),
                clock(number.seconds()),
            );
            if !number.performer.is_empty() {
                let _ = write!(text, " | {}", number.performer);
            }
            for (n, piece) in number.pieces.iter().enumerate() {
                let and = if n == 0 { " | " } else { " и " };
                let _ = write!(text, "{and}{}", lines_of(map, *piece));
            }
            text.push('\n');
        }
        let rest: Vec<String> = self
            .rest(map)
            .into_iter()
            .filter(|rest| rest.what != PAUSE)
            .map(|rest| {
                format!(
                    "{} {} ({})",
                    rest.what,
                    lines_of(map, rest.span),
                    clock(rest.span.len())
                )
            })
            .collect();
        if !rest.is_empty() {
            let _ = writeln!(text, "Убрано, кроме пауз: {}", rest.join("; "));
        }
        text
    }
}

/// Строки расшифровки, которые звучат в куске: «строки 12–40».
pub fn lines_of(map: &Map, span: Span) -> String {
    let lines = map.lines();
    // край номера точнее строки: строка, от которой в куске доли секунды, не его
    let inside = |line: &Line| {
        let share = line.to.min(span.to) - line.from.max(span.from);
        line.sound != Sound::Silence && share > LINE_SHARE.min(0.5 * (line.to - line.from))
    };
    let first = lines.iter().position(inside);
    let last = lines.iter().rposition(inside);
    match (first, last) {
        (Some(first), Some(last)) if first == last => format!("строка {}", first + 1),
        (Some(first), Some(last)) => format!("строки {}–{}", first + 1, last + 1),
        _ => "без строк".into(),
    }
}

impl Number {
    /// Как назвать номер в одну строку.
    pub fn label(&self) -> String {
        if self.title.is_empty() {
            self.kind.clone()
        } else {
            format!("{} «{}»", self.kind, self.title)
        }
    }

    /// Что от кусков номера остаётся между этими местами.
    fn within(&self, from: f64, to: f64) -> Vec<Span> {
        let pieces = self.pieces.iter();
        let inside = pieces.map(|piece| Span::new(piece.from.max(from), piece.to.min(to)));
        inside.filter(|piece| !piece.is_empty()).collect()
    }

    /// Сделать `at` началом номера: подрезать или продлить первый кусок.
    fn cut_before(&mut self, at: f64) {
        while self.pieces.len() > 1 && self.pieces[0].to <= at {
            self.pieces.remove(0);
        }
        if let Some(first) = self.pieces.first_mut() {
            *first = Span::new(at.min(first.to), first.to);
        }
    }

    /// Сделать `at` концом номера.
    fn cut_after(&mut self, at: f64) {
        while self.pieces.len() > 1 && self.pieces[self.pieces.len() - 1].from >= at {
            self.pieces.pop();
        }
        if let Some(last) = self.pieces.last_mut() {
            *last = Span::new(last.from, at.max(last.from));
        }
    }
}

/// Найденное место номера.
struct Place {
    span: Span,
    fade_in: f64,
    fade_out: f64,
    spoken_to: Option<f64>,
}

/// Найти точные края: строки говорят где примерно, слова — где именно.
fn find(map: &Map, said: &Value, span: Span, remarks: &mut Vec<String>) -> Result<Place, String> {
    let words = |key| Some(text(said, key)).filter(|words| !words.is_empty());
    let rough = Rough {
        from: span.from,
        to: span.to,
        first: words("first_words"),
        last: words("last_words"),
        no_amen: without_amen(said),
    };
    let edges = edges::find(map, &rough);
    let (from, to) = (edges.from, edges.to);
    let (first, last) = (from + edges.fade_in, to - edges.fade_out);
    if last - first < LEAST_SOUND {
        return Err(format!(
            "между {} и {} не нашлось звука: проверь строки и слова",
            clock(span.from),
            clock(span.to)
        ));
    }
    if !edges.found {
        remarks.push(format!(
            "у номера с {} до {} названные слова рядом не нашлись, край взят по звуку",
            clock(from),
            clock(to)
        ));
    }
    if edges.amen {
        remarks.push(format!(
            "«аминь» сразу после номера с {} до {} уже вошло в него, спрашивать о нём не нужно",
            clock(from),
            clock(to)
        ));
    }
    Ok(Place {
        span: Span::new(from, to),
        fade_in: edges.fade_in,
        fade_out: edges.fade_out,
        spoken_to: edges.spoken_to,
    })
}

/// Человек попросил кончить номер до «аминь».
fn without_amen(said: &Value) -> bool {
    said.get("no_amen").and_then(Value::as_bool).unwrap_or(false)
}

/// Строки `from_line` и `to_line` как время. Без них — `None`.
fn lines(map: &Map, said: &Value) -> Result<Option<Span>, String> {
    let (Some(from), Some(to)) = (line(map, said, "from_line")?, line(map, said, "to_line")?) else {
        return Ok(None);
    };
    if to.to <= from.from {
        return Err("to_line стоит раньше from_line".into());
    }
    Ok(Some(Span::new(from.from, to.to)))
}

fn line(map: &Map, said: &Value, key: &str) -> Result<Option<Span>, String> {
    let Some(value) = said.get(key).filter(|value| !value.is_null()) else {
        return Ok(None);
    };
    let place = whole(value).ok_or_else(|| format!("{key} должен быть номером строки"))?;
    let line = place.checked_sub(1).and_then(|n| map.lines().get(n));
    let line = line.ok_or_else(|| format!("строки {place} нет, всего строк {}", map.lines().len()))?;
    Ok(Some(Span {
        from: line.from,
        to: line.to,
    }))
}

/// Целое число: ИИ иногда пишет его строкой.
fn whole(value: &Value) -> Option<usize> {
    let number = number_of(value)?;
    (number >= 0.0 && number.fract() == 0.0).then_some(number as usize)
}

fn number_of(value: &Value) -> Option<f64> {
    match value {
        Value::Number(number) => number.as_f64(),
        Value::String(text) => text.trim().replace(',', ".").parse().ok(),
        _ => None,
    }
    .filter(|number| number.is_finite())
}

fn text(said: &Value, key: &str) -> String {
    said.get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim()
        .to_string()
}

/// С большой буквы.
fn capital(text: &str) -> String {
    let mut letters = text.trim().chars();
    letters
        .next()
        .map_or_else(String::new, |first| first.to_uppercase().chain(letters).collect())
}

/// Число с запятой, без лишних нулей: `1,5`.
fn short(number: f64) -> String {
    let text = format!("{number:.1}");
    text.trim_end_matches('0').trim_end_matches('.').replace('.', ",")
}
