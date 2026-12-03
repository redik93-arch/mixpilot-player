//! Вид окна: цвета, шрифты, размеры.

use egui::{Color32, FontData, FontDefinitions, FontFamily, FontId, TextStyle};
use std::sync::Arc;

pub const WINDOW: Color32 = Color32::from_rgb(15, 17, 21);
pub const PANEL: Color32 = Color32::from_rgb(23, 26, 31);
pub const PANEL_EDGE: Color32 = Color32::from_rgb(38, 43, 51);
/// Панель выбранной дорожки.
pub const PANEL_SELECTED: Color32 = Color32::from_rgb(30, 41, 56);
pub const RULER: Color32 = Color32::from_rgb(27, 31, 36);
pub const LANE: Color32 = Color32::from_rgb(19, 22, 27);
pub const LANE_LINE: Color32 = Color32::from_rgb(30, 34, 41);

pub const TEXT: Color32 = Color32::from_rgb(230, 237, 243);
pub const TEXT_DIM: Color32 = Color32::from_rgb(139, 148, 158);
pub const TEXT_FAINT: Color32 = Color32::from_rgb(89, 98, 111);

pub const ITEM: Color32 = Color32::from_rgb(30, 58, 92);
pub const ITEM_SELECTED: Color32 = Color32::from_rgb(39, 80, 127);
pub const ITEM_TITLE: Color32 = Color32::from_rgb(23, 46, 74);
pub const ITEM_TITLE_SELECTED: Color32 = Color32::from_rgb(33, 68, 110);
pub const ITEM_EDGE: Color32 = Color32::from_rgb(63, 106, 160);
pub const ITEM_EDGE_SELECTED: Color32 = Color32::from_rgb(140, 190, 255);
pub const WAVE: Color32 = Color32::from_rgb(169, 208, 255);
pub const WAVE_MUTED: Color32 = Color32::from_rgb(110, 122, 138);
pub const ITEM_MUTED: Color32 = Color32::from_rgb(38, 43, 51);
/// Огибающая громкости: её линия и точки.
pub const ENVELOPE: Color32 = Color32::from_rgb(178, 150, 255);
/// Полоса огибающей под дорожкой.
pub const ENVELOPE_LANE: Color32 = Color32::from_rgb(21, 22, 31);

pub const CURSOR: Color32 = Color32::from_rgb(240, 243, 246);
pub const PLAYHEAD: Color32 = Color32::from_rgb(63, 185, 80);
pub const MARKER: Color32 = Color32::from_rgb(227, 179, 65);
pub const ACCENT: Color32 = Color32::from_rgb(76, 154, 255);
/// Решение преподавателя на ленте ученика.
pub const GHOST: Color32 = Color32::from_rgb(255, 121, 198);
/// Выделение времени: полоса на линейке и лёгкая заливка поверх дорожек.
pub const TIME_SEL: Color32 = Color32::from_rgb(86, 212, 221);

pub const OK: Color32 = Color32::from_rgb(63, 185, 80);
pub const WARNING: Color32 = Color32::from_rgb(227, 179, 65);
pub const ERROR: Color32 = Color32::from_rgb(248, 81, 73);

/// Имя семейства с полужирным начертанием: заголовки и имена дорожек.
pub const STRONG: &str = "strong";

pub fn strong(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(STRONG.into()))
}

/// Шрифт Inter вшит в программу: окно выглядит одинаково на любом компьютере. Значки и редкие
/// знаки берутся из шрифтов, которые идут с библиотекой интерфейса.
fn fonts() -> FontDefinitions {
    let mut fonts = FontDefinitions::default();
    fonts.font_data.insert(
        "inter".into(),
        Arc::new(FontData::from_static(include_bytes!(
            "../assets/fonts/Inter-Regular.otf"
        ))),
    );
    fonts.font_data.insert(
        "inter-semibold".into(),
        Arc::new(FontData::from_static(include_bytes!(
            "../assets/fonts/Inter-SemiBold.otf"
        ))),
    );
    let proportional = fonts.families.entry(FontFamily::Proportional).or_default();
    proportional.insert(0, "inter".into());
    let mut strong = vec!["inter-semibold".to_owned()];
    strong.extend(proportional.iter().cloned());
    fonts.families.insert(FontFamily::Name(STRONG.into()), strong);
    fonts
}

/// Кегль обычного текста при этом стиле.
pub fn body_size(style: &egui::Style) -> f32 {
    TextStyle::Body.resolve(style).size
}

/// Сделать всё, что рисуется с этим стилем, в `k` раз крупнее: текст, отступы, кнопки, кружки
/// выбора. Так панель урока бывает крупнее остального окна. Отступы и размеры остаются целыми:
/// иначе края виджетов легли бы между точками экрана и расплылись.
pub fn enlarge(style: &mut egui::Style, k: f32) {
    for font in style.text_styles.values_mut() {
        font.size *= k;
    }
    let spacing = &mut style.spacing;
    spacing.item_spacing = (spacing.item_spacing * k).round();
    spacing.button_padding = (spacing.button_padding * k).round();
    spacing.interact_size = (spacing.interact_size * k).round();
    spacing.indent = (spacing.indent * k).round();
    spacing.icon_width = (spacing.icon_width * k).round();
    spacing.icon_width_inner = (spacing.icon_width_inner * k).round();
    spacing.icon_spacing = (spacing.icon_spacing * k).round();
}

/// Настроить вид окна. Вызывается один раз при запуске.
pub fn apply(ctx: &egui::Context) {
    ctx.set_fonts(fonts());
    ctx.set_theme(egui::Theme::Dark);
    ctx.all_styles_mut(|style| {
        style.text_styles = [
            (TextStyle::Small, FontId::proportional(11.5)),
            (TextStyle::Body, FontId::proportional(13.5)),
            (TextStyle::Button, FontId::proportional(13.5)),
            (TextStyle::Heading, strong(17.0)),
            (TextStyle::Monospace, FontId::monospace(13.0)),
        ]
        .into();
        style.spacing.item_spacing = egui::vec2(6.0, 6.0);
        style.spacing.button_padding = egui::vec2(9.0, 4.0);
        style.spacing.interact_size.y = 24.0;
        let visuals = &mut style.visuals;
        visuals.panel_fill = PANEL;
        visuals.window_fill = PANEL;
        visuals.extreme_bg_color = WINDOW;
        visuals.override_text_color = Some(TEXT);
        visuals.selection.bg_fill = ACCENT.gamma_multiply(0.45);
        visuals.selection.stroke.color = TEXT;
        visuals.widgets.noninteractive.bg_stroke.color = PANEL_EDGE;
        visuals.widgets.inactive.weak_bg_fill = Color32::from_rgb(36, 41, 49);
        visuals.widgets.inactive.bg_fill = Color32::from_rgb(36, 41, 49);
        visuals.widgets.hovered.weak_bg_fill = Color32::from_rgb(48, 55, 66);
        visuals.widgets.hovered.bg_fill = Color32::from_rgb(48, 55, 66);
        visuals.widgets.active.weak_bg_fill = Color32::from_rgb(58, 67, 80);
        visuals.widgets.active.bg_fill = Color32::from_rgb(58, 67, 80);
    });
}
