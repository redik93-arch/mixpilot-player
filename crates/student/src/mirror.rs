//! Пульт урока внизу окна, как на странице ученика: каналы урока с метрами входа и после фейдера,
//! фейдером, MUTE и гейном, возвраты эффектов и мастер. Дома это сам пульт: фейдер тянут мышью,
//! MUTE переключают щелчком, гейн дорожки крутят здесь же. На стенде пульт урока показывает
//! настоящий Ui24R: фейдеры и MUTE крутят на нём самом, а здесь — только гейн дорожки записи
//! (у входов с USB гейна на пульте нет).
//!
//! Шкалы те же, что на странице: фейдер −60…+10 дБ (ниже −60 — −∞), метры −80…0 дБFS линейно по
//! децибелам, как на пульте Ui24R.

use crate::channel::Target;
use crate::model::{ChannelStrip, FxStrip, MasterStrip, Mirror, SILENCE_DB};
use egui::text::{LayoutJob, TextWrapping};
use egui::{
    pos2, vec2, Align, Color32, FontId, Id, Painter, Rect, Response, Role, Sense, Stroke, StrokeKind,
    TextFormat, Ui, WidgetInfo,
};
use mixpilot_ui::theme;

/// Что человек сделал с пультом в этом кадре.
#[derive(Debug, Clone, PartialEq)]
pub enum Knob {
    /// Фейдер `key` (`i.0.mix`, `f.0.mix`, `m.mix`), дБ; −∞ — [`SILENCE_DB`]. `last` — фейдер
    /// отпустили: это значение должно дойти до программы обязательно.
    Fader { key: String, db: f64, last: bool },
    /// MUTE `key` (`i.0.mute`, `f.0.mute`, `m.mute`) включить или снять.
    Mute { key: String, on: bool },
    /// Гейн канала `channel` (номер на пульте, с единицы): громкость дорожки записи, дБ.
    Gain { channel: u32, db: f64, last: bool },
    /// SOLO `key` (`i.0.solo`) включить или снять.
    Solo { key: String, on: bool },
    /// Щёлкнули по имени канала, эффекта или мастера: открыть его панель, а если она открыта —
    /// закрыть.
    Open(Target),
    /// Ручка панели `key` встала в положение `value` (0…1, как на пульте). `last` — её отпустили.
    Set { key: String, value: f64, last: bool },
    /// Панель просит программу о другом: пресет, вид, доля такта или темп эффекта. Команда — как
    /// её примет программа.
    Command(serde_json::Value),
    /// Панель закрыли.
    Close,
}

/// Как показывать пульт.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Setup {
    /// Пульт урока — сам пульт (дома): MUTE переключают здесь. На стенде он только показывает
    /// Ui24R, кроме гейна дорожки записи.
    pub control: bool,
    /// Программа принимает фейдер в дБ: фейдеры можно тянуть. Иначе они только показывают.
    pub faders: bool,
    /// Сдвиг шкалы гейна для показа: дома гейн подписан по шкале преампа пульта (+24 дБ), как на
    /// вкладке GAIN планшета.
    pub gain_offset: f64,
    /// Программа присылает панель канала: щелчок по имени канала её открывает.
    pub panel: bool,
    /// В панели канала есть де-эссер: он назван и в подсказке у имени канала.
    pub deesser: bool,
    /// Программа присылает панели эффектов: щелчок по имени эффекта открывает его панель.
    pub fx_panel: bool,
    /// Программа присылает панель мастера: щелчок по «Мастер» её открывает.
    pub master_panel: bool,
    /// Чья панель открыта: её имя подсвечено.
    pub open: Option<Target>,
}

/// Полоса канала не уже этого: уже — пульт прокручивается вбок.
const STRIP_LEAST: f32 = 52.0;
/// И не шире этого, даже если каналов мало.
const STRIP_MOST: f32 = 80.0;
/// Промежуток между полосами.
const STRIP_GAP: f32 = 4.0;
/// Промежуток перед возвратами эффектов и перед мастером.
const GROUP_GAP: f32 = 8.0;
/// Ширина линейки дБFS слева.
const RULER_W: f32 = 34.0;
/// Деления линейки, дБFS.
const RULER: [f64; 6] = [0.0, -12.0, -24.0, -36.0, -48.0, -60.0];
/// Целевая зона пиков на входе, дБFS (теория «гейн»).
const ZONE: (f64, f64) = (-18.0, -6.0);
/// Пределы гейна дорожки, дБ.
const GAIN: (f64, f64) = (-30.0, 24.0);
/// Сколько держать своё значение после того, как ручку отпустили: пока программа не пришлёт
/// новое (она шлёт состояние пять раз в секунду).
const HOLD_SECONDS: f64 = 0.6;

/// Высота полосы вместе с подписями, кроме самих столбиков.
const ROWS: f32 = 154.0;
/// Поля рамки пульта сверху и снизу вместе.
const MARGINS: f32 = 20.0;
/// Самые короткие столбики пульта; короче уровни не разглядеть.
pub const BARS_LEAST: f32 = 80.0;
/// Самые длинные столбики пульта.
pub const BARS_MOST: f32 = 220.0;

/// Доля высоты фейдера: −60…+10 дБ, ниже −60 — самый низ.
pub fn fader_share(db: f64) -> f64 {
    if db < -60.0 {
        0.0
    } else {
        ((db + 60.0) / 70.0).min(1.0)
    }
}

/// Фейдер по доле высоты: у самого низа — −∞.
pub fn fader_db(share: f64) -> f64 {
    if share < 0.015 {
        SILENCE_DB
    } else {
        share.min(1.0) * 70.0 - 60.0
    }
}

/// Доля высоты метра: −80…0 дБFS, линейно по децибелам, как на пульте.
pub fn meter_share(db: f64) -> f64 {
    if db < -80.0 {
        0.0
    } else {
        ((db + 80.0) / 80.0).min(1.0)
    }
}

/// Децибелы для подписи: «+3.0», «−6.5», «−∞».
pub fn db_text(db: f64) -> String {
    if db < -100.0 {
        "−∞".into()
    } else if db > 0.0 {
        format!("+{db:.1}")
    } else {
        minus(format!("{db:.1}"))
    }
}

