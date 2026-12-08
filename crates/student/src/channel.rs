//! Панель канала виртуального пульта дома: EQ с кривой, гейт, компрессор, посылы на эффекты,
//! панорама и фаза одного канала — то же, что на странице `/mixer`, но в окне. Открывается
//! щелчком по имени канала на пульте урока и встаёт в боковую колонку на место шагов урока.
//!
//! Ручки ходят положениями 0…1, как ручки пульта Ui24R, и уходят программе командой `mixer-set`.
//! Подписи в единицах (Гц, дБ, мс) и кривую EQ окно берёт из панели, которую присылает программа:
//! шкалы пульта считает она.

use crate::mirror::{db_text, Knob};
use crate::model::{Band, ChannelDetail, CheckStatus, EqUnits};
use crate::steps;
use egui::{
    pos2, vec2, Align2, Color32, FontId, Id, Rect, Response, RichText, Role, Sense, Stroke, Ui, WidgetInfo,
};
use mixpilot_ui::theme;
use std::f64::consts::{PI, SQRT_2};

/// Открытая панель канала.
#[derive(Debug, Clone, PartialEq)]
pub struct Panel {
    /// Номер канала на пульте, с единицы.
    pub channel: u32,
    /// Имя с полосы пульта: его видно, пока программа не прислала панель.
    pub name: String,
    /// Панель от программы; `None` — ещё не пришла.
    pub detail: Option<ChannelDetail>,
}

/// Ширина подписи ручки слева.
const LABEL_W: f32 = 112.0;
/// Ширина значения ручки справа.
const VALUE_W: f32 = 70.0;
/// Сколько держать своё положение ручки после того, как её отпустили: пока программа не
/// пришлёт новое.
const HOLD_SECONDS: f64 = 0.6;
/// Частоты сетки кривой EQ.
const GRID_HZ: [f64; 8] = [50.0, 100.0, 200.0, 500.0, 1000.0, 2000.0, 5000.0, 10000.0];

/// Нарисовать панель в боковой колонке урока (на месте шагов). `gr` — сжатие компрессора канала
/// сейчас, доля 0…1 (×20 дБ); `step` — шаг урока, который идёт сейчас, одной строкой и итоги его
/// проверок ([`steps::brief`]), чтобы видеть, засчитано ли то, что крутишь. Возвращает, что
/// сделали с ручками; закрыли панель — [`Knob::Close`].
pub fn show(ui: &mut Ui, panel: &Panel, gr: f64, step: Option<&(String, Vec<CheckStatus>)>) -> Vec<Knob> {
    let mut knobs = Vec::new();
    let name = panel
        .detail
        .as_ref()
        .map(|d| d.name.clone())
        .filter(|n| !n.trim().is_empty())
        .unwrap_or_else(|| panel.name.clone());
    if ui.button("← К шагам урока").clicked() {
        knobs.push(Knob::Close);
    }
    if let Some((text, marks)) = step {
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            for status in marks {
                steps::mark(ui, *status);
            }
            ui.add_space(4.0);
            ui.add(egui::Label::new(RichText::new(text).color(theme::text_dim()).size(12.5)).wrap());
        });
    }
    ui.add_space(6.0);
    ui.label(RichText::new(format!("Канал {} · {}", panel.channel, name)).font(theme::strong(17.0)));
    ui.add(
        egui::Label::new(
            RichText::new("Ручки ходят, как на пульте Ui24R: тяни или щёлкни в нужное место.")
                .color(theme::text_faint())
                .size(12.5),
        )
        .wrap(),
    );
    ui.add_space(8.0);
    let Some(detail) = &panel.detail else {
        ui.horizontal(|ui| {
            ui.spinner();
            ui.label("Жду панель канала от программы…");
        });
        return knobs;
    };
    let mut knob = Knobs {
        detail,
        list: &mut knobs,
    };
    eq(ui, &mut knob);
    ui.add_space(14.0);
    dynamics(ui, &mut knob, gr);
    ui.add_space(14.0);
    sends(ui, &mut knob);
    knobs
}

