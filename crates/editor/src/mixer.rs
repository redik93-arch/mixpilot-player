//! Микшер (Ctrl+M): полоса внизу окна, в которой у каждой дорожки свой столбик, как на пульте.
//! В столбике то же, что в панели дорожки на ленте: ручка панорамы, задержка, кнопки M, S и FX,
//! громкость.
//! Здесь громкость ещё и фейдером, а рядом с ним индикатор уровня крупнее, с цифрой пика над ним.
//! Слева, как в привычных звуковых редакторах, стоит столбик мастера: его кнопки M и FX, фейдер и
//! индикатор всего звука проекта.

use crate::editor::{db_text, Editor};
use crate::meters::{self, peak_number, PeakOf};
use crate::theme;
use crate::timeline::{
    arm_button, effects_button, master_effects_button, mute_button, pan_knob, pan_text, parse_db, parse_pan,
    solo_button, toggle_text, KnobDrag, GAIN_RANGE,
};
use crate::track_delay::DelayField;
use egui::text::{LayoutJob, TextFormat, TextWrapping};
use egui::{
    pos2, vec2, Align, Align2, Button, CursorIcon, DragValue, FontId, Key, Layout, Modifiers, Rangef, Rect,
    Role, ScrollArea, Sense, Stroke, Ui, UiBuilder, WidgetInfo,
};
use mixpilot_editor_core::{Action, Project, Track, TrackId};

/// Ширина столбика дорожки.
pub const STRIP_WIDTH: f32 = 92.0;
/// Ширина столбика мастера.
pub const MASTER_STRIP_WIDTH: f32 = 112.0;
/// Высота микшера, когда его открывают.
pub const MIXER_HEIGHT: f32 = 316.0;
/// Ряды столбика над фейдером: где по высоте начинаются панорама, задержка и кнопки, и где
/// середина ряда с цифрой пика.
const PAN: f32 = 8.0;
const DELAY: f32 = 35.0;
const BUTTONS: f32 = 62.0;
const PEAKS: f32 = 97.0;
/// Высота полей и кнопок.
const ROW: f32 = 22.0;
/// Верх хода фейдера, дБ. Громче фейдером не сделать, а числом можно.
pub const FADER_TOP_DB: f32 = 12.0;
/// Низ хода фейдера, дБ.
pub const FADER_FLOOR_DB: f32 = -60.0;
/// С Shift фейдер идёт за указателем во столько раз медленнее: так громкость ставят точнее.
const FINE: f32 = 0.2;

/// Цифры у фейдера, когда хода хватает на все.
const FADER_MARKS: [f32; 8] = [12.0, 6.0, 0.0, -6.0, -12.0, -24.0, -40.0, -60.0];
/// Цифры у фейдера, когда ход короче.
const FADER_MARKS_SHORT: [f32; 5] = [12.0, 0.0, -12.0, -24.0, -60.0];
/// Цифры у фейдера, когда микшер совсем низкий.
const FADER_MARKS_LOW: [f32; 4] = [12.0, 0.0, -24.0, -60.0];

/// Где на ходе фейдера стоит громкость `db`: 0 — низ, 1 — верх. Ход растянут около нуля и сжат
/// внизу, как у фейдера на пульте: от +12 до −12 дБ уходит больше половины хода, а всё, что тише
/// −24 дБ, — меньше трети.
pub fn fader_share(db: f32) -> f32 {
    let db = db.clamp(FADER_FLOOR_DB, FADER_TOP_DB);
    1.0 - ((FADER_TOP_DB - db) / (FADER_TOP_DB - FADER_FLOOR_DB)).sqrt()
}

/// Громкость в точке хода фейдера `share`, с точностью до десятой доли децибела.
pub fn fader_db(share: f32) -> f32 {
    let rest = 1.0 - share.clamp(0.0, 1.0);
    let db = FADER_TOP_DB - (FADER_TOP_DB - FADER_FLOOR_DB) * rest * rest;
    (db * 10.0).round() / 10.0
}

/// Чей столбик: дорожки или мастера.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Strip {
    Track(TrackId),
    Master,
}

/// Поле числа в столбике.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Field {
    Gain(Strip),
    Pan(TrackId),
}

