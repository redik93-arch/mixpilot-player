//! Нарезка: план номеров становится дорожками проекта.
//!
//! Записи на диске нарезка не трогает: каждый номер ложится на свою дорожку куском той же записи и
//! на то же место ленты, где он звучал. Всё, что в номера не вошло, лежит на заглушенной дорожке
//! «Убрано», поэтому вернуть можно любое место. Весь план — одно действие, и отменяется оно одним
//! шагом.

use crate::hearing::Hearing;
use crate::map::{Map, Part};
use crate::names;
use crate::plan::{Number, Plan, Span};
use mixpilot_editor_core::{
    Action, Channels, Fade, FadeShape, Item, NewItem, NewTrack, Project, SourceId, Time, Track, TrackId,
    MIN_ITEM_LEN,
};
use serde::{Deserialize, Serialize};

/// Дорожка со всем, что в номера не вошло.
pub const REMOVED: &str = "Убрано";
/// Склеенные куски заходят друг на друга, с: на стыке не слышно, что шум зала другой.
const JOINT: f64 = 0.1;
/// Где звук обрывается не в нуле, такой фейд убирает щелчок, с.
const NO_CLICK: f64 = 0.004;
/// Края, которые разошлись не больше чем на столько, — те же самые, с.
const SAME: f64 = 0.002;

/// Кусок записи на ленте.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Piece {
    pub source: SourceId,
    /// Где кусок начинается на ленте.
    pub pos: Time,
    pub len: Time,
    /// С какого места записи он взят.
    pub offset: Time,
    pub gain_db: f32,
    pub channels: Channels,
    pub fade_in: Fade,
    pub fade_out: Fade,
    /// Звук продолжает предыдущий кусок без разрыва: рекордер просто начал новый файл.
    pub goes_on: bool,
}

impl Piece {
    fn end(&self) -> Time {
        self.pos + self.len
    }
}

/// Дорожка с записью, какой она была до нарезки.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Tape {
    pub track: TrackId,
    /// По порядку на ленте.
    pub pieces: Vec<Piece>,
}

/// Где лежит нарезанное.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Laid {
    /// Номер плана ([`Number::id`]) и его дорожка.
    pub numbers: Vec<(u32, TrackId)>,
    pub removed: Option<TrackId>,
}

impl Laid {
    /// Разобрать, какая дорожка чья: `tracks` — дорожки действия [`Tape::cut`] по порядку.
    pub fn new(plan: &Plan, tracks: &[TrackId]) -> Laid {
        let ids = plan.numbers.iter().map(|number| number.id);
        Laid {
            numbers: ids.zip(tracks.iter().copied()).collect(),
            removed: tracks.get(plan.numbers.len()).copied(),
        }
    }

    /// Дорожка номера.
    pub fn track(&self, number: u32) -> Option<TrackId> {
        let found = self.numbers.iter().find(|(id, _)| *id == number);
        found.map(|(_, track)| *track)
    }
}

impl Tape {
    /// Запись, которая лежит на дорожке. Если дорожки нет или она пустая — `None`.
    ///
    /// `goes_on` отвечает, продолжает ли второй элемент первый без разрыва звука.
    pub fn of(project: &Project, track: TrackId, goes_on: impl Fn(&Item, &Item) -> bool) -> Option<Tape> {
        let items: Vec<&Item> = project
            .track(track)?
            .items
            .iter()
            .filter(|item| !item.mute)
            .collect();
        let pieces: Vec<Piece> = items
            .iter()
            .enumerate()
            .map(|(n, item)| Piece {
                source: item.source,
                pos: item.pos,
                len: item.len,
                offset: item.offset,
                gain_db: item.gain_db,
                channels: item.channels,
                fade_in: item.fade_in,
                fade_out: item.fade_out,
                goes_on: n > 0 && items[n - 1].end() == item.pos && goes_on(items[n - 1], item),
            })
            .collect();
        (!pieces.is_empty()).then_some(Tape { track, pieces })
    }

    /// Лежит ли запись на своей дорожке так же, как лежала, когда её слушали.
    pub fn still_there(&self, project: &Project) -> bool {
        let now = Tape::of(project, self.track, |_, _| false);
        let bare = |tape: &Tape| -> Vec<Piece> {
            let pieces = tape.pieces.iter().cloned();
            pieces
                .map(|piece| Piece {
                    goes_on: false,
                    ..piece
                })
                .collect()
        };
        now.is_some_and(|now| bare(&now) == bare(self))
    }

