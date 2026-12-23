//! Экраны во всё окно: поля и колонки, плитки, плашки, выбор кнопками, окна поверх экрана.
//!
//! Из них собраны вход и начальный экран MixPilot Studio. Вид тот же, что у экранов окна MixPilot:
//! белые плитки на «земле», главная кнопка залита акцентом, мелкий серый текст — пояснения.

use crate::theme;
use egui::{
    vec2, Align, Atom, Button, Color32, Label, Layout, Response, RichText, Role, ScrollArea, Stroke, Ui,
    Vec2, WidgetInfo,
};

/// Шире этого содержимое экрана делится на две колонки (окно шире 1100 точек).
pub const TWO_COLUMNS: f32 = 1000.0;
/// Промежуток между колонками и плитками.
pub const GAP: f32 = 16.0;
/// Заголовок плитки.
pub const TILE_TITLE: f32 = 16.0;
/// Заголовок экрана.
pub const SCREEN_TITLE: f32 = 25.0;
/// Шире этого содержимое экрана не растягивается и стоит посередине.
const PAGE_MOST: f32 = 1400.0;

// ---------------------------------------------------------------- слова

/// Текст бледнее обычного: пояснение рядом с главным.
pub fn muted(ui: &mut Ui, text: impl Into<String>) -> Response {
    ui.add(Label::new(RichText::new(text.into()).color(theme::text_dim())).wrap())
}

/// Мелкий серый текст с переносом: подробности.
pub fn small(ui: &mut Ui, text: impl Into<String>) -> Response {
    tinted(ui, text, theme::text_faint())
}

/// Мелкий текст своего цвета: предупреждение, ошибка, «сдано».
pub fn tinted(ui: &mut Ui, text: impl Into<String>, color: Color32) -> Response {
    let size = theme::body_size(ui.style()) - 1.5;
    ui.add(Label::new(RichText::new(text.into()).color(color).size(size)).wrap())
}

/// Слово при числе: 1 устройство, 2 устройства, 5 устройств.
pub fn plural<'a>(n: usize, one: &'a str, few: &'a str, many: &'a str) -> &'a str {
    let (a, b) = (n % 10, n % 100);
    if a == 1 && b != 11 {
        one
    } else if (2..=4).contains(&a) && !(12..=14).contains(&b) {
        few
    } else {
        many
    }
}

/// Главная кнопка экрана: залита акцентом.
pub fn primary(text: impl Into<String>) -> Button<'static> {
    theme::primary_button(text.into())
}

/// Главная кнопка экрана, не меньше `least`: надпись посередине.
pub fn large(text: impl Into<String>, least: Vec2) -> Button<'static> {
    let text = RichText::new(text).color(theme::on_accent());
    // без пустых соседей egui прижал бы надпись к левому краю широкой кнопки
    Button::new((Atom::grow(), text, Atom::grow()))
        .gap(0.0)
        .fill(theme::accent())
        .stroke(Stroke::NONE)
        .min_size(least)
}

// ---------------------------------------------------------------- место на экране

/// Экран во всю ширину окна: поля по краям, прокрутка по высоте.
pub fn page(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
    ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
        let room = ui.available_width();
        let margin = if room >= TWO_COLUMNS + 48.0 { 24.0 } else { 16.0 };
        let width = (room - 2.0 * margin).clamp(200.0, PAGE_MOST);
        let left = ((room - width) / 2.0).max(margin).floor();
        ui.add_space(14.0);
        ui.horizontal(|ui| {
            ui.add_space(left);
            ui.vertical(|ui| {
                ui.set_width(width);
                add(ui);
            });
        });
        ui.add_space(20.0);
    });
}

/// Колонка посередине окна шириной до `width`, с прокруткой, если не помещается по высоте.
pub fn centered(ui: &mut Ui, width: f32, add: impl FnOnce(&mut Ui)) {
    ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
        let room = ui.available_width();
        let width = width.min(room - 32.0).max(200.0);
        let margin = ((room - width) / 2.0).max(16.0);
        ui.add_space(28.0);
        ui.horizontal(|ui| {
            ui.add_space(margin);
            ui.vertical(|ui| {
                ui.set_width(width);
                add(ui);
            });
        });
        ui.add_space(28.0);
    });
}