/// Панель и куда складывать, что крутили.
struct Knobs<'a> {
    detail: &'a ChannelDetail,
    list: &'a mut Vec<Knob>,
}

impl Knobs<'_> {
    /// Ключ ручки канала: `eq.hpf.freq` → `i.2.eq.hpf.freq`.
    fn key(&self, part: &str) -> String {
        format!("i.{}.{part}", self.detail.channel.saturating_sub(1))
    }

    fn raw(&self, part: &str) -> f64 {
        self.detail.raw.get(&self.key(part)).copied().unwrap_or(0.0)
    }

    fn limits(&self, part: &str) -> [f64; 2] {
        self.detail
            .limits
            .get(&self.key(part))
            .copied()
            .filter(|[a, b]| a < b)
            .unwrap_or([0.0, 1.0])
    }

    fn set(&mut self, part: &str, value: f64, last: bool) {
        self.list.push(Knob::Set {
            key: self.key(part),
            value,
            last,
        });
    }
}

/// Заголовок раздела с кнопкой «вкл/выкл».
fn heading(ui: &mut Ui, title: &str, on: bool) -> bool {
    let mut clicked = false;
    ui.horizontal(|ui| {
        ui.label(RichText::new(title).font(theme::strong(14.0)));
        ui.add_space(4.0);
        clicked = toggle(
            ui,
            if on { "вкл" } else { "выкл" },
            &format!("{title}: вкл/выкл"),
            on,
            true,
        );
    });
    ui.add_space(2.0);
    clicked
}

/// Кнопка-переключатель: подсвечена, когда включена.
fn toggle(ui: &mut Ui, text: &str, label: &str, on: bool, enabled: bool) -> bool {
    let fill = if on { theme::toggle_on() } else { theme::button() };
    let response = ui.add_enabled(
        enabled,
        // на бирюзовой заливке включённой кнопки — светлые буквы в обеих темах
        egui::Button::new(RichText::new(text).size(12.0).color(if on {
            Color32::WHITE
        } else {
            theme::text_dim()
        }))
        .fill(fill)
        .min_size(vec2(36.0, 20.0)),
    );
    let label = label.to_string();
    response.widget_info(|| WidgetInfo::selected(Role::Button, enabled, on, label.clone()));
    response.clicked()
}

/// Ряд выбора из двух-трёх положений ручки: `options` — подпись и положение.
fn choice(ui: &mut Ui, knob: &mut Knobs, title: &str, part: &str, options: &[(&str, f64)], enabled: bool) {
    let current = knob.raw(part);
    ui.horizontal(|ui| {
        ui.add_sized(
            vec2(LABEL_W, 20.0),
            egui::Label::new(RichText::new(title).color(theme::text_dim()).size(12.5)),
        );
        for (text, value) in options {
            let selected = (current - value).abs() < 0.25;
            if toggle(ui, text, &format!("{title}: {text}"), selected, enabled) && !selected {
                knob.set(part, *value, true);
            }
        }
    });
}