    /// Та же ли запись лежит на `other`, и на сколько она там сдвинута. `same` отвечает, одна ли запись в
    /// двух файлах проекта.
    ///
    /// Громкость, каналы, фейды и разрезы на месте не в счёт: слова и время в записи от них не меняются.
    pub fn shift_to(&self, other: &Tape, same: impl Fn(SourceId, SourceId) -> bool) -> Option<Time> {
        let (ours, theirs) = (self.whole(), other.whole());
        let shift = theirs.first()?.pos - ours.first()?.pos;
        let alike = |(a, b): (&Piece, &Piece)| {
            b.pos - a.pos == shift && (a.offset, a.len) == (b.offset, b.len) && same(a.source, b.source)
        };
        (ours.len() == theirs.len() && ours.iter().zip(&theirs).all(alike)).then_some(shift)
    }

    /// Куски, в которых разрезанное на месте снова целое.
    fn whole(&self) -> Vec<Piece> {
        let mut whole: Vec<Piece> = Vec::new();
        for piece in &self.pieces {
            match whole.last_mut() {
                Some(last)
                    if last.source == piece.source
                        && last.end() == piece.pos
                        && last.offset + last.len == piece.offset =>
                {
                    last.len += piece.len;
                }
                _ => whole.push(piece.clone()),
            }
        }
        whole
    }

    /// Сколько в ленте звука, с.
    pub fn seconds(&self) -> f64 {
        self.pieces.iter().map(|piece| piece.len.as_secs_f64()).sum()
    }

    /// Записи, из которых лента состоит, по порядку и без повторов.
    pub fn sources(&self) -> Vec<SourceId> {
        let mut sources = Vec::new();
        for piece in &self.pieces {
            if !sources.contains(&piece.source) {
                sources.push(piece.source);
            }
        }
        sources
    }

