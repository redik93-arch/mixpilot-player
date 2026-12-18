//! Приборы тренажёра: база EM 500 G3 (полрэка: дисплей, ESC и ручка) и ручной передатчик SKM 500 G3
//! (дисплей, ON/OFF, ▼ ▲, SET, переключатель MUTE) — как на странице тренажёра.

use super::paint::{self, ink, Press};
use super::{Bench, Focus, Soundcheck, SCAN};
use egui::text::LayoutJob;
use egui::{
    Align2, Color32, CornerRadius, FontId, Pos2, Rect, RichText, Sense, Stroke, TextFormat, Ui, Vec2,
};
use mixpilot_rf::g3::{battery_bars, gkrch, menu_text, preset_label, rx_menu, tx_menu, Key, MenuText};
use mixpilot_rf::model::{
    meter_dbuv, AudioState, Eq, MuteMode, MuteWhy, RxResult, RxState, TxDisplay, TxState,
};
use mixpilot_rf::units::{fmt_db, fmt_mhz_unit};
use mixpilot_ui::theme;
use std::time::Duration;

/// Ступени индикатора AF: сколько от 100 % девиации.
const AF_STEPS: [f64; 8] = [-30.0, -24.0, -18.0, -12.0, -9.0, -6.0, -3.0, -1.0];
/// Удерживать ◀ на ручке, чтобы выключить squelch.
const HOLD_LEFT: Duration = Duration::from_secs(3);
/// Удерживать ON/OFF, чтобы выключить передатчик.
const HOLD_POWER: Duration = Duration::from_millis(1200);

/// Цвет передатчика из «#rrggbb».
pub(super) fn color(hex: &str) -> Color32 {
    let hex = hex.trim_start_matches('#');
    let v = u32::from_str_radix(hex, 16).unwrap_or(0x888888);
    if hex.len() == 3 {
        let (r, g, b) = ((v >> 8) & 0xf, (v >> 4) & 0xf, v & 0xf);
        return Color32::from_rgb((r * 17) as u8, (g * 17) as u8, (b * 17) as u8);
    }
    Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)
}

/// Цветной кружок передатчика.
pub(super) fn dot(ui: &mut Ui, c: Color32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(11.0), Sense::hover());
    ui.painter()
        .circle(rect.center(), 5.0, c, Stroke::new(1.0, Color32::from_gray(85)));
}

/// Подсказка под прибором: что за пункт меню (жёлтым) и что делать.
fn hint(ui: &mut Ui, label: Option<&str>, text: &str, tail: Option<&str>) {
    let mut job = LayoutJob::default();
    let size = 12.0;
    if let Some(label) = label {
        job.append(
            &format!("{label}: "),
            0.0,
            TextFormat::simple(
                theme::strong(size),
                // на светлом фоне жёлтый не читается — тёмно-янтарный
                if theme::is_light() {
                    Color32::from_rgb(0x8a, 0x5a, 0x00)
                } else {
                    paint::HINT_LABEL
                },
            ),
        );
    }
    job.append(
        text,
        0.0,
        TextFormat::simple(FontId::proportional(size), theme::text()),
    );
    if let Some(tail) = tail {
        job.append(
            tail,
            0.0,
            TextFormat::simple(FontId::proportional(size), theme::text_dim()),
        );
    }
    job.wrap.max_width = ui.available_width();
    ui.add(egui::Label::new(job).wrap());
}

/// Что сейчас не так — на дисплее (Advanced → Warnings; тексты — допущение тренажёра).
fn warning(rx: &RxState, res: &RxResult, peak: bool) -> Option<&'static str> {
    match res.mute {
        Some(MuteWhy::TxMute) => return Some("TX MUTE"),
        _ if peak => return Some("AF PEAK"),
        Some(MuteWhy::Pilot) => return Some("NO PILOT"),
        Some(MuteWhy::Squelch) if res.tx.is_some() => return Some("LOW RF"),
        Some(MuteWhy::Squelch) => return Some("RF MUTE"),
        None => {}
    }
    if res.tx_battery.is_some_and(|b| b < 0.1) {
        return Some("LOW BATT");
    }
    if rx.squelch_dbuv.is_none() && res.tx.is_none() {
        return Some("NO SQL");
    }
    None
}

/// Значение меню на дисплее: мигает, пока меняют; в имени подчёркнут знак, который меняют.
fn menu_value(painter: &egui::Painter, pos: Pos2, m: &MenuText, size: f32, ink: Color32, off: bool) {
    let c = if m.editing && off {
        paint::faint(ink, 0.15)
    } else {
        ink
    };
    match m.cursor {
        Some(cursor) => {
            let text: Vec<char> = format!("{:<8}", m.value).chars().collect();
            let w = size * 0.62;
            for (k, ch) in text.iter().enumerate() {
                let x = pos.x + k as f32 * w;
                let cc = if k == cursor && off {
                    paint::faint(ink, 0.15)
                } else {
                    ink
                };
                painter.text(
                    Pos2::new(x, pos.y),
                    Align2::LEFT_CENTER,
                    ch.to_string(),
                    FontId::monospace(size),
                    cc,
                );
                if k == cursor {
                    painter.line_segment(
                        [
                            Pos2::new(x, pos.y + size * 0.55),
                            Pos2::new(x + w * 0.9, pos.y + size * 0.55),
                        ],
                        Stroke::new(2.0, cc),
                    );
                }
            }
        }
        None => {
            painter.text(pos, Align2::LEFT_CENTER, &m.value, FontId::monospace(size), c);
        }
    }
}

