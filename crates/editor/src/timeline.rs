//! Лента: линейка времени, дорожки с элементами и волной, курсор и прокрутка.

use crate::editor::{db_text, Editor};
use crate::media::Wave;
use crate::theme;
use crate::view::{tick_label, ticks, TimeView};
use egui::{
    pos2, vec2, Align, Align2, Button, Color32, CornerRadius, DragValue, FontId, Label, Layout, Mesh,
    Painter, PointerButton, Pos2, Rect, Response, RichText, Role, ScrollArea, Sense, Shape, Stroke,
    StrokeKind, Ui, UiBuilder, WidgetInfo,
};
use mixpilot_editor_audio::peaks::BASE;
use mixpilot_editor_audio::{db_to_gain, MinMax, Peaks, WavFile};
use mixpilot_editor_core::{Action, Item, Project, SourceId, Time, Track, TrackId};
use std::collections::HashMap;
use std::sync::Arc;

/// Ширина заголовков дорожек.
pub const HEADER_WIDTH: f32 = 196.0;
/// Высота линейки: сверху полоса маркеров, под ней время.
pub const RULER_HEIGHT: f32 = 44.0;
/// Высота полосы маркеров в линейке. У маркеров своя полоса, чтобы их флажки не закрывали
/// подписи времени.
const MARKER_BAND: f32 = 17.0;
pub const LANE_HEIGHT: f32 = 132.0;
const SCROLLBAR_HEIGHT: f32 = 14.0;
const TITLE_HEIGHT: f32 = 17.0;
/// Мельче этого числа кадров на столбец экрана волна рисуется по самим сэмплам записи, а не
/// по заранее посчитанным ячейкам: иначе были бы видны ступеньки.
const SAMPLES_BELOW: f64 = 64.0;
/// Громкость дорожки в заголовке: от тишины до +24 дБ.
const GAIN_RANGE: std::ops::RangeInclusive<f32> = -60.0..=24.0;

/// Кусок записи в памяти: по нему рисуется волна на крупном масштабе.
struct SampleWindow {
    from: u64,
    to: u64,
    channels: usize,
    data: Vec<f32>,
}

impl SampleWindow {
    /// Наименьший и наибольший сэмпл канала на кадрах от `from` до `to`.
    fn range(&self, channel: usize, from: u64, to: u64) -> MinMax {
        let mut result = MinMax::EMPTY;
        let from = from.max(self.from);
        let to = to.min(self.to);
        for frame in from..to {
            result.add(self.data[(frame - self.from) as usize * self.channels + channel]);
        }
        result
    }

    fn sample(&self, channel: usize, frame: u64) -> Option<f32> {
        (self.from..self.to)
            .contains(&frame)
            .then(|| self.data[(frame - self.from) as usize * self.channels + channel])
    }
}

/// Состояние ленты между кадрами.
#[derive(Default)]
pub struct Timeline {
    samples: HashMap<SourceId, SampleWindow>,
    bytes: Vec<u8>,
    /// Тянут ползунок прокрутки: на каком расстоянии от его левого края его взяли.
    scroll_grab: Option<f32>,
    /// Тянут громкость дорожки: значение, которое запишется с концом жеста.
    gain_drag: Option<(TrackId, f32)>,
    /// В прошлом кадре звучащее место было видно: тогда лента перелистывается вслед за ним.
    playhead_was_visible: bool,
}

/// Место на экране для момента времени. Далёкие значения прижаты, чтобы не терять точность.
fn screen_x(rect: Rect, view: &TimeView, time: Time) -> f32 {
    rect.left() + view.x_of(time).clamp(-1.0e6, 1.0e6) as f32
}

/// Нажатие или протяжка по линейке либо ленте: куда поставить курсор.
fn press_or_scrub(response: &Response, ui: &Ui, playing: bool) -> Option<Pos2> {
    let (pressed, moved) = ui.input(|i| (i.pointer.primary_pressed(), i.pointer.delta() != egui::Vec2::ZERO));
    let press = pressed && response.is_pointer_button_down_on();
    // во время звука курсор за мышью не тащим: каждый шаг был бы перескоком звука
    let scrub = !playing && moved && response.dragged_by(PointerButton::Primary);
    if press || scrub {
        response.interact_pointer_pos()
    } else {
        None
    }
}

