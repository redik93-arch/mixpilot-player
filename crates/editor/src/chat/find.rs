//! Где на ленте лежит запись, с которой работает чат.
//!
//! Человек может удалить дорожки и положить ту же запись заново, подвинуть её или сделать громче. Слова
//! и план от этого не меняются, поэтому чат находит запись сам: ни слушать её, ни составлять план второй
//! раз не нужно.

use super::hearing::{self, Known};
use super::tools::tape_of;
use super::work::Work;
use super::Chat;
use crate::editor::Editor;
use mixpilot_assistant::cut::Tape;
use mixpilot_editor_core::{Project, SourceId, Time};
use std::path::Path;

/// Записи, длины которых расходятся больше чем на столько, с, — точно разные.
const SAME_LENGTH: f64 = 0.5;

impl Chat {
    /// Проект изменился: если запись переложили, найти её и продолжить с того же плана. Если отменой
    /// вернулась прежняя нарезка, возвращается и работа над ней.
    pub(super) fn follow_recording(&mut self, editor: &Editor) {
        let serial = editor.session().serial();
        if self.followed.replace(serial) == Some(serial) {
            return;
        }
        if self.work.as_ref().is_none_or(|work| work.is_here(editor)) {
            return;
        }
        let returned = self.earlier.iter().rposition(|work| work.is_cut(editor));
        let next = match returned {
            Some(at) => Some(self.earlier.remove(at)),
            None => self.moved(editor),
        };
        if let Some(next) = next {
            self.turn_to(next);
        }
    }

    /// Взяться за послушанную запись. Если это та, с которой уже работали, её план остаётся.
    pub(super) fn take_up(&mut self, editor: &Editor, tape: Tape) {
        let map = self.map_of(&tape);
        let mut known = self.work.iter().chain(self.earlier.iter().rev());
        let next = match known.find_map(|work| Some((work, self.shift(&work.tape, &tape)?))) {
            Some((work, by)) => work.moved(editor, tape, map, by),
            None => Work::new(tape, map),
        };
        self.turn_to(next);
    }

    /// Прежняя работа нужна, только пока её нарезку можно вернуть отменой.
    fn turn_to(&mut self, next: Work) {
        let before = self.work.replace(next);
        self.earlier.extend(before.filter(Work::was_cut));
        self.changed();
    }

    /// Та же запись на новом месте ленты, вместе с планом.
    fn moved(&mut self, editor: &Editor) -> Option<Work> {
        let project = editor.project();
        self.recognise(project);
        let work = self.work.as_ref()?;
        let places = project.tracks.iter().filter_map(|track| {
            let tape = Tape::of(project, track.id, |_, _| false)?;
            Some((self.shift(&work.tape, &tape)?, track.id))
        });
        // запись положили дважды: берётся та, что ближе к прежнему месту
        let (by, track) = places.min_by_key(|(by, _)| by.0.abs())?;
        let tape = tape_of(editor, track)?;
        let map = self.map_of(&tape);
        Some(work.moved(editor, tape, map, by))
    }

    /// На сколько запись с ленты `ours` сдвинута на ленте `theirs`. `None` — записи там разные.
    fn shift(&self, ours: &Tape, theirs: &Tape) -> Option<Time> {
        let key = |source: SourceId| self.known.get(&source).map(|known| &known.key);
        ours.shift_to(theirs, |a, b| a == b || key(a).is_some() && key(a) == key(b))
    }

    /// Найти среди записей проекта те, что уже послушаны: файл мог прийти из другой папки.
    fn recognise(&mut self, project: &Project) {
        for source in &project.sources {
            if self.known.contains_key(&source.id) {
                continue;
            }
            let seconds = source.duration().as_secs_f64();
            let mut alike = self
                .known
                .values()
                .filter(|known| (known.hearing.seconds - seconds).abs() <= SAME_LENGTH)
                .peekable();
            if alike.peek().is_none() {
                continue;
            }
            let Ok(key) = hearing::key(Path::new(&source.path)) else {
                continue;
            };
            if let Some(known) = alike.find(|known| known.key == key) {
                let known = Known {
                    source: source.id,
                    ..known.clone()
                };
                self.known.insert(source.id, known);
            }
        }
    }
}
