//! Рисование приборов тренажёра: ЖК-дисплеи G3, кнопки корпуса, градиенты.

use super::Hold;
use egui::epaint::{Mesh, Vertex, WHITE_UV};
use egui::{Align2, Color32, CornerRadius, FontId, Painter, Pos2, Rect, Response, Sense, Stroke, Ui, Vec2};
use mixpilot_ui::theme;
use std::time::{Duration, Instant};

/// Подсветка дисплея G3 сверху и снизу; выключенный дисплей.
pub const LCD_TOP: Color32 = Color32::from_rgb(0xf6, 0xb5, 0x52);
pub const LCD_BOTTOM: Color32 = Color32::from_rgb(0xe1, 0x9b, 0x30);
pub const LCD_OFF_TOP: Color32 = Color32::from_rgb(0x4a, 0x41, 0x35);
pub const LCD_OFF_BOTTOM: Color32 = Color32::from_rgb(0x3d, 0x36, 0x2d);
/// Светлые буквы на тёмной плашке (PEAK, MUTE).
pub const LCD_LIT: Color32 = Color32::from_rgb(0xf3, 0xad, 0x49);
/// Корпус приборов.
pub const CASE_TOP: Color32 = Color32::from_rgb(0x34, 0x38, 0x3e);
pub const CASE_BOTTOM: Color32 = Color32::from_rgb(0x1c, 0x1e, 0x21);
pub const CASE_TEXT: Color32 = Color32::from_rgb(0xc9, 0xce, 0xd6);
pub const CASE_FAINT: Color32 = Color32::from_rgb(0x8b, 0x92, 0x9c);
/// Подсказка к пункту меню — жёлтым, как у страницы.
pub const HINT_LABEL: Color32 = Color32::from_rgb(0xf0, 0xc3, 0x6a);

/// Цвет сегментов при контрасте дисплея 1…16 (`None` — заводские 8).
pub fn ink(contrast: Option<f64>) -> Color32 {
    let seg = 0.35 + 0.65 * ((contrast.unwrap_or(8.0) - 1.0) / 15.0);
    Color32::from_rgba_unmultiplied(38, 22, 4, (seg.clamp(0.0, 1.0) * 255.0) as u8)
}

/// Тот же цвет, но бледнее: погашенный сегмент, мигание.
pub fn faint(c: Color32, k: f32) -> Color32 {
    c.gamma_multiply(k)
}

/// Мигание дисплея: полсекунды видно, полсекунды бледно.
pub fn blink_off(ui: &Ui) -> bool {
    ui.ctx().request_repaint_after(Duration::from_millis(250));
    ui.input(|i| i.time) % 1.0 >= 0.5
}

/// Прямоугольник с плавным переходом цвета сверху вниз.
pub fn vgradient(painter: &Painter, rect: Rect, top: Color32, bottom: Color32) {
    let mut mesh = Mesh::default();
    let i = mesh.vertices.len() as u32;
    for (pos, color) in [
        (rect.left_top(), top),
        (rect.right_top(), top),
        (rect.right_bottom(), bottom),
        (rect.left_bottom(), bottom),
    ] {
        mesh.vertices.push(Vertex {
            pos,
            uv: WHITE_UV,
            color,
        });
    }
    mesh.indices.extend([i, i + 1, i + 2, i, i + 2, i + 3]);
    painter.add(mesh);
}

/// Прямоугольник с переходом цвета слева направо по точкам `stops` (доля ширины, цвет).
pub fn hgradient(painter: &Painter, rect: Rect, stops: &[(f32, Color32)]) {
    let mut mesh = Mesh::default();
    for pair in stops.windows(2) {
        let (a, ca) = pair[0];
        let (b, cb) = pair[1];
        let x0 = rect.left() + rect.width() * a;
        let x1 = rect.left() + rect.width() * b;
        let i = mesh.vertices.len() as u32;
        for (pos, color) in [
            (Pos2::new(x0, rect.top()), ca),
            (Pos2::new(x1, rect.top()), cb),
            (Pos2::new(x1, rect.bottom()), cb),
            (Pos2::new(x0, rect.bottom()), ca),
        ] {
            mesh.vertices.push(Vertex {
                pos,
                uv: WHITE_UV,
                color,
            });
        }
        mesh.indices.extend([i, i + 1, i + 2, i, i + 2, i + 3]);
    }
    painter.add(mesh);
}