/// Ручка: подпись, дорожка с положением и значение в единицах. Щелчок ставит ручку в точку,
/// протяжка ведёт её; `reset` — положение по двойному щелчку.
#[allow(clippy::too_many_arguments)]
fn slider(
    ui: &mut Ui,
    knob: &mut Knobs,
    label: &str,
    part: &str,
    text: &str,
    enabled: bool,
    reset: Option<f64>,
) {
    let key = knob.key(part);
    let [min, max] = knob.limits(part);
    let id = ui.make_persistent_id(("channel-knob", &key));
    let value = held(ui, id).unwrap_or_else(|| knob.raw(part)).clamp(min, max);
    ui.horizontal(|ui| {
        ui.add_sized(
            vec2(LABEL_W, 20.0),
            egui::Label::new(
                RichText::new(label_tail(label))
                    .color(theme::text_dim())
                    .size(12.5),
            )
            .truncate(),
        );
        let gap = ui.spacing().item_spacing.x;
        let track_w = (ui.available_width() - VALUE_W - gap).max(60.0);
        let (rect, _) = ui.allocate_exact_size(vec2(track_w, 20.0), Sense::hover());
        let sense = if enabled {
            Sense::click_and_drag()
        } else {
            Sense::hover()
        };
        let response = ui.interact(rect, id, sense);
        let mut shown = value;
        if enabled {
            let at = |response: &Response| {
                response.interact_pointer_pos().map(|p| {
                    let share = f64::from((p.x - rect.left() - 6.0) / (rect.width() - 12.0)).clamp(0.0, 1.0);
                    min + share * (max - min)
                })
            };
            if let (true, Some(reset)) = (response.double_clicked(), reset) {
                shown = reset;
                hold(ui, id, shown, HOLD_SECONDS);
                knob.set(part, shown, true);
            } else if response.drag_stopped() || response.clicked() {
                if let Some(v) = at(&response) {
                    shown = v;
                }
                hold(ui, id, shown, HOLD_SECONDS);
                knob.set(part, shown, true);
            } else if response.is_pointer_button_down_on() {
                if let Some(v) = at(&response) {
                    if v != shown || held(ui, id).is_none() {
                        shown = v;
                        hold(ui, id, shown, 3600.0);
                        knob.set(part, shown, false);
                    }
                }
            }
        }
        let text = text.to_string();
        let name = label.to_string();
        response.widget_info(|| {
            let mut info = WidgetInfo::slider(enabled, shown, name.clone());
            info.current_text_value = Some(text.clone());
            info
        });
        if enabled && reset.is_some() {
            response
                .clone()
                .on_hover_text("Тяни или щёлкни; двойной щелчок — в середину");
        }
        paint_track(
            ui,
            rect,
            (shown - min) / (max - min),
            enabled,
            response.hovered() || response.is_pointer_button_down_on(),
        );
        ui.add_sized(
            vec2(VALUE_W, 20.0),
            egui::Label::new(RichText::new(text).monospace().size(12.0).color(if enabled {
                theme::text()
            } else {
                theme::text_faint()
            })),
        );
    });
}

/// Подпись ручки без раздела: «Полоса 1: частота» → «частота».
fn label_tail(label: &str) -> &str {
    label.rsplit_once(": ").map_or(label, |(_, tail)| tail)
}

fn paint_track(ui: &Ui, rect: Rect, share: f64, enabled: bool, active: bool) {
    let painter = ui.painter();
    let line = Rect::from_center_size(rect.center(), vec2(rect.width() - 12.0, 4.0));
    painter.rect_filled(line, 2.0, theme::well());
    let x = line.left() + share.clamp(0.0, 1.0) as f32 * line.width();
    let fill = Rect::from_x_y_ranges(line.left()..=x, line.y_range());
    painter.rect_filled(
        fill,
        2.0,
        if enabled {
            theme::accent().gamma_multiply(0.7)
        } else {
            theme::button()
        },
    );
    let knob = Rect::from_center_size(pos2(x, rect.center().y), vec2(10.0, 16.0));
    let color = if !enabled {
        theme::button_hover()
    } else if active {
        theme::text()
    } else {
        theme::thumb()
    };
    painter.rect_filled(knob, 2.0, color);
    painter.hline(knob.x_range(), knob.center().y, Stroke::new(1.0, theme::ink()));
}

/// Своё положение ручки, пока её держат и чуть после.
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

