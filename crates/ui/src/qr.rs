//! QR-код для камеры телефона: вход через MChat. Кодирует `qrcodegen` (генератор Nayuki), рисует
//! окно само: чёрное на белом с полем вокруг — так камеры читают уверенно, тема окна тут ни при чём.

use egui::{vec2, Color32, Rect, Response, Role, Sense, Ui, WidgetInfo};
use qrcodegen::{QrCode, QrCodeEcc};

/// Белое поле вокруг кода, клеток.
const BORDER: i32 = 2;

/// Клетки QR-кода текста `text` (`true` — чёрная) и их число по стороне, без поля. `None` — текст
/// не помещается в QR-код.
pub fn modules(text: &str) -> Option<(usize, Vec<bool>)> {
    let code = QrCode::encode_text(text, QrCodeEcc::Medium).ok()?;
    let n = code.size();
    let cells = (0..n)
        .flat_map(|y| (0..n).map(move |x| (x, y)))
        .map(|(x, y)| code.get_module(x, y))
        .collect();
    Some((n as usize, cells))
}

/// Нарисовать QR-код со стороной `side` точек. `label` — что это, для экранного диктора и тестов.
pub fn show(ui: &mut Ui, text: &str, side: f32, label: &str) -> Response {
    let (rect, response) = ui.allocate_exact_size(vec2(side, side), Sense::hover());
    response.widget_info(|| WidgetInfo::labeled(Role::Image, true, label));
    paint(ui, rect, text);
    response
}

/// Нарисовать клетки кода в квадрате `rect` на белом поле.
fn paint(ui: &Ui, rect: Rect, text: &str) {
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 0.0, Color32::WHITE);
    let Some((n, cells)) = modules(text) else {
        return;
    };
    let total = n as f32 + 2.0 * BORDER as f32;
    // клетка — целое число пикселей, иначе края клеток расплываются и камера читает хуже
    let pixels = ui.ctx().pixels_per_point();
    let cell = ((rect.width() * pixels / total).floor() / pixels).max(1.0 / pixels);
    let origin = rect.center() - vec2(cell * n as f32, cell * n as f32) / 2.0;
    let origin = egui::pos2(
        (origin.x * pixels).round() / pixels,
        (origin.y * pixels).round() / pixels,
    );
    for y in 0..n {
        let mut x = 0;
        while x < n {
            if !cells[y * n + x] {
                x += 1;
                continue;
            }
            // соседние чёрные клетки строки — одним прямоугольником: меньше фигур, нет швов
            let mut run = 1;
            while x + run < n && cells[y * n + x + run] {
                run += 1;
            }
            let min = origin + vec2(x as f32 * cell, y as f32 * cell);
            painter.rect_filled(
                Rect::from_min_size(min, vec2(run as f32 * cell, cell)),
                0.0,
                Color32::BLACK,
            );
            x += run;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_link_becomes_a_square_of_cells() {
        let (n, cells) = modules("https://mchat-ai.com/link/12345678").unwrap();
        assert_eq!(cells.len(), n * n);
        // три метки по углам: верхняя левая клетка чёрная, за меткой — белая полоса
        assert!(cells[0] && cells[6] && !cells[7]);
        assert!(cells[n - 1] && cells[(n - 1) * n]);
        assert!(
            modules(&"я".repeat(4000)).is_none(),
            "такой текст в QR-код не влезает"
        );
    }
}
