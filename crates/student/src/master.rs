//! Панель мастера виртуального пульта дома — как у мастера цифрового пульта: графический
//! эквалайзер на 31 полосу с HPF и LPF и компрессор. У каждой стороны (L и R) свои ручки, стороны
//! можно связать: тогда ручки левой ведут обе. Открывается щелчком по «Мастер» на пульте урока и
//! встаёт на место шагов урока, как панель канала.
//!
//! Полосы графического EQ — столбики прямо на экране: их тянут мышью вверх и вниз, двойной
//! щелчок ставит полосу в нуль. Ход полосы лежит по высоте экрана (±`range` дБ, его присылает
//! программа): окно двигает положение ручки пульта 0…1, а число в децибелах считает программа.

use crate::channel::{
    self, hz, level, peak, power, Dial, Head, Heading, Knobs, Live, Need, Open, Stage, EQ_HIGH_HZ, EQ_LOW_HZ,
};
use crate::mirror::{db_text, Knob};
use crate::model::{CompUnits, GeqSide, MasterComp, MasterDetail, MasterEq};
use egui::{
    pos2, vec2, Align, Align2, Color32, FontId, Id, Layout, Rect, RichText, Role, Sense, Shape, Stroke, Ui,
    UiBuilder, WidgetInfo,
};
use mixpilot_ui::graph::{self, FreqPlot};
use mixpilot_ui::knob::{self, wheel_steps};
use mixpilot_ui::theme;
use std::f64::consts::SQRT_2;

/// Вкладка панели мастера.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Tab {
    #[default]
    Eq,
    Comp,
}

/// Стороны мастера в ключах пульта и на экране.
const SIDES: [&str; 2] = ["l", "r"];
const SIDE_NAMES: [&str; 2] = ["L", "R"];

/// Ход полосы, если программа его не назвала, дБ.
const RANGE_DB: f64 = 15.0;
/// Добротность полосы, если программа её не назвала.
const GEQ_Q: f64 = 3.15;
/// Шаг полосы колесом мыши, дБ.
const WHEEL_DB: f64 = 0.5;
/// Ширина столбика полосы и его ручки, не больше.
const BAR_MOST: f32 = 9.0;
/// Высота ручки на столбике полосы.
const CAP_H: f32 = 6.0;
/// Диаметр ручек HPF и LPF и ширина места под каждую; столбиком у высокого экрана ручки крупнее,
/// до `DIAL_MOST`.
const DIAL: f32 = 40.0;
const DIAL_MOST: f32 = 56.0;
const DIAL_W: f32 = 70.0;
/// Панель шире этого — HPF и LPF стоят столбиком справа от экрана EQ, а под экраном остаётся
/// один тонкий ряд; уже — ручки встают под экран, и экран ниже.
const SIDE_COLUMN: f32 = 480.0;
/// Зазор между экраном EQ и столбиком ручек.
const COLUMN_GAP: f32 = 10.0;
/// Экран EQ рядом с ручками не ниже этого. Столбику у низкого экрана тесно: HPF и LPF встают в ряд,
/// и место под каждую — такой ширины.
const SCREEN_LEAST: f32 = 70.0;
const DIAL_W_LOW: f32 = 60.0;
/// Высота тонкого ряда под экраном, пока его не намерили.
const ROW_H: f32 = 26.0;

/// Ширина ряда «стороны», когда они врозь.
const SIDES_W: f32 = 222.0;

/// В обычной шапке у мастера помещается компрессор с рядом «стороны» над ним и ручками в два ряда,
/// в плотной «стороны» стоят рядом с заголовком, а ручки — в один ряд.
const NEED: Need = Need {
    roomy: 310.0,
    tight: 194.0,
};