/// Дисплей: подсветка и тёмная рамка.
pub fn lcd(painter: &Painter, rect: Rect, on: bool) {
    let (top, bottom) = if on {
        (LCD_TOP, LCD_BOTTOM)
    } else {
        (LCD_OFF_TOP, LCD_OFF_BOTTOM)
    };
    vgradient(painter, rect, top, bottom);
    painter.rect_stroke(
        rect,
        4.0,
        Stroke::new(2.0, Color32::from_rgb(0x12, 0x13, 0x15)),
        egui::StrokeKind::Outside,
    );
}

/// Текст дисплея моноширинным шрифтом.
pub fn lcd_text(painter: &Painter, pos: Pos2, anchor: Align2, text: &str, size: f32, color: Color32) -> Rect {
    painter.text(pos, anchor, text, FontId::monospace(size), color)
}

/// Значок в рамке на дисплее (P, EQ, MUTE); `inverse` — светлые буквы на тёмной плашке.
pub fn lcd_badge(painter: &Painter, right_center: Pos2, text: &str, ink: Color32, inverse: bool) -> f32 {
    let galley = painter.layout_no_wrap(text.to_string(), FontId::monospace(10.5), ink);
    let size = galley.size() + Vec2::new(4.0, 0.0);
    let rect = Rect::from_min_size(
        Pos2::new(right_center.x - size.x, right_center.y - size.y / 2.0),
        size,
    );
    if inverse {
        painter.rect_filled(rect, 2.0, ink);
        painter.text(
            rect.center(),
            Align2::CENTER_CENTER,
            text,
            FontId::monospace(10.5),
            LCD_LIT,
        );
    } else {
        painter.rect_stroke(rect, 2.0, Stroke::new(1.5, ink), egui::StrokeKind::Inside);
        painter.galley(rect.min + Vec2::new(2.0, 0.0), galley, ink);
    }
    size.x
}

/// Батарея передатчика: три деления; `None` — база не знает (нужен pilot).
pub fn battery(painter: &Painter, right_center: Pos2, bars: Option<u8>, ink: Color32, blink: bool) -> f32 {
    let size = Vec2::new(22.0, 11.0);
    let rect = Rect::from_min_size(
        Pos2::new(right_center.x - size.x - 3.0, right_center.y - size.y / 2.0),
        size,
    );
    let c = if bars.is_none() || blink {
        faint(ink, 0.25)
    } else {
        ink
    };
    painter.rect_stroke(rect, 1.5, Stroke::new(1.5, c), egui::StrokeKind::Inside);
    painter.rect_filled(
        Rect::from_min_size(
            Pos2::new(rect.right(), rect.center().y - 2.5),
            Vec2::new(2.0, 5.0),
        ),
        0.0,
        c,
    );
    for k in 0..3u8 {
        let x = rect.left() + 3.0 + k as f32 * 6.0;
        let lit = bars.is_some_and(|b| k < b);
        painter.rect_filled(
            Rect::from_min_size(Pos2::new(x, rect.top() + 2.5), Vec2::new(4.5, 6.0)),
            0.0,
            if lit { c } else { faint(c, 0.12) },
        );
    }
    size.x + 3.0
}

/// Замок: кнопки прибора заблокированы.
pub fn lock(painter: &Painter, right_center: Pos2, ink: Color32) -> f32 {
    let body = Rect::from_center_size(right_center - Vec2::new(5.0, -1.5), Vec2::new(9.0, 7.0));
    painter.rect_filled(body, 1.0, ink);
    let c = body.center_top();
    let r = 3.0;
    let points: Vec<Pos2> = (0..=12)
        .map(|k| {
            let a = std::f32::consts::PI * (1.0 + k as f32 / 12.0);
            Pos2::new(c.x + r * a.cos(), c.y + r * a.sin())
        })
        .collect();
    painter.add(egui::Shape::line(points, Stroke::new(1.5, ink)));
    12.0
}