impl Field {
    /// Действие, которое записывает в проект число `value` из этого поля.
    fn action(self, value: f32) -> Action {
        match self {
            Field::Gain(Strip::Track(track)) => Action::SetTrackGain {
                track,
                gain_db: value,
            },
            Field::Gain(Strip::Master) => Action::SetMasterGain { gain_db: value },
            Field::Pan(track) => Action::SetTrackPan {
                track,
                pan: value / 100.0,
            },
        }
    }

    /// Число, которое сейчас записано в проекте. `None` — дорожки больше нет.
    fn recorded(self, project: &Project) -> Option<f32> {
        match self {
            Field::Gain(Strip::Track(track)) => project.track(track).map(|t| t.gain_db),
            Field::Gain(Strip::Master) => Some(project.master.gain_db),
            Field::Pan(track) => project.track(track).map(|t| t.pan * 100.0),
        }
    }

    /// Записать в проект число `value`, если оно не то, что уже записано; иначе на экране и в
    /// звуке снова записанное.
    fn finish(self, editor: &mut Editor, value: f32) {
        if self
            .recorded(editor.project())
            .is_some_and(|recorded| recorded != value)
        {
            // звук уже идёт с новым числом: возвращать прежнее перед записью незачем
            editor.apply(self.action(value));
        } else {
            editor.end_preview();
        }
    }
}

/// Фейдер, который сейчас тянут.
#[derive(Clone, Copy, Debug)]
struct FaderDrag {
    strip: Strip,
    /// Где он на ходе. Указатель сдвигает его на столько же, на сколько сдвинулся сам, а не
    /// переносит туда, где нажали: так громкость не прыгает от нажатия.
    share: f32,
    /// Громкость, которую он даёт; её уже слышно.
    db: f32,
}

/// Где что лежит в столбике.
struct Parts {
    /// Ход фейдера по высоте: низ — `FADER_FLOOR_DB`, верх — `FADER_TOP_DB`.
    travel: Rangef,
    /// Где фейдер ловит указатель.
    fader: Rect,
    /// Индикатор уровня.
    meter: Rect,
    /// Поле громкости.
    gain: Rect,
    /// Имя столбика.
    name: Rect,
}

impl Parts {
    /// Столбик на месте `rect` с индикатором шириной `meter_width`. Сверху остаётся место под
    /// панораму, задержку, кнопки и цифру пика.
    fn new(rect: Rect, meter_width: f32) -> Parts {
        let (left, right) = (rect.left() + 6.0, rect.right() - 6.0);
        let top = rect.top() + PEAKS + 11.0;
        let bottom = (rect.bottom() - 54.0).max(top + 40.0);
        let travel = Rangef::new(top + 6.0, bottom - 6.0);
        let center = left + 30.0;
        let fader = Rect::from_x_y_ranges(center - 11.0..=center + 11.0, top..=bottom);
        let meter = Rect::from_x_y_ranges(fader.right() + 6.0..=fader.right() + 6.0 + meter_width, travel);
        Parts {
            travel,
            fader,
            meter,
            gain: Rect::from_min_size(pos2(left, rect.bottom() - 48.0), vec2(right - left, 22.0)),
            name: Rect::from_min_max(pos2(left, rect.bottom() - 22.0), pos2(right, rect.bottom() - 6.0)),
        }
    }

    /// Высота точки `share` на ходе фейдера: 0 — низ хода, 1 — верх.
    fn fader_y(&self, share: f32) -> f32 {
        self.travel.max - share * self.travel.span()
    }
}

/// Микшер: что в нём сейчас тянут или набирают.
#[derive(Default)]
pub struct Mixer {
    fader: Option<FaderDrag>,
    field: Option<(Field, f32)>,
    knob: Option<KnobDrag>,
    delay: DelayField,
}

impl Mixer {
    /// Микшер закрыли: незаконченный жест бросается, на экране и в звуке снова записанное.
    pub fn close(&mut self, editor: &mut Editor) {
        let held = self.fader.take().is_some();
        let typed = self.field.take().is_some();
        let turned = self.knob.take().is_some();
        let delayed = self.delay.abandon();
        if held || typed || turned || delayed {
            editor.end_preview();
        }
    }