impl Timeline {
    /// Нарисовать ленту на всё свободное место.
    pub fn show(&mut self, ui: &mut Ui, editor: &mut Editor) {
        let full = ui.available_rect_before_wrap();
        ui.allocate_rect(full, Sense::hover());
        let ruler = Rect::from_min_max(
            pos2(full.left() + HEADER_WIDTH, full.top()),
            pos2(full.right(), full.top() + RULER_HEIGHT),
        );
        let corner = Rect::from_min_max(full.min, pos2(ruler.left(), ruler.bottom()));
        let bar = Rect::from_min_max(pos2(ruler.left(), full.bottom() - SCROLLBAR_HEIGHT), full.max);
        let bar_corner = Rect::from_min_max(pos2(full.left(), bar.top()), pos2(bar.left(), full.bottom()));
        let body = Rect::from_min_max(pos2(full.left(), ruler.bottom()), pos2(full.right(), bar.top()));

        editor.lane_width = ruler.width().max(1.0) as f64;
        if editor.fit_pending {
            editor.zoom_fit();
        }
        self.follow(editor);
        self.wheel(ui, editor, Rect::from_min_max(ruler.min, bar.max));

        let project = editor.shown_snapshot();
        self.tracks(ui, editor, &project, body);
        self.ruler(ui, editor, &project, ruler);
        let painter = ui.painter_at(full);
        painter.rect_filled(corner, 0.0, theme::PANEL);
        painter.text(
            corner.left_center() + vec2(12.0, 0.0),
            Align2::LEFT_CENTER,
            "Дорожки",
            FontId::proportional(11.5),
            theme::TEXT_FAINT,
        );
        painter.hline(
            corner.x_range(),
            corner.bottom() - 0.5,
            Stroke::new(1.0, theme::PANEL_EDGE),
        );
        painter.rect_filled(bar_corner, 0.0, theme::PANEL);
        self.scrollbar(ui, editor, &project, bar);
        painter.vline(
            ruler.left() - 0.5,
            full.y_range(),
            Stroke::new(1.0, theme::PANEL_EDGE),
        );

        self.samples.retain(|id, _| project.source(*id).is_some());
    }

    /// Во время звука лента перелистывается, когда звучащее место уходит за правый край.
    fn follow(&mut self, editor: &mut Editor) {
        let Some(playhead) = editor.playhead() else {
            self.playhead_was_visible = false;
            return;
        };
        let width = editor.lane_width;
        let x = editor.view.x_of(playhead);
        if self.playhead_was_visible && x >= width {
            editor.view.left = (playhead.as_secs_f64() - 0.05 * width / editor.view.px_per_sec).max(0.0);
        }
        let x = editor.view.x_of(playhead);
        self.playhead_was_visible = (0.0..width).contains(&x);
    }

    /// Колесо мыши над лентой: масштаб вокруг указателя; с Shift — прокрутка.
    fn wheel(&mut self, ui: &Ui, editor: &mut Editor, area: Rect) {
        let (scroll, zoom, pointer) =
            ui.input(|i| (i.smooth_scroll_delta, i.zoom_delta(), i.pointer.hover_pos()));
        let Some(pointer) = pointer.filter(|p| area.contains(*p)) else {
            return;
        };
        let x = (pointer.x - area.left()) as f64;
        if zoom != 1.0 {
            editor.view.zoom_around(x, zoom as f64);
        }
        if scroll.y != 0.0 {
            // один щелчок колеса — масштаб примерно в 1,25 раза
            editor.view.zoom_around(x, (scroll.y as f64 * 0.0045).exp());
        }
        if scroll.x != 0.0 {
            editor.view.scroll_px(-scroll.x as f64);
        }
    }

    fn ruler(&mut self, ui: &mut Ui, editor: &mut Editor, project: &Project, rect: Rect) {
        let response = ui.interact(rect, ui.scope_id().with("ruler"), Sense::click_and_drag());
        response.widget_info(|| WidgetInfo::labeled(Role::Group, true, "Линейка времени"));
        if let Some(pos) = press_or_scrub(&response, ui, editor.playing()) {
            editor.set_cursor(editor.view.time_at((pos.x - rect.left()) as f64));
        }
        let view = editor.view;
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 0.0, theme::RULER);
        let band = Rect::from_min_max(rect.min, pos2(rect.right(), rect.top() + MARKER_BAND));
        painter.rect_filled(band, 0.0, theme::PANEL);