/// Пик для подписи: «−14»; без сигнала — «—».
pub fn peak_text(db: f64) -> String {
    if db < -100.0 {
        "—".into()
    } else {
        minus(format!("{db:.0}"))
    }
}

/// Типографский минус вместо дефиса; «−0» — просто «0».
fn minus(text: String) -> String {
    let text = text.replace('-', "−");
    if text.trim_start_matches('−').chars().all(|c| c == '0' || c == '.') {
        text.trim_start_matches('−').to_string()
    } else {
        text
    }
}

/// Высота полосы пульта без рамки, если столбикам дать `bars` точек.
fn height(bars: f32) -> f32 {
    ROWS + bars
}

/// Высота пульта с рамкой без самих столбиков: подписи, гейн, кнопки, поля.
pub fn frame_height() -> f32 {
    ROWS + MARGINS
}

/// Ширина полосы, если `count` полос с линейкой и промежутками должны встать в `width` точек:
/// не уже [`STRIP_LEAST`] (тогда пульт прокручивается вбок) и не шире [`STRIP_MOST`].
pub fn strip_width(width: f32, count: usize) -> f32 {
    let count = count.max(1) as f32;
    let fixed = RULER_W + STRIP_GAP * count + 2.0 * GROUP_GAP + 2.0;
    ((width - fixed) / count).floor().clamp(STRIP_LEAST, STRIP_MOST)
}

/// Кнопка полного пульта в правом нижнем углу, рядом с полосами.
const DOOR: egui::Vec2 = egui::Vec2::new(236.0, 64.0);
/// Она же поменьше: значок и под ним надпись в две строки.
const DOOR_SMALL: egui::Vec2 = egui::Vec2::new(112.0, 84.0);
/// А когда места рядом с полосами нет — узкая полоска во всю высоту пульта.
const DOOR_TAB: f32 = 40.0;
const DOOR_GAP: f32 = 12.0;

/// Какая кнопка полного пульта помещается рядом с полосами.
#[derive(Clone, Copy, PartialEq)]
enum Door {
    Wide,
    Small,
    Tab,
}

impl Door {
    /// `spare` — сколько места остаётся справа от самых широких полос.
    fn of(spare: f32) -> Door {
        if spare >= DOOR.x + DOOR_GAP {
            Door::Wide
        } else if spare >= DOOR_SMALL.x + DOOR_GAP {
            Door::Small
        } else {
            Door::Tab
        }
    }

    /// Место кнопки в пульте, который занимает `whole`.
    fn place(self, whole: Rect) -> Rect {
        let corner = whole.right_bottom();
        match self {
            Door::Wide => Rect::from_min_max(corner - DOOR, corner),
            Door::Small => Rect::from_min_max(corner - DOOR_SMALL, corner),
            Door::Tab => whole.with_min_x(corner.x - DOOR_TAB),
        }
    }
}

/// Нарисовать пульт во всю ширину со столбиками высотой `bars`. Полосы каналов сужаются под
/// ширину окна, пока не дойдут до самых узких, дальше пульт прокручивается вбок. `door` — надпись
/// на кнопке полного пульта в правом нижнем углу, если он есть. Возвращает, что сделали с ручками, и
/// нажали ли эту кнопку.
pub fn show(ui: &mut Ui, mirror: &Mirror, setup: Setup, bars: f32, door: Option<&str>) -> (Vec<Knob>, bool) {
    let bars = bars.clamp(BARS_LEAST, BARS_MOST);
    let mut knobs = Vec::new();
    let mut open = false;
    theme::tile_frame()
        .inner_margin(egui::Margin::symmetric(10, 10))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            let count = mirror.channels.len() + mirror.fx.len() + 1;
            let whole = ui.available_rect_before_wrap();
            // полосы дальше самых широких не растут, и справа от «Мастера» остаётся место
            let widest = strips_width(count, strip_width(whole.width(), count));
            let form = Door::of(whole.width() - widest);
            let room = whole.width()
                - if door.is_some() && form == Door::Tab {
                    DOOR_TAB + DOOR_GAP
                } else {
                    0.0
                };
            let width = strip_width(room, count);
            let below = whole.top() + height(bars);
            let strips = Rect::from_min_max(whole.min, pos2(whole.left() + room, below));
            ui.scope_builder(egui::UiBuilder::new().max_rect(strips), |ui| {
                egui::ScrollArea::horizontal()
                    .id_salt("lesson-mixer")
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        ui.horizontal_top(|ui| {
                            ui.spacing_mut().item_spacing.x = STRIP_GAP;
                            ruler(ui, bars);
                            for channel in &mirror.channels {
                                channel_strip(ui, channel, setup, width, bars, &mut knobs);
                            }
                            ui.add_space(GROUP_GAP);
                            for fx in &mirror.fx {
                                fx_strip(ui, fx, setup, width, bars, &mut knobs);
                            }
                            ui.add_space(GROUP_GAP);
                            master_strip(ui, &mirror.master, setup, width, bars, &mut knobs);
                        });
                    });
            });
            if let Some(name) = door {
                let place = form.place(whole.with_max_y(below));
                open = full_mixer_door(ui, place, name, form);
            }
        });
    (knobs, open)
}

/// Ширина всех полос с линейкой и промежутками.
fn strips_width(count: usize, width: f32) -> f32 {
    let count = count.max(1) as f32;
    RULER_W + (STRIP_GAP + width) * count + 2.0 * GROUP_GAP + 2.0
}

