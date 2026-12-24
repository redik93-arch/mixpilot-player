//! Видео урока над полосой урока, как на странице ученика: на экране кадр, которому сейчас пора
//! по часам плеера. Кадры расшифровывает [`Player`] в своём потоке; окно в каждом своём кадре
//! только спрашивает, что показывать.

use crate::app::Action;
use crate::link::VideoOpener;
use crate::model::Video;
use egui::{
    pos2, vec2, Align2, Color32, ColorImage, FontId, Rect, Role, Sense, TextureHandle, TextureOptions, Ui,
    Vec2, WidgetInfo,
};
use mixpilot_ui::theme;
use mixpilot_video::{Player, State};
use std::sync::Arc;
use std::time::Duration;

/// Пока видео играет, окно перерисовывается не реже этого, даже если следующий кадр не готов.
const FRAME: Duration = Duration::from_millis(33);
/// И не чаще этого: кадр видео ждёт своего времени не точнее.
const SOONEST: Duration = Duration::from_millis(4);
/// Цвета надписей поверх видео: оно чёрное в обеих темах, и тёмный текст светлой темы на нём не виден.
const ON_FILM: &theme::Palette = &theme::DARK;

/// Видео урока, открытое в окне.
pub struct LessonVideo {
    /// Адрес видео на сервере программы: другое видео — другой плеер.
    pub path: String,
    player: Player,
    texture: Option<TextureHandle>,
}

impl LessonVideo {
    /// Открыть видео в своём потоке; `ctx` будит окно, когда кадр готов.
    pub fn open(path: &str, open: VideoOpener, ctx: &egui::Context) -> LessonVideo {
        let target = path.to_string();
        let wake = ctx.clone();
        LessonVideo {
            path: path.to_string(),
            player: Player::start(move || open(&target), Arc::new(move || wake.request_repaint())),
            texture: None,
        }
    }

    /// Пропорции кадра (ширина к высоте); пока видео не открылось — 16:9.
    pub fn aspect(&self) -> f32 {
        match self.player.state() {
            State::Ready { size: (w, h), .. } if w > 0 && h > 0 => w as f32 / h as f32,
            _ => 16.0 / 9.0,
        }
    }
}

/// Время видео по часам плеера, как на странице: позиция в песне минус начало видео в песне плюс
/// пропуск в начале файла видео и калибровка.
pub fn video_time(video: &Video, pos: f64, calib_ms: i32) -> f64 {
    pos - video.position + video.soffs + f64::from(calib_ms) / 1000.0
}

/// Что сказать поверх видео, если на нём сейчас не урок.
fn note(state: &State, t: f64) -> Option<String> {
    match state {
        State::Opening => Some("Видео открывается…".into()),
        State::Failed(why) => Some(format!("Видео не показывается: {why}")),
        State::Ready { .. } if t < 0.0 => Some(format!("видео начнётся через {} с", (-t).ceil() as i64)),
        State::Ready {
            duration: Some(duration),
            ..
        } if t >= *duration => Some("видео закончилось".into()),
        State::Ready { .. } => None,
    }
}

/// Место кадра размером `size` на чёрной карточке `card`: целиком, в точке от её края. И как скруглены
/// его углы: вслед за углами карточки, тем меньше, чем дальше от них кадр.
fn place(card: Rect, size: Vec2) -> (Rect, f32) {
    let room = card.shrink(1.0);
    let scale = (room.width() / size.x).min(room.height() / size.y);
    let frame = Rect::from_center_size(room.center(), size * scale);
    let from_edge = (frame.min - card.min).max_elem();
    (frame, (f32::from(theme::RADIUS_CARD) - from_edge).max(0.0))
}

/// Нарисовать видео размером `size` (кадр встаёт в него целиком): кадр для времени видео `t`. В
/// углу — «Свернуть», видео сворачивается в полоску.
pub(crate) fn show(
    ui: &mut Ui,
    video: &mut LessonVideo,
    t: f64,
    playing: bool,
    size: Vec2,
    calib_ms: i32,
    actions: &mut Vec<Action>,
) {
    let (rect, response) = ui.allocate_exact_size(size, Sense::hover());
    if let Some(frame) = video.player.update(t, playing) {
        let image =
            ColorImage::from_rgba_unmultiplied([frame.width as usize, frame.height as usize], &frame.rgba);
        match &mut video.texture {
            Some(texture) => texture.set(image, TextureOptions::LINEAR),
            None => {
                video.texture = Some(
                    ui.ctx()
                        .load_texture("видео урока", image, TextureOptions::LINEAR),
                )
            }
        }
    }
    let state = video.player.state();
    let note = note(&state, t);
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, theme::RADIUS_CARD, Color32::BLACK);
    if let Some(texture) = &video.texture {
        let size = texture.size_vec2();
        let (frame, corners) = place(rect, size);
        egui::Image::from_texture((texture.id(), size))
            .corner_radius(corners)
            .tint(if note.is_some() {
                Color32::from_gray(90)
            } else {
                Color32::WHITE
            })
            .paint_at(ui, frame);
    }
    if let Some(note) = &note {
        let galley = painter.layout(
            note.clone(),
            FontId::proportional(14.0),
            ON_FILM.text,
            (rect.width() - 48.0).max(80.0),
        );
        let band = Rect::from_center_size(rect.center(), galley.size() + vec2(24.0, 14.0));
        painter.rect_filled(band, 6.0, Color32::from_black_alpha(170));
        painter.galley(band.min + vec2(12.0, 7.0), galley, ON_FILM.text);
    }
    if calib_ms != 0 {
        painter.text(
            rect.right_bottom() + vec2(-8.0, -6.0),
            Align2::RIGHT_BOTTOM,
            format!("калибровка {}{calib_ms} мс", if calib_ms > 0 { "+" } else { "" }),
            FontId::proportional(11.0),
            ON_FILM.text_dim,
        );
    }
    let mut value = note.clone().unwrap_or_else(|| match video.player.shown() {
        Some(shown) => format!("кадр {shown:.2} с"),
        None => "кадра ещё нет".into(),
    });
    if calib_ms != 0 {
        value.push_str(&format!(
            " · калибровка {}{calib_ms} мс",
            if calib_ms > 0 { "+" } else { "" }
        ));
    }
    response.widget_info(|| {
        let mut info = WidgetInfo::labeled(Role::Image, true, "Видео урока");
        info.current_text_value = Some(value.clone());
        info
    });
    response.on_hover_text(
        "Видео идёт за звуком. [ и ] — сдвинуть видео на 10 мс, если оно опережает звук или отстаёт",
    );
    if fold(ui, rect) {
        actions.push(Action::VideoShown(false));
    }
    if matches!(state, State::Failed(_)) {
        // видео в браузере показывает страница ученика
        let link = Rect::from_center_size(rect.center_bottom() + vec2(0.0, -22.0), vec2(220.0, 20.0));
        if ui
            .place(
                link,
                egui::Link::new(egui::RichText::new("открыть урок в браузере").color(ON_FILM.accent)),
            )
            .clicked()
        {
            actions.push(Action::Open("/".into()));
        }
    }
    if playing {
        let wait = video.player.next_in().unwrap_or(FRAME).clamp(SOONEST, FRAME);
        ui.ctx().request_repaint_after(wait);
    } else if let Some(wait) = video.player.retry_in() {
        // на паузе кадр ждёт перемотки, а её очередь ещё не пришла
        ui.ctx().request_repaint_after(wait.max(SOONEST));
    }
}