/// Нарисовать панель мастера: шапку с вкладками EQ и Компрессор и саму вкладку.
pub(crate) fn show(
    ui: &mut Ui,
    detail: Option<&MasterDetail>,
    live: &Live,
    open: &Open,
    knobs: &mut Vec<Knob>,
) {
    let tabs = [(Tab::Eq, "EQ"), (Tab::Comp, "Компрессор")];
    let mut tab = Tab::default();
    let title = "Мастер";
    let heading = Heading {
        title,
        short: title,
        id: "master-tab",
        need: NEED.with_comp(ui.available_width()),
        row: SIDES_W,
    };
    let Head { wide, low, beside } = channel::head(ui, &heading, &tabs, &mut tab, open, knobs);
    let Some(detail) = detail else {
        channel::waiting(ui, "панель мастера");
        return;
    };
    let mut knob = Knobs::new(&detail.raw, &detail.limits, "m.".into(), knobs, open.fits);
    match tab {
        Tab::Eq => geq(ui, &mut knob, &detail.units.eq),
        Tab::Comp => comp(ui, &mut knob, &detail.units.comp, live, wide, low, beside),
    }
}

/// Сторона, которую выбрали на экране (0 — L, 1 — R); одна на EQ и компрессор.
fn side_id() -> Id {
    Id::unique("master-side")
}

/// Ряд «стороны»: связаны ли (ручка `linked_part`), а если врозь — какая на экране.
fn sides(ui: &mut Ui, knob: &mut Knobs, what: &str, linked_part: &str, linked: bool, side: &mut usize) {
    ui.spacing_mut().item_spacing.x = 4.0;
    ui.label(RichText::new("стороны").color(theme::text_dim()).size(12.5));
    let label = format!("{what}: стороны L и R связаны");
    let tie = egui::Button::new(RichText::new("L+R связаны").size(12.0).color(if linked {
        Color32::WHITE
    } else {
        theme::text_dim()
    }))
    .fill(if linked {
        theme::toggle_on()
    } else {
        theme::button()
    })
    .min_size(vec2(36.0, 22.0));
    let response = ui.add(tie);
    response.widget_info(|| WidgetInfo::selected(Role::Button, true, linked, label.clone()));
    let response = response.on_hover_text(if linked {
        "Ручки левой стороны ведут обе. Щелчок — развести: у каждой стороны свои ручки"
    } else {
        "У каждой стороны свои ручки. Щелчок — связать: правая пойдёт за левой"
    });
    if response.clicked() {
        knob.set(linked_part, if linked { 0.0 } else { 1.0 }, true);
    }
    if !linked {
        ui.add_space(2.0);
        let options = [(0usize, SIDE_NAMES[0]), (1usize, SIDE_NAMES[1])];
        crate::screens::segmented_sized(ui, side, &options, true, vec2(32.0, 22.0));
    }
}

// ---------------------------------------------------------------- графический EQ