    /// Карта ленты. `heard` отдаёт услышанное в записи; кусок без него считается тишиной.
    pub fn map<'a>(&self, heard: impl Fn(SourceId) -> Option<&'a Hearing>) -> Map {
        let parts: Vec<Part> = self
            .pieces
            .iter()
            .filter_map(|piece| {
                Some(Part {
                    hearing: heard(piece.source)?,
                    at: piece.pos.as_secs_f64(),
                    offset: piece.offset.as_secs_f64(),
                    len: piece.len.as_secs_f64(),
                })
            })
            .collect();
        Map::new(&parts)
    }

    /// Действие, которое раскладывает план по дорожкам: сначала номера по порядку, последней
    /// «Убрано».
    ///
    /// `before` — прежний план и где он лежит, если запись уже нарезана. Номера, которых правка не
    /// касалась, остаются как есть, вместе со всем, что человек сделал на их дорожках руками.
    pub fn cut(&self, project: &Project, map: &Map, plan: &Plan, before: Option<(&Plan, &Laid)>) -> Action {
        let laid = before.map(|(_, laid)| laid);
        let track_of = |id: u32| project.track(laid?.track(id)?);
        let removed = laid.and_then(|laid| project.track(laid.removed?));
        // новые дорожки звучат, как звучала дорожка записи
        let like = match before {
            Some(_) => removed,
            None => project.track(self.track),
        }
        .map(|track| track.id);
        let mut tracks = Vec::with_capacity(plan.numbers.len() + 1);
        for (n, number) in plan.numbers.iter().enumerate() {
            let old = before.and_then(|(plan, _)| plan.numbers.iter().find(|old| old.id == number.id));
            let track = track_of(number.id);
            let items = match (old, track) {
                (Some(old), Some(track)) if old.pieces == number.pieces => {
                    let named = (&old.kind, &old.title) == (&number.kind, &number.title);
                    (!named).then(|| rename(track, number))
                }
                _ => Some(self.lay(number, project.sample_rate, old.zip(track))),
            };
            tracks.push(NewTrack {
                keep: track.map(|track| track.id),
                like: if track.is_none() { like } else { None },
                name: names::track(n + 1, &number.kind),
                mute: false,
                items,
            });
        }
        let rest = plan.rest(map).into_iter().flat_map(|rest| {
            let (from, to) = frames(rest.span, project.sample_rate);
            let mut items = self.between(from, to, from, &rest.what);
            soften(&mut items);
            items
        });
        tracks.push(NewTrack {
            keep: removed.map(|track| track.id),
            like: if removed.is_none() { like } else { None },
            name: REMOVED.to_string(),
            mute: true,
            items: Some(rest.collect()),
        });
        let remove = match laid {
            Some(laid) => laid
                .numbers
                .iter()
                .filter(|(id, _)| plan.numbers.iter().all(|number| number.id != *id))
                .filter_map(|(_, track)| project.track(*track))
                .map(|track| track.id)
                .collect(),
            None => like.into_iter().collect(),
        };
        Action::Arrange { remove, tracks }
    }

    /// Элементы номера. Если он уже лежал на дорожке, громкость, каналы и фейды, которые поправил
    /// человек, берутся оттуда. `before` — каким номер был и его дорожка.
    fn lay(&self, number: &Number, rate: u32, before: Option<(&Number, &Track)>) -> Vec<NewItem> {
        let name = names::item(&number.kind, &number.title);
        let joint = Fade {
            len: Time::from_secs_f64(JOINT).snap_to_frames(rate),
            shape: FadeShape::EqualPower,
        };
        let mut items: Vec<NewItem> = Vec::new();
        let mut end = Time::ZERO;
        for span in &number.pieces {
            let (from, to) = frames(*span, rate);
            // первый кусок стоит, где звучал, следующие придвигаются к нему
            let start = if items.is_empty() { from } else { end - joint.len };
            let mut next = self.between(from, to, start, &name);
            if let (Some(left), Some(right)) = (items.last_mut(), next.first_mut()) {
                (left.fade_out, right.fade_in) = (joint, joint);
            }
            items.append(&mut next);
            end = start + (to - from);
        }
        let old = before.map(|(old, _)| fades(old, rate));
        let before = before
            .map(|(_, track)| track.items.as_slice())
            .unwrap_or_default();
        for item in &mut items {
            let same = |old: &&Item| {
                let common = (old.source_end().min(item.offset + item.len)) - old.offset.max(item.offset);
                old.source == item.source && common > Time::ZERO
            };
            if let Some(old) = before.iter().find(same) {
                (item.gain_db, item.channels, item.mute) = (old.gain_db, old.channels, old.mute);
            }
        }
        let (fade_in, fade_out) = fades(number, rate);
        let by_hand = |fade: Fade, ours: Option<Fade>| Some(fade).filter(|fade| ours != Some(*fade));
        if let Some(first) = items.first_mut() {
            let own = before
                .first()
                .and_then(|item| by_hand(item.fade_in, old.map(|old| old.0)));
            first.fade_in = own.unwrap_or(fade_in);
        }
        if let Some(last) = items.last_mut() {
            let own = before
                .last()
                .and_then(|item| by_hand(item.fade_out, old.map(|old| old.1)));
            last.fade_out = own.unwrap_or(fade_out);
        }
        // звук из других записей, который человек положил рядом, остаётся на месте
        let foreign = before.iter().filter(|item| self.place(item).is_none());
        items.extend(foreign.map(copy));
        items
    }

    /// Куски ленты от `from` до `to`, поставленные с места `start`.
    fn between(&self, from: Time, to: Time, start: Time, name: &str) -> Vec<NewItem> {
        let mut items: Vec<NewItem> = Vec::new();
        for piece in &self.pieces {
            let (left, right) = (piece.pos.max(from), piece.end().min(to));
            if right - left < MIN_ITEM_LEN {
                continue;
            }
            let mut item = NewItem {
                source: piece.source,
                name: name.to_string(),
                pos: start + (left - from),
                len: right - left,
                offset: piece.offset + (left - piece.pos),
                gain_db: piece.gain_db,
                mute: false,
                channels: piece.channels,
                fade_in: if left == piece.pos {
                    piece.fade_in
                } else {
                    Fade::default()
                },
                fade_out: if right == piece.end() {
                    piece.fade_out
                } else {
                    Fade::default()
                },
            };
            if let Some(last) = items.last_mut().filter(|_| !piece.goes_on) {
                last.fade_out = no_click(last.fade_out);
                item.fade_in = no_click(item.fade_in);
            }
            items.push(item);
        }
        items
    }

    /// План, каким его оставил человек: края, которые он подвинул на ленте руками, новые имена,
    /// удалённые дорожки.
    pub fn follow(&self, project: &Project, plan: &Plan, laid: &Laid) -> Plan {
        let mut plan = plan.clone();
        let mut gone = Vec::new();
        for (n, number) in plan.numbers.iter_mut().enumerate() {
            let track = laid.track(number.id).and_then(|id| project.track(id));
            let Some(track) = track.filter(|track| !track.items.is_empty()) else {
                gone.push(number.id);
                continue;
            };
            let spans = self.spans(track);
            let same = spans.len() == number.pieces.len()
                && spans
                    .iter()
                    .zip(&number.pieces)
                    .all(|(a, b)| (a.from - b.from).abs() <= SAME && (a.to - b.to).abs() <= SAME);
            if !same && !spans.is_empty() {
                number.pieces = spans;
            }
            if track.name != names::track(n + 1, &number.kind) {
                let kind = names::kind_of(&track.name);
                if !kind.is_empty() {
                    number.kind = kind.to_string();
                }
            }
            let mut named = track.items.iter().filter(|item| self.place(item).is_some());
            if let Some(first) = named
                .next()
                .filter(|first| named.all(|item| item.name == first.name))
            {
                let name = first.name.trim();
                if name != names::item(&number.kind, &number.title) && !name.is_empty() {
                    number.title = name.to_string();
                }
            }
        }
        for id in gone {
            plan.take_out(id, "");
        }
        plan
    }

    /// Какие места ленты лежат на дорожке, по порядку.
    fn spans(&self, track: &Track) -> Vec<Span> {
        let mut spans: Vec<Span> = Vec::new();
        for from in track.items.iter().filter(|item| !item.mute) {
            let Some(at) = self.place(from) else {
                continue;
            };
            let span = Span::new(at.as_secs_f64(), (at + from.len).as_secs_f64());
            match spans.last_mut() {
                // человек разрезал элемент или рекордер начал новый файл: место на ленте одно
                Some(last) if (span.from - last.to).abs() <= SAME => last.to = span.to,
                _ => spans.push(span),
            }
        }
        spans
    }

    /// Где на ленте до нарезки звучало начало элемента. Элементу из чужой записи места нет.
    fn place(&self, item: &Item) -> Option<Time> {
        let common = |piece: &&Piece| {
            (piece.offset + piece.len).min(item.source_end()) - piece.offset.max(item.offset)
        };
        let pieces = self.pieces.iter().filter(|piece| piece.source == item.source);
        let piece = pieces
            .max_by_key(common)
            .filter(|piece| common(piece) > Time::ZERO)?;
        Some((piece.pos + (item.offset - piece.offset)).max(Time::ZERO))
    }
}