/// EQ: кривая, HPF и его крутизна, четыре полосы, LPF.
fn eq(ui: &mut Ui, knob: &mut Knobs) {
    let units = knob.detail.units.eq.clone();
    if heading(ui, "EQ", units.on) {
        knob.set("eq.bypass", if units.on { 1.0 } else { 0.0 }, true);
    }
    curve(ui, &units);
    ui.add_space(6.0);
    let on = units.on;
    let hpf = if units.hpf <= 0.0 {
        "выкл".to_string()
    } else {
        hz(units.hpf)
    };
    slider(ui, knob, "EQ: HPF", "eq.hpf.freq", &hpf, on, None);
    choice(
        ui,
        knob,
        "срез HPF",
        "eq.hpf.slope",
        &[("12 дБ/окт", 0.0), ("24 дБ/окт", 1.0)],
        on,
    );
    for (k, band) in units.bands.iter().enumerate().take(4) {
        let n = k + 1;
        ui.add_space(4.0);
        ui.label(
            RichText::new(format!("полоса {n}"))
                .color(theme::text_faint())
                .size(12.0),
        );
        slider(
            ui,
            knob,
            &format!("Полоса {n}: частота"),
            &format!("eq.b{n}.freq"),
            &hz(band.hz),
            on,
            None,
        );
        slider(
            ui,
            knob,
            &format!("Полоса {n}: усиление"),
            &format!("eq.b{n}.gain"),
            &format!("{} дБ", db_text(band.db)),
            on,
            Some(0.5),
        );
        slider(
            ui,
            knob,
            &format!("Полоса {n}: Q"),
            &format!("eq.b{n}.q"),
            &format!("{:.2}", band.q),
            on,
            None,
        );
    }
    ui.add_space(4.0);
    let lpf = if units.lpf <= 0.0 {
        "выкл".to_string()
    } else {
        hz(units.lpf)
    };
    slider(ui, knob, "EQ: LPF", "eq.lpf.freq", &lpf, on, None);
}

/// Гейт и компрессор с метром сжатия.
fn dynamics(ui: &mut Ui, knob: &mut Knobs, gr: f64) {
    let gate = knob.detail.units.gate.clone();
    if heading(ui, "Гейт", gate.on) {
        let on = !gate.on;
        knob.set("gate.bypass", if on { 0.0 } else { 1.0 }, true);
        knob.set("gate.enabled", if on { 1.0 } else { 0.0 }, true);
    }
    let on = gate.on;
    slider(
        ui,
        knob,
        "Гейт: порог",
        "gate.thresh",
        &format!("{} дБ", db_text(gate.threshold)),
        on,
        None,
    );
    slider(
        ui,
        knob,
        "Гейт: глубина",
        "gate.depth",
        &format!("{} дБ", db_text(gate.depth)),
        on,
        None,
    );
    slider(ui, knob, "Гейт: атака", "gate.attack", &ms(gate.attack), on, None);
    slider(ui, knob, "Гейт: удержание", "gate.hold", &ms(gate.hold), on, None);
    slider(
        ui,
        knob,
        "Гейт: восстановление",
        "gate.release",
        &ms(gate.release),
        on,
        None,
    );
    ui.add_space(12.0);

    let comp = knob.detail.units.comp.clone();
    if heading(ui, "Компрессор", comp.on) {
        knob.set("dyn.bypass", if comp.on { 1.0 } else { 0.0 }, true);
    }
    reduction(ui, if comp.on { gr } else { 0.0 });
    let on = comp.on;
    slider(
        ui,
        knob,
        "Компрессор: порог",
        "dyn.threshold",
        &format!("{} дБ", db_text(comp.threshold)),
        on,
        None,
    );
    slider(
        ui,
        knob,
        "Компрессор: ratio",
        "dyn.ratio",
        &ratio(comp.ratio),
        on,
        None,
    );
    slider(
        ui,
        knob,
        "Компрессор: атака",
        "dyn.attack",
        &ms(comp.attack),
        on,
        None,
    );
    slider(
        ui,
        knob,
        "Компрессор: восстановление",
        "dyn.release",
        &ms(comp.release),
        on,
        None,
    );
    slider(
        ui,
        knob,
        "Компрессор: выход",
        "dyn.outgain",
        &format!("{} дБ", db_text(comp.out)),
        on,
        None,
    );
    choice(
        ui,
        knob,
        "колено",
        "dyn.softknee",
        &[("жёсткое", 0.0), ("мягкое", 1.0)],
        on,
    );
}