/// Вкладка EQ: экран с полосами-столбиками и кривой; на широкой панели справа от экрана —
/// HPF и LPF столбиком (у низкого экрана — в ряд), под экраном — выключатель, стороны и «Все
/// полосы в 0». На узкой ручки встают под экран.
fn geq(ui: &mut Ui, knob: &mut Knobs, eq: &MasterEq) {
    let mut side: usize = ui.data(|d| d.get_temp(side_id())).unwrap_or(0).min(1);
    let shown = if eq.linked { 0 } else { side };
    let units = eq.sides.get(shown).cloned().unwrap_or_default();
    let other = eq.sides.get(1 - shown).cloned();
    let span = if eq.range > 0.0 { eq.range } else { RANGE_DB };
    let width = ui.available_width();
    let column = width >= SIDE_COLUMN;
    // под экраном — ряд или два: их высота намерена в прошлом кадре, экрану — остальное
    let rows_id = Id::unique("master-eq-rows");
    let spacing = ui.spacing().item_spacing.y;
    let first = if column { ROW_H } else { ROW_H + knob::height(DIAL) };
    let below = ui.data(|d| d.get_temp::<f32>(rows_id)).unwrap_or(first) + 8.0 + spacing;
    // под рядом — ещё промежуток, пока высоты хватает
    let dials = 2.0 * knob::height(DIAL) + spacing;
    let room = ui.available_height() - below;
    let room = if room - spacing >= dials {
        room - spacing
    } else {
        room
    };
    let least = if column { SCREEN_LEAST } else { 120.0 };
    let height = room.floor().clamp(least, 440.0);
    let (row, _) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
    // ручки столбиком не помещаются — встанут в ряд
    let abreast = column && height < dials;
    let place = if abreast {
        row.with_max_x(row.right() - 2.0 * DIAL_W_LOW - COLUMN_GAP)
    } else if column {
        row.with_max_x(row.right() - DIAL_W - COLUMN_GAP)
    } else {
        row
    };
    ui.interact(place, Id::unique("master-eq-screen"), Sense::hover())
        .widget_info(|| WidgetInfo::labeled(Role::Image, true, "EQ мастера"));
    let plot = FreqPlot::inside(place, EQ_LOW_HZ, EQ_HIGH_HZ, span);
    let parts: Vec<String> = (0..units.bands.len())
        .map(|k| format!("eq.peak.{}.{k}", SIDES[shown]))
        .collect();
    let hot = bars(ui, knob, &plot, eq, &units, &parts);
    screen(
        ui,
        knob,
        place,
        &plot,
        eq,
        &units,
        other.as_ref().filter(|_| !eq.linked),
        &parts,
        hot,
    );
    if abreast {
        let top = row.center().y - knob::height(DIAL) / 2.0;
        let rect = Rect::from_min_max(pos2(place.right() + COLUMN_GAP, top), row.max);
        let mut beside = ui.new_child(
            UiBuilder::new()
                .max_rect(rect)
                .layout(Layout::left_to_right(Align::Min)),
        );
        beside.spacing_mut().item_spacing.x = 0.0;
        filters(&mut beside, knob, eq, &units, shown, DIAL, DIAL_W_LOW);
    } else if column {
        // столбик ручек — посередине высоты экрана, с зазором по росту экрана; у высокого
        // экрана ручки крупнее
        let words = knob::height(0.0);
        let diameter = ((row.height() - 2.0 * words - 3.0 * 14.0) / 2.0).clamp(DIAL, DIAL_MOST);
        let two = 2.0 * knob::height(diameter);
        let gap = ((row.height() - two) / 3.0).clamp(ui.spacing().item_spacing.y, 14.0);
        let top = row.top() + ((row.height() - two - gap) / 2.0).max(0.0);
        let rect = Rect::from_min_max(pos2(row.right() - DIAL_W, top), row.max);
        let mut col = ui.new_child(
            UiBuilder::new()
                .max_rect(rect)
                .layout(Layout::top_down(Align::Center)),
        );
        col.spacing_mut().item_spacing.y = gap;
        filters(&mut col, knob, eq, &units, shown, diameter, DIAL_W);
    }
    ui.add_space(8.0);
    let rows = ui
        .vertical(|ui| controls(ui, knob, eq, &units, shown, &parts, &mut side, column))
        .response
        .rect
        .height();
    ui.data_mut(|d| {
        d.insert_temp(rows_id, rows);
        d.insert_temp(side_id(), side);
    });
}

/// Усиление полосы, как его показывать сейчас: пока её тянут — от своего положения ручки (столько
/// же долей хода, сколько её увели от положения, которое знает программа), иначе — от программы.
fn shown_db(ui: &Ui, knob: &Knobs, part: &str, db: f64, span: f64) -> f64 {
    match knob.held(ui, part) {
        Some(held) => (db + (held - knob.raw(part)) * 2.0 * span).clamp(-span, span),
        None => db,
    }
}

/// Где на экране столбик полосы `k`: середина и полуширина места, которое он берёт мышью.
fn bar_place(plot: &FreqPlot, units: &GeqSide, k: usize) -> (f32, f32) {
    let x = |k: usize| plot.x(units.bands[k].hz);
    let center = x(k);
    let left = if k > 0 { (center - x(k - 1)) / 2.0 } else { 8.0 };
    let right = if k + 1 < units.bands.len() {
        (x(k + 1) - center) / 2.0
    } else {
        8.0
    };
    (center, left.min(right).max(3.0))
}