    /// Нарисовать микшер на всём месте `ui`: мастер стоит слева, столбики дорожек листаются вбок.
    pub fn show(&mut self, ui: &mut Ui, editor: &mut Editor) {
        let project = editor.shown_snapshot();
        let full = ui.available_rect_before_wrap();
        ui.allocate_rect(full, Sense::hover());
        let painter = ui.painter_at(full);
        painter.rect_filled(full, 0.0, theme::panel());
        painter.hline(
            full.x_range(),
            full.top() + 0.5,
            Stroke::new(1.0, theme::panel_edge()),
        );
        // столбики начинаются под чертой, отделяющей микшер от транспорта
        let full = Rect::from_min_max(pos2(full.left(), full.top() + 1.0), full.max);
        let master = Rect::from_min_max(full.min, pos2(full.left() + MASTER_STRIP_WIDTH, full.bottom()));
        let lanes = Rect::from_min_max(pos2(master.right() + 2.0, full.top()), full.max);
        let mut strips = ui.new_child(
            UiBuilder::new()
                .id_salt("mixer-tracks")
                .max_rect(lanes)
                .layout(Layout::left_to_right(Align::Min)),
        );
        // полоса прокрутки занимает своё место под столбиками, а не ложится на их имена
        strips.spacing_mut().scroll = egui::style::ScrollStyle::solid();
        ScrollArea::horizontal()
            .id_salt("mixer-scroll")
            .auto_shrink([false, false])
            .show(&mut strips, |ui| {
                ui.spacing_mut().item_spacing = vec2(1.0, 0.0);
                let height = ui.available_height();
                for (index, track) in project.tracks.iter().enumerate() {
                    let (rect, _) = ui.allocate_exact_size(vec2(STRIP_WIDTH, height), Sense::hover());
                    self.track_strip(ui, editor, index, track, rect);
                }
            });
        if project.tracks.is_empty() {
            painter.text(
                lanes.center(),
                Align2::CENTER_CENTER,
                "Дорожек пока нет: импортируйте запись или добавьте дорожку",
                FontId::proportional(12.5),
                theme::text_faint(),
            );
        }
        self.master_strip(ui, editor, &project, master);
        // дорожку, у которой тянут фейдер или набирают число, удалили посреди жеста (например,
        // отменой): жест бросается, иначе натянутое записалось бы, когда дорожка вернётся
        let project = editor.project();
        let fader_gone = self
            .fader
            .is_some_and(|drag| Field::Gain(drag.strip).recorded(project).is_none());
        let field_gone = self
            .field
            .is_some_and(|(field, _)| field.recorded(project).is_none());
        let knob_gone = self
            .knob
            .is_some_and(|drag| Field::Pan(drag.track).recorded(project).is_none());
        let delay_gone = self.delay.abandon_lost(project);
        if fader_gone {
            self.fader = None;
        }
        if field_gone {
            self.field = None;
        }
        if knob_gone {
            self.knob = None;
        }
        if fader_gone || field_gone || knob_gone || delay_gone {
            editor.end_preview();
        }
    }

