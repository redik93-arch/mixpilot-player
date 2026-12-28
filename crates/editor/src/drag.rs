//! Правки мышью на ленте: подрезка краёв, перетаскивание элементов, фейды и перенос маркеров.
//!
//! Экран сообщает только, за что взяли элемент или маркер и где сейчас указатель. Что из этого
//! выйдет, решается здесь: куда встанет край, к чему он прилипнет, какое действие запишется. Пока
//! жест идёт, правка видна и слышна, но в истории её нет; с концом жеста записывается один шаг
//! отмены.

use crate::editor::Editor;
use crate::track_delay::delay_text;
use mixpilot_editor_core::{format_clock, Action, Item, ItemId, Marker, MarkerId, Project, Time};

/// На каком расстоянии (в точках экрана) край прилипает к курсору, маркеру или чужому краю.
pub const SNAP_PX: f64 = 8.0;

/// За что взяли элемент.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Grip {
    /// За середину: элемент едет по времени и по дорожкам, а с ним всё выделенное.
    Body,
    /// За левый край: подрезка начала.
    Start,
    /// За правый край: подрезка конца.
    End,
    /// За ручку фейда в начале.
    FadeIn,
    /// За ручку фейда в конце.
    FadeOut,
}

/// Что тянут.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Held {
    /// Элемент: за край, за середину или за ручку фейда.
    Item(ItemId, Grip),
    /// Маркер или регион: за флажок на линейке.
    Marker(MarkerId),
}

/// Что тянут и каким оно было в начале жеста.
#[derive(Debug, Clone)]
enum Target {
    Item {
        item: ItemId,
        grip: Grip,
        origin: Item,
        /// На какой по счёту дорожке элемент лежал (счёт с нуля).
        origin_track: usize,
        /// Что едет вместе с ним, когда его взяли за середину.
        items: Vec<ItemId>,
    },
    Marker {
        marker: MarkerId,
        origin: Marker,
    },
}

/// Жест, который сейчас идёт.
#[derive(Debug, Clone)]
pub struct Drag {
    target: Target,
    /// Момент под указателем в начале жеста.
    grabbed_at: Time,
    /// Места, к которым прилипают края: начало проекта, курсор, маркеры, края других элементов.
    points: Vec<Time>,
    /// Правка, которая запишется, если жест закончить сейчас.
    action: Option<Action>,
    snapped: Option<Time>,
}

impl Drag {
    /// Что тянут.
    pub fn held(&self) -> Held {
        match &self.target {
            Target::Item { item, grip, .. } => Held::Item(*item, *grip),
            Target::Marker { marker, .. } => Held::Marker(*marker),
        }
    }

    /// Место, к которому сейчас прилип край или маркер: экран рисует там линию.
    pub fn snapped(&self) -> Option<Time> {
        self.snapped
    }

    /// Жест уже что-то изменил: если его закончить, в истории появится шаг.
    pub fn changed(&self) -> bool {
        self.action.is_some()
    }

    /// Что вышло у жеста в проекте `project`, словами.
    fn readout(&self, project: &Project) -> String {
        match &self.target {
            Target::Item {
                item,
                grip,
                origin,
                origin_track,
                ..
            } => match project.find_item(*item) {
                Some((track, index)) => readout(
                    *grip,
                    origin,
                    &project.tracks[track].items[index],
                    // дорожку называем, только если элемент переехал на другую
                    (track != *origin_track).then_some(track + 1),
                ),
                None => String::new(),
            },
            Target::Marker { marker, origin } => project
                .marker(*marker)
                .map(|marker| marker_readout(origin, marker))
                .unwrap_or_default(),
        }
    }
}

/// Где сейчас маркер и на сколько он ушёл от места, где его взяли, словами.
fn marker_readout(origin: &Marker, marker: &Marker) -> String {
    let what = if marker.is_region() {
        "Регион"
    } else {
        "Маркер"
    };
    let place = place_text(origin.pos, marker.pos);
    if marker.name.is_empty() {
        format!("{what}: {place}")
    } else {
        format!("{what} «{}»: {place}", marker.name)
    }
}

