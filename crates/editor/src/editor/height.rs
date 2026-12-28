//! Высота дорожек на ленте: одна на все и своя у тех, которым её поменяли отдельно.
//!
//! Это вид, а не звук, как и масштаб по времени: в историю отмены высота не попадает и несохранённым
//! проект не делает. Общую высоту программа помнит между запусками, а свои ложатся в файл проекта,
//! когда его сохраняют.

use super::Editor;
use mixpilot_editor_core::file::Look;
use mixpilot_editor_core::{Project, TrackId};
use std::collections::BTreeMap;

/// Обычная высота дорожки, точек экрана: в её панели видно всё.
pub const TRACK_HEIGHT: f32 = 104.0;
/// Самая низкая дорожка: в её панели остаётся одна строка с именем и кнопками M, S, FX.
pub const TRACK_HEIGHT_LEAST: f32 = 30.0;
/// Самая высокая.
pub const TRACK_HEIGHT_MOST: f32 = 480.0;

/// Во сколько раз своя высота может отличаться от общей: больше не бывает и между самой низкой и
/// самой высокой дорожкой.
const OWN_MOST: f32 = TRACK_HEIGHT_MOST / TRACK_HEIGHT_LEAST;

fn allowed(height: f32) -> f32 {
    if height.is_finite() {
        height.clamp(TRACK_HEIGHT_LEAST, TRACK_HEIGHT_MOST)
    } else {
        TRACK_HEIGHT
    }
}

/// Высота дорожек.
#[derive(Clone, Debug, PartialEq)]
pub struct Heights {
    /// Высота дорожек, у которых нет своей. Не округляется: медленный поворот колеса меняет её на
    /// доли точки.
    all: f32,
    /// Дорожки со своей высотой: во сколько раз они выше остальных. Вместе с остальными растут и
    /// они. Высота удалённой дорожки помнится: отмена вернёт её такой, какой она была.
    own: BTreeMap<TrackId, f32>,
}

impl Default for Heights {
    fn default() -> Heights {
        Heights {
            all: TRACK_HEIGHT,
            own: BTreeMap::new(),
        }
    }
}

impl Heights {
    /// Общая высота.
    pub fn all(&self) -> f32 {
        self.all
    }

    pub fn set_all(&mut self, height: f32) {
        self.all = allowed(height);
    }

    /// Высота дорожки: целое число точек, чтобы строки в её панели не размывались.
    pub fn of(&self, track: TrackId) -> f32 {
        let own = self.own.get(&track).copied().unwrap_or(1.0);
        allowed(self.all * own).round()
    }

    /// Есть ли у дорожки своя высота.
    pub fn is_own(&self, track: TrackId) -> bool {
        self.own.contains_key(&track)
    }

    /// Дать дорожке свою высоту.
    pub fn set(&mut self, track: TrackId, height: f32) {
        self.own.insert(track, allowed(height) / self.all);
    }

    /// Дорожка снова такая же, как остальные.
    pub fn forget(&mut self, track: TrackId) {
        self.own.remove(&track);
    }

    /// Все дорожки снова обычной высоты.
    pub fn reset(&mut self) {
        *self = Heights::default();
    }

    /// Взять свои высоты из файла проекта. Общая остаётся: она у человека одна на все проекты.
    pub(super) fn take_look(&mut self, look: Look) {
        self.own = look.track_heights;
        self.own
            .retain(|_, own| (1.0 / OWN_MOST..=OWN_MOST).contains(own));
    }

    /// Свои высоты дорожек проекта, какими они лягут в его файл.
    pub(super) fn look(&self, project: &Project) -> Look {
        let own = self.own.iter().map(|(track, own)| (*track, *own));
        Look {
            track_heights: own.filter(|(track, _)| project.track(*track).is_some()).collect(),
        }
    }
}

impl Editor {
    /// Высота дорожек на ленте.
    pub fn heights(&self) -> &Heights {
        &self.heights
    }

    /// Дорожкам дали свою высоту, которой ещё нет в файле проекта.
    pub fn look_unsaved(&self) -> bool {
        self.heights.look(self.project()) != self.look_saved
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIRST: TrackId = TrackId(1);
    const SECOND: TrackId = TrackId(2);

    #[test]
    fn a_track_with_its_own_height_grows_with_the_others() {
        let mut heights = Heights::default();
        heights.set(FIRST, 208.0);
        assert_eq!((heights.of(FIRST), heights.of(SECOND)), (208.0, 104.0));
        heights.set_all(156.0);
        assert_eq!((heights.of(FIRST), heights.of(SECOND)), (312.0, 156.0));
        heights.forget(FIRST);
        assert_eq!(heights.of(FIRST), 156.0);
        heights.set(FIRST, 60.0);
        heights.reset();
        assert_eq!((heights.of(FIRST), heights.of(SECOND)), (104.0, 104.0));
        assert!(!heights.is_own(FIRST));
    }

    #[test]
    fn the_height_stays_within_reason() {
        let mut heights = Heights::default();
        heights.set_all(1e9);
        assert_eq!(heights.all(), TRACK_HEIGHT_MOST);
        heights.set_all(-1.0);
        assert_eq!(heights.all(), TRACK_HEIGHT_LEAST);
        heights.set_all(f32::NAN);
        assert_eq!(heights.all(), TRACK_HEIGHT);
        heights.set(FIRST, 1e9);
        heights.set(SECOND, -5.0);
        assert_eq!(heights.of(FIRST), TRACK_HEIGHT_MOST);
        assert_eq!(heights.of(SECOND), TRACK_HEIGHT_LEAST);
        // своя высота помнится и там, где дорожке уже некуда расти или сжиматься
        heights.set_all(TRACK_HEIGHT_LEAST);
        assert_eq!(heights.of(SECOND), TRACK_HEIGHT_LEAST);
        heights.set_all(208.0);
        assert_eq!((heights.of(FIRST), heights.of(SECOND)), (TRACK_HEIGHT_MOST, 60.0));
    }

    #[test]
    fn odd_heights_from_a_file_are_skipped() {
        let mut heights = Heights::default();
        let odd = [(1, 2.0), (2, 0.0), (3, f32::NAN), (4, 1e6), (5, -1.0), (6, 0.5)];
        heights.take_look(Look {
            track_heights: odd.map(|(track, own)| (TrackId(track), own)).into(),
        });
        assert_eq!(heights.own, [(TrackId(1), 2.0), (TrackId(6), 0.5)].into());
    }
}