/// Полосы-столбики: их тянут мышью вверх и вниз (с Shift — точнее), двойной щелчок — в нуль,
/// колесо мыши — по полдецибела. Возвращает полосу под указателем или в руке.
fn bars(
    ui: &mut Ui,
    knob: &mut Knobs,
    plot: &FreqPlot,
    eq: &MasterEq,
    units: &GeqSide,
    parts: &[String],
) -> Option<usize> {
    let mut hot = None;
    let span = plot.span;
    let travel = f64::from(plot.area.height());
    for (k, band) in units.bands.iter().enumerate() {
        let part = &parts[k];
        let (x, half) = bar_place(plot, units, k);
        let rect = Rect::from_x_y_ranges(
            x - half..=x + half,
            plot.area.top() - 4.0..=plot.area.bottom() + 4.0,
        );
        let id = knob.id(part).with("bar");
        let sense = if eq.on {
            Sense::click_and_drag()
        } else {
            Sense::hover()
        };
        let response = ui.interact(rect, id, sense);
        let name = format!("EQ мастера: {}", band_name(band.hz));
        let text = format!("{} дБ", db_text(band.db));
        let on = eq.on;
        response.widget_info(|| {
            let mut info = WidgetInfo::labeled(Role::Slider, on, name.clone());
            info.current_text_value = Some(text.clone());
            info
        });
        if response.hovered() || response.dragged() || response.is_pointer_button_down_on() {
            hot = Some(k);
        }
        if !eq.on {
            continue;
        }
        let grip_id = id.with("grip");
        if response.drag_started() {
            // то, что мышь прошла до того, как окно поняло, что это протяжка, тоже в счёт
            let start = response.total_drag_delta().unwrap_or_default() - response.drag_delta();
            let g = knob.shown(ui, part) - f64::from(start.y) / travel;
            ui.data_mut(|d| d.insert_temp(grip_id, g));
        }
        let grip = ui.data(|d| d.get_temp::<f64>(grip_id));
        if response.double_clicked() {
            knob.turn(ui, part, 0.5, true);
        } else if let (true, Some(mut g)) = (response.dragged() || response.drag_stopped(), grip) {
            let slow = if ui.input(|i| i.modifiers.shift) {
                knob::FINE
            } else {
                1.0
            };
            g -= f64::from(response.drag_delta().y * slow) / travel;
            let last = response.drag_stopped();
            if last {
                ui.data_mut(|d| d.remove::<f64>(grip_id));
            } else {
                ui.data_mut(|d| d.insert_temp(grip_id, g));
            }
            let [min, max] = knob.limits(part);
            let to = g.clamp(min, max);
            if last || to != knob.shown(ui, part) {
                knob.turn(ui, part, to, last);
            }
        } else if knob.wheel && response.hovered() {
            let steps = f64::from(wheel_steps(ui).y);
            if steps != 0.0 {
                let [min, max] = knob.limits(part);
                let to = (knob.shown(ui, part) + steps * WHEEL_DB / (2.0 * span)).clamp(min, max);
                knob.turn(ui, part, to, true);
            }
        }
    }
    hot
}

/// Срезы HPF и LPF стороны: 24 дБ на октаву, как у мастера Ui24R. Выключатель EQ их не трогает.
fn cuts(units: &GeqSide) -> Vec<Stage> {
    let hpf = (units.hpf > 0.0).then(|| channel::high_pass(units.hpf.clamp(20.0, 20_000.0), SQRT_2 / 2.0));
    let lpf = (units.lpf > 0.0).then(|| channel::low_pass(units.lpf.clamp(20.0, 22_050.0), SQRT_2 / 2.0));
    [hpf, lpf]
        .into_iter()
        .flatten()
        .flatten()
        .map(|c| (c, 2))
        .collect()
}

