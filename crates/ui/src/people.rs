//! Кто садится за компьютер: строки людей с кружком букв, крупные кнопки входа и код для сайта.
//!
//! Вид тот же, что у экрана входа окна MixPilot: вся строка человека — кнопка, справа плашка
//! «Войти», крупная кнопка под списком начинает вход по коду. Слова экранов — у самих программ.

use crate::theme;
use egui::{
    pos2, vec2, Align, Button, Color32, Label, Layout, Rect, Response, RichText, Role, Sense, Stroke,
    StrokeKind, Ui, WidgetInfo,
};

/// Высота строки человека.
const ROW_HEIGHT: f32 = 64.0;
/// Промежуток между строками.
pub const ROW_GAP: f32 = 8.0;
/// Сторона кружка с первыми буквами имени.
const AVATAR: f32 = 40.0;
/// Высота плашки «Войти» справа в строке.
const PILL_HEIGHT: f32 = 36.0;
/// Сторона кнопки-крестика ([`cross_button`]).
pub const CROSS: f32 = PILL_HEIGHT;
/// Высота крупной кнопки.
const WIDE_HEIGHT: f32 = 52.0;
/// Поля внутри строки и крупной кнопки.
const PAD: f32 = 12.0;

/// Человек, который уже входил здесь: вся строка — крупная кнопка. Слева кружок с первыми буквами
/// имени, имя и @ник, справа плашка «Войти →». Под мышью строка приподнимается и обводится цветом
/// акцента.
pub fn person_button(ui: &mut Ui, name: &str, nick: Option<&str>, enabled: bool) -> Response {
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), ROW_HEIGHT), sense);
    response.widget_info(|| WidgetInfo::labeled(Role::Button, enabled, format!("Это я: {name}")));
    if ui.is_rect_visible(rect) {
        let hovered = enabled && response.hovered();
        let down = enabled && response.is_pointer_button_down_on();
        let mut painter = ui.painter().clone();
        if !enabled {
            painter.multiply_opacity(0.55);
        }
        // под мышью строка приподнимается: тень глубже, рисунок на точку выше
        let card = if hovered && !down {
            rect.translate(vec2(0.0, -1.0))
        } else {
            rect
        };
        let shadow = if hovered {
            theme::shadow_raised()
        } else {
            theme::shadow()
        };
        painter.add(shadow.as_shape(card, theme::RADIUS));
        let (fill, edge) = if down {
            (theme::accent_tint(), Stroke::new(1.5, theme::accent()))
        } else if hovered {
            (theme::button_hover(), Stroke::new(1.5, theme::accent()))
        } else {
            (theme::button(), Stroke::new(1.0, theme::field_edge()))
        };
        painter.rect(card, theme::RADIUS, fill, edge, StrokeKind::Inside);
        let middle = card.center().y;
        let avatar = Rect::from_center_size(
            pos2(card.left() + PAD + AVATAR / 2.0, middle),
            vec2(AVATAR, AVATAR),
        );
        paint_avatar(&painter, avatar, name, theme::accent_tint(), theme::accent());
        // плашка «Войти →» справа: залита акцентом, как главные кнопки
        let word = painter.layout_no_wrap("Войти  →".to_owned(), theme::strong(15.0), theme::on_accent());
        let pill_width = (word.size().x + 32.0).max(104.0);
        let pill = Rect::from_center_size(
            pos2(card.right() - PAD - pill_width / 2.0, middle),
            vec2(pill_width, PILL_HEIGHT),
        );
        let pill_fill = if hovered {
            theme::accent().lerp_to_gamma(theme::text(), 0.12)
        } else {
            theme::accent()
        };
        painter.rect_filled(pill, PILL_HEIGHT / 2.0, pill_fill);
        painter.galley(pill.center() - word.size() / 2.0, word, theme::on_accent());
        // имя крупно, под ним @ник; длинное обрезается многоточием
        let left = avatar.right() + 14.0;
        let room = (pill.left() - 12.0 - left).max(40.0);
        let title = one_line(&painter, name, theme::strong(18.0), theme::text(), room);
        let nick = nick.filter(|nick| !nick.is_empty()).map(|nick| {
            one_line(
                &painter,
                &format!("@{nick}"),
                egui::FontId::proportional(14.0),
                theme::text_dim(),
                room,
            )
        });
        let title_height = title.size().y;
        let height = title_height + nick.as_ref().map_or(0.0, |nick| nick.size().y + 1.0);
        let top = middle - height / 2.0;
        painter.galley(pos2(left, top), title, theme::text());
        if let Some(nick) = nick {
            painter.galley(pos2(left, top + title_height + 1.0), nick, theme::text_dim());
        }
        if response.has_focus() {
            focus_ring(&painter, card);
        }
    }
    if enabled {
        response.on_hover_cursor(egui::CursorIcon::PointingHand)
    } else {
        response
    }
}