/// Ближайшее к `time` место из `points`, если до него не дальше `reach`.
fn nearest(points: &[Time], time: Time, reach: Time) -> Option<Time> {
    points
        .iter()
        .copied()
        .min_by_key(|point| (*point - time).0.abs())
        .filter(|point| (*point - time).0.abs() <= reach.0)
}

/// Длительность для показа: до минуты секундами с сотыми, дальше как время на линейке.
pub fn length_text(len: Time) -> String {
    if len < Time::from_secs(60) {
        format!("{:.2} с", len.as_secs_f64()).replace('.', ",")
    } else {
        format_clock(len)
    }
}

/// На сколько что-то изменилось: «−0,99 с», «+3 мс». Минус — раньше или короче, плюс — позже или
/// длиннее. Сотых долей секунды не хватает, когда правят у самых сэмплов.
fn shift_text(shift: Time) -> String {
    let size = Time(shift.0.abs());
    if !shift.is_zero() && size < Time::from_millis(10) {
        return delay_text(shift.as_millis_f64());
    }
    let sign = if shift < Time::ZERO { "−" } else { "+" };
    format!("{sign}{}", length_text(size))
}

/// Место на ленте и рядом — на сколько оно ушло от прежнего.
fn place_text(before: Time, now: Time) -> String {
    format!("{} ({})", format_clock(now), shift_text(now - before))
}

impl Editor {
    /// Жест, который сейчас идёт.
    pub fn drag(&self) -> Option<&Drag> {
        self.drag.as_ref()
    }

    /// Взять элемент за `grip`; `at` — момент под указателем. Прежний незаконченный жест
    /// отменяется. Возвращает, начался ли жест: такого элемента может не быть, а пока идёт запись,
    /// элементы стоят на месте.
    pub fn begin_drag(&mut self, item: ItemId, grip: Grip, at: Time) -> bool {
        self.cancel_drag();
        if self.held_by_recording() {
            return false;
        }
        let project = self.project();
        let Some((origin_track, index)) = project.find_item(item) else {
            return false;
        };
        let origin = project.tracks[origin_track].items[index].clone();
        // за середину тянут всё выделенное, если взятый элемент в него входит
        let items: Vec<ItemId> = if grip == Grip::Body && self.is_selected(item) {
            self.selection().iter().copied().collect()
        } else {
            vec![item]
        };
        let points = self.snap_points(&items, None);
        self.drag = Some(Drag {
            target: Target::Item {
                item,
                grip,
                origin,
                origin_track,
                items,
            },
            grabbed_at: at,
            points,
            action: None,
            snapped: None,
        });
        true
    }

    /// Взять маркер или регион за флажок; `at` — момент под указателем. Регион едет целиком.
    /// Прежний незаконченный жест отменяется. Возвращает, есть ли такой маркер.
    pub fn begin_marker_drag(&mut self, marker: MarkerId, at: Time) -> bool {
        self.cancel_drag();
        let Some(origin) = self.project().marker(marker).cloned() else {
            return false;
        };
        let points = self.snap_points(&[], Some(marker));
        self.drag = Some(Drag {
            target: Target::Marker { marker, origin },
            grabbed_at: at,
            points,
            action: None,
            snapped: None,
        });
        true
    }

    /// Куда встанет край выделения времени, который тянут к моменту `at`: к маркеру, краю
    /// элемента, курсору или началу проекта, если до них не дальше `SNAP_PX` (с `snap`), а иначе
    /// на границу сэмпла. Второе — место, к которому край прилип.
    pub fn snap_time(&self, at: Time, snap: bool) -> (Time, Option<Time>) {
        let reach = if snap {
            Time::from_secs_f64(SNAP_PX / self.view.px_per_sec)
        } else {
            Time(-1)
        };
        match nearest(&self.snap_points(&[], None), at, reach) {
            Some(point) => (point, Some(point)),
            None => (
                at.max(Time::ZERO).snap_to_frames(self.project().sample_rate),
                None,
            ),
        }
    }

    /// Места, к которым прилипают края и маркеры. Элементы из `skip` и маркер `skip_marker` не в
    /// счёт: это они и едут.
    fn snap_points(&self, skip: &[ItemId], skip_marker: Option<MarkerId>) -> Vec<Time> {
        let project = self.project();
        let mut points = vec![Time::ZERO, self.cursor()];
        for marker in &project.markers {
            if Some(marker.id) != skip_marker {
                points.push(marker.pos);
                points.extend(marker.end);
            }
        }
        for item in project.tracks.iter().flat_map(|track| track.items.iter()) {
            if !skip.contains(&item.id) {
                points.push(item.pos);
                points.push(item.end());
            }
        }
        points.sort();
        points.dedup();
        points
    }

