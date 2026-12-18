//! Пульт: входы, куда приходят базы (гейн, индикатор с зоной −18…−6 dBFS, фейдер, MUTE, SOLO), фон
//! записи и мастер. Индикатор входа — до фейдера: по нему ставят гейн, как в уроках курса
//! звукооператора.

use super::devices::color;
use super::{paint, Bench};
use egui::{Align2, Color32, FontId, Pos2, Rect, RichText, Sense, Stroke, Ui, Vec2};
use mixpilot_rf::edit::set_console_gain;
use mixpilot_rf::practice::CONSOLE_ZONE;
use mixpilot_rf::units::sgn;
use mixpilot_ui::theme;

/// Низ шкалы индикатора, dBFS.
const LO: f64 = -48.0;
/// Высота индикаторов и фейдеров.
const TALL: f32 = 150.0;
/// Ширина полосы входа; у фона и мастера уже.
const STRIP: f32 = 104.0;
const NARROW: f32 = 86.0;

const fn rgb(v: u32) -> Color32 {
    Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)
}

const GREEN: Color32 = rgb(0x3fb950);
const AMBER: Color32 = rgb(0xd29922);
const ORANGE: Color32 = rgb(0xf0883e);
const RED: Color32 = rgb(0xf85149);
const KNOB_TOP: Color32 = rgb(0xe6e8eb);
const KNOB_BOTTOM: Color32 = rgb(0x9aa3ad);

/// Доля высоты индикатора для уровня.
fn pct(db: f64) -> f32 {
    if db.is_finite() {
        ((db - LO) / -LO).clamp(0.0, 1.0) as f32
    } else {
        0.0
    }
}

/// Пульт целиком; не помещается — полосы прокручиваются вбок. Прокрутку вбок ставим, только когда
/// она нужна: egui отдаёт ей и «прокрути к кнопке» по вертикали, и тогда окно не доезжает до
/// кнопки пульта, которую выбрали с клавиатуры.
pub(super) fn console(ui: &mut Ui, bench: &mut Bench) {
    let n = bench.scene.receivers.len() as f32;
    // полосы с рамками и промежутки между ними
    let need = n * (STRIP + 2.0) + 2.0 * (NARROW + 2.0) + GAP * (n + 1.0);
    if need <= ui.available_width() {
        strips(ui, bench);
    } else {
        egui::ScrollArea::horizontal()
            .id_salt("rf-desk")
            .show(ui, |ui| strips(ui, bench));
    }
}

/// Промежуток между полосами пульта.
const GAP: f32 = 8.0;

fn strips(ui: &mut Ui, bench: &mut Bench) {
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = GAP;
        for i in 0..bench.scene.receivers.len() {
            input(ui, bench, i);
        }
        music(ui, bench);
        master(ui, bench);
    });
}

/// Полоса пульта: плашка цвета полос пульта MixPilot, всё по центру.
fn strip(ui: &mut Ui, width: f32, add: impl FnOnce(&mut Ui)) {
    egui::Frame::NONE
        .fill(theme::strip())
        .stroke(Stroke::new(1.0, theme::border()))
        .corner_radius(10.0)
        .inner_margin(egui::Margin::same(6))
        .show(ui, |ui| {
            ui.set_width(width - 12.0);
            ui.spacing_mut().item_spacing.y = 6.0;
            ui.vertical_centered(add);
        });
}

/// Имя полосы с цветной чертой снизу.
fn name(ui: &mut Ui, text: &str, line: Color32, tip: Option<String>) {
    let label = egui::Label::new(RichText::new(text).font(theme::strong(12.0))).truncate();
    let response = ui.add(label);
    let r = response.rect;
    ui.painter()
        .hline(r.x_range(), r.bottom() + 2.5, Stroke::new(3.0, line));
    if let Some(tip) = tip {
        response.on_hover_text(tip);
    }
    ui.add_space(2.0);
}