/// Что нажали в строке человека, которому нужно войти заново.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Again {
    /// «Войти»: вход по коду.
    SignIn,
    /// Крестик: убрать из списка.
    Forget,
}

/// Человек, от которого компьютер отключили на сайте: строка не нажимается, справа — «Войти» и
/// крестик «убрать из списка». `busy` — программа ждёт ответа, `can_link` — вход по коду доступен.
pub fn person_again(ui: &mut Ui, name: &str, busy: bool, can_link: bool) -> Option<Again> {
    let mut pressed = None;
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), ROW_HEIGHT), Sense::hover());
    ui.painter().rect(
        rect,
        theme::RADIUS,
        theme::window(),
        Stroke::new(1.0, theme::border()),
        StrokeKind::Inside,
    );
    let inner = rect.shrink2(vec2(PAD, 0.0));
    let mut row = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(inner)
            .layout(Layout::left_to_right(Align::Center)),
    );
    row.spacing_mut().item_spacing.x = 14.0;
    let (avatar, _) = row.allocate_exact_size(vec2(AVATAR, AVATAR), Sense::hover());
    paint_avatar(row.painter(), avatar, name, theme::rail(), theme::text_faint());
    row.with_layout(Layout::right_to_left(Align::Center), |ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        let cross = cross_button(
            ui,
            !busy,
            &format!("Убрать «{name}» из списка на этом компьютере"),
        )
        .on_hover_text("убрать из списка на этом компьютере");
        if cross.clicked() {
            pressed = Some(Again::Forget);
        }
        let enabled = !busy && can_link;
        let again = ui.add_enabled(enabled, second_pill("Войти"));
        again.widget_info(|| WidgetInfo::labeled(Role::Button, enabled, format!("Войти заново: {name}")));
        let again = if enabled {
            again.on_hover_cursor(egui::CursorIcon::PointingHand)
        } else {
            again
        };
        if again.clicked() {
            pressed = Some(Again::SignIn);
        }
        ui.with_layout(Layout::top_down(Align::Min), |ui| {
            ui.spacing_mut().item_spacing.y = 1.0;
            // по высоте строки: имя и пометка — посередине
            let height = 22.0 + 18.0;
            ui.add_space(((ui.available_height() - height) / 2.0).max(0.0));
            let name = RichText::new(name)
                .font(theme::strong(16.0))
                .color(theme::text_dim());
            ui.add(Label::new(name).truncate());
            crate::page::small(ui, "нужно войти заново");
        });
    });
    pressed
}

/// Кнопка с каймой и надписью цвета акцента, скруглённая, как плашка «Войти» в строке человека.
fn second_pill(text: &str) -> Button<'static> {
    Button::new(
        RichText::new(text)
            .font(theme::strong(15.0))
            .color(theme::accent()),
    )
    .fill(theme::tile())
    .stroke(Stroke::new(1.5, theme::accent()))
    .corner_radius(PILL_HEIGHT / 2.0)
    .min_size(vec2(96.0, PILL_HEIGHT))
}

/// Текст в одну строку не шире `width`: что не влезло, заменяется многоточием.
fn one_line(
    painter: &egui::Painter,
    text: &str,
    font: egui::FontId,
    color: Color32,
    width: f32,
) -> std::sync::Arc<egui::Galley> {
    let mut job = egui::text::LayoutJob::simple_singleline(text.to_owned(), font, color);
    job.wrap = egui::text::TextWrapping::truncate_at_width(width);
    painter.layout_job(job)
}

/// Первые буквы имени и фамилии: «Аня Смирнова» — «АС», «Боря» — «Б».
pub fn initials(name: &str) -> String {
    name.split_whitespace()
        .filter_map(|word| word.chars().find(|c| c.is_alphanumeric()))
        .take(2)
        .flat_map(char::to_uppercase)
        .collect()
}

/// Кружок с первыми буквами имени в квадрате со стороной `side`.
pub fn avatar(ui: &mut Ui, name: &str, side: f32) -> Response {
    let (rect, response) = ui.allocate_exact_size(vec2(side, side), Sense::hover());
    paint_avatar(ui.painter(), rect, name, theme::accent_tint(), theme::accent());
    response
}