/// Звенья EQ стороны: срезы и колокола полос.
fn stages(units: &GeqSide, q: f64, db: impl Fn(usize) -> f64) -> Vec<Stage> {
    let q = if q > 0.0 { q } else { GEQ_Q };
    let mut out = cuts(units);
    for (k, band) in units.bands.iter().enumerate() {
        out.extend(peak(band.hz.max(20.0), q, db(k)).map(|c| (c, 1)));
    }
    out
}

/// Экран EQ мастера: сетка, столбики полос, кривая стороны на экране; у разведённых сторон —
/// тонкой линией кривая другой стороны. Выключатель EQ обходит только полосы: HPF и LPF режут и
/// без них, поэтому поверх серой кривой остаётся их кривая.
#[allow(clippy::too_many_arguments)]
fn screen(
    ui: &Ui,
    knob: &Knobs,
    place: Rect,
    plot: &FreqPlot,
    eq: &MasterEq,
    units: &GeqSide,
    other: Option<&GeqSide>,
    parts: &[String],
    hot: Option<usize>,
) {
    if !ui.is_rect_visible(place) {
        return;
    }
    let span = plot.span;
    let painter = ui.painter_at(place);
    graph::screen(&painter, place);
    plot.grid(&painter, place);
    let dbs: Vec<f64> = units
        .bands
        .iter()
        .enumerate()
        .map(|(k, band)| shown_db(ui, knob, &parts[k], band.db, span))
        .collect();
    let zero = plot.y(0.0);
    let ink = if eq.on {
        theme::accent()
    } else {
        theme::text_faint()
    };
    // срезы HPF и LPF — серой тенью
    let freqs = plot.freqs();
    let cut = cuts(units);
    for filter in &cut {
        let points = plot.points(&freqs, |k| level(&[*filter], freqs[k]));
        graph::fill(&painter, &points, zero, theme::text_faint(), 0.2, 0.2);
    }
    // столбики полос: от нуля до усиления, ручка на конце
    for (k, db) in dbs.iter().enumerate() {
        let (x, half) = bar_place(plot, units, k);
        let w = (half * 1.2).min(BAR_MOST);
        let y = plot.y(*db);
        let lit = hot == Some(k);
        let fill = if lit { theme::text() } else { ink };
        if (y - zero).abs() > 0.5 {
            let bar = Rect::from_x_y_ranges(x - w / 2.0..=x + w / 2.0, y.min(zero)..=y.max(zero));
            painter.rect_filled(bar, 2.0, fill.gamma_multiply(if eq.on { 0.45 } else { 0.3 }));
        }
        // ручка полосы в нуле — приглушённая: ровный ряд ручек не спорит с кривой
        let cap = Rect::from_center_size(pos2(x, y), vec2(w + 3.0, CAP_H));
        let cap_ink = match (eq.on, lit || db.abs() >= 0.05) {
            (false, _) => theme::text_faint(),
            (true, true) => fill,
            (true, false) => fill.gamma_multiply(0.55),
        };
        painter.rect_filled(cap, 2.0, cap_ink);
        if lit {
            painter.vline(
                x,
                plot.area.y_range(),
                Stroke::new(1.0, theme::text_faint().gamma_multiply(0.5)),
            );
        }
    }
    // кривая: другая сторона — тонкой линией, эта — поверх
    let curve = |stages: &[Stage], width: f32, color: Color32| {
        let points = plot.points(&freqs, |k| level(stages, freqs[k]));
        painter.add(Shape::line(points, Stroke::new(width, color)));
    };
    if let (true, Some(other)) = (eq.on, other) {
        let all = stages(other, eq.q, |k| other.bands[k].db);
        curve(&all, 1.0, theme::text_faint());
    }
    let all = stages(units, eq.q, |k| dbs[k]);
    if eq.on {
        curve(&all, 2.0, theme::text());
    } else {
        curve(&all, 2.0, theme::text_faint());
        if !cut.is_empty() {
            curve(&cut, 2.0, theme::text());
        }
    }
    // подпись у полосы под указателем: число — от программы, пока полосу не тянут
    if let Some(k) = hot {
        let (x, _) = bar_place(plot, units, k);
        let text = format!("{} · {} дБ", band_name(units.bands[k].hz), db_text(dbs[k]));
        graph::bubble(&painter, pos2(x, plot.y(dbs[k])), &text, place);
    }
    if !eq.on {
        painter.text(
            plot.area.center_top() + vec2(0.0, 6.0),
            Align2::CENTER_TOP,
            if cut.is_empty() {
                "EQ выключен: звук идёт мимо"
            } else {
                "Полосы выключены, HPF и LPF работают"
            },
            FontId::proportional(12.0),
            theme::text_dim(),
        );
    }
}

