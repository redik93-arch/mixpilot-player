//! Высота дорожек на экране: из каких полос складывается дорожка, что помещается на низкой, а что
//! только на высокой, чем высоту меняют и что при этом остаётся на месте.

use super::{pressed_on, record, Timeline, NEW_TRACK_STRIP, TITLE_HEIGHT};
use crate::editor::{Editor, Heights, TRACK_HEIGHT, TRACK_HEIGHT_LEAST, TRACK_HEIGHT_MOST};
use crate::theme;
use egui::{
    pos2, vec2, CursorIcon, Event, InputState, Key, MouseWheelSource, Rangef, Rect, Role, Sense, Stroke,
    StrokeKind, Ui, WidgetInfo,
};
use mixpilot_editor_core::TrackId;
use mixpilot_ui::os;

/// Высота полосы огибающей громкости под дорожкой обычной высоты.
pub const ENVELOPE_HEIGHT: f32 = 84.0;
/// Полоса огибающей ниже и выше вместе с дорожкой, но в этих пределах: на самой низкой ещё можно
/// взять точку, а самая высокая не отнимает место у дорожек.
const ENVELOPE_LIMITS: Rangef = Rangef {
    min: 56.0,
    max: 200.0,
};
/// Просвет под каждой полосой.
pub(super) const GAP: f32 = 1.0;
/// За сколько точек от нижнего края панели дорожки её берут, чтобы поменять высоту.
const EDGE: f32 = 4.0;
/// Насколько край должен уйти за указателем, чтобы у дорожки появилась своя высота: иначе её давал
/// бы и щелчок дрогнувшей рукой.
const EDGE_START: f32 = 2.0;
/// Ближе этого к обычной высоте ползунок встаёт на неё сам.
const MAGNET: f32 = 3.0;
/// Колесо, которое повернулось раньше чем через столько секунд после нажатия Ctrl, повернулось вместе с
/// ним. На медленном компьютере кадр идёт и дольше, поэтому следующий кадр — тоже «вместе».
const TOGETHER: f64 = 0.04;

/// Что помещается на дорожке такой высоты: каждая следующая строка — всё, что было, и ещё немного.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Room {
    /// Имя и кнопки M, S, FX. В полоске слева только номер, галочка стоит рядом с именем.
    Tiny,
    /// Галочка над номером.
    Low,
    /// Громкость с панорамой, красная кнопка записи и полоса имени над волной.
    Middle,
    /// Огибающая, панорама и пик числом, часы задержки.
    Full,
}

impl Room {
    pub(crate) fn of(height: f32) -> Room {
        // высота дорожки — целое число точек, а у места на экране это разность двух дробных чисел
        match height + 0.5 {
            height if height >= 97.0 => Room::Full,
            height if height >= 66.0 => Room::Middle,
            height if height >= 46.0 => Room::Low,
            _ => Room::Tiny,
        }
    }
}

/// Где элемент стоит на ленте дорожки по высоте.
#[derive(Clone, Copy, Debug)]
pub(super) struct ItemPlace {
    /// Весь элемент.
    pub(super) frame: Rangef,
    /// Его имя: полоса вдоль верхнего края, а на низкой дорожке — плашка поверх волны.
    pub(super) title: Rangef,
    /// Волна и кривые фейдов.
    pub(super) wave: Rangef,
    /// Выше этой точки указатель берёт ручки фейдов.
    pub(super) fades: f32,
    /// Дорожка низкая: отдельной полосы у имени нет.
    pub(super) low: bool,
}

impl ItemPlace {
    pub(super) fn on(lane: Rangef) -> ItemPlace {
        let low = Room::of(lane.span()) < Room::Middle;
        if low {
            let frame = Rangef::new(lane.min + 2.0, lane.max - 3.0);
            ItemPlace {
                frame,
                title: Rangef::new(frame.min + 1.0, frame.min + 15.0),
                wave: frame.shrink(1.0),
                fades: frame.min + TITLE_HEIGHT.min(frame.span() * 0.45),
                low,
            }
        } else {
            let frame = Rangef::new(lane.min + 5.0, lane.max - 6.0);
            let title = Rangef::new(frame.min, frame.min + TITLE_HEIGHT);
            ItemPlace {
                frame,
                title,
                wave: Rangef::new(title.max + 1.0, frame.max - 1.0),
                fades: title.max,
                low,
            }
        }
    }
}