fn paint_avatar(painter: &egui::Painter, rect: Rect, name: &str, fill: Color32, ink: Color32) {
    painter.circle_filled(rect.center(), rect.width() / 2.0, fill);
    let letters = initials(name);
    if letters.is_empty() {
        return;
    }
    let galley = painter.layout_no_wrap(letters, theme::strong((rect.width() * 0.4).round()), ink);
    painter.galley(rect.center() - galley.size() / 2.0, galley, ink);
}

/// Черта с «или» посередине: выбрать себя из списка — или войти по коду.
pub fn or_line(ui: &mut Ui) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 22.0), Sense::hover());
    let painter = ui.painter();
    let galley = painter.layout_no_wrap(
        "или".to_owned(),
        egui::FontId::proportional(13.5),
        theme::text_faint(),
    );
    let middle = rect.center();
    let half = galley.size().x / 2.0 + 12.0;
    let line = Stroke::new(1.0, theme::border());
    painter.hline(rect.left()..=middle.x - half, middle.y, line);
    painter.hline(middle.x + half..=rect.right(), middle.y, line);
    painter.galley(middle - galley.size() / 2.0, galley, theme::text_faint());
}

/// Вид крупной кнопки входа.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Look {
    /// Залита акцентом: главное действие экрана.
    Main,
    /// Кайма и надпись цвета акцента: действие рядом с главным.
    Second,
}

/// Крупная кнопка входа по коду во всю ширину: значок QR-кода и надпись посередине. `waiting` —
/// код уже просят: вместо значка крутится колёсико.
pub fn code_button(ui: &mut Ui, text: &str, look: Look, enabled: bool, waiting: bool) -> Response {
    let width = ui.available_width();
    let (icon, gap) = (22.0, 12.0);
    // надпись переносится, только если не влезает в узкую колонку
    let galley = ui.painter().layout(
        text.to_owned(),
        theme::strong(16.0),
        Color32::PLACEHOLDER,
        (width - 2.0 * PAD - icon - gap).max(80.0),
    );
    let height = WIDE_HEIGHT.max(galley.size().y + 20.0);
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let (rect, response) = ui.allocate_exact_size(vec2(width, height), sense);
    response.widget_info(|| WidgetInfo::labeled(Role::Button, enabled, text));
    if ui.is_rect_visible(rect) {
        let hovered = enabled && response.hovered();
        let down = enabled && response.is_pointer_button_down_on();
        let (fill, edge, ink) = wide_colors(look, enabled, hovered, down);
        let painter = ui.painter();
        if enabled {
            painter.add(theme::shadow().as_shape(rect, theme::RADIUS));
        }
        painter.rect(rect, theme::RADIUS, fill, edge, StrokeKind::Inside);
        let total = icon + gap + galley.size().x;
        let left = (rect.center().x - total / 2.0).max(rect.left() + PAD);
        let mark = Rect::from_center_size(pos2(left + icon / 2.0, rect.center().y), vec2(icon, icon));
        if waiting {
            egui::Spinner::new().size(icon).color(ink).paint_at(ui, mark);
        } else {
            paint_qr_mark(painter, mark, ink);
        }
        let at = pos2(mark.right() + gap, rect.center().y - galley.size().y / 2.0);
        painter.galley(at, galley, ink);
        if response.has_focus() {
            focus_ring(painter, rect);
        }
    }
    if enabled {
        response.on_hover_cursor(egui::CursorIcon::PointingHand)
    } else {
        response
    }
}

/// Заливка, кайма и цвет надписи крупной кнопки.
fn wide_colors(look: Look, enabled: bool, hovered: bool, down: bool) -> (Color32, Stroke, Color32) {
    match (look, enabled) {
        (_, false) => (
            theme::rail(),
            Stroke::new(1.0, theme::border()),
            theme::text_faint(),
        ),
        (Look::Main, true) => {
            let fill = if down {
                theme::accent().lerp_to_gamma(theme::window(), 0.18)
            } else if hovered {
                theme::accent().lerp_to_gamma(theme::text(), 0.12)
            } else {
                theme::accent()
            };
            (fill, Stroke::NONE, theme::on_accent())
        }
        (Look::Second, true) => {
            let fill = if down {
                theme::accent_tint().lerp_to_gamma(theme::accent(), 0.2)
            } else if hovered {
                theme::accent_tint()
            } else {
                theme::button()
            };
            let edge = Stroke::new(if hovered { 2.0 } else { 1.5 }, theme::accent());
            (fill, edge, theme::accent())
        }
    }
}