/// Кнопка, которая открывает полный пульт: справа внизу, а на его экране там же — «К видео».
fn full_mixer_door(ui: &mut Ui, rect: Rect, name: &str, form: Door) -> bool {
    let response = ui.interact(rect, Id::unique("full-mixer-door"), Sense::click());
    response.widget_info(|| WidgetInfo::labeled(Role::Button, true, name));
    let painter = ui.painter();
    let (fill, edge) = if response.is_pointer_button_down_on() {
        (theme::button_down(), theme::accent())
    } else if response.hovered() {
        (theme::accent_tint(), theme::accent())
    } else {
        (theme::accent_tint(), theme::info_edge())
    };
    painter.rect_filled(rect, theme::RADIUS_CARD, fill);
    painter.rect_stroke(
        rect,
        theme::RADIUS_CARD,
        Stroke::new(1.0, edge),
        StrokeKind::Inside,
    );
    let size = theme::body_size(ui.style());
    let icon = |x: f32, y: f32, side: f32| Rect::from_center_size(pos2(x, y), vec2(side, side));
    if form == Door::Wide {
        faders_icon(painter, icon(rect.left() + 30.0, rect.center().y, 26.0));
        let left = rect.left() + 56.0;
        let title = painter.layout_no_wrap(name.into(), theme::strong(size + 1.0), theme::text());
        let note = painter.layout_no_wrap(
            "весь пульт, как на планшете".into(),
            FontId::proportional(size - 1.5),
            theme::text_dim(),
        );
        let top = rect.center().y - (title.size().y + note.size().y) / 2.0;
        let below = top + title.size().y;
        painter.galley(pos2(left, top), title, theme::text());
        painter.galley(pos2(left, below), note, theme::text_dim());
        return response.clicked();
    }
    if form == Door::Small {
        let mut title = LayoutJob::simple(
            name.into(),
            theme::strong(size + 0.5),
            theme::text(),
            rect.width() - 12.0,
        );
        title.halign = egui::Align::Center;
        let title = painter.layout_job(title);
        // значок и надпись — одной стопкой посередине кнопки
        let (side, gap) = (22.0, 6.0);
        let top = rect.center().y - (side + gap + title.size().y) / 2.0;
        faders_icon(painter, icon(rect.center().x, top + side / 2.0, side));
        painter.galley(pos2(rect.center().x, top + side + gap), title, theme::text());
    } else {
        faders_icon(painter, icon(rect.center().x, rect.top() + 24.0, 20.0));
        crate::lesson::upright_text(ui, rect, 44.0, name);
    }
    response
        .on_hover_text("Весь пульт во всё окно, как на планшете")
        .clicked()
}

/// Значок пульта: три фейдера.
fn faders_icon(painter: &Painter, rect: Rect) {
    let color = theme::accent();
    for (k, knob) in [0.62, 0.3, 0.5].into_iter().enumerate() {
        let x = rect.left() + rect.width() * (k as f32 + 0.5) / 3.0;
        painter.vline(x, rect.y_range(), Stroke::new(1.5, color));
        let cap = vec2(rect.width() * 0.26, rect.height() * 0.2);
        let at = pos2(x, rect.top() + rect.height() * knob);
        painter.rect_filled(Rect::from_center_size(at, cap), 2.0, color);
    }
}

/// Где что в полосе по высоте.
struct Rows {
    name: Rect,
    gain: Rect,
    peak: Rect,
    bars: Rect,
    db: Rect,
    badge: Rect,
    mute: Rect,
}

impl Rows {
    fn of(strip: Rect, bars: f32) -> Rows {
        let x = strip.x_range();
        let mut y = strip.top() + 6.0;
        let mut take = |h: f32| {
            let row = Rect::from_x_y_ranges(x, y..=y + h);
            y += h + 4.0;
            row
        };
        Rows {
            name: take(20.0),
            gain: take(28.0),
            peak: take(12.0),
            bars: take(bars),
            db: take(14.0),
            // CLIP или метки обработки; меткам — до двух строк
            badge: take(22.0),
            mute: take(20.0),
        }
    }
}

/// Отвести место под полосу и залить фон.
fn strip_rect(ui: &mut Ui, width: f32, bars: f32, fill: Color32) -> Rect {
    let (rect, _) = ui.allocate_exact_size(vec2(width, height(bars)), Sense::hover());
    ui.painter().rect_filled(rect, 10.0, fill);
    rect
}

/// Ширина текста одной строкой.
fn line_width(painter: &Painter, text: &str, font: &FontId) -> f32 {
    let galley = painter.layout_no_wrap(text.to_string(), font.clone(), Color32::WHITE);
    galley.size().x
}

/// Текст в одну строку по центру ряда; не влез — обрезается многоточием.
fn text(painter: &Painter, row: Rect, text: &str, size: f32, color: Color32) {
    let mut job = LayoutJob::single_section(
        text.to_string(),
        TextFormat::simple(FontId::proportional(size), color),
    );
    job.wrap = TextWrapping::truncate_at_width(row.width() - 4.0);
    job.halign = Align::Center;
    let galley = painter.layout_job(job);
    painter.galley(
        pos2(row.center().x, row.center().y - galley.size().y / 2.0),
        galley,
        color,
    );
}

/// Линейка дБFS слева от каналов: деления совпадают с метрами.
fn ruler(ui: &mut Ui, bars: f32) {
    let (rect, _) = ui.allocate_exact_size(vec2(RULER_W, height(bars)), Sense::hover());
    let rows = Rows::of(rect, bars);
    let painter = ui.painter();
    text(painter, rows.name, "дБFS", 9.5, theme::text_faint());
    for mark in RULER {
        let y = rows.bars.bottom() - meter_share(mark) as f32 * rows.bars.height();
        let label = if mark == 0.0 {
            "0".to_string()
        } else {
            minus(format!("{mark:.0}"))
        };
        painter.text(
            pos2(rows.bars.right() - 4.0, y),
            egui::Align2::RIGHT_CENTER,
            label,
            FontId::monospace(9.5),
            theme::text_faint(),
        );
    }
}

/// Цвета полосы заглушённого канала бледнее, как на странице.
fn dim(color: Color32, muted: bool) -> Color32 {
    if muted {
        color.gamma_multiply(0.55)
    } else {
        color
    }
}

/// Столбики полосы шириной `width`: вход, после фейдера и фейдер — шире у широкой полосы.
struct Columns {
    input: f32,
    meter: f32,
    fader: f32,
}

impl Columns {
    fn of(width: f32) -> Columns {
        let k = ((width - STRIP_LEAST) / (STRIP_MOST - STRIP_LEAST)).clamp(0.0, 1.0);
        Columns {
            input: 8.0 + 2.0 * k,
            meter: 12.0 + 2.0 * k,
            fader: 16.0 + 4.0 * k,
        }
    }
}

