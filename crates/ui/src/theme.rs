//! Вид окна: цвета, шрифты, размеры.

use egui::{Color32, FontData, FontDefinitions, FontFamily, FontId, TextStyle};
use std::sync::Arc;

// Окно графитовое, без синевы, как у привычных звуковых редакторов: на сером глазу легче
// различать панели, кнопки и записи. Цвета свои: чужих тем и картинок здесь нет.

/// Лента под дорожками и всё самое тёмное в окне.
pub const WINDOW: Color32 = Color32::from_rgb(35, 37, 41);
/// Меню, линейка, микшер, панель урока.
pub const PANEL: Color32 = Color32::from_rgb(44, 47, 52);
/// Шов между панелями.
pub const PANEL_EDGE: Color32 = Color32::from_rgb(23, 24, 27);
/// Панель инструментов в углу над дорожками и строка транспорта.
pub const BAR: Color32 = Color32::from_rgb(56, 59, 65);
/// Место под панелями дорожек.
pub const TRACKS: Color32 = Color32::from_rgb(47, 50, 55);
/// Панель дорожки.
pub const TRACK_PANEL: Color32 = Color32::from_rgb(51, 54, 60);
/// Панель выбранной дорожки.
pub const PANEL_SELECTED: Color32 = Color32::from_rgb(58, 68, 82);
/// Строка мастера над дорожками и его столбик в микшере.
pub const MASTER_PANEL: Color32 = Color32::from_rgb(58, 61, 67);
/// Полоска с номером дорожки у левого края её панели. У выбранной дорожки она цвета `ACCENT`.
pub const STRIP: Color32 = Color32::from_rgb(42, 44, 48);
pub const RULER: Color32 = Color32::from_rgb(44, 47, 52);
/// Полоса маркеров и регионов в верхней части линейки.
pub const RULER_BAND: Color32 = Color32::from_rgb(50, 53, 58);
/// Риски и цифры линейки.
pub const TICK: Color32 = Color32::from_rgb(138, 145, 154);
pub const LANE: Color32 = Color32::from_rgb(39, 41, 46);
/// Полоса выбранной дорожки.
pub const LANE_SELECTED: Color32 = Color32::from_rgb(43, 47, 54);
pub const LANE_LINE: Color32 = Color32::from_rgb(27, 29, 32);

pub const TEXT: Color32 = Color32::from_rgb(233, 235, 238);
pub const TEXT_DIM: Color32 = Color32::from_rgb(167, 173, 182);
pub const TEXT_FAINT: Color32 = Color32::from_rgb(124, 131, 141);
/// Тёмный текст на светлом: на включённом соло, на флажках маркеров, на номере выбранной дорожки.
pub const INK: Color32 = Color32::from_rgb(23, 24, 27);

/// Кнопка в покое: M, S, FX, кнопки транспорта.
pub const BUTTON: Color32 = Color32::from_rgb(74, 78, 86);
/// Кнопка панели инструментов в покое.
pub const TOOL: Color32 = Color32::from_rgb(68, 72, 79);
/// Под указателем и нажатая.
pub const BUTTON_HOVER: Color32 = Color32::from_rgb(88, 93, 102);
pub const BUTTON_DOWN: Color32 = Color32::from_rgb(102, 108, 118);
/// Включённый переключатель: привязка, автокроссфейд, микшер.
pub const TOGGLE_ON: Color32 = Color32::from_rgb(47, 93, 143);
/// Включённые M (заглушить), S (соло) и FX (на дорожке есть эффекты).
pub const MUTE_ON: Color32 = Color32::from_rgb(224, 83, 61);
pub const SOLO_ON: Color32 = Color32::from_rgb(240, 196, 25);
pub const FX_ON: Color32 = Color32::from_rgb(47, 143, 67);

/// Жёлоб ползунка, фон индикатора уровня, табло часов, поля ввода.
pub const WELL: Color32 = Color32::from_rgb(29, 31, 34);
/// Ручка ползунка и фейдера.
pub const THUMB: Color32 = Color32::from_rgb(217, 221, 227);
/// Ручка панорамы: круг и его край.
pub const KNOB: Color32 = Color32::from_rgb(37, 40, 44);
pub const KNOB_EDGE: Color32 = Color32::from_rgb(90, 95, 104);
/// Рамка поля: имя дорожки, табло часов.
pub const FIELD_EDGE: Color32 = Color32::from_rgb(74, 78, 86);

pub const ITEM: Color32 = Color32::from_rgb(51, 90, 128);
pub const ITEM_SELECTED: Color32 = Color32::from_rgb(63, 109, 152);
pub const ITEM_TITLE: Color32 = Color32::from_rgb(42, 75, 107);
pub const ITEM_TITLE_SELECTED: Color32 = Color32::from_rgb(75, 127, 176);
pub const ITEM_EDGE: Color32 = Color32::from_rgb(79, 126, 170);
pub const ITEM_EDGE_SELECTED: Color32 = Color32::from_rgb(169, 208, 255);
pub const WAVE: Color32 = Color32::from_rgb(185, 220, 255);
pub const WAVE_MUTED: Color32 = Color32::from_rgb(118, 125, 135);
pub const ITEM_MUTED: Color32 = Color32::from_rgb(58, 61, 66);
/// Огибающая громкости: её линия и точки.
pub const ENVELOPE: Color32 = Color32::from_rgb(178, 150, 255);
/// Полоса огибающей под дорожкой.
pub const ENVELOPE_LANE: Color32 = Color32::from_rgb(36, 35, 45);

pub const CURSOR: Color32 = Color32::from_rgb(242, 244, 246);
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
        visuals.window_fill = Color32::from_rgb(50, 53, 58);
        visuals.window_stroke.color = PANEL_EDGE;
        visuals.extreme_bg_color = WELL;
        visuals.faint_bg_color = Color32::from_rgb(48, 51, 56);
        visuals.override_text_color = Some(TEXT);
        visuals.selection.bg_fill = TOGGLE_ON;
        visuals.selection.stroke.color = TEXT;
        visuals.widgets.noninteractive.bg_stroke.color = PANEL_EDGE;
        visuals.widgets.inactive.weak_bg_fill = TOOL;
        visuals.widgets.inactive.bg_fill = TOOL;
        visuals.widgets.hovered.weak_bg_fill = BUTTON_HOVER;
        visuals.widgets.hovered.bg_fill = BUTTON_HOVER;
        visuals.widgets.active.weak_bg_fill = BUTTON_DOWN;
        visuals.widgets.active.bg_fill = BUTTON_DOWN;
    });
}