/// Вход пульта, куда приходит база `i`.
fn input(ui: &mut Ui, bench: &mut Bench, i: usize) {
    let rx = bench.scene.receivers[i].clone();
    let tx = bench.scene.txs.get(i).cloned();
    let gain = bench.scene.mixer.gain_db.get(&rx.id).copied().unwrap_or(0.0);
    let fader = bench.desk.fader(&rx.id);
    let peak_at_base = bench
        .sim
        .as_ref()
        .and_then(|s| s.receivers.get(i))
        .is_some_and(|r| r.peak);
    let level = bench.shown.desk.get(i).copied().unwrap_or(f64::NEG_INFINITY);
    let hold = bench.shown.desk_hold.get(i).copied().unwrap_or(f64::NEG_INFINITY);
    let (mute, solo) = (
        bench.desk.mute.get(&rx.id).copied().unwrap_or(false),
        bench.desk.solo.get(&rx.id).copied().unwrap_or(false),
    );
    let base_name = if rx.lcd_name.trim().is_empty() {
        rx.name.clone()
    } else {
        rx.lcd_name.trim().to_string()
    };
    let mut new_gain = None;
    let mut new_fader = None;
    let (mut flip_mute, mut flip_solo) = (false, false);
    strip(ui, STRIP, |ui| {
        let title = format!(
            "{} · {}",
            i + 5,
            tx.as_ref().map_or(rx.name.as_str(), |t| t.name.as_str())
        );
        let line = tx.as_ref().map_or(Color32::from_gray(0x55), |t| color(&t.color));
        name(
            ui,
            &title,
            line,
            Some(format!("вход {}: база «{base_name}»", i + 5)),
        );
        ui.label(RichText::new("Гейн").size(11.0).color(theme::text_dim()));
        ui.spacing_mut().slider_width = ui.available_width();
        let mut g = gain;
        let slider = egui::Slider::new(&mut g, 0.0..=60.0)
            .step_by(1.0)
            .show_value(false)
            .text("");
        let response = ui.add(slider).on_hover_text("гейн входа пульта");
        response.widget_info(|| egui::WidgetInfo::slider(true, g, format!("гейн входа {}", i + 5)));
        if response.changed() {
            new_gain = Some(g);
        }
        ui.label(RichText::new(format!("{} дБ", sgn(g, 0))).size(11.0));
        pair(ui, |ui| {
            meter(ui, level, hold, true);
            new_fader = fader_ui(
                ui,
                ("input", &rx.id),
                Fader {
                    value: fader,
                    min: -60.0,
                    max: 10.0,
                    reset: 0.0,
                    label: format!("фейдер входа {}", i + 5),
                    tip: format!("фейдер {} дБ (двойной щелчок — 0)", sgn(fader, 1)),
                },
            );
        });
        ui.label(RichText::new(sgn(hold, 0)).size(12.0))
            .on_hover_text("пик за последние секунды, dBFS");
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            let width = (ui.available_width() - 4.0) / 2.0;
            let input = i + 5;
            flip_mute = toggle(
                ui,
                "MUTE",
                &format!("MUTE входа {input}"),
                mute,
                theme::mute_on(),
                Color32::WHITE,
                width,
            );
            flip_solo = toggle(
                ui,
                "SOLO",
                &format!("SOLO входа {input}"),
                solo,
                theme::solo_on(),
                theme::ink(),
                width,
            );
        });
        if peak_at_base {
            ui.label(RichText::new("PEAK на базе").size(10.0).color(theme::error()));
        }
    });
    if let Some(g) = new_gain {
        set_console_gain(&mut bench.scene, &rx.id, g);
        bench.touched();
    }
    if let Some(v) = new_fader {
        bench.desk.fader_db.insert(rx.id.clone(), v);
        bench.desk_touched();
    }
    if flip_mute {
        bench.desk.mute.insert(rx.id.clone(), !mute);
        bench.desk_touched();
    }
    if flip_solo {
        bench.desk.solo.insert(rx.id.clone(), !solo);
        bench.desk_touched();
    }
}