fn channel_strip(ui: &mut Ui, ch: &ChannelStrip, setup: Setup, width: f32, bars: f32, knobs: &mut Vec<Knob>) {
    let name = ch.label();
    let open = setup.open == Some(Target::Channel(ch.index));
    let rect = strip_rect(
        ui,
        width,
        bars,
        if open {
            theme::panel_selected()
        } else {
            theme::strip()
        },
    );
    let rows = Rows::of(rect, bars);
    let muted = ch.mute;
    channel_name(ui, rows.name, ch, &name, setup, knobs);
    gain(ui, rows.gain, ch, &name, setup, knobs);
    text(
        ui.painter(),
        rows.peak,
        &format!("пик {}", peak_text(ch.peak)),
        10.0,
        dim(theme::text_dim(), muted),
    );
    // столбики: вход, после фейдера, фейдер
    let c = Columns::of(width);
    let bars_x = rows.bars.center().x - (c.input + c.meter + c.fader + 12.0) / 2.0;
    let column = |left: f32, width: f32| Rect::from_x_y_ranges(left..=left + width, rows.bars.y_range());
    let input = column(bars_x, c.input);
    meter(ui.painter(), input, ch.pre, Some(ch.peak), true, muted);
    if ch.clip {
        ui.painter().rect_stroke(
            input.expand(1.0),
            2.0,
            Stroke::new(2.0, theme::error()),
            StrokeKind::Outside,
        );
    }
    meter(
        ui.painter(),
        column(bars_x + c.input + 6.0, c.meter),
        ch.meter,
        None,
        false,
        muted,
    );
    let key = format!("i.{}.mix", ch.index.saturating_sub(1));
    let shown = fader(
        ui,
        column(bars_x + c.input + c.meter + 12.0, c.fader),
        &key,
        &name,
        ch.fader,
        setup,
        knobs,
        muted,
    );
    text(
        ui.painter(),
        rows.db,
        &db_text(shown),
        11.0,
        dim(theme::text_dim(), muted),
    );
    if ch.clip {
        badge(ui.painter(), rows.badge, "CLIP", theme::error());
    } else {
        processing(ui.painter(), rows.badge, ch, muted);
    }
    let channel = ch.index.saturating_sub(1);
    if setup.control {
        // дома рядом с MUTE — SOLO, как на странице /mixer
        let (left, right) = halves(rows.mute);
        mute(
            ui,
            left,
            &format!("i.{channel}.mute"),
            &name,
            ch.mute,
            setup,
            knobs,
        );
        solo(ui, right, &format!("i.{channel}.solo"), &name, ch.solo, knobs);
    } else {
        mute(
            ui,
            rows.mute,
            &format!("i.{channel}.mute"),
            &name,
            ch.mute,
            setup,
            knobs,
        );
    }
}

/// Левая и правая половины ряда кнопок.
fn halves(row: Rect) -> (Rect, Rect) {
    let center = row.center().x;
    (
        Rect::from_x_y_ranges(row.left()..=center - 1.0, row.y_range()),
        Rect::from_x_y_ranges(center + 1.0..=row.right(), row.y_range()),
    )
}

/// Имя канала, которое не влезло целиком (`fits` — влезает ли такой текст): начало, многоточие и
/// последний знак. «Оркес… L» и «Оркес… R» различаются, два «Оркестр…» — нет. `None` — отдельного
/// конца из одного-двух знаков у имени нет или не влезло и так.
fn short_name(name: &str, fits: impl Fn(&str) -> bool) -> Option<String> {
    let (head, tail) = name.trim_end().rsplit_once(' ')?;
    if tail.chars().count() > 2 {
        return None;
    }
    let head: Vec<char> = head.trim_end().chars().collect();
    (2..head.len())
        .rev()
        .map(|n| format!("{}… {tail}", head[..n].iter().collect::<String>()))
        .find(|text| fits(text))
}

/// Подпись полосы без кнопки: эффект, мастер, канал на стенде.
fn strip_title(painter: &Painter, row: Rect, name: &str, color: Color32) {
    let font = theme::strong(11.5);
    let fits = |text: &str| line_width(painter, text, &font) <= row.width() - 6.0;
    let short = if fits(name) { None } else { short_name(name, fits) };
    let text = short.unwrap_or_else(|| name.to_string());
    let mut job = LayoutJob::single_section(text, TextFormat::simple(font.clone(), color));
    job.wrap = TextWrapping::truncate_at_width(row.width() - 6.0);
    job.halign = Align::Center;
    let galley = painter.layout_job(job);
    painter.galley(
        pos2(row.center().x, row.center().y - galley.size().y / 2.0),
        galley,
        color,
    );
}

/// Имя канала. Дома у новой программы — кнопка со стрелкой, как поле выбора: открывает панель
/// канала (EQ, гейт, компрессор, де-эссер, посылы).
fn channel_name(ui: &mut Ui, row: Rect, ch: &ChannelStrip, name: &str, setup: Setup, knobs: &mut Vec<Knob>) {
    let color = dim(theme::text(), ch.mute);
    if !(setup.control && setup.panel) {
        strip_title(ui.painter(), row, name, color);
        return;
    }
    let target = Target::Channel(ch.index);
    let hint = if setup.deesser {
        "EQ, гейт, компрессор, де-эссер и посылы на эффекты"
    } else {
        "EQ, гейт, компрессор и посылы на эффекты"
    };
    if panel_name(ui, row, target, name, color, setup, "панель канала", hint) {
        knobs.push(Knob::Open(target));
    }
}