/// Метр сжатия компрессора: доля 0…1 — до 20 дБ.
fn reduction(ui: &mut Ui, gr: f64) {
    let db = (gr * 20.0).clamp(0.0, 20.0);
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 16.0), Sense::hover());
    response.widget_info(|| {
        let mut info = WidgetInfo::labeled(Role::Meter, true, "Компрессор: сжатие");
        info.value = Some(db);
        info.current_text_value = Some(format!("{db:.0} дБ"));
        info
    });
    let painter = ui.painter();
    painter.rect_filled(rect, 3.0, theme::well());
    let fill = Rect::from_x_y_ranges(
        rect.left()..=rect.left() + (gr.clamp(0.0, 1.0) as f32) * rect.width(),
        rect.y_range(),
    );
    painter.rect_filled(fill, 3.0, theme::warning().gamma_multiply(0.8));
    painter.text(
        rect.left_center() + vec2(6.0, 0.0),
        Align2::LEFT_CENTER,
        format!("сжатие {db:.0} дБ"),
        FontId::proportional(11.0),
        theme::text(),
    );
    ui.add_space(4.0);
}

/// Посылы на эффекты урока и сам канал: панорама и фаза.
fn sends(ui: &mut Ui, knob: &mut Knobs) {
    ui.label(RichText::new("Посылы на эффекты").font(theme::strong(14.0)));
    ui.add_space(2.0);
    let list = knob.detail.units.sends.clone();
    if list.is_empty() {
        ui.label(RichText::new("в этом уроке эффектов нет").color(theme::text_faint()));
    }
    for send in &list {
        let fx = send.fx.max(1);
        let part = |what: &str| format!("fx.{}.{what}", fx - 1);
        let title = if send.name.is_empty() {
            format!("FX{fx}")
        } else {
            format!("FX{fx} · {}", send.name)
        };
        ui.horizontal(|ui| {
            ui.label(RichText::new(&title).color(theme::text_dim()).size(12.5));
            if toggle(
                ui,
                if send.on { "вкл" } else { "выкл" },
                &format!("FX{fx}: вкл/выкл"),
                send.on,
                true,
            ) {
                knob.set(&part("mute"), if send.on { 1.0 } else { 0.0 }, true);
            }
        });
        let level = send
            .db
            .map_or_else(|| "−∞".to_string(), |db| format!("{} дБ", db_text(db)));
        slider(
            ui,
            knob,
            &format!("FX{fx}: уровень"),
            &part("value"),
            &level,
            send.on,
            None,
        );
        ui.horizontal_wrapped(|ui| {
            ui.add_space(LABEL_W + ui.spacing().item_spacing.x);
            if toggle(
                ui,
                "после фейдера",
                &format!("FX{fx}: после фейдера"),
                send.post,
                true,
            ) && !send.post
            {
                knob.set(&part("post"), 1.0, true);
            }
            if toggle(ui, "до фейдера", &format!("FX{fx}: до фейдера"), !send.post, true) && send.post
            {
                knob.set(&part("post"), 0.0, true);
            }
        });
        ui.add_space(6.0);
    }
    ui.add_space(8.0);
    ui.label(RichText::new("Канал").font(theme::strong(14.0)));
    ui.add_space(2.0);
    let units = &knob.detail.units;
    let (pan, invert) = (units.pan, units.invert);
    slider(
        ui,
        knob,
        "Канал: панорама",
        "pan",
        &pan_text(pan),
        true,
        Some(0.5),
    );
    ui.horizontal(|ui| {
        ui.add_space(LABEL_W + ui.spacing().item_spacing.x);
        if toggle(ui, "фаза Ø", "Канал: фаза", invert, true) {
            knob.set("invert", if invert { 0.0 } else { 1.0 }, true);
        }
    });
}