/// Полосы, из которых складывается дорожка, сверху вниз.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Strips {
    /// Лента с элементами, а слева от неё панель дорожки.
    pub(super) lane: f32,
    /// Вход дорожки, которая готова к записи.
    pub(super) input: Option<f32>,
    /// Огибающая громкости.
    pub(super) envelope: Option<f32>,
}

impl Strips {
    pub(super) fn of(editor: &Editor, track: TrackId) -> Strips {
        let lane = editor.heights().of(track);
        Strips {
            lane,
            input: editor.armed(track).is_some().then_some(record::INPUT_HEIGHT),
            envelope: editor.envelope_shown(track).then(|| envelope_height(lane)),
        }
    }

    /// Полосы всех дорожек проекта.
    fn all(editor: &Editor) -> Vec<Strips> {
        let tracks = &editor.shown().tracks;
        tracks.iter().map(|track| Strips::of(editor, track.id)).collect()
    }

    fn each(self) -> impl Iterator<Item = f32> {
        [Some(self.lane), self.input, self.envelope].into_iter().flatten()
    }

    /// Сколько места дорожка занимает в списке.
    fn height(self) -> f32 {
        self.each().map(|strip| strip + GAP).sum()
    }
}

fn envelope_height(lane: f32) -> f32 {
    ENVELOPE_LIMITS
        .clamp(lane * ENVELOPE_HEIGHT / TRACK_HEIGHT)
        .round()
}

/// Высота списка: все дорожки и под ними место для кнопки новой.
fn list_height(tracks: &[Strips]) -> f32 {
    tracks.iter().map(|strips| strips.height()).sum::<f32>() + NEW_TRACK_STRIP
}

/// Место в списке дорожек, не зависящее от их высоты.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Spot {
    /// Доля высоты полосы `strip` у дорожки `track`: 0 — её верх, 1 — низ. То и другое по порядку.
    On { track: usize, strip: usize, share: f32 },
    /// Ниже всех дорожек, на столько точек.
    Below(f32),
}

/// Что лежит в списке на высоте `y` от его верха.
fn spot_at(tracks: &[Strips], y: f32) -> Spot {
    let mut top = 0.0;
    for (track, strips) in tracks.iter().enumerate() {
        for (strip, height) in strips.each().enumerate() {
            if y < top + height + GAP {
                let share = ((y - top) / height).clamp(0.0, 1.0);
                return Spot::On { track, strip, share };
            }
            top += height + GAP;
        }
    }
    Spot::Below(y - top)
}

/// На какой высоте от верха списка лежит место `spot`.
fn height_of(tracks: &[Strips], spot: Spot) -> f32 {
    let above = |count: usize| tracks[..count].iter().map(|strips| strips.height()).sum::<f32>();
    match spot {
        Spot::On { track, strip, share } => {
            let mut top = above(track);
            for (number, height) in tracks[track].each().enumerate() {
                if number == strip {
                    return top + share * height;
                }
                top += height + GAP;
            }
            top
        }
        Spot::Below(down) => above(tracks.len()) + down,
    }
}

/// Кто держит Ctrl, пока крутится колесо. Сенсорные панели ноутбуков с Windows выдают щипок за колесо с
/// Ctrl, и драйвер нажимает его в тот же миг, когда колесо повернулось. Человек сначала берётся за
/// клавишу, а крутит потом.
#[derive(Debug, Default)]
pub(super) struct CtrlWheel {
    /// Когда Ctrl нажали: секунды часов окна и номер кадра.
    since: Option<(f64, u64)>,
    /// С этим нажатием колесо уже крутили, и чей это Ctrl, решено.
    turned: bool,
    /// Ctrl нажал драйвер: колесо с ним — щипок.
    pinch: bool,
}