/// Имя полосы — кнопка со стрелкой, как поле выбора: открывает панель `target` (`what` — какую,
/// для экранного диктора; `hint` — что в ней). Открытая подсвечена. Возвращает, что её нажали.
#[allow(clippy::too_many_arguments)]
fn panel_name(
    ui: &mut Ui,
    row: Rect,
    target: Target,
    name: &str,
    color: Color32,
    setup: Setup,
    what: &str,
    hint: &str,
) -> bool {
    let open = setup.open == Some(target);
    let rect = row.shrink2(vec2(2.0, 0.0));
    let response = ui.interact(
        rect,
        ui.make_persistent_id(("panel-name", target)),
        Sense::click(),
    );
    let label = format!("{name}: {what}");
    response.widget_info(|| WidgetInfo::selected(Role::Button, true, open, label.clone()));
    let close = format!("Закрыть {what}");
    let response = response.on_hover_text(if open { close.as_str() } else { hint });
    let fill = if open {
        theme::toggle_on()
    } else if response.hovered() {
        theme::button_hover()
    } else {
        theme::field()
    };
    let painter = ui.painter();
    painter.rect_filled(rect, 6.0, fill);
    if !open {
        painter.rect_stroke(
            rect,
            6.0,
            Stroke::new(1.0, theme::field_edge()),
            StrokeKind::Inside,
        );
    }
    // на бирюзовой плашке открытой панели — светлые буквы, как на кнопках-переключателях
    let color = if open { theme::on_accent() } else { color };
    // у узкой полосы стрелки нет: всё место — имени; и у широкой стрелка уступает место имени,
    // если без неё имя влезает целиком («Оркестр R», а не «Оркестр…»)
    let layout = |name: &str, room: f32| {
        let mut job =
            LayoutJob::single_section(name.to_string(), TextFormat::simple(theme::strong(11.0), color));
        job.wrap = TextWrapping::truncate_at_width(room);
        painter.layout_job(job)
    };
    let mut arrow = rect.width() >= 60.0;
    let mut galley = layout(name, rect.width() - if arrow { 13.0 } else { 6.0 });
    if arrow && galley.elided {
        let whole = layout(name, rect.width() - 6.0);
        if !whole.elided {
            arrow = false;
            galley = whole;
        }
    }
    if galley.elided {
        let room = rect.width() - if arrow { 13.0 } else { 6.0 };
        let font = theme::strong(11.0);
        if let Some(short) = short_name(name, |text| line_width(painter, text, &font) <= room) {
            galley = layout(&short, room);
        }
    }
    let wide = galley.size().x + if arrow { 9.0 } else { 0.0 };
    let left = rect.center().x - wide / 2.0;
    let tip = pos2(left + galley.size().x + 6.0, rect.center().y + 0.5);
    painter.galley(pos2(left, rect.center().y - galley.size().y / 2.0), galley, color);
    if arrow {
        // стрелка «раскрыть»: в шрифтах окна знака «▾» нет
        painter.add(egui::Shape::convex_polygon(
            vec![
                tip + vec2(-3.0, -1.6),
                tip + vec2(3.0, -1.6),
                tip + vec2(0.0, 2.2),
            ],
            if open {
                theme::on_accent()
            } else {
                theme::text_faint()
            },
            Stroke::NONE,
        ));
    }
    response.clicked()
}

/// Что включено в канале — мелко, как метки на полосе страницы `/mixer`: HPF, EQ, DS (жёлтая, пока
/// убавляет де-эссер), COMP (жёлтая, пока компрессор сжимает), GATE. Не влезли в строку —
/// переносятся на вторую.
fn processing(painter: &Painter, row: Rect, ch: &ChannelStrip, muted: bool) {
    let names = crate::channel::flags(ch.hpf, ch.eq, ch.comp, ch.gate, ch.deesser);
    let works = |name: &str| match name {
        "COMP" => ch.gr > 0.05,
        "DS" => ch.deesser_gr > 0.05,
        _ => false,
    };
    let list: Vec<(&str, bool, bool)> = names.iter().map(|name| (*name, true, works(name))).collect();
    marks(painter, row, &list, muted);
}

/// Метки обработки в ряду: (имя, включено, сейчас сжимает — жёлтая). Выключенные не пишутся.
fn marks(painter: &Painter, row: Rect, list: &[(&str, bool, bool)], muted: bool) {
    let names: Vec<(&str, bool)> = list
        .iter()
        .filter(|(_, on, _)| *on)
        .map(|(name, _, squeezing)| (*name, *squeezing))
        .collect();
    if names.is_empty() {
        return;
    }
    let mut job = LayoutJob::default();
    for (k, (name, squeezing)) in names.iter().enumerate() {
        let color = if *squeezing {
            crate::channel::squeezing()
        } else {
            theme::text_dim()
        };
        let part = if k == 0 {
            name.to_string()
        } else {
            format!(" {name}")
        };
        job.append(
            &part,
            0.0,
            TextFormat::simple(FontId::proportional(8.5), dim(color, muted)),
        );
    }
    job.wrap = TextWrapping {
        max_width: row.width() - 4.0,
        max_rows: 2,
        break_anywhere: false,
        overflow_character: Some('…'),
    };
    job.halign = Align::Center;
    let galley = painter.layout_job(job);
    painter.galley(
        pos2(row.center().x, row.center().y - galley.size().y / 2.0),
        galley,
        theme::text_dim(),
    );
}

fn fx_strip(ui: &mut Ui, fx: &FxStrip, setup: Setup, width: f32, bars: f32, knobs: &mut Vec<Knob>) {
    let name = if fx.preset.is_empty() {
        format!("FX{}", fx.index)
    } else {
        format!("FX{} · {}", fx.index, fx.preset)
    };
    let open = setup.open == Some(Target::Fx(fx.index));
    let rect = strip_rect(
        ui,
        width,
        bars,
        if open {
            theme::panel_selected()
        } else {
            theme::fx_panel()
        },
    );
    let rows = Rows::of(rect, bars);
    let muted = fx.mute;
    let color = dim(theme::text(), muted);
    if setup.control && setup.fx_panel {
        let target = Target::Fx(fx.index);
        let hint = "Вид эффекта, пресет, ручки и темп";
        if panel_name(ui, rows.name, target, &name, color, setup, "панель эффекта", hint) {
            knobs.push(Knob::Open(target));
        }
    } else {
        strip_title(ui.painter(), rows.name, &name, color);
    }
    let kind = if fx.kind.is_empty() {
        "эффект"
    } else {
        fx.kind.as_str()
    };
    text(
        ui.painter(),
        rows.gain,
        kind,
        10.0,
        dim(theme::text_faint(), muted),
    );
    let c = Columns::of(width);
    let bars_x = rows.bars.center().x - (c.meter + c.fader + 6.0) / 2.0;
    let column = |left: f32, width: f32| Rect::from_x_y_ranges(left..=left + width, rows.bars.y_range());
    meter(
        ui.painter(),
        column(bars_x, c.meter),
        fx.meter,
        None,
        false,
        muted,
    );
    let key = format!("f.{}.mix", fx.index.saturating_sub(1));
    let shown = fader(
        ui,
        column(bars_x + c.meter + 6.0, c.fader),
        &key,
        &name,
        fx.fader,
        setup,
        knobs,
        muted,
    );
    text(
        ui.painter(),
        rows.db,
        &db_text(shown),
        11.0,
        dim(theme::text_dim(), muted),
    );
    mute(
        ui,
        rows.mute,
        &format!("f.{}.mute", fx.index.saturating_sub(1)),
        &name,
        fx.mute,
        setup,
        knobs,
    );
}