/// Фон записи: фейдер и MUTE.
fn music(ui: &mut Ui, bench: &mut Bench) {
    let (db, mute) = (bench.desk.music_db, bench.desk.music_mute);
    let mut new_db = None;
    let mut flip = false;
    strip(ui, NARROW, |ui| {
        name(
            ui,
            "Музыка",
            Color32::from_gray(0x55),
            Some("фон записи — музыка без певцов".into()),
        );
        pair(ui, |ui| {
            new_db = fader_ui(
                ui,
                "music",
                Fader {
                    value: db,
                    min: -60.0,
                    max: 10.0,
                    reset: 0.0,
                    label: "фейдер музыки".into(),
                    tip: format!("фон {} дБ", sgn(db, 1)),
                },
            );
        });
        flip = toggle(
            ui,
            "MUTE",
            "MUTE музыки",
            mute,
            theme::mute_on(),
            Color32::WHITE,
            44.0,
        );
    });
    if let Some(v) = new_db {
        bench.desk.music_db = v;
        bench.desk_touched();
    }
    if flip {
        bench.desk.music_mute = !mute;
        bench.desk_touched();
    }
}

/// Мастер: индикатор выхода и фейдер.
fn master(ui: &mut Ui, bench: &mut Bench) {
    let db = bench.desk.master_db;
    let (level, hold) = (bench.shown.master, bench.shown.master_hold);
    let mut new_db = None;
    strip(ui, NARROW, |ui| {
        name(ui, "Мастер", Color32::from_gray(0x55), None);
        pair(ui, |ui| {
            meter(ui, level, hold, false);
            new_db = fader_ui(
                ui,
                "master",
                Fader {
                    value: db,
                    min: -60.0,
                    max: 6.0,
                    reset: -6.0,
                    label: "мастер".into(),
                    tip: format!("мастер {} дБ", sgn(db, 1)),
                },
            );
        });
    });
    if let Some(v) = new_db {
        bench.desk.master_db = v;
        bench.desk_touched();
    }
}

/// Индикатор и фейдер рядом.
fn pair(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        add(ui);
    });
}

/// Кнопка-переключатель MUTE или SOLO: нажатая — своим цветом (`fill`, надпись `ink`), как на пульте
/// MixPilot. `label` — имя для экранного диктора и тестов: чья это кнопка.
fn toggle(ui: &mut Ui, text: &str, label: &str, on: bool, fill: Color32, ink: Color32, width: f32) -> bool {
    let mut words = RichText::new(text).size(10.0);
    if on {
        words = words.color(ink);
    }
    let mut button = egui::Button::new(words)
        .selected(on)
        .min_size(Vec2::new(width.max(36.0), 20.0));
    if on {
        button = button.fill(fill).stroke(Stroke::NONE);
    }
    let response = ui.add(button);
    response.widget_info(|| egui::WidgetInfo::selected(egui::accesskit::Role::Button, true, on, label));
    response.clicked()
}

/// Индикатор входа (или мастера): пики, зона −18…−6 dBFS, пик, который держится, деления.
fn meter(ui: &mut Ui, db: f64, hold: f64, zone: bool) {
    let (rect, response) = ui.allocate_exact_size(Vec2::new(14.0, TALL), Sense::hover());
    let painter = ui.painter();
    painter.rect_filled(rect, 3.0, theme::well());
    painter.rect_stroke(
        rect,
        3.0,
        Stroke::new(1.0, theme::border()),
        egui::StrokeKind::Inside,
    );
    let y = |db: f64| rect.bottom() - rect.height() * pct(db);
    if zone {
        let r = Rect::from_x_y_ranges(rect.x_range(), y(CONSOLE_ZONE.hi)..=y(CONSOLE_ZONE.lo));
        painter.rect_filled(r, 0.0, Color32::from_rgba_unmultiplied(63, 185, 80, 46));
        let edge = Stroke::new(1.0, Color32::from_rgba_unmultiplied(63, 185, 80, 153));
        painter.hline(r.x_range(), r.top(), edge);
        painter.hline(r.x_range(), r.bottom(), edge);
    }
    let h = rect.height() * pct(db);
    if h > 0.0 {
        let fill = Rect::from_min_max(
            Pos2::new(rect.left() + 2.0, rect.bottom() - h),
            Pos2::new(rect.right() - 2.0, rect.bottom()),
        );
        let stops: &[(f32, Color32)] = if db > -1.0 {
            &[(0.0, GREEN), (0.5, AMBER), (1.0, RED)]
        } else if db > CONSOLE_ZONE.hi {
            &[(0.0, GREEN), (0.6, AMBER), (1.0, ORANGE)]
        } else {
            &[(0.0, GREEN), (0.7, GREEN), (1.0, AMBER)]
        };
        paint::vstops(painter, fill, stops);
    }
    if hold.is_finite() {
        let at = y(hold);
        painter.rect_filled(
            Rect::from_x_y_ranges(rect.x_range(), at - 1.0..=at + 1.0),
            0.0,
            theme::text(),
        );
    }
    for mark in [-6.0, -18.0, -30.0, -42.0] {
        painter.text(
            Pos2::new(rect.left() + 17.0, y(mark)),
            Align2::LEFT_CENTER,
            sgn(mark, 0),
            FontId::proportional(9.0),
            theme::text_faint(),
        );
    }
    response.on_hover_text("пики на входе пульта, dBFS");
}

