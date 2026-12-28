//! Показать номер на ленте и проиграть его: целиком, один край или края всех номеров подряд.

use super::work::Place;
use super::Chat;
use crate::editor::Editor;
use mixpilot_assistant::plan::Number;
use mixpilot_editor_core::Time;
use std::collections::VecDeque;

/// Сколько звука играть у края, с, кроме фейда: хватает, чтобы услышать, не съедено ли слово.
const EDGE: f64 = 3.0;
/// Столько места видно вокруг края, с, и такая доля окна — под номер целиком.
const AROUND: f64 = 12.0;
const FILLS: f64 = 0.8;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Edge {
    Start,
    End,
}

/// Отрезок, который надо проиграть.
#[derive(Debug, Clone, Copy)]
struct Leg {
    number: u32,
    place: Place,
    from: Time,
    to: Time,
    /// Показать место крупно: слушают край.
    close: bool,
}

/// Прослушивание отрезков подряд.
pub(super) struct Tour {
    now: Leg,
    next: VecDeque<Leg>,
}

impl Tour {
    /// Начать. `None` — играть нечего или сейчас нельзя: идёт запись со входа.
    fn start(editor: &mut Editor, legs: Vec<Leg>) -> Option<Tour> {
        let mut next = VecDeque::from(legs);
        let now = next.pop_front()?;
        if editor.held_by_recording() {
            return None;
        }
        reveal(editor, &now);
        editor.set_cursor(now.from);
        if !editor.playing() {
            editor.toggle_play();
        }
        Some(Tour { now, next })
    }

    /// Номер, который играет.
    pub fn number(&self) -> Option<u32> {
        Some(self.now.number)
    }

    /// Где он лежит на ленте.
    pub fn place(&self) -> Place {
        self.now.place
    }

    /// Перейти к следующему отрезку, если нынешний кончился. `false` — всё проиграно или человек
    /// остановил звук сам.
    pub fn tick(&mut self, editor: &mut Editor) -> bool {
        let Some(at) = editor.playhead() else {
            return false;
        };
        // звук ушёл отсюда не сам: человек щёлкнул в другое место
        let slack = Time::from_secs_f64(0.5);
        if at + slack < self.now.from || at > self.now.to + slack + slack {
            return false;
        }
        if at < self.now.to {
            return true;
        }
        match self.next.pop_front() {
            Some(leg) => {
                self.now = leg;
                reveal(editor, &leg);
                editor.set_cursor(leg.from);
                true
            }
            None => {
                editor.stop_and_return();
                false
            }
        }
    }
}

/// Показать отрезок на ленте: его дорожку и его место.
fn reveal(editor: &mut Editor, leg: &Leg) {
    editor.show_track(leg.place.track);
    let (from, to) = if leg.close {
        let edge = if leg.from == leg.place.from {
            leg.from
        } else {
            leg.to
        };
        let edge = edge.as_secs_f64();
        (edge - AROUND / 2.0, edge + AROUND / 2.0)
    } else {
        let (from, to) = (leg.place.from.as_secs_f64(), leg.place.to.as_secs_f64());
        let margin = (to - from) * (1.0 / FILLS - 1.0) / 2.0;
        (from - margin, to + margin)
    };
    editor.show_time(from, to);
}

impl Chat {
    /// Показать номер и проиграть его: целиком или один край.
    pub(super) fn show(&mut self, editor: &mut Editor, number: u32, edge: Option<Edge>) {
        let now = self.now(editor);
        let leg = now.zip(self.work.as_ref()).and_then(|(now, work)| {
            let place = work.place(editor, &now, number)?;
            let number = now.plan.numbers.iter().find(|known| known.id == number)?;
            Some(match edge {
                None => whole(number, place),
                Some(edge) => at_edge(number, place, edge),
            })
        });
        self.tour = leg.and_then(|leg| Tour::start(editor, vec![leg]));
    }

    /// Проиграть подряд начало и конец каждого номера.
    pub(super) fn play_edges(&mut self, editor: &mut Editor) {
        let Some((now, work)) = self.now(editor).zip(self.work.as_ref()) else {
            return;
        };
        let legs = now.plan.numbers.iter().filter_map(|number| {
            let place = work.place(editor, &now, number.id)?;
            Some([Edge::Start, Edge::End].map(|edge| at_edge(number, place, edge)))
        });
        let legs = legs.flatten().collect();
        self.tour = Tour::start(editor, legs);
    }

    pub(super) fn quiet(&mut self, editor: &mut Editor) {
        if self.tour.take().is_some() {
            editor.stop_and_return();
        }
    }
}

fn whole(number: &Number, place: Place) -> Leg {
    Leg {
        number: number.id,
        place,
        from: place.from,
        to: place.to,
        close: false,
    }
}

fn at_edge(number: &Number, place: Place, edge: Edge) -> Leg {
    let fade = match edge {
        Edge::Start => number.fade_in,
        Edge::End => number.fade_out,
    };
    let long = Time::from_secs_f64(fade + EDGE).min(place.to - place.from);
    let (from, to) = match edge {
        Edge::Start => (place.from, place.from + long),
        Edge::End => (place.to - long, place.to),
    };
    Leg {
        number: number.id,
        place,
        from,
        to,
        close: true,
    }
}