fn master_strip(
    ui: &mut Ui,
    master: &MasterStrip,
    setup: Setup,
    width: f32,
    bars: f32,
    knobs: &mut Vec<Knob>,
) {
    let name = "Мастер";
    let open = setup.open == Some(Target::Master);
    let rect = strip_rect(
        ui,
        width,
        bars,
        if open {
            theme::panel_selected()
        } else {
            theme::master_panel()
        },
    );
    let rows = Rows::of(rect, bars);
    if setup.control && setup.master_panel {
        let hint = "EQ на 31 полосу и компрессор мастера";
        if panel_name(
            ui,
            rows.name,
            Target::Master,
            name,
            theme::text(),
            setup,
            "панель мастера",
            hint,
        ) {
            knobs.push(Knob::Open(Target::Master));
        }
    } else {
        strip_title(ui.painter(), rows.name, name, theme::text());
    }
    // что включено на мастере: EQ и компрессор (жёлтый, пока сжимает)
    marks(
        ui.painter(),
        rows.gain,
        &[("EQ", master.eq, false), ("COMP", master.comp, master.gr > 0.05)],
        false,
    );
    text(
        ui.painter(),
        rows.peak,
        &format!("пик {}", peak_text(master.peak)),
        10.0,
        theme::text_dim(),
    );
    let c = Columns::of(width);
    let bars_x = rows.bars.center().x - (c.meter + c.fader + 6.0) / 2.0;
    let column = |left: f32, width: f32| Rect::from_x_y_ranges(left..=left + width, rows.bars.y_range());
    let level = column(bars_x, c.meter);
    meter(ui.painter(), level, master.meter, Some(master.peak), false, false);
    if master.clip {
        ui.painter().rect_stroke(
            level.expand(1.0),
            2.0,
            Stroke::new(2.0, theme::error()),
            StrokeKind::Outside,
        );
        badge(ui.painter(), rows.badge, "CLIP", theme::error());
    }
    let shown = fader(
        ui,
        column(bars_x + c.meter + 6.0, c.fader),
        "m.mix",
        name,
        master.fader,
        setup,
        knobs,
        false,
    );
    text(ui.painter(), rows.db, &db_text(shown), 11.0, theme::text_dim());
    mute(ui, rows.mute, "m.mute", name, master.mute, setup, knobs);
}

/// Столбик метра снизу вверх: зелёный, у верха жёлтый, у самого нуля красный. На входе — целевая
/// зона пиков и чёрточка пика.
fn meter(painter: &Painter, rect: Rect, db: f64, peak: Option<f64>, zone: bool, muted: bool) {
    painter.rect_filled(rect, 2.0, theme::well());
    let y_of = |db: f64| rect.bottom() - meter_share(db) as f32 * rect.height();
    let top = y_of(db);
    for (from, to, color) in [
        (-80.0, -16.0, theme::ok()),
        (-16.0, -3.0, theme::warning()),
        (-3.0, 0.0, theme::error()),
    ] {
        let (low, high) = (y_of(from), y_of(to).max(top));
        if high < low {
            painter.rect_filled(
                Rect::from_x_y_ranges(rect.x_range(), high..=low),
                0.0,
                dim(color, muted),
            );
        }
    }
    // деления каждые 6 дБ
    let mut mark = -6.0;
    while mark > -80.0 {
        let y = y_of(mark);
        painter.hline(rect.x_range(), y, Stroke::new(1.0, Color32::from_black_alpha(70)));
        mark -= 6.0;
    }
    if zone {
        let band = Rect::from_x_y_ranges(rect.x_range(), y_of(ZONE.1)..=y_of(ZONE.0));
        painter.rect_filled(band, 0.0, theme::accent().gamma_multiply(0.18));
        painter.rect_stroke(
            band,
            0.0,
            Stroke::new(1.0, theme::accent().gamma_multiply(0.5)),
            StrokeKind::Inside,
        );
    }
    if let Some(peak) = peak.filter(|p| *p > -80.0) {
        let y = y_of(peak);
        painter.hline(rect.x_range(), y, Stroke::new(2.0, dim(theme::text(), muted)));
    }
}

/// Значок под столбиками: «CLIP».
fn badge(painter: &Painter, row: Rect, label: &str, fill: Color32) {
    let galley = painter.layout_no_wrap(label.to_string(), FontId::proportional(9.5), Color32::WHITE);
    let size = galley.size() + vec2(8.0, 2.0);
    let rect = Rect::from_center_size(row.center(), size);
    painter.rect_filled(rect, 4.0, fill);
    painter.galley(rect.min + vec2(4.0, 1.0), galley, Color32::WHITE);
}

/// Своё значение ручки, пока её держат и чуть после: (значение, до какого времени держать).
fn held(ui: &Ui, id: Id) -> Option<f64> {
    let now = ui.input(|i| i.time);
    ui.data(|d| d.get_temp::<(f64, f64)>(id))
        .filter(|(_, until)| now < *until)
        .map(|(value, _)| value)
}

fn hold(ui: &Ui, id: Id, value: f64, seconds: f64) {
    let until = ui.input(|i| i.time) + seconds;
    ui.data_mut(|d| d.insert_temp(id, (value, until)));
    ui.ctx()
        .request_repaint_after(std::time::Duration::from_secs_f64(seconds));
}

