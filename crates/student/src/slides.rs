//! Экскурсия шага курса «Звукоредактор», как `Slides` страницы ученика: картинка с подписью,
//! листается «← предыдущая» / «следующая →»; щелчок по картинке открывает её крупно.
//!
//! Картинки лежат в папке урока, их отдаёт программа по `/api/theory/<урок>/img/<файл>`. Окно
//! просит каждую один раз и держит готовой, пока открыт урок.

use crate::http::component;
use crate::link::Picture;
use crate::screens::{muted, primary};
use egui::{vec2, Color32, ColorImage, Id, Sense, TextureHandle, TextureOptions, Ui};
use mixpilot_ui::{markdown, theme};
use std::collections::HashMap;

/// Адрес картинки урока у программы: `img/trim.png` → `/api/theory/<урок>/img/trim.png`.
pub(crate) fn image_path(lesson: &str, src: &str) -> String {
    if src.starts_with('/') || src.starts_with("http://") || src.starts_with("https://") {
        return src.to_string();
    }
    let file = src.strip_prefix("img/").unwrap_or(src);
    format!("/api/theory/{}/img/{}", component(lesson), component(file))
}

/// Картинка: просили, пришла или нет.
enum Slot {
    Waiting,
    Ready(TextureHandle),
    Missing(String),
}

/// Картинки уроков, которые окно уже просило.
#[derive(Default)]
pub(crate) struct Pictures {
    slots: HashMap<String, Slot>,
    /// Картинки, которые надо попросить у программы.
    pub(crate) wanted: Vec<String>,
    /// Картинка, открытая крупно.
    pub(crate) zoomed: Option<String>,
}

impl Pictures {
    /// Картинка пришла от программы.
    pub(crate) fn arrived(&mut self, ctx: &egui::Context, path: String, picture: Result<Picture, String>) {
        let slot = match picture {
            Ok(picture) => {
                let image = ColorImage::from_rgba_unmultiplied(picture.size, &picture.rgba);
                Slot::Ready(ctx.load_texture(&path, image, TextureOptions::LINEAR))
            }
            Err(why) => Slot::Missing(why),
        };
        self.slots.insert(path, slot);
    }

    /// Готовая картинка; если её ещё не просили — попросить.
    fn get(&mut self, path: &str) -> Option<&Slot> {
        if !self.slots.contains_key(path) {
            self.slots.insert(path.to_string(), Slot::Waiting);
            self.wanted.push(path.to_string());
        }
        self.slots.get(path)
    }

    /// Урок сменился: картинки прежнего больше не нужны.
    pub(crate) fn clear(&mut self) {
        self.slots.clear();
        self.wanted.clear();
        self.zoomed = None;
    }
}

/// Картинка во всю ширину, но не выше `max_height`. Возвращает, щёлкнули ли по ней.
fn picture(ui: &mut Ui, pictures: &mut Pictures, path: &str, max_height: f32) -> bool {
    match pictures.get(path) {
        Some(Slot::Ready(texture)) => {
            let size = texture.size_vec2();
            let k = (ui.available_width() / size.x).min(max_height / size.y).min(1.0);
            let response = ui
                .add(egui::Image::new((texture.id(), size * k)).sense(Sense::click()))
                .on_hover_text("открыть картинку крупно");
            response.clicked()
        }
        Some(Slot::Missing(why)) => {
            muted(ui, format!("Картинка не показывается: {why}."));
            false
        }
        _ => {
            ui.horizontal(|ui| {
                ui.spinner();
                muted(ui, "Загружаю картинку…");
            });
            false
        }
    }
}

/// Экскурсия: картинка `index` с подписью и листание. `wide` — карточка во всю ширину окна:
/// картинку не ограничиваем по высоте. Возвращает новый номер картинки, если листали.
pub(crate) fn show(
    ui: &mut Ui,
    pictures: &mut Pictures,
    lesson: &str,
    slides: &[crate::course::Slide],
    index: usize,
    wide: bool,
) -> Option<usize> {
    if slides.is_empty() {
        return None;
    }
    let i = index.min(slides.len() - 1);
    let slide = &slides[i];
    let mut turned = None;
    egui::Frame::NONE
        .fill(Color32::from_white_alpha(5))
        .stroke(egui::Stroke::new(1.0, theme::FIELD_EDGE))
        .corner_radius(10.0)
        .inner_margin(10)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            if let Some(image) = &slide.image {
                let path = image_path(lesson, image);
                let max_height = if wide { 2000.0 } else { 360.0 };
                if picture(ui, pictures, &path, max_height) {
                    pictures.zoomed = Some(path);
                }
                ui.add_space(8.0);
            }
            markdown::show(ui, &slide.text);
            if slides.len() > 1 {
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if ui.add_enabled(i > 0, egui::Button::new("← предыдущая")).clicked() {
                        turned = Some(i - 1);
                    }
                    muted(
                        ui,
                        format!(
                            "картинка {} из {} · щелчок по картинке — крупно",
                            i + 1,
                            slides.len()
                        ),
                    );
                    let more = i + 1 < slides.len();
                    let next = if more {
                        primary("следующая →")
                    } else {
                        egui::Button::new("следующая →")
                    };
                    if ui.add_enabled(more, next).clicked() {
                        turned = Some(i + 1);
                    }
                });
            } else if slide.image.is_some() {
                ui.add_space(4.0);
                muted(ui, "щелчок по картинке — крупно");
            }
        });
    turned
}

/// Картинка крупно поверх окна, пока её не закроют.
pub(crate) fn zoom(ctx: &egui::Context, pictures: &mut Pictures) {
    let Some(path) = pictures.zoomed.clone() else {
        return;
    };
    let texture = match pictures.slots.get(&path) {
        Some(Slot::Ready(texture)) => texture.clone(),
        _ => {
            pictures.zoomed = None;
            return;
        }
    };
    let mut close = false;
    let screen = ctx.content_rect().size();
    let modal = egui::Modal::new(Id::unique("slide-zoom")).show(ctx, |ui| {
        let size = texture.size_vec2();
        let room = vec2(screen.x - 80.0, screen.y - 140.0);
        let k = (room.x / size.x).min(room.y / size.y).min(2.0);
        if ui
            .add(egui::Image::new((texture.id(), size * k)).sense(Sense::click()))
            .on_hover_text("закрыть")
            .clicked()
        {
            close = true;
        }
        ui.add_space(8.0);
        if ui.button("Закрыть").clicked() {
            close = true;
        }
    });
    if close || modal.should_close() {
        pictures.zoomed = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lesson_pictures_come_from_the_lesson_folder() {
        assert_eq!(
            image_path("edit-trim-01", "img/trim edges.png"),
            "/api/theory/edit-trim-01/img/trim%20edges.png"
        );
        assert_eq!(image_path("e1", "/media/x.png"), "/media/x.png");
    }
}