    /// Столбик дорожки: панорама, задержка, кнопки M, S и FX, кнопка записи, цифра пика, фейдер с
    /// индикатором, громкость числом и имя. Щелчок по столбику выбирает дорожку.
    fn track_strip(&mut self, ui: &mut Ui, editor: &mut Editor, index: usize, track: &Track, rect: Rect) {
        let number = index + 1;
        let selected = editor.selected_track() == Some(track.id);
        let panel = ui.interact(
            rect,
            ui.scope_id().with(("mixer-strip", track.id.0)),
            Sense::click(),
        );
        panel.widget_info(|| {
            WidgetInfo::selected(
                Role::ListItem,
                true,
                selected,
                format!("Столбик дорожки {number} в микшере"),
            )
        });
        if panel.clicked() {
            editor.select_track(track.id);
        }
        let painter = ui.painter_at(rect);
        painter.rect_filled(
            rect,
            0.0,
            if selected {
                theme::panel_selected()
            } else {
                theme::track_panel()
            },
        );
        let (left, right) = (rect.left() + 6.0, rect.right() - 6.0);

        // ручка панорамы и панорама числом
        let typed = match self.field {
            Some((Field::Pan(id), value)) if id == track.id => value,
            _ => track.pan * 100.0,
        };
        let mut row = ui.new_child(
            UiBuilder::new()
                .id_salt(("mixer-pan", track.id.0))
                .max_rect(Rect::from_min_size(
                    pos2(left, rect.top() + PAN),
                    vec2(right - left, ROW),
                ))
                .layout(Layout::left_to_right(Align::Center)),
        );
        row.spacing_mut().item_spacing.x = 4.0;
        let pan = pan_knob(
            &mut row,
            editor,
            &mut self.knob,
            track,
            typed,
            format!("Ручка панорамы дорожки {number} в микшере"),
        );
        let field = Rect::from_min_max(
            pos2(left + 26.0, rect.top() + PAN),
            pos2(right, rect.top() + PAN + ROW),
        );
        self.field(
            ui,
            editor,
            Field::Pan(track.id),
            pan,
            field,
            format!("Панорама дорожки {number} в микшере"),
        );
        self.delay.show(
            ui,
            editor,
            track,
            Rect::from_min_size(pos2(left, rect.top() + DELAY), vec2(right - left, ROW)),
            format!("Задержка дорожки {number} в микшере"),
        );

        let buttons = Rect::from_min_size(pos2(left, rect.top() + BUTTONS), vec2(right - left, ROW));
        let mut row = ui.new_child(
            UiBuilder::new()
                .id_salt(("mixer-buttons", track.id.0))
                .max_rect(buttons)
                .layout(Layout::left_to_right(Align::Center)),
        );
        row.spacing_mut().item_spacing.x = 4.0;
        row.spacing_mut().button_padding = vec2(4.0, 2.0);
        let size = vec2(24.0, 22.0);
        mute_button(
            &mut row,
            editor,
            track,
            size,
            Some(format!("M дорожки {number} в микшере")),
        );
        solo_button(
            &mut row,
            editor,
            track,
            size,
            Some(format!("S дорожки {number} в микшере")),
        );
        effects_button(
            &mut row,
            editor,
            track,
            size,
            format!("Эффекты дорожки {number} в микшере"),
        );

        let parts = Parts::new(rect, 12.0);
        arm_button(
            ui,
            editor,
            track.id,
            pos2(parts.fader.center().x, rect.top() + PEAKS),
            format!("Запись на дорожку {number} в микшере"),
        );
        let channels = editor.track_level(track.id);
        peak_number(
            ui,
            editor,
            Rect::from_center_size(pos2(parts.meter.center().x, rect.top() + PEAKS), vec2(40.0, 14.0)),
            &channels,
            PeakOf::Track(track.id),
            format!("Пик дорожки {number} в микшере"),
            Align2::CENTER_CENTER,
        );
        let gain = self.fader(
            ui,
            editor,
            Strip::Track(track.id),
            track.gain_db,
            &parts,
            format!("Фейдер дорожки {number}"),
        );
        meter(&painter, &parts, channels);
        self.field(
            ui,
            editor,
            Field::Gain(Strip::Track(track.id)),
            gain,
            parts.gain,
            format!("Громкость дорожки {number} в микшере"),
        );
        // номер и имя внизу столбика на плашке; у выбранной дорожки она цвета выбора, как полоска
        // с номером в панели дорожки
        painter.rect_filled(
            parts.name.expand2(vec2(2.0, 2.0)),
            3.0,
            if selected { theme::accent() } else { theme::strip() },
        );
        let ink = if selected {
            theme::on_accent()
        } else {
            theme::text()
        };
        let mut job = LayoutJob::default();
        let font = |size| {
            TextFormat::simple(
                FontId::proportional(size),
                if selected {
                    theme::on_accent()
                } else {
                    theme::text_dim()
                },
            )
        };
        job.append(&format!("{number} "), 0.0, font(11.5));
        job.append(&track.name, 0.0, TextFormat::simple(theme::strong(12.0), ink));
        job.wrap = TextWrapping::truncate_at_width(parts.name.width() - 6.0);
        let galley = painter.layout_job(job);
        let at = pos2(
            parts.name.center().x - galley.size().x / 2.0,
            parts.name.center().y - galley.size().y / 2.0,
        );
        painter.galley(at, galley, ink);
        ui.interact(
            parts.name,
            ui.scope_id().with(("mixer-name", track.id.0)),
            Sense::hover(),
        )
        .on_hover_text(format!("Дорожка {number}: {}", track.name));
    }