/// Фейдер: дорожка с ручкой. Возвращает, что на нём показано (пока тянут — своё значение).
#[allow(clippy::too_many_arguments)]
fn fader(
    ui: &mut Ui,
    rect: Rect,
    key: &str,
    name: &str,
    db: f64,
    setup: Setup,
    knobs: &mut Vec<Knob>,
    muted: bool,
) -> f64 {
    let id = ui.make_persistent_id(("fader", key));
    let sense = if setup.faders {
        Sense::click_and_drag()
    } else {
        Sense::hover()
    };
    let response = ui.interact(rect, id, sense);
    let mut shown = held(ui, id).unwrap_or(db);
    if setup.faders {
        let at = |response: &Response| {
            response.interact_pointer_pos().map(|p| {
                let share = f64::from((rect.bottom() - p.y) / rect.height()).clamp(0.0, 1.0);
                fader_db(share)
            })
        };
        if response.double_clicked() {
            shown = 0.0;
            hold(ui, id, shown, HOLD_SECONDS);
            knobs.push(Knob::Fader {
                key: key.to_string(),
                db: shown,
                last: true,
            });
        } else if response.drag_stopped() || response.clicked() {
            if let Some(value) = at(&response) {
                shown = value;
            }
            hold(ui, id, shown, HOLD_SECONDS);
            knobs.push(Knob::Fader {
                key: key.to_string(),
                db: shown,
                last: true,
            });
        } else if response.is_pointer_button_down_on() {
            if let Some(value) = at(&response) {
                if value != shown || held(ui, id).is_none() {
                    shown = value;
                    // пока держат — держим своё значение, сколько бы ни держали
                    hold(ui, id, shown, 3600.0);
                    knobs.push(Knob::Fader {
                        key: key.to_string(),
                        db: shown,
                        last: false,
                    });
                }
            }
        }
    }
    response.widget_info(|| {
        let mut info = WidgetInfo::slider(setup.faders, shown, format!("{name}: фейдер"));
        info.current_text_value = Some(format!("{} дБ", db_text(shown)));
        info
    });
    let hint = if setup.faders {
        "Тяни; двойной щелчок — 0 дБ"
    } else if setup.control {
        "Фейдер двигается на пульте в браузере (/mixer): эта версия MixPilot не принимает фейдеры из окна"
    } else {
        "Фейдер двигается на самом пульте Ui24R"
    };
    response.clone().on_hover_text(hint);

    let painter = ui.painter();
    painter.rect_filled(rect, 3.0, theme::well());
    painter.vline(
        rect.center().x,
        rect.top() + 4.0..=rect.bottom() - 4.0,
        Stroke::new(2.0, theme::lane_line()),
    );
    // отметка 0 дБ на дорожке
    let zero = rect.bottom() - fader_share(0.0) as f32 * rect.height();
    painter.hline(
        rect.x_range(),
        zero,
        Stroke::new(1.0, theme::tick().gamma_multiply(0.5)),
    );
    let y = rect.bottom() - fader_share(shown) as f32 * rect.height();
    let knob = Rect::from_center_size(
        pos2(rect.center().x, y.clamp(rect.top() + 5.0, rect.bottom() - 5.0)),
        vec2(rect.width() - 2.0, 10.0),
    );
    let color = if response.hovered() || response.is_pointer_button_down_on() {
        theme::thumb_hover()
    } else {
        theme::thumb()
    };
    painter.rect_filled(knob, 3.0, dim(color, muted));
    painter.rect_stroke(
        knob,
        3.0,
        Stroke::new(1.0, theme::knob_edge()),
        StrokeKind::Inside,
    );
    painter.hline(knob.x_range(), knob.center().y, Stroke::new(1.0, theme::ink()));
    shown
}

/// Кнопка MUTE: красная, когда канал закрыт. На стенде — не кнопка, а знак: красный «MUTE», только
/// когда канал закрыт на пульте, как на странице ученика.
fn mute(ui: &mut Ui, row: Rect, key: &str, name: &str, on: bool, setup: Setup, knobs: &mut Vec<Knob>) {
    let rect = Rect::from_center_size(row.center(), vec2(row.width().min(44.0), 18.0));
    // в половине ряда (рядом SOLO) — мельче
    // у самой узкой полосы — ещё мельче
    let size = if rect.width() < 28.0 {
        8.0
    } else if rect.width() < 40.0 {
        9.0
    } else {
        10.0
    };
    if !setup.control {
        let response = ui.interact(rect, ui.make_persistent_id(("mute", key)), Sense::hover());
        response.widget_info(|| WidgetInfo::selected(Role::Label, false, on, format!("{name}: MUTE")));
        if on {
            response.on_hover_text("Канал закрыт на пульте");
            let painter = ui.painter();
            painter.rect_filled(rect, 5.0, theme::mute_on());
            painter.text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                "MUTE",
                FontId::proportional(size),
                Color32::WHITE,
            );
        }
        return;
    }
    let response = ui.interact(rect, ui.make_persistent_id(("mute", key)), Sense::click());
    response.widget_info(|| WidgetInfo::selected(Role::Button, true, on, format!("{name}: MUTE")));
    let hint = if on {
        "Снять MUTE"
    } else {
        "Закрыть канал"
    };
    let response = response.on_hover_text(hint);
    if response.clicked() {
        knobs.push(Knob::Mute {
            key: key.to_string(),
            on: !on,
        });
    }
    let fill = if on {
        theme::mute_on()
    } else if response.hovered() {
        theme::button_hover()
    } else {
        theme::button()
    };
    let painter = ui.painter();
    painter.rect_filled(rect, 5.0, fill);
    if !on && theme::is_light() {
        painter.rect_stroke(
            rect,
            5.0,
            Stroke::new(1.0, theme::field_edge()),
            StrokeKind::Inside,
        );
    }
    painter.text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        "MUTE",
        FontId::proportional(size),
        if on { Color32::WHITE } else { theme::text_dim() },
    );
}

/// Кнопка SOLO дома: жёлтая, когда канал слушают один.
fn solo(ui: &mut Ui, rect: Rect, key: &str, name: &str, on: bool, knobs: &mut Vec<Knob>) {
    let rect = Rect::from_center_size(rect.center(), vec2(rect.width().min(30.0), 18.0));
    let response = ui.interact(rect, ui.make_persistent_id(("solo", key)), Sense::click());
    response.widget_info(|| WidgetInfo::selected(Role::Button, true, on, format!("{name}: SOLO")));
    let response = response.on_hover_text(if on {
        "Снять SOLO"
    } else {
        "Слушать только этот канал"
    });
    if response.clicked() {
        knobs.push(Knob::Solo {
            key: key.to_string(),
            on: !on,
        });
    }
    let fill = if on {
        theme::solo_on()
    } else if response.hovered() {
        theme::button_hover()
    } else {
        theme::button()
    };
    let painter = ui.painter();
    painter.rect_filled(rect, 3.0, fill);
    painter.text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        "SOLO",
        FontId::proportional(if rect.width() < 28.0 { 8.0 } else { 9.0 }),
        if on { theme::ink() } else { theme::text_dim() },
    );
}