    /// Указатель сейчас над моментом `at` и на `track_delta` дорожек ниже, чем в начале жеста.
    /// `snap` — прилипать ли к курсору, маркерам и краям других элементов. Правка сразу видна
    /// и слышна.
    pub fn drag_to(&mut self, at: Time, track_delta: i32, snap: bool) {
        let Some(mut drag) = self.drag.take() else {
            return;
        };
        let rate = self.project().sample_rate;
        let reach = if snap {
            Time::from_secs_f64(SNAP_PX / self.view.px_per_sec)
        } else {
            Time(-1)
        };
        let shift = at - drag.grabbed_at;
        let points = &drag.points;
        let mut snapped = None;
        // край, который едет за указателем, прилипает к соседнему месту, а иначе встаёт на
        // границу сэмпла
        let mut settle = |edge: Time| match nearest(points, edge, reach) {
            Some(point) => {
                snapped = Some(point);
                point
            }
            None => edge.snap_to_frames(rate),
        };
        let action = match &drag.target {
            Target::Marker { marker, origin } => Action::MoveMarker {
                marker: *marker,
                pos: settle(origin.pos + shift),
            },
            Target::Item {
                item,
                grip,
                origin,
                items,
                ..
            } => match grip {
                Grip::Start => Action::TrimStart {
                    item: *item,
                    to: settle(origin.pos + shift),
                },
                Grip::End => Action::TrimEnd {
                    item: *item,
                    to: settle(origin.end() + shift),
                },
                Grip::Body => {
                    // прилипает тот край взятого элемента, которому до своего места ближе
                    let by_start = nearest(points, origin.pos + shift, reach).map(|p| (p - origin.pos, p));
                    let by_end = nearest(points, origin.end() + shift, reach).map(|p| (p - origin.end(), p));
                    let closer = match (by_start, by_end) {
                        (Some(a), Some(b)) if (b.0 - shift).0.abs() < (a.0 - shift).0.abs() => Some(b),
                        (Some(a), _) => Some(a),
                        (None, b) => b,
                    };
                    let delta = match closer {
                        Some((delta, point)) => {
                            snapped = Some(point);
                            delta
                        }
                        None => shift.snap_to_frames(rate),
                    };
                    Action::Move {
                        items: items.clone(),
                        delta,
                        track_delta,
                    }
                }
                Grip::FadeIn => {
                    let end = settle(origin.pos + origin.fade_in.len + shift);
                    Action::SetFadeIn {
                        item: *item,
                        len: (end - origin.pos).max(Time::ZERO),
                        shape: origin.fade_in.shape,
                    }
                }
                Grip::FadeOut => {
                    let start = settle(origin.end() - origin.fade_out.len + shift);
                    Action::SetFadeOut {
                        item: *item,
                        len: (origin.end() - start).max(Time::ZERO),
                        shape: origin.fade_out.shape,
                    }
                }
            },
        };
        if self.preview(&action) {
            // линия прилипания честная: её нет, если край до места не дошёл (упёрся в начало
            // записи, в начало проекта или в другой край того же элемента)
            let shown = self.shown();
            let landed = |point: Time| match drag.held() {
                Held::Marker(marker) => shown.marker(marker).is_some_and(|m| m.pos == point),
                Held::Item(item, grip) => shown.item(item).is_some_and(|item| match grip {
                    Grip::Start => item.pos == point,
                    Grip::End => item.end() == point,
                    Grip::Body => item.pos == point || item.end() == point,
                    Grip::FadeIn => item.pos + item.fade_in.len == point,
                    Grip::FadeOut => item.end() - item.fade_out.len == point,
                }),
            };
            drag.snapped = snapped.filter(|point| landed(*point));
            drag.action = Some(action);
        } else {
            // край вернулся туда, где был: записывать нечего
            drag.action = None;
            drag.snapped = None;
        }
        self.drag = Some(drag);
    }