/// Частота для подписи: «80 Гц», «1.25 кГц», «12.5 кГц».
pub fn hz(v: f64) -> String {
    if v >= 10_000.0 {
        format!("{:.1} кГц", v / 1000.0)
    } else if v >= 1000.0 {
        format!("{:.2} кГц", v / 1000.0)
    } else {
        format!("{v:.0} Гц")
    }
}

/// Время для подписи: «3.5 мс», «120 мс», «1.25 с».
pub fn ms(v: f64) -> String {
    if v >= 1000.0 {
        format!("{:.2} с", v / 1000.0)
    } else if v < 10.0 {
        format!("{v:.1} мс")
    } else {
        format!("{v:.0} мс")
    }
}

/// Ratio компрессора: «2.50:1», «4.0:1», «∞:1».
pub fn ratio(r: Option<f64>) -> String {
    match r {
        None => "∞:1".into(),
        Some(r) if r < 3.0 => format!("{r:.2}:1"),
        Some(r) => format!("{r:.1}:1"),
    }
}

/// Панорама: «центр», «L 50», «R 30».
pub fn pan_text(v: f64) -> String {
    let v = v.round() as i64;
    match v {
        0 => "центр".into(),
        v if v < 0 => format!("L {}", -v),
        v => format!("R {v}"),
    }
}

/// Кривая EQ: сетка частот и уровней, АЧХ и точки полос.
fn curve(ui: &mut Ui, eq: &EqUnits) {
    let width = ui.available_width();
    let (rect, response) =
        ui.allocate_exact_size(vec2(width, (width * 0.36).clamp(100.0, 150.0)), Sense::hover());
    response.widget_info(|| WidgetInfo::labeled(Role::Image, true, "Кривая EQ"));
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 4.0, theme::well());
    let x = |f: f64| rect.left() + ((f / 20.0).ln() / 1102.5_f64.ln()) as f32 * rect.width();
    let y = |db: f64| rect.center().y - (db / 24.0) as f32 * rect.height() / 2.0;
    let grid = Stroke::new(1.0, theme::lane_line().gamma_multiply(1.6));
    let font = FontId::proportional(9.5);
    for f in GRID_HZ {
        painter.vline(x(f), rect.y_range(), grid);
        let label = if f >= 1000.0 {
            format!("{}k", f / 1000.0)
        } else {
            format!("{f}")
        };
        painter.text(
            pos2(x(f) + 2.0, rect.bottom() - 2.0),
            Align2::LEFT_BOTTOM,
            label,
            font.clone(),
            theme::text_faint(),
        );
    }
    for db in [-12.0, 0.0, 12.0] {
        painter.hline(rect.x_range(), y(db), grid);
        let label = if db > 0.0 {
            format!("+{db}")
        } else {
            db_text(db).replace(".0", "")
        };
        painter.text(
            pos2(rect.left() + 2.0, y(db) - 1.0),
            Align2::LEFT_BOTTOM,
            label,
            font.clone(),
            theme::text_faint(),
        );
    }
    let points: Vec<_> = response_points(eq, 160)
        .into_iter()
        .map(|(f, db)| pos2(x(f), y(db).clamp(rect.top(), rect.bottom())))
        .collect();
    let color = if eq.on {
        theme::accent()
    } else {
        theme::text_faint()
    };
    painter.add(egui::Shape::line(points, Stroke::new(2.0, color)));
    if eq.on {
        for (k, band) in eq.bands.iter().enumerate() {
            let at = pos2(
                x(band.hz.max(20.0)),
                y(band.db).clamp(rect.top() + 4.0, rect.bottom() - 4.0),
            );
            painter.circle_filled(at, 4.0, theme::marker());
            painter.text(
                at + vec2(6.0, -4.0),
                Align2::LEFT_BOTTOM,
                format!("{}", k + 1),
                font.clone(),
                theme::marker(),
            );
        }
    }
}