/// База в рэке номер `i`. Строка над базой не ниже `caption`, чтобы базы одного ряда стояли
/// вровень, когда над одной из них подсказка меню в две строки. Возвращает, сколько этой строке
/// нужно самой.
pub(super) fn receiver(ui: &mut Ui, bench: &mut Bench, i: usize, caption: f32) -> f32 {
    let rx = bench.scene.receivers[i].clone();
    let res: Option<RxResult> = bench.sim.as_ref().and_then(|s| s.receivers.get(i)).cloned();
    let nav = bench.nav_rx(&rx.id);
    let tx_color = bench
        .scene
        .txs
        .get(i)
        .map(|t| color(&t.color))
        .unwrap_or(Color32::GRAY);
    let own = res
        .as_ref()
        .and_then(|r| r.tx.as_deref())
        .and_then(|id| bench.scene.txs.iter().position(|t| t.id == id));
    let now_ms = bench.now_ms();
    let peak = own.is_some_and(|o| bench.shown.peak(o, now_ms))
        && res.as_ref().is_some_and(|r| r.audio != AudioState::Muted);
    let af = bench.shown.rx.get(i).copied().unwrap_or(f64::NEG_INFINITY);
    let scanning = bench
        .scanning
        .get(&rx.id)
        .map(|at| (at.elapsed().as_secs_f64() / SCAN.as_secs_f64()).min(1.0));
    let sc = bench.sc.get(&rx.id).copied();
    let active = bench.active_rx == rx.id;
    let name = rx.lcd_name.trim().to_string();
    let title = if name.is_empty() {
        format!("База {} → вход {} пульта", i + 1, i + 5)
    } else {
        format!("База {} · {name} → вход {} пульта", i + 1, i + 5)
    };
    let menu = menu_text(rx_menu(), &nav, &rx);
    let mut keys: Vec<Key> = Vec::new();

    let frame = egui::Frame::NONE
        .inner_margin(egui::Margin::same(4))
        .corner_radius(10.0)
        .stroke(if active {
            Stroke::new(2.0, theme::accent())
        } else {
            Stroke::new(2.0, Color32::TRANSPARENT)
        });
    let shown = frame.show(ui, |ui| {
        // строка над базой: куда она идёт и её squelch и выход, а пока открыто меню или Soundcheck
        // — подсказка к ним, прямо над дисплеем. Подсказка про ручку — одна, в заголовке рэка
        let squelch = res.as_ref().map(|_| {
            format!(
                "Squelch {} · AF Out {}",
                rx.squelch_dbuv
                    .map_or("Off".to_string(), |s| format!("{} dBµV", s as i64)),
                fmt_db(rx.af_out_db)
            )
        });
        let natural = ui
            .scope(|ui| match &menu {
                Some(m) => {
                    ui.horizontal_top(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        dot(ui, tx_color);
                        hint(
                            ui,
                            Some(m.label),
                            m.hint,
                            m.editing.then_some(" · SET — сохранить, ESC — отменить"),
                        );
                    });
                }
                None if nav.view == 2 => {
                    ui.horizontal_top(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        dot(ui, tx_color);
                        hint(
                            ui,
                            None,
                            "Soundcheck: певец ходит по сцене, база запоминает самый слабый и самый сильный \
                                 сигнал на каждой антенне. Нужно не меньше 40 дБмкВ везде.",
                            None,
                        );
                    });
                }
                None => {
                    egui::containers::Sides::new()
                        .height(18.0)
                        .shrink_left()
                        .truncate()
                        .show(
                            ui,
                            |ui| {
                                ui.spacing_mut().item_spacing.x = 6.0;
                                dot(ui, tx_color);
                                ui.label(RichText::new(&title).size(12.0).color(theme::text_dim()));
                            },
                            |ui| {
                                if let Some(squelch) = &squelch {
                                    ui.label(RichText::new(squelch).size(12.0).color(theme::text_dim()));
                                }
                            },
                        );
                }
            })
            .response
            .rect
            .height();
        if natural < caption {
            ui.add_space(caption - natural);
        }
        let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 112.0), Sense::hover());
        let painter = ui.painter_at(rect.expand(2.0));
        paint::vgradient(&painter, rect, paint::CASE_TOP, paint::CASE_BOTTOM);
        painter.rect_stroke(
            rect,
            6.0,
            Stroke::new(1.0, Color32::from_rgb(0x0b, 0x0c, 0x0d)),
            egui::StrokeKind::Inside,
        );
        let inner = rect.shrink2(Vec2::new(12.0, 10.0));
        // слева: модель и окно синхронизации
        painter.text(
            inner.left_top() + Vec2::new(0.0, 8.0),
            Align2::LEFT_TOP,
            "EM 500 G3",
            theme::strong(10.0),
            paint::CASE_TEXT,
        );
        let ir = Rect::from_min_size(inner.left_top() + Vec2::new(0.0, 34.0), Vec2::new(54.0, 16.0));
        painter.rect_filled(ir, 3.0, Color32::from_rgb(0x12, 0x14, 0x16));
        painter.text(
            ir.center() - Vec2::new(5.0, 0.0),
            Align2::CENTER_CENTER,
            "SYNC",
            FontId::proportional(9.0),
            paint::CASE_FAINT,
        );
        // окно ИК-синхронизации
        painter.circle(
            Pos2::new(ir.right() - 8.0, ir.center().y),
            3.0,
            Color32::from_rgb(0x2a, 0x0e, 0x12),
            Stroke::new(1.0, paint::CASE_FAINT),
        );
        // справа: ESC и ручка
        let jog_c = Pos2::new(inner.right() - 31.0, inner.center().y);
        let esc = Rect::from_center_size(
            Pos2::new(jog_c.x - 31.0 - 10.0 - 19.0, inner.center().y),
            Vec2::new(38.0, 28.0),
        );
        let lcd = Rect::from_min_max(
            Pos2::new(inner.left() + 58.0 + 10.0, inner.top()),
            Pos2::new(esc.left() - 10.0, inner.bottom()),
        );
        draw_rx_lcd(
            ui,
            &painter,
            lcd,
            &rx,
            res.as_ref(),
            &nav,
            menu.as_ref(),
            af,
            peak,
            scanning,
            sc,
        );

        let label = |what: &str| format!("База {}: {what}", i + 1);
        let r = paint::button_area(ui, esc, &label("ESC"), true);
        paint::case_button(&painter, esc, "ESC", 11.0, &r, true);
        if paint::press(ui, &r, &mut bench.hold, None).pressed {
            keys.push(Key::Esc);
        }
        // ручка: ◀ ▶ — крутить (или колёсико мыши), середина — нажать (SET)
        painter.circle_filled(jog_c, 31.0, Color32::from_rgb(0x17, 0x19, 0x1c));
        painter.circle_filled(jog_c, 28.0, Color32::from_rgb(0x2a, 0x2d, 0x32));
        painter.circle_filled(
            jog_c + Vec2::new(-5.0, -6.0),
            15.0,
            Color32::from_rgba_unmultiplied(0x5a, 0x5f, 0x67, 90),
        );
        let left = Rect::from_center_size(jog_c - Vec2::new(20.0, 0.0), Vec2::new(18.0, 40.0));
        let right = Rect::from_center_size(jog_c + Vec2::new(20.0, 0.0), Vec2::new(18.0, 40.0));
        let set = Rect::from_center_size(jog_c, Vec2::splat(26.0));
        let rl = paint::button_area(ui, left, &label("◀"), true);
        let rr = paint::button_area(ui, right, &label("▶"), true);
        let rs = paint::button_area(ui, set, &label("SET"), true);
        let glyph = |r: &egui::Response| {
            if r.hovered() {
                Color32::WHITE
            } else {
                paint::CASE_TEXT
            }
        };
        painter.text(
            left.center(),
            Align2::CENTER_CENTER,
            "◀",
            FontId::proportional(11.0),
            glyph(&rl),
        );
        painter.text(
            right.center(),
            Align2::CENTER_CENTER,
            "▶",
            FontId::proportional(11.0),
            glyph(&rr),
        );
        let set_c = if rs.is_pointer_button_down_on() {
            set.center() + Vec2::new(0.0, 1.0)
        } else {
            set.center()
        };
        painter.circle_filled(set_c, 13.0, Color32::from_rgb(0x4f, 0x54, 0x5b));
        painter.circle_stroke(set_c, 13.0, Stroke::new(1.0, Color32::from_rgb(0x1a, 0x1b, 0x1d)));
        painter.text(
            set_c,
            Align2::CENTER_CENTER,
            "SET",
            theme::strong(8.0),
            paint::CASE_TEXT,
        );
        let p: Press = paint::press(ui, &rl, &mut bench.hold, Some(HOLD_LEFT));
        if p.pressed {
            keys.push(Key::Down);
        }
        if p.held {
            keys.push(Key::HoldLeft);
        }
        if paint::press(ui, &rr, &mut bench.hold, None).pressed {
            keys.push(Key::Up);
        }
        if paint::press(ui, &rs, &mut bench.hold, None).pressed {
            keys.push(Key::Set);
        }
        // колёсико мыши над ручкой крутит её, а не страницу
        let jog = Rect::from_center_size(jog_c, Vec2::splat(62.0));
        if let Some(key) = bench.turn(paint::wheel(ui, jog)) {
            keys.push(key);
        }
        natural
    });
    // щелчок по базе — с ней работают клавиатурой
    let pressed_here = ui.input(|i| i.pointer.primary_pressed())
        && ui
            .input(|i| i.pointer.interact_pos())
            .is_some_and(|p| shown.response.rect.contains(p));
    if pressed_here || !keys.is_empty() {
        bench.active_rx = rx.id.clone();
        bench.focus = Some(Focus::Rx(rx.id.clone()));
    }
    for key in keys {
        bench.rx_key(&rx.id, key);
    }
    shown.inner
}