/// Ручки HPF и LPF стороны на экране диаметром `diameter`, место под каждую шириной `width`:
/// столбиком или рядом справа от экрана или рядом под ним — как стоит `ui`.
fn filters(
    ui: &mut Ui,
    knob: &mut Knobs,
    eq: &MasterEq,
    units: &GeqSide,
    shown: usize,
    diameter: f32,
    width: f32,
) {
    let who = if eq.linked {
        "EQ мастера".to_string()
    } else {
        format!("EQ мастера {}", SIDE_NAMES[shown])
    };
    let labels = [format!("{who}: HPF"), format!("{who}: LPF")];
    let parts = [
        format!("eq.hpf.{}", SIDES[shown]),
        format!("eq.lpf.{}", SIDES[shown]),
    ];
    let texts = [filter_text(units.hpf), filter_text(units.lpf)];
    let hints = [
        "HPF: срезает низ ниже этой частоты, 24 дБ на октаву. В самом низу — выключен. Работает и \
         при выключенном EQ.",
        "LPF: срезает верх выше этой частоты, 24 дБ на октаву. В самом верху — выключен. Работает и \
         при выключенном EQ.",
    ];
    for k in 0..2 {
        let dial = Dial::new(&labels[k], &parts[k], &texts[k], hints[k], true);
        channel::dial(ui, knob, diameter, width, &dial);
    }
}

/// Под экраном: выключатель, стороны и «Все полосы в 0» одним рядом (он переносится, если не
/// влез); на узкой панели ниже — ещё ряд с HPF и LPF.
#[allow(clippy::too_many_arguments)]
fn controls(
    ui: &mut Ui,
    knob: &mut Knobs,
    eq: &MasterEq,
    units: &GeqSide,
    shown: usize,
    parts: &[String],
    side: &mut usize,
    column: bool,
) {
    let on = eq.on;
    let flat = |ui: &mut Ui, knob: &mut Knobs| {
        let flat = ui
            .add_enabled(on, egui::Button::new("Все полосы в 0"))
            .on_hover_text("Поставить все 31 полосу этой стороны в 0 дБ");
        if flat.clicked() {
            for part in parts {
                knob.turn(ui, part, 0.5, true);
            }
        }
    };
    ui.horizontal_wrapped(|ui| {
        if power(ui, "EQ мастера: вкл/выкл", on) {
            knob.set("eq.bypass", if on { 1.0 } else { 0.0 }, true);
        }
        ui.add_space(6.0);
        sides(ui, knob, "EQ мастера", "eq.linked", eq.linked, side);
        if column {
            ui.add_space(6.0);
            flat(ui, knob);
        }
    });
    if !column {
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            filters(ui, knob, eq, units, shown, DIAL, DIAL_W);
            ui.add_space(4.0);
            flat(ui, knob);
        });
    }
}

/// Полоса графического EQ словами, как она подписана на пульте: «31.5 Гц», «1 кГц», «12.5 кГц».
pub(crate) fn band_name(hz: f64) -> String {
    let trim = |text: String| {
        if text.contains('.') {
            text.trim_end_matches('0').trim_end_matches('.').to_string()
        } else {
            text
        }
    };
    if hz >= 1000.0 {
        format!("{} кГц", trim(format!("{:.2}", hz / 1000.0)))
    } else {
        format!("{} Гц", trim(format!("{hz:.1}")))
    }
}