/// Вертикальный фейдер: что показывает и куда двигается.
struct Fader {
    value: f64,
    min: f64,
    max: f64,
    reset: f64,
    /// Имя для экранного диктора и тестов.
    label: String,
    tip: String,
}

/// Фейдер: тащить, колесо мыши, двойной щелчок — к исходному. Шаг 0,5 дБ. Новое значение, если его
/// сдвинули.
fn fader_ui(ui: &mut Ui, salt: impl std::hash::Hash + std::fmt::Debug, f: Fader) -> Option<f64> {
    const STEP: f64 = 0.5;
    let (outer, _) = ui.allocate_exact_size(Vec2::new(40.0, TALL), Sense::hover());
    let rect = Rect::from_min_max(Pos2::new(outer.left() + 14.0, outer.top()), outer.max);
    let id = ui.make_persistent_id(("rf-fader", salt));
    let response = ui.interact(rect, id, Sense::click_and_drag());
    let value = f.value;
    let label = f.label.clone();
    response.widget_info(|| egui::WidgetInfo::slider(true, value, &label));
    let clamp = |v: f64| ((v / STEP).round() * STEP).clamp(f.min, f.max);
    let mut out = None;
    if response.double_clicked() {
        out = Some(f.reset);
    } else if response.is_pointer_button_down_on() {
        if let Some(p) = response.interact_pointer_pos() {
            let k = 1.0 - f64::from((p.y - rect.top()) / rect.height());
            out = Some(clamp(f.min + k * (f.max - f.min)));
        }
    }
    let notches = paint::wheel(ui, rect);
    if notches.abs() >= 0.5 {
        out = Some(clamp(out.unwrap_or(value) + STEP * f64::from(notches.round())));
    }
    let shown = out.unwrap_or(value);
    let painter = ui.painter();
    let track = Rect::from_min_size(
        Pos2::new(rect.left() + 11.0, rect.top()),
        Vec2::new(4.0, rect.height()),
    );
    painter.rect_filled(track, 2.0, theme::well());
    painter.rect_stroke(
        track,
        2.0,
        Stroke::new(1.0, theme::border()),
        egui::StrokeKind::Inside,
    );
    let k = ((shown - f.min) / (f.max - f.min)).clamp(0.0, 1.0) as f32;
    let y = rect.bottom() - rect.height() * k;
    let knob = Rect::from_center_size(Pos2::new(rect.center().x, y), Vec2::new(26.0, 14.0));
    painter.rect_filled(
        knob.translate(Vec2::new(0.0, 1.0)),
        3.0,
        Color32::from_black_alpha(140),
    );
    paint::vgradient(painter, knob, KNOB_TOP, KNOB_BOTTOM);
    painter.hline(
        knob.x_range().shrink(4.0),
        knob.center().y,
        Stroke::new(1.0, Color32::from_gray(0x55)),
    );
    if !response.is_pointer_button_down_on() {
        response.on_hover_text(f.tip);
    }
    out.filter(|v| *v != value)
}