#[allow(clippy::too_many_arguments)]
fn draw_rx_lcd(
    ui: &Ui,
    painter: &egui::Painter,
    lcd: Rect,
    rx: &RxState,
    res: Option<&RxResult>,
    nav: &mixpilot_rf::g3::Nav<RxState>,
    menu: Option<&MenuText>,
    af: f64,
    peak: bool,
    scanning: Option<f64>,
    sc: Option<Soundcheck>,
) {
    paint::lcd(painter, lcd, true);
    let ink = ink(rx.lcd_contrast);
    let off = paint::blink_off(ui);
    let painter = painter.with_clip_rect(lcd);
    let inner = lcd.shrink2(Vec2::new(4.0, 3.0));
    let rf = res.map_or(f64::NEG_INFINITY, |r| meter_dbuv(r.input_dbm));
    let rf_lit = if rf.is_finite() {
        ((rf / 5.0).floor() + if rf > 0.0 { 1.0 } else { 0.0 }).clamp(0.0, 10.0) as usize
    } else {
        0
    };
    let af_lit = AF_STEPS.iter().filter(|&&s| af >= s).count();
    let bar = |k: f32| {
        Rect::from_min_size(
            inner.left_top() + Vec2::new(k * 22.0, 0.0),
            Vec2::new(22.0, inner.height()),
        )
    };
    paint::seg_bar(
        &painter,
        bar(0.0),
        rf_lit,
        10,
        rx.squelch_dbuv.map(|s| s / 50.0),
        "RF",
        None,
        ink,
    );
    paint::seg_bar(
        &painter,
        bar(1.0),
        af_lit,
        8,
        None,
        "AF",
        Some(("PEAK", peak)),
        ink,
    );
    let main = Rect::from_min_max(inner.left_top() + Vec2::new(48.0, 0.0), inner.right_bottom())
        .shrink2(Vec2::new(4.0, 0.0));
    let small = 12.0;
    let top_y = main.top() + 8.0;
    let mid_y = main.center().y + 1.0;
    let bottom_y = main.bottom() - 8.0;
    if let Some(p) = scanning {
        paint::lcd_text(
            &painter,
            Pos2::new(main.left(), top_y),
            Align2::LEFT_CENTER,
            "Scanning…",
            small,
            ink,
        );
        let bar = Rect::from_min_size(Pos2::new(main.left(), mid_y), Vec2::new(main.width(), 9.0));
        painter.rect_stroke(bar, 2.0, Stroke::new(1.5, ink), egui::StrokeKind::Inside);
        painter.rect_filled(
            Rect::from_min_size(bar.min, Vec2::new(bar.width() * p as f32, bar.height())),
            0.0,
            ink,
        );
    } else if let Some(flash) = &nav.flash {
        paint::lcd_text(
            &painter,
            Pos2::new(main.left(), main.center().y),
            Align2::LEFT_CENTER,
            flash,
            20.0,
            ink,
        );
    } else if let Some(m) = menu {
        paint::lcd_text(
            &painter,
            Pos2::new(main.left(), top_y),
            Align2::LEFT_CENTER,
            m.label,
            small,
            ink,
        );
        let size = if m.value.chars().count() > 10 { 18.0 } else { 27.0 };
        menu_value(&painter, Pos2::new(main.left(), mid_y), m, size, ink, off);
        if let Some(sub) = &m.sub {
            paint::lcd_text(
                &painter,
                Pos2::new(main.left(), bottom_y),
                Align2::LEFT_CENTER,
                sub,
                small,
                ink,
            );
        }
    } else if nav.view == 2 {
        soundcheck(&painter, main, res, sc, ink);
    } else {
        let name = rx.lcd_name.trim();
        let warn = if rx.warnings {
            res.and_then(|r| warning(rx, r, peak))
        } else {
            None
        };
        match warn {
            Some(w) => {
                let c = if off { paint::faint(ink, 0.15) } else { ink };
                paint::lcd_text(
                    &painter,
                    Pos2::new(main.left(), top_y),
                    Align2::LEFT_CENTER,
                    w,
                    small,
                    c,
                );
            }
            None => {
                let text = if nav.view == 1 {
                    if name.is_empty() {
                        " ".to_string()
                    } else {
                        name.to_string()
                    }
                } else {
                    preset_label(rx.preset)
                };
                paint::lcd_text(
                    &painter,
                    Pos2::new(main.left(), top_y),
                    Align2::LEFT_CENTER,
                    &text,
                    small,
                    ink,
                );
            }
        }
        // значки справа: батарея передатчика, замок, EQ, pilot
        let mut x = main.right();
        let bars = res.and_then(|r| r.tx_battery).map(battery_bars);
        x -= paint::battery(&painter, Pos2::new(x, top_y), bars, ink, bars == Some(0) && off) + 5.0;
        if rx.auto_lock {
            x -= paint::lock(&painter, Pos2::new(x, top_y), ink) + 5.0;
        }
        if rx.eq != Eq::Flat {
            x -= paint::lcd_badge(&painter, Pos2::new(x, top_y), "EQ", ink, false) + 5.0;
        }
        if rx.pilot {
            let blink = res.is_some_and(|r| r.pilot_ok == Some(false)) && off;
            let c = if blink { paint::faint(ink, 0.15) } else { ink };
            paint::lcd_badge(&painter, Pos2::new(x, top_y), "P", c, false);
        }
        let big = if nav.view == 1 {
            preset_label(rx.preset)
        } else if name.is_empty() {
            format!("{:.3}", rx.freq_mhz)
        } else {
            name.to_string()
        };
        paint::lcd_text(
            &painter,
            Pos2::new(main.left(), mid_y),
            Align2::LEFT_CENTER,
            &big,
            27.0,
            ink,
        );
        let unit = if nav.view == 1 || !name.is_empty() {
            format!("{:.3} MHz", rx.freq_mhz)
        } else {
            "MHz".to_string()
        };
        paint::lcd_text(
            &painter,
            Pos2::new(main.left(), bottom_y),
            Align2::LEFT_CENTER,
            &unit,
            small,
            ink,
        );
        // какая антенна сейчас и MUTE
        let mut x = main.right();
        if res.is_some_and(|r| r.mute.is_some()) {
            x -= paint::lcd_badge(&painter, Pos2::new(x, bottom_y), "MUTE", ink, true) + 5.0;
        }
        let open = res.is_some_and(|r| r.squelch_open);
        for (text, which) in [
            ("II", mixpilot_rf::model::Ab::B),
            ("I", mixpilot_rf::model::Ab::A),
        ] {
            let on = open && res.is_some_and(|r| r.selected == which);
            let r = paint::lcd_text(
                &painter,
                Pos2::new(x, bottom_y),
                Align2::RIGHT_CENTER,
                text,
                11.0,
                if on { ink } else { paint::faint(ink, 0.12) },
            );
            x = r.left() - 5.0;
        }
    }
}