impl CtrlWheel {
    /// Что в кадре номер `frame` просят масштабом: во сколько раз крупнее время и во сколько раз выше
    /// дорожки. Щипок двумя пальцами меняет время, а колесо с Ctrl (на Mac с ⌘) — дорожки. egui сводит то
    /// и другое в одно число, и здесь оно раскладывается обратно.
    pub(super) fn zooms(&mut self, input: &InputState, frame: u64) -> (f32, f32) {
        let together = |(since, pressed): (f64, u64)| {
            input.time - since < TOGETHER || frame.saturating_sub(pressed) <= 1
        };
        for event in &input.events {
            let Event::MouseWheel {
                source, modifiers, ..
            } = event
            else {
                continue;
            };
            if modifiers.command && !self.turned {
                self.turned = true;
                // Mac о щипке говорит сам, а Windows не знает даже, чем крутят
                self.pinch = *source == MouseWheelSource::Unknown && self.since.is_none_or(together);
            }
        }
        if input.modifiers.command {
            self.since.get_or_insert((input.time, frame));
        } else {
            (self.since, self.turned) = (None, false);
        }
        let both = input.zoom_delta();
        if self.pinch || input.multi_touch().is_some() {
            // то же говорят и пальцы на сенсорном экране
            return (both, 1.0);
        }
        let pinch: f32 = input
            .events
            .iter()
            .filter_map(|event| match event {
                Event::Zoom(by) => Some(*by),
                _ => None,
            })
            .product();
        (pinch, both / pinch)
    }
}

/// Нижний край панели, который тянут.
#[derive(Clone, Debug)]
pub(super) struct EdgeDrag {
    track: TrackId,
    /// Высота дорожки и указателя, когда край взяли.
    height: f32,
    y: f32,
    /// Высоты до жеста: их возвращает Escape.
    before: Heights,
    /// Край уже пошёл за указателем.
    moved: bool,
}

/// Где на ходе ползунка стоит высота: одинаковый сдвиг меняет её в одинаковое число раз.
fn share_of(height: f32) -> f32 {
    (height / TRACK_HEIGHT_LEAST).ln() / (TRACK_HEIGHT_MOST / TRACK_HEIGHT_LEAST).ln()
}

fn height_at(share: f32) -> f32 {
    TRACK_HEIGHT_LEAST * (TRACK_HEIGHT_MOST / TRACK_HEIGHT_LEAST).powf(share)
}

impl Timeline {
    /// Поменять высоту дорожек так, чтобы то, что лежит в окне на высоте `y` от верха списка, на ней и
    /// осталось.
    fn resize(&mut self, editor: &mut Editor, y: f32, change: impl FnOnce(&mut Heights)) {
        let before = Strips::all(editor);
        let spot = spot_at(&before, self.scrolled.by + y);
        change(&mut editor.heights);
        let after = Strips::all(editor);
        let shift = height_of(&after, spot) - height_of(&before, spot);
        self.scrolled.most = (list_height(&after) - self.scrolled.room).max(0.0);
        self.scrolled.by = (self.scrolled.by + shift).clamp(0.0, self.scrolled.most);
    }

    /// Что остаётся на месте, когда высоту меняют не под указателем: верх выбранной дорожки, а если
    /// её не видно, верх окна.
    fn steady(&self, editor: &Editor) -> f32 {
        let mut top = -self.scrolled.by;
        for (track, strips) in editor.shown().tracks.iter().zip(Strips::all(editor)) {
            if editor.selected_track() == Some(track.id) {
                return if top < self.scrolled.room {
                    top.max(0.0)
                } else {
                    0.0
                };
            }
            top += strips.height();
        }
        0.0
    }

    /// Колесо с Ctrl над лентой или панелями: все дорожки в `factor` раз выше, а то, что под
    /// указателем, стоит на месте. `y` — высота указателя от верха списка.
    pub(super) fn turn_heights(&mut self, editor: &mut Editor, y: f32, factor: f32) {
        if editor.shown().tracks.is_empty() {
            return;
        }
        let y = y.clamp(0.0, self.scrolled.room);
        self.resize(editor, y, |heights| heights.set_all(heights.all() * factor));
    }

