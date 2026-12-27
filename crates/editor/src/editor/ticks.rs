//! Галочки на дорожках: ими выделяют несколько дорожек, чтобы удалить их сразу.
//!
//! Выделено бывает что-то одно: или элементы на ленте, или дорожки. Галочка снимает выделение
//! элементов, а нажатие на ленту снимает галочки, поэтому Delete удаляет ровно то, что подсвечено.
//! И элементы, и дорожки вместе выделяет только Ctrl+A. Выбранная дорожка, та, на которую ляжет
//! импорт, от галочек не зависит.

use super::Editor;
use mixpilot_editor_core::{Action, ItemId, TrackId};
use mixpilot_editor_lesson::fmt::count;
use std::collections::BTreeSet;

/// Какие дорожки отмечены.
#[derive(Debug, Default)]
pub(super) struct Ticks {
    on: BTreeSet<TrackId>,
    /// Галочка, которую нажали последней, если после неё не выбирали дорожку: отсюда Shift
    /// отмечает дорожки подряд.
    last: Option<TrackId>,
}

impl Ticks {
    pub fn clear(&mut self) {
        *self = Ticks::default();
    }

    pub fn retain(&mut self, exists: impl Fn(TrackId) -> bool) {
        self.on.retain(|track| exists(*track));
        self.last = self.last.filter(|track| exists(*track));
    }
}

impl Editor {
    /// Стоит ли на дорожке галочка.
    pub fn ticked(&self, track: TrackId) -> bool {
        self.ticks.on.contains(&track)
    }

    /// Стоит ли галочка хоть на одной дорожке.
    pub fn any_ticked(&self) -> bool {
        !self.ticks.on.is_empty()
    }

    /// Дорожки с галочками, по порядку на ленте.
    pub fn ticked_tracks(&self) -> Vec<TrackId> {
        let tracks = self.project().tracks.iter().map(|track| track.id);
        tracks.filter(|track| self.ticked(*track)).collect()
    }

    /// Подсвечена ли дорожка. Пока галочек нет, это выбранная дорожка, а при них — все, на которых
    /// они стоят: видно, что удалит Delete.
    pub fn highlighted(&self, track: TrackId) -> bool {
        if self.any_ticked() {
            self.ticked(track)
        } else {
            self.selected_track() == Some(track)
        }
    }

    /// Выбрать дорожку. Shift отмечает дорожки подряд уже от неё.
    pub(super) fn choose_track(&mut self, track: TrackId) {
        self.selected_track = Some(track);
        self.ticks.last = None;
    }

    /// Поставить дорожке галочку или снять её.
    pub fn toggle_tick(&mut self, track: TrackId) {
        if self.project().track(track).is_none() {
            return;
        }
        self.selection.clear();
        if !self.ticks.on.remove(&track) {
            self.ticks.on.insert(track);
        }
        self.ticks.last = Some(track);
        self.tell_ticked();
    }

    /// Поставить галочки подряд: от дорожки, на которую нажимали последней, до этой.
    pub fn tick_through(&mut self, track: TrackId) {
        let project = self.project();
        let Some(to) = project.track_index(track) else {
            return;
        };
        let from = self.ticks.last.or(self.selected_track);
        let from = from.and_then(|from| project.track_index(from)).unwrap_or(to);
        let row = &project.tracks[from.min(to)..=from.max(to)];
        let row: Vec<TrackId> = row.iter().map(|track| track.id).collect();
        self.selection.clear();
        self.ticks.on.extend(row);
        self.ticks.last = Some(track);
        self.tell_ticked();
    }

    /// Выделить всё: и элементы на ленте, и сами дорожки.
    pub fn select_all(&mut self) {
        let tracks = &self.project().tracks;
        let items = tracks.iter().flat_map(|track| &track.items);
        let items: BTreeSet<ItemId> = items.map(|item| item.id).collect();
        self.ticks.on = tracks.iter().map(|track| track.id).collect();
        self.selection = items;
        match (self.ticks.on.len(), self.selection.len()) {
            (0, _) => {}
            (_, 0) => self.tell_ticked(),
            (tracks, items) => self.info(format!(
                "Выделено всё: дорожек {tracks}, элементов {items}. Delete — удалить всё, Shift+Delete — \
                 только элементы"
            )),
        }
    }

    /// Снять всё выделение: и элементы, и галочки с дорожек.
    pub fn clear_selection(&mut self) {
        self.selection.clear();
        self.untick();
    }

    /// Снять галочки, а выделенные элементы оставить: дальше речь о них.
    pub fn untick(&mut self) {
        if self.any_ticked() {
            self.ticks.clear();
            self.tell_ticked();
        }
    }

    fn tell_ticked(&mut self) {
        let ticked = self.ticks.on.len();
        let tracks = &self.project().tracks;
        let bare = tracks
            .iter()
            .all(|track| track.items.is_empty() || !self.ticked(track.id));
        self.info(match (ticked, bare) {
            (0, _) => "Выделение дорожек снято".into(),
            (n, true) => format!("Выделено дорожек: {n}. Delete — удалить"),
            (n, false) => format!("Выделено дорожек: {n}. Delete — удалить вместе с элементами"),
        });
    }

    /// Как назвать в меню удаление дорожек с галочками: «Удалить 3 дорожки».
    pub fn removal_label(&self) -> String {
        match self.ticks.on.len() {
            0 | 1 => "Удалить дорожку".into(),
            n => format!("Удалить {}", count(n, "дорожку", "дорожки", "дорожек")),
        }
    }

    /// Удалить все дорожки с галочками вместе с их элементами одним шагом: «Отменить» возвращает
    /// их разом.
    pub fn remove_ticked_tracks(&mut self) -> bool {
        let tracks = self.ticked_tracks();
        if let [track] = tracks[..] {
            return self.remove_track(track);
        }
        let ticked = tracks.len();
        let actions = tracks.into_iter().map(|track| Action::RemoveTrack { track });
        let removed = ticked > 0 && self.apply_all(actions.collect()).is_some();
        if removed {
            self.info(format!("Удалено дорожек: {ticked}. Вернуть — Ctrl+Z"));
        }
        removed
    }
}