/// Soundcheck: уровень на каждой антенне сейчас, самый слабый и самый сильный, AF max.
fn soundcheck(
    painter: &egui::Painter,
    main: Rect,
    res: Option<&RxResult>,
    sc: Option<Soundcheck>,
    ink: Color32,
) {
    let a = res.map_or(f64::NEG_INFINITY, |r| meter_dbuv(r.a.total_dbm));
    let b = res
        .and_then(|r| r.b.as_ref())
        .map_or(f64::NEG_INFINITY, |b| meter_dbuv(b.total_dbm));
    let v = |x: f64| {
        if x.is_finite() {
            format!("{}", x.round() as i64)
        } else {
            "--".into()
        }
    };
    let sc = sc.unwrap_or_default();
    for (k, (label, now, lo, hi)) in [("I", a, sc.min_a, sc.max_a), ("II", b, sc.min_b, sc.max_b)]
        .into_iter()
        .enumerate()
    {
        let y = main.top() + 12.0 + k as f32 * 22.0;
        paint::lcd_text(
            painter,
            Pos2::new(main.left(), y),
            Align2::LEFT_CENTER,
            label,
            12.0,
            ink,
        );
        let w = paint::seg_row(
            painter,
            Pos2::new(main.left() + 20.0, y),
            |s| now.is_finite() && now > s as f64 * 5.0,
            10,
            ink,
        );
        paint::lcd_text(
            painter,
            Pos2::new(main.left() + 24.0 + w, y),
            Align2::LEFT_CENTER,
            &v(now),
            12.0,
            ink,
        );
        paint::lcd_text(
            painter,
            Pos2::new(main.right(), y),
            Align2::RIGHT_CENTER,
            &format!("{}/{}", v(lo), v(hi)),
            10.0,
            ink,
        );
    }
    let af = if sc.af_max.is_finite() {
        fmt_db(sc.af_max.round())
    } else {
        "--".into()
    };
    paint::lcd_text(
        painter,
        Pos2::new(main.left(), main.bottom() - 7.0),
        Align2::LEFT_CENTER,
        &format!("RF min/max dBµV · AF max {af}"),
        10.0,
        ink,
    );
}