/// Края куска на границах кадров проекта.
fn frames(span: Span, rate: u32) -> (Time, Time) {
    let on_frame = |seconds: f64| Time::from_secs_f64(seconds).max(Time::ZERO).snap_to_frames(rate);
    (on_frame(span.from), on_frame(span.to))
}

/// Плавный вход номера и плавный уход.
fn fades(number: &Number, rate: u32) -> (Fade, Fade) {
    let fade = |seconds: f64| Fade {
        len: Time::from_secs_f64(seconds).snap_to_frames(rate),
        // громкость растёт сразу, без ступеньки: так сделано в монтажах хозяина записей
        shape: FadeShape::Fast,
    };
    (fade(number.fade_in), fade(number.fade_out))
}

/// Стык, на котором звук может оборваться не в нуле, получает фейд, если его ещё нет.
fn no_click(fade: Fade) -> Fade {
    if fade.len > Time::ZERO {
        return fade;
    }
    Fade {
        len: Time::from_secs_f64(NO_CLICK),
        shape: FadeShape::Linear,
    }
}

/// Убрать щелчки с краёв куска, который целиком ни к чему не примыкает.
fn soften(items: &mut [NewItem]) {
    if let Some(first) = items.first_mut() {
        first.fade_in = no_click(first.fade_in);
    }
    if let Some(last) = items.last_mut() {
        last.fade_out = no_click(last.fade_out);
    }
}

/// То, что лежит на дорожке, под именем номера.
fn rename(track: &Track, number: &Number) -> Vec<NewItem> {
    let name = names::item(&number.kind, &number.title);
    let items = track.items.iter().map(copy);
    items
        .map(|item| NewItem {
            name: name.clone(),
            ..item
        })
        .collect()
}

fn copy(item: &Item) -> NewItem {
    NewItem {
        source: item.source,
        name: item.name.clone(),
        pos: item.pos,
        len: item.len,
        offset: item.offset,
        gain_db: item.gain_db,
        mute: item.mute,
        channels: item.channels,
        fade_in: item.fade_in,
        fade_out: item.fade_out,
    }
}