    /// Что сейчас получается у жеста, словами: для подписи возле указателя и строки состояния.
    pub fn drag_readout(&self) -> Option<String> {
        let drag = self.drag.as_ref()?;
        Some(drag.readout(self.shown()))
    }

    /// Закончить жест: правка записывается одним шагом отмены. Жест, который ничего не изменил,
    /// следа не оставляет.
    pub fn end_drag(&mut self) {
        let Some(mut drag) = self.drag.take() else {
            return;
        };
        match drag.action.take() {
            // звук уже играет новое состояние: возвращать прежнее перед записью незачем
            Some(action) => {
                if self.apply(action).is_some() {
                    let text = drag.readout(self.project());
                    self.info(text);
                }
            }
            None => self.end_preview(),
        }
    }

    /// Бросить жест: всё возвращается к тому, что было до него.
    pub fn cancel_drag(&mut self) {
        if let Some(drag) = self.drag.take() {
            self.end_preview();
            if drag.action.is_some() {
                self.info("Правка мышью отменена");
            }
        }
    }
}

/// Итог жеста словами: `origin` — элемент до жеста, `item` — он же сейчас, `track` — номер
/// дорожки, на которую он переехал. В скобках всегда разница с тем, что было до жеста.
fn readout(grip: Grip, origin: &Item, item: &Item, track: Option<usize>) -> String {
    match grip {
        Grip::Start => format!(
            "Начало: {}, длина {}",
            place_text(origin.pos, item.pos),
            length_text(item.len)
        ),
        Grip::End => format!(
            "Конец: {}, длина {}",
            place_text(origin.end(), item.end()),
            length_text(item.len)
        ),
        Grip::Body => {
            let place = format!("Начало: {}", place_text(origin.pos, item.pos));
            match track {
                Some(number) => format!("{place}, дорожка {number}"),
                None => place,
            }
        }
        Grip::FadeIn => fade_readout("начале", origin.fade_in.len, item.fade_in.len),
        Grip::FadeOut => fade_readout("конце", origin.fade_out.len, item.fade_out.len),
    }
}

/// Фейд словами. Был он и раньше — рядом видно, на сколько стал длиннее или короче.
fn fade_readout(edge: &str, before: Time, now: Time) -> String {
    let len = length_text(now);
    match (before.is_zero(), now.is_zero()) {
        (_, true) => format!("Фейда в {edge} нет"),
        (true, false) => format!("Фейд в {edge}: {len}"),
        (false, false) => format!("Фейд в {edge}: {len} ({})", shift_text(now - before)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_nearest_point_wins_only_within_reach() {
        let points = [
            Time::from_millis(0),
            Time::from_millis(1000),
            Time::from_millis(1500),
        ];
        let reach = Time::from_millis(80);
        assert_eq!(
            nearest(&points, Time::from_millis(1040), reach),
            Some(Time::from_millis(1000))
        );
        assert_eq!(
            nearest(&points, Time::from_millis(1460), reach),
            Some(Time::from_millis(1500))
        );
        assert_eq!(nearest(&points, Time::from_millis(1200), reach), None);
        // без прилипания досягаемость отрицательная: не прилипает даже точное совпадение
        assert_eq!(nearest(&points, Time::from_millis(1000), Time(-1)), None);
        assert_eq!(nearest(&[], Time::ZERO, reach), None);
    }

    #[test]
    fn lengths_read_naturally() {
        assert_eq!(length_text(Time::from_millis(500)), "0,50 с");
        assert_eq!(length_text(Time::from_millis(12_340)), "12,34 с");
        assert_eq!(length_text(Time::from_secs(75)), "1:15.000");
    }

    #[test]
    fn a_shift_has_its_sign_and_is_never_a_false_zero() {
        for (ms, text) in [
            (-990.0, "−0,99 с"),
            (1500.0, "+1,50 с"),
            (0.0, "+0,00 с"),
            (-75_000.0, "−1:15.000"),
            // у самых сэмплов сотых долей секунды мало
            (10.0, "+0,01 с"),
            (-3.0, "−3 мс"),
            (1000.0 / 48_000.0, "+0,02 мс"),
        ] {
            assert_eq!(shift_text(Time::from_millis_f64(ms)), text);
        }
    }
}