    /// Столбик мастера: кнопки M и FX, цифры пиков левого и правого канала, фейдер с индикатором
    /// и громкость числом.
    fn master_strip(&mut self, ui: &mut Ui, editor: &mut Editor, project: &Project, rect: Rect) {
        let master = &project.master;
        let painter = ui.painter_at(rect.expand2(vec2(2.0, 0.0)));
        painter.rect_filled(rect, 0.0, theme::master_panel());
        // от дорожек мастер отделён двойным швом, как и на ленте
        painter.rect_filled(
            Rect::from_min_max(
                pos2(rect.right(), rect.top()),
                pos2(rect.right() + 2.0, rect.bottom()),
            ),
            0.0,
            theme::panel_edge(),
        );
        let (left, right) = (rect.left() + 6.0, rect.right() - 6.0);

        let buttons = Rect::from_min_size(pos2(left, rect.top() + 8.0), vec2(right - left, 22.0));
        let mut row = ui.new_child(
            UiBuilder::new()
                .id_salt("mixer-master-buttons")
                .max_rect(buttons)
                .layout(Layout::left_to_right(Align::Center)),
        );
        let mut mute = Button::new(toggle_text("M", master.mute, theme::text())).min_size(vec2(28.0, 22.0));
        if master.mute {
            mute = mute.fill(theme::mute_on());
        }
        let hint = if master.mute {
            "Мастер заглушён. Нажмите, чтобы включить"
        } else {
            "Заглушить мастер: весь звук проекта"
        };
        let response = row.add(mute).on_hover_text(hint);
        response.widget_info(|| WidgetInfo::selected(Role::Button, true, master.mute, "M мастера в микшере"));
        if response.clicked() {
            editor.set_master_mute(!master.mute);
        }
        master_effects_button(
            &mut row,
            editor,
            master,
            vec2(28.0, 22.0),
            "FX мастера в микшере".into(),
        );

        let parts = Parts::new(rect, 20.0);
        let channels = editor.meters().master();
        for (k, (channel, side)) in channels.iter().zip(["Л", "П"]).enumerate() {
            let y = rect.top() + PEAKS - 17.0 * (1 - k) as f32;
            painter.text(
                pos2(parts.meter.center().x - 24.0, y),
                Align2::RIGHT_CENTER,
                side,
                FontId::proportional(10.0),
                theme::text_faint(),
            );
            let name = if k == 0 { "левого" } else { "правого" };
            peak_number(
                ui,
                editor,
                Rect::from_center_size(pos2(parts.meter.center().x, y), vec2(44.0, 15.0)),
                std::slice::from_ref(channel),
                PeakOf::Master,
                format!("Пик {name} канала мастера в микшере"),
                Align2::CENTER_CENTER,
            );
        }
        let gain = self.fader(
            ui,
            editor,
            Strip::Master,
            master.gain_db,
            &parts,
            "Фейдер мастера".into(),
        );
        meter(&painter, &parts, channels);
        self.field(
            ui,
            editor,
            Field::Gain(Strip::Master),
            gain,
            parts.gain,
            "Громкость мастера в микшере".into(),
        );
        painter.text(
            parts.name.center(),
            Align2::CENTER_CENTER,
            "МАСТЕР",
            theme::strong(12.0),
            if master.mute {
                theme::error()
            } else {
                theme::text()
            },
        );
    }