// --- АЧХ канального EQ: те же биквады, что в звуке пульта (RBJ при 48 кГц)

const SR: f64 = 48_000.0;

/// Биквад: b0, b1, b2, a1, a2 (a0 = 1).
#[derive(Debug, Clone, Copy)]
struct Coef([f64; 5]);

fn high_pass(hz: f64, q: f64) -> Option<Coef> {
    if hz < 20.1 {
        return None;
    }
    let w = 2.0 * PI * hz / SR;
    let (c, a) = (w.cos(), w.sin() / (2.0 * q));
    let n = 1.0 / (1.0 + a);
    Some(Coef([
        0.5 * (1.0 + c) * n,
        -(1.0 + c) * n,
        0.5 * (1.0 + c) * n,
        -2.0 * c * n,
        (1.0 - a) * n,
    ]))
}

fn low_pass(hz: f64, q: f64) -> Option<Coef> {
    if hz > 22_049.9 {
        return None;
    }
    let w = 2.0 * PI * hz / SR;
    let (c, a) = (w.cos(), w.sin() / (2.0 * q));
    let n = 1.0 / (1.0 + a);
    Some(Coef([
        0.5 * (1.0 - c) * n,
        (1.0 - c) * n,
        0.5 * (1.0 - c) * n,
        -2.0 * c * n,
        (1.0 - a) * n,
    ]))
}

fn peak(hz: f64, q: f64, gain_db: f64) -> Option<Coef> {
    if gain_db.abs() <= 0.001 {
        return None;
    }
    let a = 10f64.powf(gain_db / 40.0);
    let w = 2.0 * PI * hz / SR;
    let c = w.cos();
    let bw = w * (2.0 * PI - w) / (q * (4.0 * PI - w));
    let n = 1.0 / (1.0 + bw / a);
    Some(Coef([
        (1.0 + bw * a) * n,
        -2.0 * c * n,
        (1.0 - bw * a) * n,
        -2.0 * c * n,
        (1.0 - bw / a) * n,
    ]))
}

/// |H(e^jw)|² биквада.
fn mag2(Coef([b0, b1, b2, a1, a2]): Coef, w: f64) -> f64 {
    let (cw, c2w, sw, s2w) = (w.cos(), (2.0 * w).cos(), w.sin(), (2.0 * w).sin());
    let (nr, ni) = (b0 + b1 * cw + b2 * c2w, -(b1 * sw + b2 * s2w));
    let (dr, di) = (1.0 + a1 * cw + a2 * c2w, -(a1 * sw + a2 * s2w));
    (nr * nr + ni * ni) / (dr * dr + di * di)
}

/// Точки АЧХ (Гц, дБ) по логарифмической сетке 20 Гц…22 кГц. Выключенный EQ рисуется тоже
/// (серым), как на странице `/mixer`.
pub fn response_points(eq: &EqUnits, points: usize) -> Vec<(f64, f64)> {
    let stages = |slope: u32| if slope >= 24 { 2 } else { 1 };
    let mut list: Vec<(Coef, usize)> = Vec::new();
    if eq.hpf > 0.0 {
        if let Some(c) = high_pass(eq.hpf.clamp(20.0, 1000.0), SQRT_2 / 2.0) {
            list.push((c, stages(eq.hpf_slope)));
        }
    }
    for Band { hz, db, q } in &eq.bands {
        if let Some(c) = peak(hz.max(20.0), q.max(0.05), *db) {
            list.push((c, 1));
        }
    }
    if eq.lpf > 0.0 {
        if let Some(c) = low_pass(eq.lpf.clamp(1000.0, 22_050.0), SQRT_2 / 2.0) {
            list.push((c, stages(eq.lpf_slope)));
        }
    }
    let points = points.max(2);
    (0..points)
        .map(|k| {
            let f = 20.0 * 1102.5_f64.powf(k as f64 / (points - 1) as f64);
            let w = 2.0 * PI * f / SR;
            let m2: f64 = list.iter().map(|(c, n)| mag2(*c, w).powi(*n as i32)).product();
            (f, 10.0 * m2.max(1e-12).log10())
        })
        .collect()
}