/// Рамка цвета акцента вокруг кнопки, до которой дошли клавишей Tab.
fn focus_ring(painter: &egui::Painter, rect: Rect) {
    painter.rect_stroke(
        rect.expand(3.0),
        theme::RADIUS + 3,
        Stroke::new(2.0, theme::accent()),
        StrokeKind::Outside,
    );
}

/// Значок QR-кода: три квадрата с точкой по углам и клетки между ними. Рисуется линиями: такого
/// знака в шрифтах окна нет. Рисунок задан в квадрате 22×22.
fn paint_qr_mark(painter: &egui::Painter, rect: Rect, color: Color32) {
    let k = rect.width() / 22.0;
    let at = |x: f32, y: f32| rect.min + vec2(x * k, y * k);
    for (x, y) in [(0.0, 0.0), (13.0, 0.0), (0.0, 13.0)] {
        painter.rect_stroke(
            Rect::from_min_size(at(x, y), vec2(9.0 * k, 9.0 * k)),
            1.0 * k,
            Stroke::new(1.8 * k, color),
            StrokeKind::Inside,
        );
        painter.rect_filled(
            Rect::from_min_size(at(x + 3.0, y + 3.0), vec2(3.0 * k, 3.0 * k)),
            0.0,
            color,
        );
    }
    for (x, y) in [
        (13.0, 13.0),
        (19.0, 13.0),
        (16.0, 16.0),
        (13.0, 19.0),
        (19.0, 19.0),
    ] {
        painter.rect_filled(Rect::from_min_size(at(x, y), vec2(3.0 * k, 3.0 * k)), 0.0, color);
    }
}

/// Кнопка-крестик: крестик нарисован линиями, в шрифтах окна такого знака нет.
pub fn cross_button(ui: &mut Ui, enabled: bool, name: &str) -> Response {
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let (rect, response) = ui.allocate_exact_size(vec2(CROSS, CROSS), sense);
    response.widget_info(|| WidgetInfo::labeled(Role::Button, enabled, name));
    let fill = if !enabled {
        theme::strip()
    } else if response.is_pointer_button_down_on() {
        theme::button_down()
    } else if response.hovered() {
        theme::button_hover()
    } else {
        theme::tool()
    };
    let painter = ui.painter_at(rect);
    painter.rect(
        rect,
        CROSS / 2.0,
        fill,
        Stroke::new(1.0, theme::field_edge()),
        StrokeKind::Inside,
    );
    let (c, d) = (rect.center(), 5.0);
    let ink = if enabled {
        theme::text()
    } else {
        theme::text_faint()
    };
    let stroke = Stroke::new(1.6, ink);
    painter.line_segment([c + vec2(-d, -d), c + vec2(d, d)], stroke);
    painter.line_segment([c + vec2(-d, d), c + vec2(d, -d)], stroke);
    if response.has_focus() {
        focus_ring(ui.painter(), rect);
    }
    response
}

/// Адрес для чтения глазами: без «https://» и косой черты в конце.
pub fn bare(url: &str) -> &str {
    let url = url.trim();
    let url = ["https://", "http://", "HTTPS://", "HTTP://"]
        .iter()
        .find_map(|scheme| url.strip_prefix(scheme))
        .unwrap_or(url);
    url.trim_end_matches('/')
}

/// «4:05» — сколько осталось до конца срока кода.
pub fn left(ms: i64) -> String {
    let seconds = (ms.max(0) + 999) / 1000;
    format!("{}:{:02}", seconds / 60, seconds % 60)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_address_for_the_eyes_and_the_clock_of_the_code() {
        assert_eq!(bare("https://mchat-ai.com/link/"), "mchat-ai.com/link");
        assert_eq!(bare("mchat-ai.com"), "mchat-ai.com");
        assert_eq!(left(600_000), "10:00");
        assert_eq!(left(61_001), "1:02");
        assert_eq!(left(-5), "0:00");
    }

    #[test]
    fn letters_in_the_circle_of_a_person() {
        assert_eq!(initials("Аня Смирнова"), "АС");
        assert_eq!(initials("Боря"), "Б");
        assert_eq!(initials("  вера   павлова  младшая "), "ВП");
        assert_eq!(initials("«Лёва» Котов"), "ЛК");
        assert_eq!(initials(""), "");
    }
}