/// Две колонки: левая занимает `share` ширины, правая — остальное. `add(ui, 0)` рисует левую,
/// `add(ui, 1)` — правую. В узком окне колонок нет: левая часть идёт над правой.
pub fn columns(ui: &mut Ui, share: f32, mut add: impl FnMut(&mut Ui, usize)) {
    let width = ui.available_width();
    if width < TWO_COLUMNS {
        add(ui, 0);
        add(ui, 1);
        return;
    }
    let left = ((width - GAP) * share).floor();
    let right = width - GAP - left;
    ui.horizontal_top(|ui| {
        let spacing = ui.spacing().item_spacing.x;
        ui.spacing_mut().item_spacing.x = GAP;
        for (index, width) in [left, right].into_iter().enumerate() {
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.x = spacing;
                ui.set_width(width);
                add(ui, index);
            });
        }
    });
}

/// Заголовок экрана в одну строку: крупное название и пояснение рядом с ним.
pub fn screen_head(ui: &mut Ui, title: &str, note: &str) {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 14.0;
        ui.add(Label::new(RichText::new(title).font(theme::heavy(SCREEN_TITLE))).selectable(false));
        if !note.is_empty() {
            // пояснение — по нижнему краю заголовка
            ui.with_layout(Layout::left_to_right(Align::Max), |ui| {
                ui.add(Label::new(RichText::new(note).color(theme::text_dim())).selectable(false));
            });
        }
    });
    ui.add_space(10.0);
}

// ---------------------------------------------------------------- плитки и плашки

/// Плитка с заголовком: карточка на «земле», заголовок полужирным, под ним содержимое.
pub fn tile<R>(ui: &mut Ui, title: &str, add: impl FnOnce(&mut Ui) -> R) -> R {
    let inner = theme::tile_frame()
        .inner_margin(egui::Margin::symmetric(18, 16))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            if !title.is_empty() {
                ui.label(RichText::new(title).font(theme::strong(TILE_TITLE)));
                ui.add_space(2.0);
            }
            add(ui)
        })
        .inner;
    ui.add_space(GAP - ui.spacing().item_spacing.y);
    inner
}

/// Плашка с подсказкой или предупреждением. Цвет каймы говорит, о чём она: акцент — подсказка,
/// жёлтый — внимание, красный — ошибка; подложка той же краски, но мягкая.
pub fn notice<R>(ui: &mut Ui, edge: Color32, add: impl FnOnce(&mut Ui) -> R) -> R {
    let (fill, line) = if edge == theme::error() {
        (theme::bad_fill(), theme::bad_edge())
    } else if edge == theme::warning() {
        (theme::warn_fill(), theme::warn_edge())
    } else if edge == theme::ok() {
        (theme::ok_fill(), theme::ok_edge())
    } else {
        (theme::info_fill(), theme::info_edge())
    };
    theme::notice_frame(fill, line)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui)
        })
        .inner
}

/// Выбор из двух-трёх слов кнопками в одной рамке: выбранное залито акцентом. `true` — выбор
/// поменялся.
pub fn segmented<T: PartialEq + Copy>(
    ui: &mut Ui,
    value: &mut T,
    options: &[(T, &str)],
    enabled: bool,
) -> bool {
    let least = vec2(64.0, 26.0);
    let mut changed = false;
    egui::Frame::NONE
        .fill(theme::field())
        .stroke(Stroke::new(1.0, theme::field_edge()))
        .corner_radius(theme::RADIUS)
        .inner_margin(egui::Margin::same(2))
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            // высота переключателя своя, а не строки, в которой он стоит
            ui.spacing_mut().interact_size.y = least.y;
            ui.horizontal(|ui| {
                for (option, text) in options {
                    let on = *value == *option;
                    let label = if on {
                        RichText::new(*text).color(theme::on_accent())
                    } else {
                        RichText::new(*text)
                    };
                    let button = Button::new(label)
                        .fill(if on { theme::accent() } else { Color32::TRANSPARENT })
                        .stroke(Stroke::NONE)
                        .corner_radius(theme::RADIUS - 2)
                        .min_size(least);
                    let response = ui.add_enabled(enabled, button);
                    response.widget_info(|| WidgetInfo::selected(Role::RadioButton, enabled, on, *text));
                    if response.clicked() && !on {
                        *value = *option;
                        changed = true;
                    }
                }
            });
        });
    changed
}