        let step = ticks(view.px_per_sec, 84.0);
        let minor = step.major / step.parts as f64;
        let mut k = (view.left / minor).floor() as i64;
        loop {
            let secs = k as f64 * minor;
            let x = rect.left() + ((secs - view.left) * view.px_per_sec) as f32;
            if x > rect.right() {
                break;
            }
            if x >= rect.left() - 1.0 {
                if k.rem_euclid(step.parts as i64) == 0 {
                    painter.vline(
                        x,
                        (rect.bottom() - 10.0)..=rect.bottom(),
                        Stroke::new(1.0, theme::TEXT_FAINT),
                    );
                    painter.text(
                        pos2(x + 4.0, band.bottom() + 3.0),
                        Align2::LEFT_TOP,
                        tick_label(secs, step.decimals),
                        FontId::proportional(11.0),
                        theme::TEXT_DIM,
                    );
                } else {
                    painter.vline(
                        x,
                        (rect.bottom() - 4.0)..=rect.bottom(),
                        Stroke::new(1.0, theme::PANEL_EDGE),
                    );
                }
            }
            k += 1;
        }

        // маркеры и области
        for (number, marker) in project.markers.iter().enumerate() {
            let x = screen_x(rect, &view, marker.pos);
            if let Some(end) = marker.end {
                // область: полоса во всю свою длину
                let x_end = screen_x(rect, &view, end);
                let span = Rect::from_min_max(pos2(x, band.top() + 2.0), pos2(x_end, band.bottom() - 1.0));
                painter.rect_filled(span, 0.0, theme::MARKER.gamma_multiply(0.3));
                painter.vline(
                    x_end,
                    rect.y_range(),
                    Stroke::new(1.0, theme::MARKER.gamma_multiply(0.6)),
                );
            }
            if x > rect.right() {
                continue;
            }
            painter.vline(x, rect.y_range(), Stroke::new(1.0, theme::MARKER));
            // у маркера без имени на флажке его номер по порядку на ленте
            let name = if marker.name.is_empty() {
                format!("{}", number + 1)
            } else {
                marker.name.clone()
            };
            let galley = painter.layout_no_wrap(name, FontId::proportional(10.5), theme::WINDOW);
            let flag = Rect::from_min_size(
                pos2(x, band.top() + 2.0),
                vec2(galley.size().x + 8.0, MARKER_BAND - 3.0),
            );
            if flag.right() < rect.left() {
                continue;
            }
            painter.rect_filled(
                flag,
                CornerRadius {
                    nw: 0,
                    ne: 3,
                    sw: 0,
                    se: 3,
                },
                theme::MARKER,
            );
            painter.galley(
                pos2(flag.left() + 4.0, flag.center().y - galley.size().y / 2.0),
                galley,
                theme::WINDOW,
            );
        }