    /// Все дорожки в `factor` раз выше.
    pub fn scale_tracks(&mut self, editor: &mut Editor, factor: f32) {
        let y = self.steady(editor);
        self.resize(editor, y, |heights| heights.set_all(heights.all() * factor));
    }

    /// Все дорожки снова обычной высоты, и те, у которых была своя.
    pub fn normal_tracks(&mut self, editor: &mut Editor) {
        let y = self.steady(editor);
        self.resize(editor, y, Heights::reset);
    }

    /// Подобрать высоту, с которой все дорожки видны сразу и занимают всё окно.
    pub fn fit_tracks(&mut self, editor: &mut Editor) {
        let (mut fits, mut over) = (TRACK_HEIGHT_LEAST, TRACK_HEIGHT_MOST);
        // чем больше общая высота, тем выше список: самая большая подходящая ищется делением пополам
        for _ in 0..16 {
            let middle = (fits + over) / 2.0;
            editor.heights.set_all(middle);
            if list_height(&Strips::all(editor)) <= self.scrolled.room {
                fits = middle;
            } else {
                over = middle;
            }
        }
        self.resize(editor, 0.0, |heights| heights.set_all(fits));
        self.scrolled.by = 0.0;
        if self.scrolled.most > 0.0 {
            editor.info(
                "Все дорожки сразу не помещаются даже самыми низкими: остальные ниже, их видно прокруткой",
            );
        }
    }

    /// Край панели, который тянут, идёт за указателем: у дорожки появляется своя высота. Escape
    /// возвращает прежнюю. Делается до того, как дорожки нарисованы: край едет в том же кадре.
    pub(super) fn pull_edge(&mut self, ui: &Ui, editor: &mut Editor) {
        let Some(edge) = &mut self.edge else {
            return;
        };
        let (pointer, down, escape) = ui.input(|i| {
            (
                i.pointer.interact_pos(),
                i.pointer.primary_down(),
                i.key_pressed(Key::Escape),
            )
        });
        let gone = editor.shown().track(edge.track).is_none();
        if escape && !gone {
            editor.heights = edge.before.clone();
        } else if let Some(pointer) = pointer.filter(|_| !gone) {
            let by = pointer.y - edge.y;
            edge.moved |= by.abs() > EDGE_START;
            if edge.moved {
                editor.heights.set(edge.track, edge.height + by);
            }
        }
        if escape || gone || !down {
            self.edge = None;
        }
    }

    /// Нижний край панели дорожки: за него берутся, чтобы поменять её высоту. Двойной щелчок делает
    /// дорожку такой же, как остальные.
    pub(super) fn track_edge(
        &mut self,
        ui: &mut Ui,
        editor: &mut Editor,
        (number, track): (usize, TrackId),
        panel: Rect,
    ) {
        let place = Rect::from_min_max(
            pos2(panel.left(), panel.bottom() - EDGE),
            pos2(panel.right(), panel.bottom() + GAP),
        );
        let hint = "Потяните вверх или вниз, чтобы поменять высоту этой дорожки. Двойной щелчок — как у \
                    остальных. Все дорожки сразу: Ctrl + колесо";
        let held = |edge: &Option<EdgeDrag>| edge.as_ref().is_some_and(|edge| edge.track == track);
        let mut response = ui
            .interact(
                place,
                ui.scope_id().with(("track-edge", track.0)),
                Sense::click_and_drag(),
            )
            .on_hover_and_drag_cursor(CursorIcon::ResizeVertical);
        if !held(&self.edge) {
            // пока край тянут, подсказка закрыла бы дорожки под ним
            response = response.on_hover_text(os::keys(hint));
        }
        response.widget_info(|| {
            WidgetInfo::labeled(Role::Splitter, true, format!("Нижний край дорожки {number}"))
        });
        response.context_menu(|ui| self.track_menu(ui, editor, track));
        if pressed_on(&response, ui) {
            let origin = ui.input(|i| i.pointer.press_origin());
            self.edge = origin.map(|origin| EdgeDrag {
                track,
                height: editor.heights.of(track),
                y: origin.y,
                before: editor.heights.clone(),
                moved: false,
            });
        }
        if response.double_clicked() {
            editor.heights.forget(track);
        }
        if held(&self.edge) || response.hovered() {
            let y = panel.bottom() - 0.5;
            ui.painter()
                .hline(panel.x_range(), y, Stroke::new(2.0, theme::accent()));
        }
    }