/// Полоска хода дела на всю ширину: `part` от 0 до 1. `label` — что это, для экранного диктора.
pub fn progress_line(ui: &mut Ui, part: f32, color: Color32, label: &str) {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 6.0), egui::Sense::hover());
    response.widget_info(|| WidgetInfo::labeled(Role::ProgressIndicator, true, label));
    ui.painter().rect_filled(rect, 3.0, theme::well());
    let mut done = rect;
    done.set_width(rect.width() * part.clamp(0.0, 1.0));
    ui.painter().rect_filled(done, 3.0, color);
}

// ---------------------------------------------------------------- окно поверх экрана

/// Часть окна поверх экрана: содержимое (прокручивается, если не помещается) или кнопки внизу
/// (всегда на виду).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    Body,
    Foot,
}

/// Окно поверх экрана: заголовок, содержимое с прокруткой, внизу под чертой — кнопки справа.
/// `add(ui, Part::Body)` рисует содержимое, `add(ui, Part::Foot)` — кнопки: ряд идёт справа налево,
/// главную кнопку добавлять первой — она встаёт с края. Возвращает, пора ли его закрыть: щёлкнули
/// мимо или нажали Esc.
pub fn dialog(
    ctx: &egui::Context,
    id: &str,
    width: f32,
    title: &str,
    mut add: impl FnMut(&mut Ui, Part),
) -> bool {
    let frame = egui::Frame::popup(&ctx.global_style())
        .inner_margin(egui::Margin::same(24))
        .corner_radius(theme::RADIUS_CARD);
    let modal = egui::Modal::new(egui::Id::unique(id))
        .frame(frame)
        .show(ctx, |ui| {
            ui.set_width(width.min(ctx.content_rect().width() - 80.0));
            ui.add(Label::new(RichText::new(title).font(theme::strong(18.0))).wrap());
            ui.add_space(4.0);
            // содержимое — не выше окна программы без заголовка, кнопок и полей; высоту задаём и снизу,
            // иначе в первом кадре egui меряет её от середины экрана, и окно остаётся низким
            let height = (ctx.content_rect().height() - 190.0).max(160.0);
            // не помещается — это должно быть видно и тогда, когда мышь не над окном
            ui.spacing_mut().scroll.dormant_handle_opacity = 0.5;
            ScrollArea::vertical()
                .max_height(height)
                .min_scrolled_height(height)
                .show(ui, |ui| add(ui, Part::Body));
            ui.add_space(14.0);
            let y = ui.cursor().top();
            ui.painter()
                .hline(ui.max_rect().x_range(), y, Stroke::new(1.0, theme::border()));
            ui.add_space(14.0);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                // кнопки окна — крупнее кнопок в строках: до них тянутся чаще всего
                ui.spacing_mut().interact_size.y = 30.0;
                ui.spacing_mut().button_padding = vec2(14.0, 5.0);
                ui.spacing_mut().item_spacing.x = 8.0;
                add(ui, Part::Foot);
            });
        });
    modal.should_close()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_agree_with_numbers() {
        let files = |n| plural(n, "файл", "файла", "файлов");
        assert_eq!(files(1), "файл");
        assert_eq!(files(3), "файла");
        assert_eq!(files(5), "файлов");
        assert_eq!(files(11), "файлов");
        assert_eq!(files(13), "файлов");
        assert_eq!(files(21), "файл");
        assert_eq!(files(102), "файла");
        assert_eq!(files(0), "файлов");
    }
}