/// «В руках»: какой передатчик, сам SKM 500 G3 и то, чего на приборе нет (как держат, батарея, куда смотрит).
pub(super) fn hand(ui: &mut Ui, bench: &mut Bench) {
    // вкладки передатчиков: цвет кольца, имя, выключен ли
    if bench.scene.txs.is_empty() {
        return;
    }
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = Vec2::new(4.0, 4.0);
        let txs = bench.scene.txs.clone();
        for t in &txs {
            let on = t.id == bench.hand_tx;
            let tip = if t.on {
                format!("{}: {}", t.name, fmt_mhz_unit(t.freq_mhz))
            } else {
                format!("{}: выключен", t.name)
            };
            let text = if t.on {
                t.name.clone()
            } else {
                format!("{} · выкл", t.name)
            };
            // место под кружок цвета — пробелами в начале подписи, кружок рисуется поверх
            let button = egui::Button::new(RichText::new(format!("     {text}")).size(12.0))
                .selected(on)
                .stroke(if on {
                    Stroke::new(1.0, theme::accent())
                } else {
                    Stroke::new(1.0, theme::field_edge())
                })
                .fill(if on { theme::accent_tint() } else { theme::tool() });
            let response = ui.add(button);
            response
                .widget_info(|| egui::WidgetInfo::selected(egui::accesskit::Role::Button, true, on, &text));
            let c = Pos2::new(response.rect.left() + 12.0, response.rect.center().y);
            ui.painter()
                .circle(c, 5.0, color(&t.color), Stroke::new(1.0, Color32::from_gray(102)));
            if response.on_hover_text(tip).clicked() {
                bench.hand_tx = t.id.clone();
            }
        }
    });
    ui.add_space(6.0);
    let hi = bench
        .scene
        .txs
        .iter()
        .position(|t| t.id == bench.hand_tx)
        .unwrap_or(0);
    let tx = bench.scene.txs[hi].clone();
    let nav = bench.nav_tx(&tx.id);
    let now_ms = bench.now_ms();
    let af = bench.shown.tx.get(hi).copied().unwrap_or(f64::NEG_INFINITY);
    let peak = bench.shown.peak(hi, now_ms);
    let menu = if tx.on {
        menu_text(tx_menu(), &nav, &tx)
    } else {
        None
    };
    let mut keys: Vec<Key> = Vec::new();
    let mut power: Option<bool> = None;
    let mut mute_toggle = false;

    // корпус SKM 500 G3
    let width = ui.available_width();
    let height = 84.0 + 8.0 + 186.0 + 62.0;
    let (area, _) = ui.allocate_exact_size(Vec2::new(width, height), Sense::hover());
    let painter = ui.painter_at(area);
    let cx = area.center().x;
    let head = Rect::from_min_size(Pos2::new(cx - 46.0, area.top()), Vec2::new(92.0, 84.0));
    painter.rect_filled(
        head,
        CornerRadius {
            nw: 46,
            ne: 46,
            sw: 30,
            se: 30,
        },
        Color32::from_rgb(0x3a, 0x3e, 0x44),
    );
    // сетка головки
    let mut y = head.top() + 6.0;
    while y < head.bottom() - 4.0 {
        let mut x = head.left() + 6.0;
        while x < head.right() - 4.0 {
            let dx = (x - head.center().x) / 44.0;
            let dy = (y - head.center().y) / 40.0;
            if dx * dx + dy * dy < 1.0 {
                painter.circle_filled(Pos2::new(x, y), 1.1, Color32::from_rgb(0x1e, 0x20, 0x23));
            }
            x += 4.0;
        }
        y += 4.0;
    }
    painter.circle_filled(
        head.left_top() + Vec2::new(32.0, 26.0),
        14.0,
        Color32::from_rgba_unmultiplied(0x8a, 0x8f, 0x96, 50),
    );
    let ring = Rect::from_min_size(Pos2::new(cx - 40.0, head.bottom() - 2.0), Vec2::new(80.0, 10.0));
    painter.rect_filled(ring, 3.0, color(&tx.color));
    painter.rect_stroke(
        ring,
        3.0,
        Stroke::new(1.0, Color32::BLACK),
        egui::StrokeKind::Outside,
    );
    let body = Rect::from_min_size(Pos2::new(cx - 75.0, ring.bottom()), Vec2::new(150.0, 186.0));
    let case = [
        (0.0, Color32::from_rgb(0x1d, 0x1f, 0x22)),
        (0.45, Color32::from_rgb(0x3a, 0x3e, 0x44)),
        (0.7, Color32::from_rgb(0x2a, 0x2d, 0x31)),
        (1.0, Color32::from_rgb(0x17, 0x19, 0x1b)),
    ];
    paint::hgradient(&painter, body, &case);
    let tail = Rect::from_min_size(Pos2::new(cx - 48.0, body.bottom()), Vec2::new(96.0, 62.0));
    paint::hgradient(&painter, tail, &case);
    painter.rect_filled(
        Rect::from_min_size(
            tail.left_bottom() - Vec2::new(0.0, 12.0),
            Vec2::new(tail.width(), 12.0),
        ),
        CornerRadius {
            nw: 0,
            ne: 0,
            sw: 22,
            se: 22,
        },
        Color32::from_rgb(0x26, 0x29, 0x2d),
    );
    let lcd = Rect::from_min_size(Pos2::new(cx - 64.0, body.top() + 12.0), Vec2::new(128.0, 74.0));
    draw_tx_lcd(ui, &painter, lcd, &tx, &nav, menu.as_ref(), af, peak);
    // кнопки
    let label = |what: &str| format!("Передатчик: {what}");
    let row_y = lcd.bottom() + 10.0;
    let names = ["ON/OFF", "▼", "▲", "SET"];
    for (k, name) in names.iter().enumerate() {
        let r = Rect::from_min_size(
            Pos2::new(cx - 66.0 + k as f32 * 34.0, row_y),
            Vec2::new(30.0, 28.0),
        );
        let enabled = k == 0 || tx.on;
        let response = paint::button_area(ui, r, &label(name), enabled);
        let shown = if k == 0 { "ON/\nOFF" } else { name };
        paint::case_button(
            &painter,
            r,
            shown,
            if k == 0 { 8.5 } else { 10.0 },
            &response,
            enabled,
        );
        if !enabled {
            continue;
        }
        if k == 0 {
            let p = paint::press(ui, &response, &mut bench.hold, Some(HOLD_POWER));
            if p.pressed {
                if let Some(h) = bench.hold.as_mut().filter(|h| h.id == response.id) {
                    h.flag = tx.on;
                }
                if !tx.on {
                    power = Some(true);
                } else if !nav.path.is_empty() {
                    keys.push(Key::Esc);
                }
            }
            if p.held && bench.hold.as_ref().is_some_and(|h| h.flag) {
                power = Some(false);
            }
        } else if paint::press(ui, &response, &mut bench.hold, None).pressed {
            keys.push([Key::Down, Key::Up, Key::Set][k - 1]);
        }
    }
    // переключатель MUTE
    let sw = Rect::from_center_size(Pos2::new(cx - 14.0, row_y + 28.0 + 18.0), Vec2::new(30.0, 14.0));
    let mute_area = Rect::from_min_max(
        sw.left_top() - Vec2::new(4.0, 3.0),
        Pos2::new(cx + 34.0, sw.bottom() + 3.0),
    );
    let mode = match tx.mute_mode {
        MuteMode::Off => "Disabled — ничего не делает",
        MuteMode::Af => "AF On/Off — глушит звук",
        MuteMode::Rf => "RF On/Off — выключает несущую",
    };
    let r = paint::button_area(ui, mute_area, &label("MUTE"), true)
        .on_hover_text(format!("переключатель MUTE (Mute Mode: {mode})"));
    if r.clicked() {
        mute_toggle = true;
    }
    painter.rect_filled(sw, 7.0, Color32::from_rgb(0x0e, 0x0f, 0x11));
    let knob_x = if tx.mute_switch {
        sw.left() + 16.0
    } else {
        sw.left() + 2.0
    };
    let knob = Rect::from_min_size(Pos2::new(knob_x, sw.top() + 2.0), Vec2::new(12.0, 10.0));
    painter.rect_filled(
        knob,
        4.0,
        if tx.mute_switch {
            Color32::from_rgb(0xe0, 0x60, 0x50)
        } else {
            Color32::from_rgb(0x8a, 0x90, 0x98)
        },
    );
    painter.text(
        Pos2::new(sw.right() + 6.0, sw.center().y),
        Align2::LEFT_CENTER,
        "MUTE",
        theme::strong(10.0),
        paint::CASE_TEXT,
    );
    painter.text(
        Pos2::new(cx, body.bottom() - 14.0),
        Align2::CENTER_CENTER,
        "SKM 500 G3",
        FontId::proportional(9.0),
        paint::CASE_FAINT,
    );
    // колёсико мыши над корпусом — ▲▼
    if tx.on {
        if let Some(key) = bench.turn(paint::wheel(ui, body)) {
            keys.push(key);
        }
    }
    if ui.input(|i| i.pointer.primary_pressed())
        && ui
            .input(|i| i.pointer.interact_pos())
            .is_some_and(|p| area.contains(p))
    {
        bench.focus = Some(Focus::Tx);
    }

    // подсказка и ГКРЧ
    match (&menu, tx.on) {
        (_, false) => hint(ui, None, "Передатчик выключен. ON/OFF — включить.", None),
        (Some(m), true) => hint(
            ui,
            Some(m.label),
            m.hint,
            m.editing.then_some(" · SET — сохранить, ON/OFF — отменить"),
        ),
        (None, true) => hint(
            ui,
            None,
            "SET — меню, ▲▼ — листать. Удерживать ON/OFF — выключить.",
            None,
        ),
    }
    let legal = gkrch(tx.freq_mhz, tx.power_mw, bench.scene.venue.outdoor);
    ui.label(
        RichText::new(format!(
            "ГКРЧ: {} {}",
            if legal.ok { "✓" } else { "✗" },
            legal.text
        ))
        .size(12.0)
        .color(if legal.ok {
            theme::text_dim()
        } else {
            theme::error()
        }),
    );

    // в руках у певца
    ui.add_space(8.0);
    type Patch = Box<dyn FnOnce(&mut TxState)>;
    let mut patch: Option<Patch> = None;
    let mut facing: Option<f64> = None;
    egui::Frame::NONE
        .stroke(Stroke::new(1.0, theme::field_edge()))
        .corner_radius(8.0)
        .inner_margin(egui::Margin::symmetric(10, 8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(
                RichText::new("В руках у певца (этого на приборе нет)")
                    .size(11.0)
                    .color(theme::text_dim()),
            );
            ui.spacing_mut().slider_width = (ui.available_width() - 150.0).max(80.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new("Батарея").size(12.0));
                let mut b = (tx.battery * 100.0).round();
                if ui
                    .add(
                        egui::Slider::new(&mut b, 0.0..=100.0)
                            .step_by(1.0)
                            .show_value(false),
                    )
                    .changed()
                {
                    patch = Some(Box::new(move |t: &mut TxState| t.battery = b / 100.0));
                }
                ui.label(RichText::new(format!("{} %", b as i64)).size(12.0));
                if tx.battery < 0.9 && ui.link(RichText::new("свежие").size(12.0)).clicked() {
                    patch = Some(Box::new(|t: &mut TxState| t.battery = 1.0));
                }
            });
            ui.horizontal(|ui| {
                ui.label(RichText::new("Наклон микрофона").size(12.0));
                let mut tilt = tx.tilt_deg;
                if ui
                    .add(
                        egui::Slider::new(&mut tilt, 0.0..=90.0)
                            .step_by(5.0)
                            .show_value(false),
                    )
                    .changed()
                {
                    patch = Some(Box::new(move |t: &mut TxState| t.tilt_deg = tilt));
                }
                ui.label(RichText::new(format!("{}°", tilt as i64)).size(12.0));
            });
            let mut grip = tx.grip_on_antenna.unwrap_or(false);
            if ui
                .checkbox(
                    &mut grip,
                    RichText::new("держит за низ корпуса — ладонь на антенне").size(12.0),
                )
                .changed()
            {
                patch = Some(Box::new(move |t: &mut TxState| t.grip_on_antenna = Some(grip)));
            }
            let perf = bench.scene.performers.iter().find(|p| p.id == tx.performer);
            let now = perf.map_or(90.0, |p| p.facing_deg.round());
            let mut options: Vec<(f64, String)> = vec![
                (90.0, "в зал".into()),
                (0.0, "вправо (вдоль сцены)".into()),
                (180.0, "влево (вдоль сцены)".into()),
                (270.0, "спиной к залу".into()),
            ];
            if !options.iter().any(|(d, _)| *d == now) {
                options.push((now, format!("повёрнут на плане ({}°)", now as i64)));
            }
            ui.horizontal(|ui| {
                ui.label(RichText::new("Смотрит").size(12.0));
                let shown = options
                    .iter()
                    .find(|(d, _)| *d == now)
                    .map(|(_, t)| t.clone())
                    .unwrap_or_default();
                egui::ComboBox::from_id_salt(("rf-facing", &tx.id))
                    .selected_text(shown)
                    .show_ui(ui, |ui| {
                        for (deg, text) in &options {
                            if ui.selectable_label(*deg == now, text).clicked() && *deg != now {
                                facing = Some(*deg);
                            }
                        }
                    });
            });
        });

    // всё, что нажали, — в площадку
    if let Some(on) = power {
        bench.tx_power(&tx.id, on);
    }
    for key in keys {
        bench.tx_key(&tx.id, key);
    }
    if mute_toggle {
        if let Some(t) = bench.scene.txs.iter_mut().find(|t| t.id == tx.id) {
            t.mute_switch = !t.mute_switch;
        }
        bench.touched();
    }
    if let Some(f) = patch {
        if let Some(t) = bench.scene.txs.iter_mut().find(|t| t.id == tx.id) {
            f(t);
        }
        bench.touched();
    }
    if let Some(deg) = facing {
        if let Some(p) = bench.scene.performers.iter_mut().find(|p| p.id == tx.performer) {
            p.facing_deg = deg;
        }
        bench.touched();
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_tx_lcd(
    ui: &Ui,
    painter: &egui::Painter,
    lcd: Rect,
    tx: &TxState,
    nav: &mixpilot_rf::g3::Nav<TxState>,
    menu: Option<&MenuText>,
    af: f64,
    peak: bool,
) {
    paint::lcd(painter, lcd, tx.on);
    if !tx.on {
        return;
    }
    let ink = ink(tx.lcd_contrast);
    let off = paint::blink_off(ui);
    let painter = painter.with_clip_rect(lcd);
    let main = lcd.shrink2(Vec2::new(6.0, 4.0));
    let top_y = main.top() + 7.0;
    let mid_y = main.center().y;
    let bottom_y = main.bottom() - 6.0;
    if let Some(flash) = &nav.flash {
        paint::lcd_text(
            &painter,
            Pos2::new(main.left(), mid_y),
            Align2::LEFT_CENTER,
            flash,
            17.0,
            ink,
        );
    } else if let Some(m) = menu {
        paint::lcd_text(
            &painter,
            Pos2::new(main.left(), top_y),
            Align2::LEFT_CENTER,
            m.label,
            11.0,
            ink,
        );
        let size = if m.value.chars().count() > 8 { 15.0 } else { 21.0 };
        menu_value(&painter, Pos2::new(main.left(), mid_y), m, size, ink, off);
        if let Some(sub) = &m.sub {
            paint::lcd_text(
                &painter,
                Pos2::new(main.left(), bottom_y),
                Align2::LEFT_CENTER,
                sub,
                11.0,
                ink,
            );
        }
    } else {
        paint::battery(
            &painter,
            Pos2::new(main.left() + 25.0, top_y),
            Some(battery_bars(tx.battery)),
            ink,
            tx.battery < 0.1 && off,
        );
        let mut x = main.right();
        let muted = tx.mute_switch && tx.mute_mode != MuteMode::Off;
        if muted {
            x -= paint::lcd_badge(&painter, Pos2::new(x, top_y), "MUTE", ink, true) + 4.0;
        }
        if tx.auto_lock {
            x -= paint::lock(&painter, Pos2::new(x, top_y), ink) + 4.0;
        }
        if tx.pilot {
            paint::lcd_badge(&painter, Pos2::new(x, top_y), "P", ink, false);
        }
        let big = match tx.display {
            TxDisplay::Name => {
                let n = tx.lcd_name.trim();
                if n.is_empty() {
                    "—".to_string()
                } else {
                    n.to_string()
                }
            }
            TxDisplay::Channel => preset_label(tx.preset),
            TxDisplay::Freq => format!("{:.3}", tx.freq_mhz),
        };
        paint::lcd_text(
            &painter,
            Pos2::new(main.left(), mid_y),
            Align2::LEFT_CENTER,
            &big,
            21.0,
            ink,
        );
        let w = paint::seg_row(
            &painter,
            Pos2::new(main.left(), bottom_y),
            |k| af >= AF_STEPS[k],
            8,
            ink,
        );
        paint::lcd_text(
            &painter,
            Pos2::new(main.left() + w + 3.0, bottom_y),
            Align2::LEFT_CENTER,
            "PK",
            9.0,
            if peak { ink } else { paint::faint(ink, 0.12) },
        );
    }
}