/// Столбик из сегментов снизу вверх; `mark` — доля высоты, где пунктир (порог squelch).
#[allow(clippy::too_many_arguments)]
pub fn seg_bar(
    painter: &Painter,
    rect: Rect,
    lit: usize,
    n: usize,
    mark: Option<f64>,
    label: &str,
    top: Option<(&str, bool)>,
    ink: Color32,
) {
    let label_h = 11.0;
    let top_h = if top.is_some() { 11.0 } else { 0.0 };
    painter.text(
        Pos2::new(rect.center().x, rect.bottom()),
        Align2::CENTER_BOTTOM,
        label,
        FontId::monospace(8.5),
        ink,
    );
    if let Some((text, on)) = top {
        let pos = Pos2::new(rect.center().x, rect.top() + 1.0);
        if on {
            let galley = painter.layout_no_wrap(text.to_string(), FontId::monospace(7.5), LCD_LIT);
            let r = Rect::from_center_size(
                pos + Vec2::new(0.0, galley.size().y / 2.0),
                galley.size() + Vec2::new(3.0, 0.0),
            );
            painter.rect_filled(r, 2.0, ink);
            painter.galley(r.min + Vec2::new(1.5, 0.0), galley, LCD_LIT);
        } else {
            painter.text(
                pos,
                Align2::CENTER_TOP,
                text,
                FontId::monospace(7.5),
                faint(ink, 0.12),
            );
        }
    }
    let col = Rect::from_min_max(
        Pos2::new(rect.center().x - 6.0, rect.top() + top_h + 2.0),
        Pos2::new(rect.center().x + 6.0, rect.bottom() - label_h),
    );
    let gap = 2.0;
    let h = ((col.height() - gap * (n as f32 - 1.0)) / n as f32).max(1.0);
    for k in 0..n {
        let y1 = col.bottom() - k as f32 * (h + gap);
        let seg = Rect::from_min_max(Pos2::new(col.left(), y1 - h), Pos2::new(col.right(), y1));
        painter.rect_filled(seg, 1.0, if k < lit { ink } else { faint(ink, 0.1) });
    }
    if let Some(m) = mark {
        let y = col.bottom() - col.height() * m.clamp(0.0, 1.0) as f32;
        let mut x = col.left() - 4.0;
        while x < col.right() + 4.0 {
            painter.line_segment(
                [Pos2::new(x, y), Pos2::new((x + 2.0).min(col.right() + 4.0), y)],
                Stroke::new(2.0, ink),
            );
            x += 4.0;
        }
    }
}

/// Строка из сегментов слева направо (Soundcheck, AF передатчика).
pub fn seg_row(
    painter: &Painter,
    left_center: Pos2,
    lit: impl Fn(usize) -> bool,
    n: usize,
    ink: Color32,
) -> f32 {
    for k in 0..n {
        let r = Rect::from_min_size(
            Pos2::new(left_center.x + k as f32 * 8.0, left_center.y - 4.5),
            Vec2::new(6.0, 9.0),
        );
        painter.rect_filled(r, 0.0, if lit(k) { ink } else { faint(ink, 0.1) });
    }
    n as f32 * 8.0
}

/// Что сделали с кнопкой прибора в этом кадре.
#[derive(Default, Clone, Copy)]
pub struct Press {
    /// Нажали (мышью — в момент нажатия, как у страницы; клавиатурой и в тестах — щелчком).
    pub pressed: bool,
    /// Держат дольше `hold`: срабатывает один раз.
    pub held: bool,
}

/// Кнопка прибора, нарисованная своими силами: `label` — имя для экранного диктора и тестов.
pub fn press(ui: &Ui, response: &Response, hold: &mut Option<Hold>, after: Option<Duration>) -> Press {
    let id = response.id;
    let down = response.is_pointer_button_down_on();
    let just = down && ui.input(|i| i.pointer.primary_pressed());
    let ours = hold.as_ref().is_some_and(|h| h.id == id);
    let mut out = Press::default();
    if just {
        *hold = Some(Hold {
            id,
            at: Instant::now(),
            fired: false,
            flag: false,
        });
        out.pressed = true;
    } else if response.clicked() && !ours {
        out.pressed = true;
    }
    if let (Some(h), Some(after)) = (hold.as_mut(), after) {
        if h.id == id && down {
            if !h.fired && h.at.elapsed() >= after {
                h.fired = true;
                out.held = true;
            }
            ui.ctx().request_repaint_after(Duration::from_millis(50));
        }
    }
    if ours && !down && !just {
        *hold = None;
    }
    out
}