    /// Фейдер громкости столбика. Его тянут вверх и вниз, с Shift — медленнее; пока тянут,
    /// громкость уже слышно, а в проект она записывается, когда фейдер отпустили. Escape во время
    /// протяжки возвращает прежнюю, двойной щелчок ставит 0 дБ. Возвращает громкость, которую
    /// фейдер даёт сейчас: число под ним показывает её в том же кадре.
    fn fader(
        &mut self,
        ui: &mut Ui,
        editor: &mut Editor,
        strip: Strip,
        shown: f32,
        parts: &Parts,
        name: String,
    ) -> f32 {
        let field = Field::Gain(strip);
        let response = ui
            .interact(
                parts.fader,
                ui.scope_id().with(("fader", strip)),
                Sense::click_and_drag(),
            )
            .on_hover_cursor(CursorIcon::ResizeVertical)
            .on_hover_text(
                "Фейдер громкости: тяните вверх или вниз, с Shift — точнее. Двойной щелчок — 0 дБ, \
                 Escape во время протяжки — вернуть как было",
            );
        if response.double_clicked() {
            self.fader = None;
            field.finish(editor, 0.0);
        } else if response.drag_started() {
            self.fader = Some(FaderDrag {
                strip,
                share: fader_share(shown),
                db: shown,
            });
        }
        if let Some(mut drag) = self.fader.filter(|drag| drag.strip == strip) {
            if ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
                // протяжка брошена: на экране и в звуке снова записанная громкость
                self.fader = None;
                editor.end_preview();
            } else if !response.dragged() {
                self.fader = None;
                field.finish(editor, drag.db);
            } else {
                let fine = if ui.input(|i| i.modifiers.shift) {
                    FINE
                } else {
                    1.0
                };
                let moved = response.drag_delta().y / parts.travel.span() * fine;
                drag.share = (drag.share - moved).clamp(0.0, 1.0);
                let db = fader_db(drag.share);
                if db != drag.db {
                    drag.db = db;
                    editor.preview(&field.action(db));
                }
                self.fader = Some(drag);
            }
        }
        let held = self.fader.filter(|drag| drag.strip == strip);
        let value = held.map_or(shown, |drag| drag.db);
        response.widget_info(|| WidgetInfo::slider(true, f64::from(value), name.clone()));