        // курсор и звучащее место: треугольник на линейке
        let head = |x: f32, color: Color32| {
            let tip = pos2(x, rect.bottom());
            painter.add(Shape::convex_polygon(
                vec![tip, tip + vec2(-5.5, -8.0), tip + vec2(5.5, -8.0)],
                color,
                Stroke::NONE,
            ));
        };
        head(screen_x(rect, &view, editor.cursor()), theme::CURSOR);
        if let Some(playhead) = editor.playhead() {
            head(screen_x(rect, &view, playhead), theme::PLAYHEAD);
        }
        painter.hline(
            rect.x_range(),
            rect.bottom() - 0.5,
            Stroke::new(1.0, theme::PANEL_EDGE),
        );
    }

    fn tracks(&mut self, ui: &mut Ui, editor: &mut Editor, project: &Arc<Project>, body: Rect) {
        ui.painter_at(body).rect_filled(body, 0.0, theme::WINDOW);
        let mut child = ui.new_child(
            UiBuilder::new()
                .max_rect(body)
                .layout(Layout::top_down(Align::Min)),
        );
        child.set_clip_rect(body.intersect(ui.clip_rect()));
        ScrollArea::vertical()
            .id_salt("tracks")
            .auto_shrink([false, false])
            // колесо мыши на ленте занято масштабом: дорожки листаются полосой прокрутки
            .scroll_source(egui::scroll_area::ScrollSource::SCROLL_BAR)
            .show(&mut child, |ui| {
                ui.spacing_mut().item_spacing = vec2(0.0, 1.0);
                for (index, track) in project.tracks.iter().enumerate() {
                    let (row, _) =
                        ui.allocate_exact_size(vec2(ui.available_width(), LANE_HEIGHT), Sense::hover());
                    let header = Rect::from_min_max(row.min, pos2(row.left() + HEADER_WIDTH, row.bottom()));
                    let lane = Rect::from_min_max(pos2(header.right(), row.top()), row.max);
                    self.lane(ui, editor, project, index, track, lane);
                    self.header(ui, editor, index, track, header);
                }
                // пустое место под дорожками тоже ставит курсор и снимает выделение
                let rest = ui.available_rect_before_wrap();
                let rest = Rect::from_min_max(pos2(rest.left() + HEADER_WIDTH, rest.top()), rest.max);
                if rest.height() > 1.0 && rest.width() > 1.0 {
                    let response = ui.interact(rest, ui.scope_id().with("below"), Sense::click_and_drag());
                    if let Some(pos) = press_or_scrub(&response, ui, editor.playing()) {
                        if ui.input(|i| i.pointer.primary_pressed()) {
                            editor.clear_selection();
                        }
                        editor.set_cursor(editor.view.time_at((pos.x - rest.left()) as f64));
                    }
                    let painter = ui.painter_at(rest);
                    self.lines(&painter, editor, project, rest);
                    if project.tracks.is_empty() {
                        painter.text(
                            rest.center_top() + vec2(0.0, 64.0),
                            Align2::CENTER_CENTER,
                            "Перетащите сюда запись WAV или нажмите «Импорт»",
                            FontId::proportional(15.0),
                            theme::TEXT_DIM,
                        );
                    }
                }
            });
    }

    fn header(&mut self, ui: &mut Ui, editor: &mut Editor, index: usize, track: &Track, rect: Rect) {
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 0.0, theme::PANEL);
        painter.hline(
            rect.x_range(),
            rect.bottom() - 0.5,
            Stroke::new(1.0, theme::PANEL_EDGE),
        );
        let mut child = ui.new_child(
            UiBuilder::new()
                .id_salt(("header", track.id.0))
                .max_rect(rect.shrink2(vec2(12.0, 10.0)))
                .layout(Layout::top_down(Align::Min)),
        );
        child.spacing_mut().item_spacing = vec2(6.0, 8.0);
        child.horizontal(|ui| {
            ui.label(RichText::new(format!("{}", index + 1)).color(theme::TEXT_FAINT));
            ui.add(Label::new(RichText::new(&track.name).font(theme::strong(13.5))).truncate());
        });
        child.horizontal(|ui| {
            let size = vec2(28.0, 22.0);
            let mut mute = Button::new("M").min_size(size);
            if track.mute {
                mute = mute.fill(theme::ERROR.gamma_multiply(0.55));
            }
            let hint = if track.mute {
                "Дорожка заглушена. Нажмите, чтобы включить"
            } else {
                "Заглушить дорожку"
            };
            if ui.add(mute).on_hover_text(hint).clicked() {
                editor.set_track_mute(track.id, !track.mute);
            }
            let mut solo = Button::new("S").min_size(size);
            if track.solo {
                solo = solo.fill(theme::WARNING.gamma_multiply(0.6));
            }
            let hint = if track.solo {
                "Соло включено: слышны только дорожки с соло"
            } else {
                "Соло: слушать только эту дорожку"
            };
            if ui.add(solo).on_hover_text(hint).clicked() {
                editor.set_track_solo(track.id, !track.solo);
            }

            let mut gain = match self.gain_drag {
                Some((id, value)) if id == track.id => value,
                _ => track.gain_db,
            };
            let response = ui
                .add(
                    DragValue::new(&mut gain)
                        .range(GAIN_RANGE)
                        .speed(0.1)
                        .custom_formatter(|value, _| format!("{} дБ", db_text(value as f32)))
                        .custom_parser(|text| {
                            text.replace(',', ".")
                                .replace('−', "-")
                                .trim_end_matches(|c: char| c.is_alphabetic() || c == ' ')
                                .trim()
                                .parse()
                                .ok()
                        }),
                )
                .on_hover_text(
                    "Громкость дорожки. Потяните в сторону или щёлкните дважды, чтобы ввести число",
                );
            if response.changed() {
                self.gain_drag = Some((track.id, gain));
                editor.preview(&Action::SetTrackGain {
                    track: track.id,
                    gain_db: gain,
                });
            }
            let finished = response.drag_stopped()
                || response.lost_focus()
                || !(response.dragged() || response.has_focus());
            if finished {
                if let Some((id, value)) = self.gain_drag.filter(|(id, _)| *id == track.id) {
                    self.gain_drag = None;
                    editor.end_preview();
                    if value != editor.project().track(id).map(|t| t.gain_db).unwrap_or(value) {
                        editor.apply(Action::SetTrackGain {
                            track: id,
                            gain_db: value,
                        });
                    }
                }
            }
        });
    }

    fn lane(
        &mut self,
        ui: &mut Ui,
        editor: &mut Editor,
        project: &Arc<Project>,
        index: usize,
        track: &Track,
        rect: Rect,
    ) {
        let response = ui.interact(
            rect,
            ui.scope_id().with(("lane", track.id.0)),
            Sense::click_and_drag(),
        );
        response
            .widget_info(|| WidgetInfo::labeled(Role::Group, true, format!("Лента дорожки {}", index + 1)));
        if let Some(pos) = press_or_scrub(&response, ui, editor.playing()) {
            let time = editor.view.time_at((pos.x - rect.left()) as f64);
            let (pressed, add) = ui.input(|i| {
                (
                    i.pointer.primary_pressed(),
                    i.modifiers.command || i.modifiers.shift,
                )
            });
            if pressed {
                // верхний из элементов под указателем: при наложении он нарисован последним
                match track.items.iter().rev().find(|item| item.contains(time)) {
                    Some(item) => editor.click_item(item.id, add),
                    None if !add => editor.clear_selection(),
                    None => {}
                }
            }
            editor.set_cursor(time);
        }

        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 0.0, theme::LANE);
        painter.hline(
            rect.x_range(),
            rect.bottom() - 0.5,
            Stroke::new(1.0, theme::LANE_LINE),
        );
        for item in &track.items {
            self.item(&painter, editor, project, track, item, rect);
        }
        self.lines(&painter, editor, project, rect);
    }

    /// Вертикальные линии поверх дорожки: маркеры, курсор, звучащее место.
    fn lines(&self, painter: &Painter, editor: &Editor, project: &Project, rect: Rect) {
        let view = editor.view;
        let visible = |x: f32| x >= rect.left() - 1.0 && x <= rect.right() + 1.0;
        for marker in &project.markers {
            let x = screen_x(rect, &view, marker.pos);
            if visible(x) {
                painter.vline(
                    x,
                    rect.y_range(),
                    Stroke::new(1.0, theme::MARKER.gamma_multiply(0.45)),
                );
            }
        }
        let x = screen_x(rect, &view, editor.cursor());
        if visible(x) {
            painter.vline(x, rect.y_range(), Stroke::new(1.0, theme::CURSOR));
        }
        if let Some(playhead) = editor.playhead() {
            let x = screen_x(rect, &view, playhead);
            if visible(x) {
                painter.vline(x, rect.y_range(), Stroke::new(1.5, theme::PLAYHEAD));
            }
        }
    }

    fn item(
        &mut self,
        painter: &Painter,
        editor: &Editor,
        project: &Project,
        track: &Track,
        item: &Item,
        lane: Rect,
    ) {
        let view = editor.view;
        let width = lane.width() as f64;
        let (x0, x1) = (view.x_of(item.pos), view.x_of(item.end()));
        if x1 < 0.0 || x0 > width {
            return;
        }
        let left = lane.left() + x0.max(-8.0) as f32;
        let right = lane.left() + x1.min(width + 8.0) as f32;
        let rect = Rect::from_min_max(
            pos2(left, lane.top() + 5.0),
            pos2(right.max(left + 1.0), lane.bottom() - 6.0),
        );
        let selected = editor.is_selected(item.id);
        let silent = item.mute || track.mute;
        let (fill, title_fill) = match (silent, selected) {
            (true, _) => (theme::ITEM_MUTED, theme::ITEM_MUTED),
            (false, true) => (theme::ITEM_SELECTED, theme::ITEM_TITLE_SELECTED),
            (false, false) => (theme::ITEM, theme::ITEM_TITLE),
        };
        let edge = if selected {
            theme::ITEM_EDGE_SELECTED
        } else {
            theme::ITEM_EDGE
        };
        painter.rect_filled(rect, 4.0, fill);
        let title = Rect::from_min_max(rect.min, pos2(rect.right(), rect.top() + TITLE_HEIGHT));
        painter.rect_filled(
            title,
            CornerRadius {
                nw: 4,
                ne: 4,
                sw: 0,
                se: 0,
            },
            title_fill,
        );
        if rect.width() > 20.0 {
            // имя остаётся на виду, даже когда начало элемента ушло за левый край
            let x = title.left().max(lane.left()) + 6.0;
            painter.with_clip_rect(title.shrink2(vec2(4.0, 0.0))).text(
                pos2(x, title.center().y),
                Align2::LEFT_CENTER,
                &item.name,
                FontId::proportional(11.0),
                if silent { theme::TEXT_DIM } else { theme::TEXT },
            );
        }
        let area = Rect::from_min_max(
            pos2(rect.left(), title.bottom() + 1.0),
            pos2(rect.right(), rect.bottom() - 1.0),
        );
        let color = if silent { theme::WAVE_MUTED } else { theme::WAVE };
        self.wave(painter, editor, project, item, area, lane, color);
        self.fades(painter, &view, item, area, lane);
        let stroke = Stroke::new(if selected { 1.5 } else { 1.0 }, edge);
        painter.rect_stroke(rect, 4.0, stroke, StrokeKind::Inside);
    }

    /// Затемнение над кривой фейда: видно, где и как звук нарастает и затухает.
    fn fades(&self, painter: &Painter, view: &TimeView, item: &Item, area: Rect, lane: Rect) {
        let shade = Color32::from_black_alpha(110);
        let line = Stroke::new(1.25, theme::TEXT.gamma_multiply(0.8));
        let draw = |from: Time, to: Time, rising: bool, shape: mixpilot_editor_core::FadeShape| {
            let (xa, xb) = (screen_x(lane, view, from), screen_x(lane, view, to));
            if xb - xa < 1.5 || xb < lane.left() || xa > lane.right() {
                return;
            }
            let steps = (((xb - xa) / 4.0) as usize).clamp(2, 64);
            let mut mesh = Mesh::default();
            let mut curve = Vec::with_capacity(steps + 1);
            for k in 0..=steps {
                let u = k as f32 / steps as f32;
                let gain = shape.gain(if rising { u as f64 } else { 1.0 - u as f64 }) as f32;
                let point = pos2(xa + (xb - xa) * u, area.bottom() - gain * area.height());
                mesh.colored_vertex(pos2(point.x, area.top()), shade);
                mesh.colored_vertex(point, shade);
                if k > 0 {
                    let i = (k as u32 - 1) * 2;
                    mesh.add_triangle(i, i + 1, i + 2);
                    mesh.add_triangle(i + 1, i + 3, i + 2);
                }
                curve.push(point);
            }
            painter.add(Shape::mesh(mesh));
            painter.line(curve, line);
        };
        if !item.fade_in.len.is_zero() {
            draw(item.pos, item.pos + item.fade_in.len, true, item.fade_in.shape);
        }
        if !item.fade_out.len.is_zero() {
            draw(
                item.end() - item.fade_out.len,
                item.end(),
                false,
                item.fade_out.shape,
            );
        }
    }

    /// Прочитать кусок записи для крупного масштаба. Берётся с запасом в полэкрана с каждой
    /// стороны, чтобы при прокрутке не читать диск на каждом кадре.
    fn window(&mut self, source: SourceId, file: &WavFile, from: u64, to: u64) -> Option<&SampleWindow> {
        let fresh = self
            .samples
            .get(&source)
            .is_some_and(|w| w.from <= from && to <= w.to);
        if !fresh {
            let info = file.info();
            let margin = (to - from) / 2 + 16;
            let read_from = from.saturating_sub(margin);
            let read_to = (to + margin).min(info.frames);
            if read_to <= read_from {
                return None;
            }
            let channels = info.channels as usize;
            let mut data = vec![0.0f32; (read_to - read_from) as usize * channels];
            file.read(read_from, &mut data, &mut self.bytes).ok()?;
            self.samples.insert(
                source,
                SampleWindow {
                    from: read_from,
                    to: read_to,
                    channels,
                    data,
                },
            );
        }
        self.samples.get(&source)
    }

    #[allow(clippy::too_many_arguments)]
    fn wave(
        &mut self,
        painter: &Painter,
        editor: &Editor,
        project: &Project,
        item: &Item,
        area: Rect,
        lane: Rect,
        color: Color32,
    ) {
        let Some(source) = project.source(item.source) else {
            return;
        };
        let note = |text: &str| {
            painter.with_clip_rect(area.intersect(lane)).text(
                pos2(area.left().max(lane.left()) + 8.0, area.center().y),
                Align2::LEFT_CENTER,
                text,
                FontId::proportional(11.5),
                theme::TEXT_DIM,
            );
        };
        if let Some(why) = editor.missing(item.source) {
            note(&format!("запись не открылась: {why}"));
            return;
        }
        let view = editor.view;
        let rate = source.sample_rate as f64;
        let shown_channels = (source.channels as usize).clamp(1, 2);
        let step = 1.0 / painter.pixels_per_point();
        let frames_per_column = rate / view.px_per_sec * step as f64;
        let x_from = area.left().max(lane.left());
        let x_to = area.right().min(lane.right());
        if x_to <= x_from || area.height() < 6.0 {
            return;
        }
        // кадр записи (дробный) под точкой экрана
        let item_x0 = lane.left() as f64 + view.x_of(item.pos);
        let offset = item.offset.as_secs_f64() * rate;
        let frame_at = |x: f32| (x as f64 - item_x0) / view.px_per_sec * rate + offset;
        let x_of_frame = |frame: f64| (item_x0 + (frame - offset) / rate * view.px_per_sec) as f32;
        // громкость элемента и фейды видны на волне так же, как слышны
        let gain = db_to_gain(item.gain_db);
        let len = item.len.as_secs_f64();
        let (fade_in, fade_out) = (item.fade_in.len.as_secs_f64(), item.fade_out.len.as_secs_f64());
        let envelope = |x: f32| -> f32 {
            let rel = (x as f64 - item_x0) / view.px_per_sec;
            let mut g = 1.0;
            if fade_in > 0.0 && rel < fade_in {
                g *= item.fade_in.shape.gain(rel / fade_in);
            }
            if fade_out > 0.0 && rel > len - fade_out {
                g *= item.fade_out.shape.gain((len - rel) / fade_out);
            }
            g as f32 * gain
        };
        let lane_height = area.height() / shown_channels as f32;
        let middle = |channel: usize| area.top() + lane_height * (channel as f32 + 0.5);
        let half = (lane_height / 2.0 - 1.0).max(1.0);

        let first_frame = frame_at(x_from).floor().max(0.0) as u64;
        let last_frame = (frame_at(x_to).ceil().max(0.0) as u64 + 2).min(source.frames);
        let peaks: Option<Arc<Peaks>> = match editor.wave_of(item.source) {
            Some(Wave::Ready(peaks)) => Some(peaks.clone()),
            _ => None,
        };
        let use_samples = frames_per_column < SAMPLES_BELOW.min(BASE as f64);
        if !use_samples && peaks.is_none() {
            match editor.wave_of(item.source) {
                Some(Wave::Building(progress)) => {
                    let percent = progress.load(std::sync::atomic::Ordering::Relaxed) / 10;
                    note(&format!("читаю запись: {percent}%"));
                }
                Some(Wave::Failed(why)) => note(&format!("запись не читается: {why}")),
                _ => {}
            }
            for channel in 0..shown_channels {
                painter.hline(
                    x_from..=x_to,
                    middle(channel),
                    Stroke::new(1.0, color.gamma_multiply(0.4)),
                );
            }
            return;
        }
        let window = if use_samples {
            let Some(file) = editor.file_of(item.source).cloned() else {
                return;
            };
            match self.window(item.source, &file, first_frame, last_frame) {
                Some(window) => Some(window),
                None => return,
            }
        } else {
            None
        };

        if frames_per_column < 1.0 {
            // крупнее сэмпла на столбец: ломаная через сэмплы, а совсем крупно — и сами точки
            let Some(window) = window else {
                return;
            };
            let px_per_frame = view.px_per_sec / rate;
            for channel in 0..shown_channels {
                let mut points = Vec::new();
                for frame in first_frame.saturating_sub(1)..last_frame {
                    let Some(sample) = window.sample(channel.min(window.channels - 1), frame) else {
                        continue;
                    };
                    let x = x_of_frame(frame as f64);
                    let y = middle(channel) - (sample * envelope(x)).clamp(-1.0, 1.0) * half;
                    points.push(pos2(x, y));
                }
                if px_per_frame >= 5.0 {
                    for point in &points {
                        painter.circle_filled(*point, 2.0, color);
                    }
                }
                painter
                    .with_clip_rect(area.intersect(lane))
                    .line(points, Stroke::new(1.25, color));
            }
            return;
        }

        let columns = ((x_to - x_from) / step).ceil() as usize;
        let mut mesh = Mesh::default();
        mesh.reserve_vertices(columns * 4 * shown_channels);
        mesh.reserve_triangles(columns * 2 * shown_channels);
        // столбцы стоят на сетке точек экрана
        let x_start = (x_from / step).floor() * step;
        for channel in 0..shown_channels {
            let center = middle(channel);
            for column in 0..=columns {
                let x = x_start + column as f32 * step;
                let (fa, fb) = (frame_at(x), frame_at(x + step));
                if fb <= 0.0 {
                    continue;
                }
                // кадр слева добавлен, чтобы соседние столбцы смыкались по высоте
                let from = (fa.floor().max(0.0) as u64).saturating_sub(1);
                let to = (fb.ceil().max(0.0) as u64).max(from + 1).min(source.frames);
                let range = match (&window, &peaks) {
                    (Some(window), _) => window.range(channel.min(window.channels - 1), from, to),
                    (None, Some(peaks)) => peaks.range(channel, from, to),
                    (None, None) => MinMax::EMPTY,
                };
                if range.is_empty() {
                    continue;
                }
                let g = envelope(x + step * 0.5);
                let mut top = center - (range.max * g).clamp(-1.0, 1.0) * half;
                let mut bottom = center - (range.min * g).clamp(-1.0, 1.0) * half;
                if bottom - top < step {
                    // тишина тоже видна: линия в одну точку экрана
                    let mid = (top + bottom) * 0.5;
                    top = mid - step * 0.5;
                    bottom = mid + step * 0.5;
                }
                mesh.add_colored_rect(Rect::from_min_max(pos2(x, top), pos2(x + step, bottom)), color);
            }
        }
        painter
            .with_clip_rect(area.intersect(lane))
            .add(Shape::mesh(mesh));
    }

    fn scrollbar(&mut self, ui: &mut Ui, editor: &mut Editor, project: &Project, rect: Rect) {
        let response = ui.interact(rect, ui.scope_id().with("hscroll"), Sense::click_and_drag());
        response.widget_info(|| WidgetInfo::labeled(Role::ScrollBar, true, "Прокрутка ленты"));
        let width = rect.width().max(1.0) as f64;
        let view = editor.view;
        let visible = width / view.px_per_sec;
        // полоса охватывает проект с запасом и всё, что сейчас видно
        let total = (project.end().as_secs_f64() * 1.05)
            .max(view.left + visible)
            .max(1e-9);
        let thumb_width = (visible / total * width).clamp(24.0_f64.min(width), width);
        let thumb_left = (view.left / total * width).min(width - thumb_width);

        if let Some(pos) = response.interact_pointer_pos() {
            let x = (pos.x - rect.left()) as f64;
            if response.drag_started() || (response.is_pointer_button_down_on() && self.scroll_grab.is_none())
            {
                let inside = x >= thumb_left && x <= thumb_left + thumb_width;
                // щелчок мимо ползунка ставит его серединой под указатель
                self.scroll_grab = Some(if inside {
                    (x - thumb_left) as f32
                } else {
                    thumb_width as f32 / 2.0
                });
            }
            if let Some(grab) = self.scroll_grab {
                let wanted = (x - grab as f64).clamp(0.0, (width - thumb_width).max(0.0));
                editor.view.left = (wanted / width * total).max(0.0);
            }
        }
        if !response.is_pointer_button_down_on() {
            self.scroll_grab = None;
        }

        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 0.0, theme::PANEL);
        painter.hline(
            rect.x_range(),
            rect.top() + 0.5,
            Stroke::new(1.0, theme::PANEL_EDGE),
        );
        let view = editor.view;
        let thumb_left = (view.left / total * width).min(width - thumb_width);
        let thumb = Rect::from_min_size(
            pos2(rect.left() + thumb_left as f32, rect.top() + 3.0),
            vec2(thumb_width as f32, rect.height() - 6.0),
        );
        let color = if response.is_pointer_button_down_on() {
            theme::TEXT_DIM
        } else if response.hovered() {
            theme::TEXT_FAINT
        } else {
            theme::PANEL_EDGE
        };
        painter.rect_filled(thumb, 4.0, color);
    }
}