    /// Ползунок высоты всех дорожек. Двойной щелчок ставит обычную.
    pub fn height_slider(&mut self, ui: &mut Ui, editor: &mut Editor, rect: Rect) {
        let enabled = !editor.project().tracks.is_empty();
        let sense = if enabled {
            Sense::click_and_drag()
        } else {
            Sense::hover()
        };
        let hint = "Высота дорожек: тяните вбок, двойной щелчок — обычная. Ещё её меняют Ctrl + колесо и \
                    клавиши Ctrl+↑, Ctrl+↓";
        let mut response = ui.interact(rect, ui.scope_id().with("track-heights"), sense);
        if self.height_grab.is_none() {
            response = response.on_hover_text(os::keys(hint));
        }
        let travel = rect.x_range().shrink(5.0);
        let x_of = |height: f32| travel.min + share_of(height) * travel.span();
        if response.double_clicked() {
            self.normal_tracks(editor);
        } else if let Some(pointer) = response.interact_pointer_pos() {
            if pressed_on(&response, ui) {
                // взяли за саму ручку: она не прыгает серединой под указатель
                let from = pointer.x - x_of(editor.heights.all());
                self.height_grab = Some(if from.abs() <= 6.0 { from } else { 0.0 });
            }
            if let Some(grab) = self.height_grab {
                let x = pointer.x - grab;
                let height = if (x - x_of(TRACK_HEIGHT)).abs() <= MAGNET {
                    TRACK_HEIGHT
                } else {
                    height_at(((x - travel.min) / travel.span()).clamp(0.0, 1.0))
                };
                if (height - editor.heights.all()).abs() > 0.01 {
                    let y = self.steady(editor);
                    self.resize(editor, y, |heights| heights.set_all(height));
                }
            }
        }
        if !response.is_pointer_button_down_on() {
            self.height_grab = None;
        }
        let height = editor.heights.all();
        // экранному диктору — проценты от обычной высоты
        let percent = f64::from((height / TRACK_HEIGHT * 100.0).round());
        response.widget_info(|| WidgetInfo::slider(enabled, percent, "Высота дорожек"));

        let painter = ui.painter_at(rect.expand(1.0));
        let y = rect.center().y;
        painter.rect_filled(
            Rect::from_x_y_ranges(rect.x_range(), y - 2.0..=y + 2.0),
            2.0,
            theme::well(),
        );
        // риска обычной высоты
        painter.vline(
            x_of(TRACK_HEIGHT),
            y - 5.0..=y + 5.0,
            Stroke::new(1.0, theme::text_faint()),
        );
        if !enabled {
            return;
        }
        let thumb = Rect::from_center_size(pos2(x_of(height), y), vec2(8.0, 12.0));
        let fill = if response.is_pointer_button_down_on() || response.hovered() {
            theme::thumb_hover()
        } else {
            theme::thumb()
        };
        let edge = Stroke::new(1.0, theme::knob_edge());
        painter.rect(thumb, 2.0, fill, edge, StrokeKind::Inside);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strips(lane: f32, input: bool, envelope: bool) -> Strips {
        Strips {
            lane,
            input: input.then_some(record::INPUT_HEIGHT),
            envelope: envelope.then(|| envelope_height(lane)),
        }
    }

    #[test]
    fn the_controls_leave_one_by_one_as_the_track_gets_lower() {
        assert_eq!(Room::of(TRACK_HEIGHT), Room::Full);
        assert_eq!(Room::of(97.0), Room::Full);
        assert_eq!(Room::of(96.0), Room::Middle);
        // место на экране бывает на волос меньше самой высоты
        assert_eq!(Room::of(65.999_99), Room::Middle);
        assert_eq!(Room::of(65.0), Room::Low);
        assert_eq!(Room::of(46.0), Room::Low);
        assert_eq!(Room::of(45.0), Room::Tiny);
        assert_eq!(Room::of(TRACK_HEIGHT_LEAST), Room::Tiny);
    }

    #[test]
    fn the_wave_keeps_most_of_a_low_track() {
        let on = |height: f32| ItemPlace::on(Rangef::new(100.0, 100.0 + height));
        // обычная дорожка: полоса имени, под ней волна
        let place = on(TRACK_HEIGHT);
        assert_eq!(place.frame, Rangef::new(105.0, 198.0));
        assert_eq!(place.title, Rangef::new(105.0, 122.0));
        assert_eq!(place.wave, Rangef::new(123.0, 197.0));
        assert!(!place.low);
        for height in TRACK_HEIGHT_LEAST as u32..=TRACK_HEIGHT_MOST as u32 {
            let height = height as f32;
            let place = on(height);
            assert!(place.wave.span() >= 23.0, "{height}: {place:?}");
            assert!(place.wave.span() >= height * 0.54, "{height}: {place:?}");
            assert!(place.frame.min > 100.0 && place.frame.max < 100.0 + height);
            // ниже ручек фейдов остаётся место взять сам элемент
            assert!(place.frame.max - place.fades >= 13.0, "{height}: {place:?}");
        }
    }

    #[test]
    fn a_place_in_the_list_is_found_again_when_the_heights_change() {
        let before = [
            strips(104.0, false, false),
            strips(104.0, true, true),
            strips(60.0, false, false),
        ];
        let after = [
            strips(52.0, false, false),
            strips(52.0, true, true),
            strips(30.0, false, false),
        ];
        // лента второй дорожки: 105 точек занимает первая
        let spot = spot_at(&before, 105.0 + 52.0);
        assert_eq!(
            spot,
            Spot::On {
                track: 1,
                strip: 0,
                share: 0.5
            }
        );
        assert_eq!(height_of(&before, spot), 157.0);
        assert_eq!(height_of(&after, spot), 53.0 + 26.0);
        // полоса входа не меняется, огибающая ниже вместе с дорожкой
        let spot = spot_at(&before, 210.0 + 17.0);
        assert_eq!(height_of(&after, spot), 53.0 + 53.0 + 17.0);
        let spot = spot_at(&before, 210.0 + 35.0 + 42.0);
        assert_eq!(height_of(&after, spot), 53.0 + 53.0 + 35.0 + 28.0);
        // ниже дорожек расстояние до последней то же
        let below = before.iter().map(|strips| strips.height()).sum::<f32>();
        assert_eq!(spot_at(&before, below + 20.0), Spot::Below(20.0));
        assert_eq!(
            list_height(&after),
            height_of(&after, Spot::Below(NEW_TRACK_STRIP))
        );
        // список, оттянутый пальцами за верх, начинается с первой дорожки
        assert_eq!(
            spot_at(&before, -30.0),
            Spot::On {
                track: 0,
                strip: 0,
                share: 0.0
            }
        );
        assert_eq!(spot_at(&[], 12.0), Spot::Below(12.0));
    }

    #[test]
    fn the_envelope_follows_the_height_of_its_track() {
        assert_eq!(envelope_height(TRACK_HEIGHT), ENVELOPE_HEIGHT);
        assert_eq!(envelope_height(TRACK_HEIGHT_LEAST), ENVELOPE_LIMITS.min);
        assert_eq!(envelope_height(208.0), 168.0);
        assert_eq!(envelope_height(TRACK_HEIGHT_MOST), ENVELOPE_LIMITS.max);
    }

    #[test]
    fn the_slider_goes_from_the_lowest_track_to_the_tallest() {
        assert_eq!(share_of(TRACK_HEIGHT_LEAST), 0.0);
        assert_eq!(share_of(TRACK_HEIGHT_MOST), 1.0);
        for height in [30.0, 52.0, 104.0, 250.0, 480.0] {
            assert!((height_at(share_of(height)) - height).abs() < 0.01, "{height}");
        }
        // обычная высота почти посередине хода
        assert!((share_of(TRACK_HEIGHT) - 0.45).abs() < 0.01);
    }
}