/// Место под кнопку с подписью для диктора.
pub fn button_area(ui: &mut Ui, rect: Rect, label: &str, enabled: bool) -> Response {
    let id = ui.make_persistent_id(("rf-button", label));
    let response = ui.interact(rect, id, if enabled { Sense::click() } else { Sense::hover() });
    let text = label.to_string();
    response.widget_info(|| egui::WidgetInfo::labeled(egui::accesskit::Role::Button, enabled, &text));
    response
}

/// Щелчки колеса мыши над `rect` в этом кадре (вверх — больше нуля); страницу под ним колесо тогда
/// не прокручивает.
pub fn wheel(ui: &Ui, rect: Rect) -> f32 {
    if !ui.rect_contains_pointer(rect) {
        return 0.0;
    }
    let line = ui.ctx().options(|o| o.input_options.line_scroll_speed);
    ui.ctx().input_mut(|i| {
        let notches: f32 = i
            .events
            .iter()
            .map(|event| match event {
                egui::Event::MouseWheel { unit, delta, .. } => match unit {
                    egui::MouseWheelUnit::Point => delta.y / line,
                    _ => delta.y,
                },
                _ => 0.0,
            })
            .sum();
        if notches != 0.0 || i.smooth_scroll_delta.y != 0.0 {
            i.smooth_scroll_delta = Vec2::ZERO;
        }
        notches
    })
}

/// Столбик с переходом цвета снизу вверх по точкам `stops` (доля высоты снизу, цвет).
pub fn vstops(painter: &Painter, rect: Rect, stops: &[(f32, Color32)]) {
    let mut mesh = Mesh::default();
    for pair in stops.windows(2) {
        let (a, ca) = pair[0];
        let (b, cb) = pair[1];
        let y0 = rect.bottom() - rect.height() * a;
        let y1 = rect.bottom() - rect.height() * b;
        let i = mesh.vertices.len() as u32;
        for (pos, color) in [
            (Pos2::new(rect.left(), y1), cb),
            (Pos2::new(rect.right(), y1), cb),
            (Pos2::new(rect.right(), y0), ca),
            (Pos2::new(rect.left(), y0), ca),
        ] {
            mesh.vertices.push(Vertex {
                pos,
                uv: WHITE_UV,
                color,
            });
        }
        mesh.indices.extend([i, i + 1, i + 2, i, i + 2, i + 3]);
    }
    painter.add(mesh);
}

/// Кнопка корпуса: тёмная, с выпуклостью; нажатая — чуть ниже.
pub fn case_button(painter: &Painter, rect: Rect, text: &str, size: f32, response: &Response, enabled: bool) {
    let down = response.is_pointer_button_down_on();
    let rect = if down {
        rect.translate(Vec2::new(0.0, 1.0))
    } else {
        rect
    };
    let (top, bottom) = if response.hovered() && enabled {
        (
            Color32::from_rgb(0x45, 0x4a, 0x52),
            Color32::from_rgb(0x2a, 0x2d, 0x33),
        )
    } else {
        (
            Color32::from_rgb(0x3a, 0x3e, 0x45),
            Color32::from_rgb(0x24, 0x27, 0x2c),
        )
    };
    vgradient(painter, rect, top, bottom);
    painter.rect_stroke(
        rect,
        CornerRadius::same(5),
        Stroke::new(1.0, Color32::from_rgb(0x11, 0x11, 0x11)),
        egui::StrokeKind::Inside,
    );
    let color = if enabled {
        Color32::from_rgb(0xd7, 0xdb, 0xe0)
    } else {
        Color32::from_rgb(0x6c, 0x70, 0x76)
    };
    painter.text(
        rect.center(),
        Align2::CENTER_CENTER,
        text,
        theme::strong(size),
        color,
    );
}