/// Срез словами: «80 Гц», «выкл».
fn filter_text(hz: f64) -> String {
    if hz <= 0.0 {
        "выкл".into()
    } else {
        self::hz(hz)
    }
}

// ---------------------------------------------------------------- компрессор

/// Вкладка «Компрессор»: стороны (на месте `beside` рядом с заголовком, если шапка плотная), а под
/// ними — компрессор стороны, как у канала.
fn comp(
    ui: &mut Ui,
    knob: &mut Knobs,
    comp: &MasterComp,
    live: &Live,
    wide: bool,
    low: bool,
    beside: Option<Rect>,
) {
    let mut side: usize = ui.data(|d| d.get_temp(side_id())).unwrap_or(0).min(1);
    let mut sides = |ui: &mut Ui| {
        let what = "Компрессор мастера";
        sides(ui, knob, what, "dyn.linked", comp.linked, &mut side);
    };
    if let Some(place) = beside {
        sides(&mut channel::row_beside(ui, place));
    } else {
        ui.horizontal(sides);
        ui.add_space(6.0);
    }
    let shown = if comp.linked { 0 } else { side };
    let units: CompUnits = comp.sides.get(shown).cloned().unwrap_or_default();
    let units = CompUnits { on: comp.on, ..units };
    channel::comp(ui, knob, &units, &format!("{}.", SIDES[shown]), live, wide, low);
    ui.data_mut(|d| d.insert_temp(side_id(), side));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::GeqBand;

    fn side(hpf: f64, lpf: f64, bands: &[(f64, f64)]) -> GeqSide {
        GeqSide {
            hpf,
            lpf,
            bands: bands.iter().map(|&(hz, db)| GeqBand { hz, db }).collect(),
        }
    }

    #[test]
    fn a_band_lifts_its_third_of_an_octave() {
        let s = side(0.0, 0.0, &[(500.0, 0.0), (1000.0, 6.0), (2000.0, 0.0)]);
        let all = stages(&s, GEQ_Q, |k| s.bands[k].db);
        assert!((level(&all, 1000.0) - 6.0).abs() < 0.1);
        // треть октавы: октавой выше почти ничего
        assert!(level(&all, 2000.0).abs() < 0.8, "{}", level(&all, 2000.0));
        let flat = side(0.0, 0.0, &[(1000.0, 0.0)]);
        assert!(stages(&flat, GEQ_Q, |_| 0.0).is_empty());
    }

    #[test]
    fn filters_of_the_master_cut_twenty_four_decibels_an_octave() {
        let s = side(100.0, 8000.0, &[(1000.0, 6.0)]);
        let cut = cuts(&s);
        assert!((level(&cut, 100.0) + 6.0).abs() < 0.3);
        let octave = level(&cut, 25.0) - level(&cut, 50.0);
        assert!((octave + 24.0).abs() < 1.0, "{octave}");
        assert!((level(&cut, 8000.0) + 6.0).abs() < 0.5);
        assert!(level(&cut, 1000.0).abs() < 0.1, "полосы — не в срезах");
        assert_eq!(stages(&s, 0.0, |_| 6.0).len(), 3);
    }

    #[test]
    fn filters_and_bands_in_words() {
        assert_eq!(filter_text(0.0), "выкл");
        assert_eq!(filter_text(80.0), "80 Гц");
        let names: Vec<String> = [20.0, 31.5, 1000.0, 1250.0, 12_500.0, 20_000.0]
            .into_iter()
            .map(band_name)
            .collect();
        assert_eq!(
            names,
            ["20 Гц", "31.5 Гц", "1 кГц", "1.25 кГц", "12.5 кГц", "20 кГц"]
        );
    }
}