/// Подпись гейна: «гейн +24.0», у узкой полосы — только число.
fn gain_label(value: String, width: f32) -> String {
    if width < 60.0 {
        value
    } else {
        format!("гейн {value}")
    }
}

/// Гейн канала. Дорожки записи (`reaper`) крутят здесь; преамп пульта только показываем.
fn gain(ui: &mut Ui, row: Rect, ch: &ChannelStrip, name: &str, setup: Setup, knobs: &mut Vec<Knob>) {
    let muted = ch.mute;
    match ch.gain_kind.as_deref() {
        Some("reaper") => {}
        Some("preamp") => {
            let value = ch.gain.unwrap_or(SILENCE_DB);
            text(
                ui.painter(),
                row,
                &gain_label(db_text(value), row.width()),
                10.0,
                dim(theme::text_faint(), muted),
            );
            return;
        }
        _ => {
            text(ui.painter(), row, "—", 10.0, theme::text_faint());
            return;
        }
    }
    let id = ui.make_persistent_id(("gain", ch.index));
    let track = Rect::from_center_size(
        pos2(row.center().x, row.top() + 7.0),
        vec2((row.width() - 12.0).min(60.0), 10.0),
    );
    let response = ui.interact(track.expand2(vec2(0.0, 3.0)), id, Sense::click_and_drag());
    let server = ch.gain.unwrap_or(0.0).clamp(GAIN.0, GAIN.1);
    let mut shown = held(ui, id).unwrap_or(server);
    let at = |response: &Response| {
        response.interact_pointer_pos().map(|p| {
            let share = f64::from((p.x - track.left()) / track.width()).clamp(0.0, 1.0);
            ((GAIN.0 + share * (GAIN.1 - GAIN.0)) * 2.0).round() / 2.0
        })
    };
    if response.drag_stopped() || response.clicked() {
        if let Some(value) = at(&response) {
            shown = value;
        }
        hold(ui, id, shown, HOLD_SECONDS);
        knobs.push(Knob::Gain {
            channel: ch.index,
            db: shown,
            last: true,
        });
    } else if response.is_pointer_button_down_on() {
        if let Some(value) = at(&response) {
            if value != shown || held(ui, id).is_none() {
                shown = value;
                hold(ui, id, shown, 3600.0);
                knobs.push(Knob::Gain {
                    channel: ch.index,
                    db: shown,
                    last: false,
                });
            }
        }
    }
    let label = gain_label(db_text(shown + setup.gain_offset), row.width());
    response.widget_info(|| {
        let mut info = WidgetInfo::slider(true, shown + setup.gain_offset, format!("{name}: гейн"));
        info.current_text_value = Some(format!("{} дБ", db_text(shown + setup.gain_offset)));
        info
    });
    let hint = if setup.gain_offset != 0.0 {
        "Гейн, как на вкладке GAIN пульта"
    } else {
        "Виртуальный гейн: громкость дорожки записи в плеере"
    };
    let response = response.on_hover_text(hint);
    let painter = ui.painter();
    painter.rect_filled(
        Rect::from_center_size(track.center(), vec2(track.width(), 4.0)),
        2.0,
        theme::well(),
    );
    let share = ((shown - GAIN.0) / (GAIN.1 - GAIN.0)) as f32;
    let x = track.left() + share * track.width();
    painter.rect_filled(
        Rect::from_x_y_ranges(track.left()..=x, track.center().y - 2.0..=track.center().y + 2.0),
        2.0,
        dim(theme::marker(), muted),
    );
    let color = if response.hovered() || response.is_pointer_button_down_on() {
        theme::thumb_hover()
    } else {
        theme::thumb()
    };
    painter.circle(
        pos2(x, track.center().y),
        5.0,
        dim(color, muted),
        Stroke::new(1.0, theme::knob_edge()),
    );
    text(
        painter,
        Rect::from_x_y_ranges(row.x_range(), row.top() + 14.0..=row.bottom()),
        &label,
        10.0,
        dim(theme::text_dim(), muted),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_scales_are_those_of_the_page() {
        assert_eq!(fader_share(10.0), 1.0);
        assert_eq!(fader_share(-60.0), 0.0);
        assert_eq!(fader_share(SILENCE_DB), 0.0);
        assert!((fader_share(0.0) - 60.0 / 70.0).abs() < 1e-9);
        assert_eq!(fader_db(0.01), SILENCE_DB, "у самого низа — −∞");
        assert!((fader_db(fader_share(-6.5)) + 6.5).abs() < 1e-9);
        assert_eq!(meter_share(0.0), 1.0);
        assert_eq!(meter_share(-40.0), 0.5);
        assert_eq!(meter_share(-90.0), 0.0);
    }

    #[test]
    fn a_long_name_keeps_the_end_that_tells_it_apart() {
        let up_to = |most: usize| move |text: &str| text.chars().count() <= most;
        assert_eq!(short_name("Оркестр L", up_to(8)).unwrap(), "Оркес… L");
        assert_eq!(short_name("Оркестр R", up_to(6)).unwrap(), "Орк… R");
        assert_eq!(short_name("Бэк-вокал 12", up_to(8)).unwrap(), "Бэк-… 12");
        // конец — слово, а не номер: такое имя режется, как обычно
        assert_eq!(short_name("Large Hall", up_to(8)), None);
        assert_eq!(short_name("Барабаны", up_to(5)), None);
        // от имени осталась бы одна буква
        assert_eq!(short_name("Оркестр L", up_to(4)), None);
    }

    #[test]
    fn levels_are_written_for_people() {
        assert_eq!(db_text(3.0), "+3.0");
        assert_eq!(db_text(-6.54), "−6.5");
        assert_eq!(db_text(0.0), "0.0");
        assert_eq!(db_text(-0.04), "0.0", "без «−0»");
        assert_eq!(db_text(SILENCE_DB), "−∞");
        assert_eq!(peak_text(-14.2), "−14");
        assert_eq!(peak_text(SILENCE_DB), "—");
    }
}