        let painter = ui.painter_at(parts.fader.expand2(vec2(30.0, 8.0)));
        let x = parts.fader.center().x;
        painter.rect_filled(
            Rect::from_x_y_ranges(x - 3.0..=x + 3.0, parts.travel),
            3.0,
            theme::well(),
        );
        let marks: &[f32] = if parts.travel.span() >= 170.0 {
            &FADER_MARKS
        } else if parts.travel.span() >= 110.0 {
            &FADER_MARKS_SHORT
        } else {
            &FADER_MARKS_LOW
        };
        for &db in marks {
            let y = parts.fader_y(fader_share(db));
            let (reach, color) = if db == 0.0 {
                (9.0, theme::text_faint())
            } else {
                (6.0, theme::panel_edge())
            };
            painter.hline(x - reach..=x + reach, y, Stroke::new(1.0, color));
            painter.text(
                pos2(parts.fader.left() - 2.0, y),
                Align2::RIGHT_CENTER,
                meters::mark_text(db),
                FontId::proportional(9.5),
                theme::text_faint(),
            );
        }
        let share = held.map_or(fader_share(shown), |drag| drag.share);
        let knob = Rect::from_center_size(pos2(x, parts.fader_y(share)), vec2(22.0, 12.0));
        let fill = if held.is_some() || response.hovered() {
            theme::thumb_hover()
        } else {
            theme::thumb()
        };
        painter.rect_filled(knob, 3.0, fill);
        painter.rect_stroke(
            knob,
            3.0,
            Stroke::new(1.0, theme::knob_edge()),
            egui::StrokeKind::Inside,
        );
        painter.hline(
            knob.x_range().shrink(4.0),
            knob.center().y,
            Stroke::new(1.0, theme::ink()),
        );
        value
    }

    /// Поле числа в столбике: громкость или панорама. Его тянут вбок или щёлкают и набирают
    /// число; пока его меняют, звук уже идёт с новым числом, а в проект оно записывается, когда
    /// поле отпустили. Escape бросает набранное, двойной щелчок ставит 0 дБ или центр.
    fn field(
        &mut self,
        ui: &mut Ui,
        editor: &mut Editor,
        field: Field,
        shown: f32,
        rect: Rect,
        name: String,
    ) {
        let mut value = match self.field {
            Some((held, value)) if held == field => value,
            _ => shown,
        };
        let (drag, hint) = match field {
            Field::Gain(strip) => (
                DragValue::new(&mut value)
                    .range(GAIN_RANGE)
                    .speed(0.1)
                    .custom_formatter(|value, _| format!("{} дБ", db_text(value as f32)))
                    .custom_parser(parse_db),
                if strip == Strip::Master {
                    "Громкость мастера: всего звука проекта сразу. Потяните в сторону или щёлкните, \
                     чтобы ввести число; двойной щелчок — 0 дБ"
                } else {
                    "Громкость дорожки. Потяните в сторону или щёлкните, чтобы ввести число; двойной \
                     щелчок — 0 дБ"
                },
            ),
            Field::Pan(_) => (
                DragValue::new(&mut value)
                    .range(-100.0..=100.0)
                    .speed(0.5)
                    .custom_formatter(|value, _| pan_text(value))
                    .custom_parser(parse_pan),
                "Панорама: влево или вправо в стерео. Потяните в сторону или щёлкните, чтобы ввести \
                 число («30 л», «30 п»); двойной щелчок — центр",
            ),
        };
        let padding = ui.spacing().button_padding;
        if matches!(field, Field::Pan(_)) {
            // слева стоит ручка: с обычными полями «100% Л» не помещается и заходит на неё
            ui.spacing_mut().button_padding.x = 2.0;
        }
        let response = ui.put(rect, drag).on_hover_text(hint);
        ui.spacing_mut().button_padding = padding;
        response.widget_info(|| {
            let mut info = WidgetInfo::drag_value(true, f64::from(value));
            info.label = Some(name.clone());
            info
        });
        if response.double_clicked() {
            self.field = None;
            response.surrender_focus();
            field.finish(editor, 0.0);
            return;
        }
        if response.changed() {
            self.field = Some((field, value));
            editor.preview(&field.action(value));
        }
        let finished =
            response.drag_stopped() || response.lost_focus() || !(response.dragged() || response.has_focus());
        if finished {
            if let Some((_, value)) = self.field.filter(|(held, _)| *held == field) {
                self.field = None;
                // Escape бросает набранное число, как в панели дорожки
                if response.lost_focus() && ui.input(|i| i.key_pressed(Key::Escape)) {
                    editor.end_preview();
                } else {
                    field.finish(editor, value);
                }
            }
        }
    }
}

/// Индикатор уровня столбика и цифры его шкалы справа.
fn meter(painter: &egui::Painter, parts: &Parts, channels: [meters::Channel; 2]) {
    meters::draw(painter, parts.meter, channels, true);
    let height = parts.meter.height();
    let marks: &[f32] = if height >= 125.0 {
        &meters::MARKS
    } else if height >= 61.0 {
        &[0.0, -12.0, -24.0, -48.0]
    } else {
        &[0.0, -24.0]
    };
    for &db in marks {
        painter.text(
            pos2(
                parts.meter.right() + 3.0,
                parts.meter.bottom() - meters::share(db) * height,
            ),
            Align2::LEFT_CENTER,
            meters::mark_text(db),
            FontId::proportional(9.5),
            theme::text_faint(),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_fader_is_wide_near_zero_and_narrow_at_the_bottom() {
        assert_eq!(fader_share(FADER_TOP_DB), 1.0);
        assert_eq!(fader_share(FADER_FLOOR_DB), 0.0);
        assert_eq!(fader_share(40.0), 1.0, "громче верха фейдер не уходит");
        assert!((fader_share(0.0) - 0.592).abs() < 0.001, "{}", fader_share(0.0));
        assert!(fader_share(12.0) - fader_share(-12.0) > 0.5);
        assert!(fader_share(-24.0) < 1.0 / 3.0);
        for db in [12.0, 6.0, 0.0, -0.5, -6.0, -12.3, -24.0, -40.0, -60.0] {
            assert_eq!(fader_db(fader_share(db)), db, "{db}");
        }
        assert_eq!(fader_db(-1.0), FADER_FLOOR_DB);
        assert_eq!(fader_db(2.0), FADER_TOP_DB);
    }
}