/// «Свернуть» в правом верхнем углу видео: светлая плашка со стрелкой вверх.
fn fold(ui: &mut Ui, video: Rect) -> bool {
    let font = FontId::proportional(12.5);
    let galley = ui
        .painter()
        .layout_no_wrap("Свернуть".into(), font, Color32::from_gray(30));
    let size = galley.size() + vec2(30.0, 8.0);
    let rect = Rect::from_min_size(pos2(video.right() - size.x - 10.0, video.top() + 10.0), size);
    let response = ui.interact(rect, ui.make_persistent_id("fold-video"), Sense::click());
    response.widget_info(|| WidgetInfo::labeled(Role::Button, true, "Свернуть видео"));
    let response = response.on_hover_text("Свернуть видео в полоску: шагу урока — больше места");
    let alpha = if response.hovered() { 240 } else { 200 };
    let painter = ui.painter();
    painter.rect_filled(rect, 8.0, Color32::from_white_alpha(alpha));
    painter.galley(
        pos2(rect.left() + 10.0, rect.center().y - galley.size().y / 2.0),
        galley,
        Color32::from_gray(30),
    );
    // стрелка вверх: в шрифтах окна знака «▴» нет
    let c = pos2(rect.right() - 13.0, rect.center().y);
    painter.add(egui::Shape::convex_polygon(
        vec![c + vec2(-3.6, 2.2), c + vec2(3.6, 2.2), c + vec2(0.0, -2.8)],
        Color32::from_gray(30),
        egui::Stroke::NONE,
    ));
    response.clicked()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_corners_of_the_picture_stay_within_the_card() {
        let card = Rect::from_min_size(pos2(16.0, 62.0), vec2(569.0, 320.0));
        let round = f32::from(theme::RADIUS_CARD);
        let centre = card.min + Vec2::splat(round);
        // кадр по карточке, с полями в несколько точек, с широкими полями по бокам, сверху и снизу
        for size in [
            vec2(1280.0, 720.0),
            vec2(1260.0, 720.0),
            vec2(640.0, 480.0),
            vec2(1280.0, 544.0),
        ] {
            let (frame, corners) = place(card, size);
            assert!(card.contains_rect(frame), "{size:?}: {frame:?}");
            assert!(
                (frame.aspect_ratio() - size.x / size.y).abs() < 0.001,
                "{size:?}: {frame:?}"
            );
            for step in 0..=10 {
                let turn = (1.0 + step as f32 / 20.0) * std::f32::consts::PI;
                let edge = frame.min + Vec2::splat(corners) + corners * Vec2::angled(turn);
                let outside = edge.x < centre.x && edge.y < centre.y && edge.distance(centre) > round + 0.01;
                assert!(!outside, "{size:?}: угол кадра выступает в {edge:?}");
            }
        }
    }

    #[test]
    fn the_video_clock_is_that_of_the_page() {
        let video = Video {
            position: 10.0,
            soffs: 1.5,
            url: "/media/x/video".into(),
        };
        assert_eq!(video_time(&video, 10.0, 0), 1.5);
        assert_eq!(video_time(&video, 20.0, 0), 11.5);
        assert!((video_time(&video, 20.0, -40) - 11.46).abs() < 1e-9);
        assert_eq!(
            note(
                &State::Ready {
                    size: (4, 2),
                    duration: Some(60.0)
                },
                -2.2
            ),
            Some("видео начнётся через 3 с".into())
        );
        assert_eq!(
            note(
                &State::Ready {
                    size: (4, 2),
                    duration: Some(60.0)
                },
                60.0
            ),
            Some("видео закончилось".into())
        );
        assert_eq!(
            note(
                &State::Ready {
                    size: (4, 2),
                    duration: Some(60.0)
                },
                30.0
            ),
            None
        );
    }
}