/// Метки обработки на полосе пульта: что включено в канале.
pub fn flags(hpf: f64, eq: bool, comp: bool, gate: bool) -> Vec<&'static str> {
    [("HPF", hpf > 0.0), ("EQ", eq), ("COMP", comp), ("GATE", gate)]
        .into_iter()
        .filter(|(_, on)| *on)
        .map(|(name, _)| name)
        .collect()
}

/// Цвет метки COMP, когда компрессор сейчас сжимает.
pub fn squeezing() -> Color32 {
    theme::warning()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(points: &[(f64, f64)], f: f64) -> f64 {
        points
            .iter()
            .min_by(|a, b| (a.0 - f).abs().total_cmp(&(b.0 - f).abs()))
            .unwrap()
            .1
    }

    fn eq(hpf: f64, slope: u32, bands: &[(f64, f64, f64)]) -> EqUnits {
        EqUnits {
            on: true,
            hpf,
            hpf_slope: slope,
            lpf: 0.0,
            lpf_slope: 12,
            bands: bands.iter().map(|&(hz, db, q)| Band { hz, db, q }).collect(),
        }
    }

    #[test]
    fn a_flat_eq_is_flat() {
        let points = response_points(&eq(0.0, 12, &[(100.0, 0.0, 1.0), (1000.0, 0.0, 1.0)]), 120);
        assert_eq!(points.len(), 120);
        assert!((points[0].0 - 20.0).abs() < 1e-9 && (points[119].0 - 22_050.0).abs() < 0.01);
        assert!(points.iter().all(|(_, db)| db.abs() < 1e-9));
    }

    #[test]
    fn a_band_lifts_its_frequency() {
        let points = response_points(&eq(0.0, 12, &[(1000.0, 6.0, 1.0)]), 400);
        let top = at(&points, 1000.0);
        assert!((top - 6.0).abs() < 0.2, "{top}");
        assert!(at(&points, 50.0).abs() < 0.3 && at(&points, 15_000.0).abs() < 0.6);
    }

    #[test]
    fn hpf_cuts_below_and_24_cuts_twice_as_steep() {
        let gentle = response_points(&eq(100.0, 12, &[]), 600);
        let steep = response_points(&eq(100.0, 24, &[]), 600);
        assert!((at(&gentle, 100.0) + 3.0).abs() < 0.3, "{}", at(&gentle, 100.0));
        assert!((at(&steep, 100.0) + 6.0).abs() < 0.5, "{}", at(&steep, 100.0));
        assert!((at(&gentle, 50.0) + 12.3).abs() < 1.0, "{}", at(&gentle, 50.0));
        assert!((at(&steep, 50.0) - 2.0 * at(&gentle, 50.0)).abs() < 0.5);
        assert!(at(&gentle, 1000.0).abs() < 0.1);
    }

    #[test]
    fn labels_in_units() {
        assert_eq!(hz(80.0), "80 Гц");
        assert_eq!(hz(1250.0), "1.25 кГц");
        assert_eq!(hz(12_500.0), "12.5 кГц");
        assert_eq!(ms(3.46), "3.5 мс");
        assert_eq!(ms(120.4), "120 мс");
        assert_eq!(ms(1250.0), "1.25 с");
        assert_eq!(ratio(None), "∞:1");
        assert_eq!(ratio(Some(2.5)), "2.50:1");
        assert_eq!(ratio(Some(4.0)), "4.0:1");
        assert_eq!(pan_text(0.0), "центр");
        assert_eq!(pan_text(-50.0), "L 50");
        assert_eq!(pan_text(30.0), "R 30");
        assert_eq!(flags(80.0, true, false, true), ["HPF", "EQ", "GATE"]);
        assert!(flags(0.0, false, false, false).is_empty());
    }
}
