//! Экран тренажёра «Радиосистемы»: шапка (начать заново, площадка, звук), вступление, рэк баз,
//! передатчик в руках, план зала, пульт, проверка настройки и что видит база. Раскладка как у
//! страницы тренажёра: в широком окне три колонки, в среднем две, в узком одна.

use super::devices::{self, color};
use super::{desk, plan, Bench, Call, Focus, PackState, SoundState, Trainer};
use crate::app::{Action, StudentApp};
use egui::text::LayoutJob;
use egui::{Align, Color32, FontId, Id, Layout, Margin, RichText, Sense, Stroke, TextFormat, Ui, Vec2};
use mixpilot_rf::g3::{preset_label, Key};
use mixpilot_rf::model::{meter_dbuv, tx_on_air, AudioState, MuteWhy};
use mixpilot_rf::pack::Start;
use mixpilot_rf::practice::{audio_text, TaskStatus};
use mixpilot_rf::units::{fmt_dbm, fmt_mhz, fmt_mhz_unit, js_round, num, sgn};
use mixpilot_ui::theme;
use std::time::Duration;

/// Пока тренажёр на экране, окно перерисовывается так часто: индикаторы живут.
const FRAME: Duration = Duration::from_millis(33);
/// Промежуток между частями экрана.
const GAP: f32 = 14.0;
/// Ширина колонки «В руках».
const HAND: f32 = 320.0;
/// Окно шире этого — три колонки, уже `NARROW` — одна.
const WIDE: f32 = 1500.0;
const NARROW: f32 = 1100.0;

/// Тренажёр на экране окна.
pub(crate) fn screen(app: &mut StudentApp, ui: &mut Ui, actions: &mut Vec<Action>) {
    let connected = app.connected;
    let student = app
        .status
        .as_ref()
        .and_then(|s| s.signed_in())
        .map(|p| p.display_name.clone());
    let Some(trainer) = app.rf.as_mut() else {
        return;
    };
    trainer.tick();
    ui.ctx().request_repaint_after(FRAME);
    let window = ui.available_width();
    if let Some(bench) = &mut trainer.bench {
        keys(ui, bench);
    }
    top(ui, trainer, connected, student.as_deref(), actions);
    // вступление — к приборам: пока площадок нет, рассказывать не о чем
    if trainer.intro && trainer.bench.is_some() {
        intro(ui, trainer);
    }
    if let Some(bench) = &mut trainer.bench {
        confirm(ui, bench, trainer_pack_name(&trainer.pack, bench), actions);
    }
    match &trainer.pack {
        PackState::Waiting => {
            ui.add_space(40.0);
            ui.vertical_centered(|ui| {
                ui.spinner();
                ui.label(
                    RichText::new("Жду площадки тренажёра от программы MixPilot…").color(theme::text_dim()),
                );
            });
        }
        PackState::Failed(why) => failed(ui, why, connected, actions),
        PackState::Ready(_) => {
            let Some(bench) = &mut trainer.bench else {
                return;
            };
            egui::ScrollArea::vertical()
                .id_salt("rf-body")
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    egui::Frame::NONE
                        .inner_margin(Margin {
                            left: 16,
                            right: 16,
                            top: 14,
                            bottom: 24,
                        })
                        .show(ui, |ui| grid(ui, bench, window));
                });
            sync_dialog(ui, bench);
        }
    }
}

/// Название площадки, на которую хотят перейти, — для вопроса «начать заново?».
fn trainer_pack_name(pack: &PackState, bench: &Bench) -> Option<String> {
    let (_, venue) = bench.confirm.as_ref()?;
    match pack {
        PackState::Ready(pack) => pack.venues().find(|v| v.id == *venue).map(|v| v.name.clone()),
        _ => None,
    }
}

/// Клавиши идут в прибор, по которому щёлкнули: ← → — ручка базы (▼ ▲ передатчика), Enter — SET,
/// Esc — ESC. Щелчок мимо приборов отпускает клавиатуру, как у страницы.
fn keys(ui: &mut Ui, bench: &mut Bench) {
    if ui.input(|i| i.pointer.primary_pressed()) {
        bench.focus = None;
    }
    if bench.sync_for.is_some() || ui.ctx().text_edit_focused() {
        return;
    }
    let Some(focus) = bench.focus.clone() else {
        return;
    };
    let table = [
        (egui::Key::ArrowRight, Key::Up),
        (egui::Key::ArrowUp, Key::Up),
        (egui::Key::ArrowLeft, Key::Down),
        (egui::Key::ArrowDown, Key::Down),
        (egui::Key::Enter, Key::Set),
        (egui::Key::Space, Key::Set),
        (egui::Key::Escape, Key::Esc),
        (egui::Key::Backspace, Key::Esc),
    ];
    let mut pressed = Vec::new();
    ui.input_mut(|i| {
        for (key, what) in table {
            while i.consume_key(egui::Modifiers::NONE, key) {
                pressed.push(what);
            }
        }
    });
    for key in pressed {
        match &focus {
            Focus::Rx(id) => bench.rx_key(id, key),
            Focus::Tx => {
                let id = bench.hand_tx.clone();
                bench.tx_key(&id, key);
            }
        }
    }
}

/// Шапка: назад в MixPilot, название и площадка, кто занимается и связь — одной строкой; второй —
/// начать заново и звук. Вторая строка переносится целыми кнопками, если окно узкое.
fn top(
    ui: &mut Ui,
    trainer: &mut Trainer,
    connected: bool,
    student: Option<&str>,
    actions: &mut Vec<Action>,
) {
    theme::tile_frame()
        .inner_margin(Margin::symmetric(16, 10))
        .outer_margin(Margin {
            left: 16,
            right: 16,
            top: 10,
            bottom: 2,
        })
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            // название, приборы и площадка — одной строкой: рэку и пульту под шапкой нужна высота
            let venue = trainer.bench.as_ref().map(|b| b.scene.venue.name.clone());
            let mut sub = "Sennheiser ew 500 G3 · диапазон B (626–668 МГц)".to_string();
            if let Some(venue) = venue {
                sub.push_str(&format!(" · {venue}"));
            }
            let mut close = false;
            egui::containers::Sides::new()
                .height(24.0)
                .shrink_left()
                .truncate()
                .show(
                    ui,
                    |ui| {
                        ui.spacing_mut().item_spacing.x = 14.0;
                        close = ui
                            .link(RichText::new("← MixPilot").size(14.0).color(theme::accent()))
                            .on_hover_text("на первый экран MixPilot")
                            .clicked();
                        ui.label(RichText::new("Радиосистемы").font(theme::strong(16.0)));
                        ui.label(RichText::new(sub).size(12.0).color(theme::text_dim()));
                    },
                    |ui| {
                        ui.spacing_mut().item_spacing.x = 10.0;
                        link_dot(ui, connected);
                        if let Some(name) = student {
                            ui.add(
                                egui::Label::new(RichText::new(name).size(12.0).color(theme::text_dim()))
                                    .truncate(),
                            )
                            .on_hover_text("ученик вошёл через MChat; сменить — на первом экране MixPilot");
                        }
                    },
                );
            if close {
                actions.push(Action::Rf(Call::Close));
            }
            if trainer.bench.is_some() {
                ui.add_space(6.0);
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = Vec2::new(6.0, 6.0);
                    restart_choice(ui, trainer);
                    ui.add_space(18.0);
                    sound(ui, trainer, actions);
                });
            }
        });
}

/// Кружок связи с программой MixPilot: зелёный — есть, красный — нет.
fn link_dot(ui: &mut Ui, connected: bool) {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(12.0), Sense::hover());
    ui.painter().circle_filled(
        rect.center(),
        5.0,
        if connected { theme::ok() } else { theme::error() },
    );
    let text = if connected {
        "связь с программой MixPilot есть"
    } else {
        "нет связи с программой MixPilot"
    };
    response.widget_info(|| egui::WidgetInfo::labeled(egui::accesskit::Role::Image, true, text));
    response.on_hover_text(text);
}

/// «Начать заново»: из коробки, готовый комплект, другая площадка — с вопросом, раз всё сбросится.
fn restart_choice(ui: &mut Ui, trainer: &mut Trainer) {
    let Some(pack) = trainer.pack() else {
        return;
    };
    let venues: Vec<(String, String)> = pack.venues().map(|v| (v.id.clone(), v.name.clone())).collect();
    let Some(bench) = trainer.bench.as_mut() else {
        return;
    };
    {
        ui.label(
            RichText::new("Начать заново:")
                .size(12.0)
                .color(theme::text_dim()),
        );
        let venue = bench.scene.venue.id.clone();
        for (start, name, tip) in [
            (
                Start::Factory,
                "Из коробки",
                "все приборы после сброса: всё на ячейке 1.01, squelch 5, pilot выключен — настраивать с нуля",
            ),
            (
                Start::Ready,
                "Готовый комплект",
                "всё настроено как надо — можно ломать и смотреть, что будет",
            ),
        ] {
            let on = bench.start == start;
            let button = egui::Button::new(RichText::new(name).size(13.0))
                .selected(on)
                .stroke(if on {
                    Stroke::new(1.0, theme::accent())
                } else {
                    Stroke::new(1.0, theme::field_edge())
                });
            if ui.add(button).on_hover_text(tip).clicked() {
                bench.confirm = Some((start, venue.clone()));
            }
        }
        if venues.len() > 1 {
            let shown = venues
                .iter()
                .find(|(id, _)| *id == venue)
                .map(|(_, name)| name.clone())
                .unwrap_or_default();
            egui::ComboBox::from_id_salt("rf-venue")
                .selected_text(RichText::new(shown).size(13.0))
                .show_ui(ui, |ui| {
                    for (id, name) in &venues {
                        if ui.selectable_label(*id == venue, name).clicked() && *id != venue {
                            bench.confirm = Some((bench.start, id.clone()));
                        }
                    }
                })
                .response
                .on_hover_text("площадка");
        }
    }
}

/// «▶ Звук» и что поёт.
fn sound(ui: &mut Ui, trainer: &mut Trainer, actions: &mut Vec<Action>) {
    {
        let size = Vec2::new(104.0, 28.0);
        match trainer.sound.state {
            SoundState::On => {
                if ui
                    .add(egui::Button::new(RichText::new("■ Звук").strong()).min_size(size))
                    .clicked()
                {
                    actions.push(Action::Rf(Call::Sound(false)));
                }
            }
            SoundState::Loading { done, total } => {
                let text = if total > 0 {
                    format!("Загружаю… {done}/{total}")
                } else {
                    "Загружаю…".to_string()
                };
                ui.add_enabled(false, egui::Button::new(text).min_size(size));
            }
            SoundState::Off => {
                let ready = trainer.bench.is_some();
                if ui
                    .add_enabled(
                        ready,
                        theme::primary_button(RichText::new("▶ Звук").strong()).min_size(size),
                    )
                    .clicked()
                {
                    actions.push(Action::Rf(Call::Sound(true)));
                }
            }
        }
        match &trainer.sound.error {
            Some(error) => {
                ui.add(egui::Label::new(RichText::new(error).size(12.0).color(theme::error())).wrap());
            }
            None => {
                let (note, detail) = sound_note(trainer);
                let response =
                    ui.add(egui::Label::new(RichText::new(note).size(12.0).color(theme::text_dim())).wrap());
                let device = trainer.sound.device().map(|(name, rate, why)| match why {
                    Some(why) => format!("звук: {name}, {rate} Гц ({why})"),
                    None => format!("звук: {name}, {rate} Гц"),
                });
                let tip: Vec<String> = [detail, device].into_iter().flatten().collect();
                if !tip.is_empty() {
                    response.on_hover_text(tip.join("\n"));
                }
            }
        }
    }
}

/// Что поёт: записи урока или синтезатор, и почему синтезатор.
fn sound_note(trainer: &Trainer) -> (String, Option<String>) {
    let song = trainer.pack().and_then(|p| p.song.clone());
    let span = |s: &mixpilot_rf::pack::Song| format!("{}–{}", mmss(s.from_s), mmss(s.to_s));
    let voices = trainer.bench.as_ref().map_or(0, |b| b.scene.txs.len());
    match (trainer.sound.synth, song) {
        (None, Some(s)) => (
            format!("поют все певцы — «{}», {} по кругу", s.title, span(&s)),
            None,
        ),
        (None, None) => ("записи для тренажёра нет — поёт синтезатор".into(), None),
        (Some(0), Some(s)) => (format!("записи «{}», {} по кругу", s.title, span(&s)), None),
        (Some(n), Some(s)) if n >= voices => (
            format!("записей «{}» нет — поёт синтезатор", s.title),
            trainer.sound.detail.clone(),
        ),
        (Some(_), Some(_)) => ("часть голосов — синтезатор".into(), trainer.sound.detail.clone()),
        (Some(_), None) => ("записи для тренажёра нет — поёт синтезатор".into(), None),
    }
}

/// 95 → «1:35».
fn mmss(s: f64) -> String {
    let s = s.max(0.0).round() as i64;
    format!("{}:{:02}", s / 60, s % 60)
}

/// Как заниматься: пока ученик не нажал «Понятно».
fn intro(ui: &mut Ui, trainer: &mut Trainer) {
    let mut hide = false;
    theme::notice_frame(theme::info_fill(), theme::info_edge())
        .inner_margin(Margin::symmetric(16, 10))
        .outer_margin(Margin {
            left: 16,
            right: 16,
            top: 8,
            bottom: 0,
        })
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_top(|ui| {
                let width = (ui.available_width() - 110.0).max(200.0);
                ui.allocate_ui_with_layout(Vec2::new(width, 0.0), Layout::top_down(Align::Min), |ui| {
                    let mut job = LayoutJob::default();
                    job.append("Как заниматься. ", 0.0, TextFormat::simple(theme::strong(14.0), theme::text()));
                    job.append(
                        "Это ваши ew 500 G3 в зале. «Из коробки» — все приборы после сброса: одна частота на всех, \
                         squelch 5, pilot выключен, поэтому базы слышат чужие передатчики. Настройте комплект по \
                         пунктам «Проверки настройки» внизу — они идут в том порядке, в каком это делают на \
                         площадке. Кнопки баз и передатчика работают как на приборах; включите «▶ Звук», чтобы \
                         слышать, что получилось. Антенны и певцов на плане зала можно двигать. «Готовый \
                         комплект» — всё уже настроено: можно ломать и слушать, что будет.",
                        0.0,
                        TextFormat::simple(FontId::proportional(14.0), theme::text()),
                    );
                    job.wrap.max_width = width;
                    ui.add(egui::Label::new(job).wrap());
                });
                if ui.button("Понятно").clicked() {
                    hide = true;
                }
            });
        });
    if hide {
        trainer.hide_intro();
    }
}

/// «Начать заново …? Текущие настройки приборов сбросятся.»
fn confirm(ui: &mut Ui, bench: &mut Bench, venue_name: Option<String>, actions: &mut Vec<Action>) {
    let Some((start, venue)) = bench.confirm.clone() else {
        return;
    };
    let what = match start {
        Start::Ready => "Готовый комплект",
        Start::Factory => "Из коробки",
    };
    let venue_name = venue_name.unwrap_or_else(|| bench.scene.venue.name.clone());
    theme::notice_frame(theme::warn_fill(), theme::warn_edge())
        .inner_margin(Margin::symmetric(16, 8))
        .outer_margin(Margin {
            left: 16,
            right: 16,
            top: 8,
            bottom: 0,
        })
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 10.0;
                ui.label(
                    RichText::new(format!(
                        "Начать заново «{what}» — {venue_name}? Текущие настройки приборов сбросятся."
                    ))
                    .size(14.0),
                );
                if ui.add(theme::primary_button("Да, начать")).clicked() {
                    bench.confirm = None;
                    actions.push(Action::Rf(Call::Restart(start, venue.clone())));
                }
                if ui.button("Нет").clicked() {
                    bench.confirm = None;
                }
            });
        });
}

/// Площадки не пришли: старая программа MixPilot или она остановилась.
fn failed(ui: &mut Ui, why: &str, connected: bool, actions: &mut Vec<Action>) {
    ui.add_space(30.0);
    crate::screens::centered(ui, 560.0, |ui| {
        ui.label(RichText::new("Тренажёр не открылся").font(theme::strong(17.0)));
        ui.add_space(6.0);
        ui.add(
            egui::Label::new(
                RichText::new(format!(
                    "Программа MixPilot не прислала окну площадки тренажёра: {why}. Тренажёр можно открыть на \
                     странице в браузере."
                ))
                .color(theme::text_dim()),
            )
            .wrap(),
        );
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            if ui
                .add_enabled(connected, egui::Button::new("Открыть в браузере"))
                .clicked()
            {
                actions.push(Action::Open("/rf".into()));
            }
            if ui
                .add_enabled(connected, egui::Button::new("Попробовать ещё раз"))
                .clicked()
            {
                actions.push(Action::Rf(Call::Open));
            }
        });
    });
}

/// Часть экрана в рамке, с заголовком и пояснением к нему.
fn section(ui: &mut Ui, title: &str, note: Option<&str>, add: impl FnOnce(&mut Ui)) {
    theme::tile_frame()
        .inner_margin(Margin::symmetric(14, 12))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            let mut job = LayoutJob::default();
            job.append(title, 0.0, TextFormat::simple(theme::strong(15.0), theme::text()));
            if let Some(note) = note {
                job.append(
                    &format!(" {note}"),
                    0.0,
                    TextFormat::simple(FontId::proportional(12.0), theme::text_dim()),
                );
            }
            job.wrap.max_width = ui.available_width();
            ui.add(egui::Label::new(job).wrap());
            ui.add_space(4.0);
            add(ui);
        });
}

/// Колонки заданной ширины рядом, каждая сверху вниз.
fn columns(ui: &mut Ui, widths: &[f32], mut add: impl FnMut(usize, &mut Ui)) {
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = GAP;
        for (k, &w) in widths.iter().enumerate() {
            ui.allocate_ui_with_layout(Vec2::new(w, 0.0), Layout::top_down(Align::Min), |ui| {
                ui.set_width(w);
                add(k, ui);
            });
        }
    });
}

/// Раскладка частей экрана по ширине окна.
fn grid(ui: &mut Ui, bench: &mut Bench, window: f32) {
    let w = ui.available_width();
    if window > WIDE {
        let hall = 560f32.min((w - HAND - 2.0 * GAP) / 2.0).max(400.0);
        let left = (w - HAND - hall - 2.0 * GAP).max(200.0);
        columns(ui, &[left, HAND, hall], |k, ui| match k {
            0 => {
                rack(ui, bench);
                ui.add_space(GAP);
                console(ui, bench);
            }
            1 => hand(ui, bench),
            _ => hall_part(ui, bench),
        });
        ui.add_space(GAP);
        columns(ui, &[left + GAP + HAND, hall], |k, ui| match k {
            0 => tasks(ui, bench),
            _ => diag(ui, bench),
        });
    } else if window > NARROW {
        let left = (w - HAND - GAP).max(200.0);
        columns(ui, &[left, HAND], |k, ui| match k {
            0 => {
                rack(ui, bench);
                ui.add_space(GAP);
                console(ui, bench);
            }
            _ => hand(ui, bench),
        });
        ui.add_space(GAP);
        columns(ui, &[left, HAND], |k, ui| match k {
            0 => hall_part(ui, bench),
            _ => diag(ui, bench),
        });
        ui.add_space(GAP);
        tasks(ui, bench);
    } else {
        rack(ui, bench);
        ui.add_space(GAP);
        hand(ui, bench);
        ui.add_space(GAP);
        console(ui, bench);
        ui.add_space(GAP);
        hall_part(ui, bench);
        ui.add_space(GAP);
        diag(ui, bench);
        ui.add_space(GAP);
        tasks(ui, bench);
    }
}

/// «одна база», «четыре базы», «шесть баз».
fn bases(n: usize) -> String {
    match n {
        1 => "одна база".into(),
        2 => "две базы".into(),
        3 => "три базы".into(),
        4 => "четыре базы".into(),
        _ => format!("{n} баз"),
    }
}

/// Рэк: базы по две в ряд, если помещаются.
fn rack(ui: &mut Ui, bench: &mut Bench) {
    let n = bench.scene.receivers.len();
    section(
        ui,
        &format!("Рэк: {} EM 500 G3", bases(n)),
        Some(
            "— нажмите на базу, чтобы работать с ней с клавиатуры (← → ручка, Enter — SET, Esc — ESC). \
             Ручка: нажать — меню, крутить — экраны (параметры, группа и канал, Soundcheck).",
        ),
        |ui| {
            let w = ui.available_width();
            let per_row = (((w + 12.0) / (430.0 + 12.0)).floor() as usize).clamp(1, n.max(1));
            let cw = (w - 12.0 * (per_row - 1) as f32) / per_row as f32;
            let all: Vec<usize> = (0..n).collect();
            for (r, row) in all.chunks(per_row).enumerate() {
                if r > 0 {
                    ui.add_space(12.0);
                }
                // строки над базами ряда — одной высоты: базы стоят вровень
                let id = ui.scope_id().with(("rf-caption", r));
                let tallest: f32 = ui.data(|d| d.get_temp(id)).unwrap_or(0.0);
                let mut needed = 0.0_f32;
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = 12.0;
                    for &i in row {
                        ui.allocate_ui_with_layout(Vec2::new(cw, 0.0), Layout::top_down(Align::Min), |ui| {
                            ui.set_width(cw);
                            needed = needed.max(devices::receiver(ui, bench, i, tallest));
                        });
                    }
                });
                if (needed - tallest).abs() > 0.5 {
                    ui.data_mut(|d| d.insert_temp(id, needed));
                    ui.ctx().request_repaint();
                }
            }
        },
    );
}

fn hand(ui: &mut Ui, bench: &mut Bench) {
    section(ui, "В руках", None, |ui| devices::hand(ui, bench));
}

fn hall_part(ui: &mut Ui, bench: &mut Bench) {
    section(ui, "Зал: антенны и певцы", None, |ui| {
        plan::hall(ui, bench)
    });
}

fn console(ui: &mut Ui, bench: &mut Bench) {
    let n = bench.scene.receivers.len();
    let inputs = if n > 1 {
        format!("входы 5–{}", n + 4)
    } else {
        "вход 5".to_string()
    };
    section(
        ui,
        "Пульт",
        Some(&format!("— {inputs}, зона пиков −18…−6 dBFS")),
        |ui| desk::console(ui, bench),
    );
}

/// Проверка настройки: пункты по порядку, как настраивают на площадке.
fn tasks(ui: &mut Ui, bench: &mut Bench) {
    let done = bench.tasks.iter().filter(|t| t.status == TaskStatus::Ok).count();
    let note = format!(
        "— {done} из {}, по порядку, как настраивают на площадке",
        bench.tasks.len()
    );
    section(ui, "Проверка настройки", Some(&note), |ui| {
        let w = ui.available_width();
        let per_row = (((w + 14.0) / (320.0 + 14.0)).floor() as usize).max(1);
        let cw = (w - 14.0 * (per_row - 1) as f32) / per_row as f32;
        let tasks = bench.tasks.clone();
        let mut toggled = None;
        for (r, row) in tasks.chunks(per_row).enumerate() {
            if r > 0 {
                ui.add_space(6.0);
            }
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 14.0;
                for t in row {
                    ui.allocate_ui_with_layout(Vec2::new(cw, 0.0), Layout::top_down(Align::Min), |ui| {
                        ui.set_width(cw);
                        if task_card(ui, t, bench.open_task == Some(t.id)) {
                            toggled = Some(t.id);
                        }
                    });
                }
            });
        }
        if let Some(id) = toggled {
            bench.open_task = if bench.open_task == Some(id) {
                None
            } else {
                Some(id)
            };
        }
    });
}

/// Пункт проверки; щелчок — раскрыть, как и зачем это делают. Щёлкнули ли.
fn task_card(ui: &mut Ui, t: &mixpilot_rf::practice::PracticeTask, open: bool) -> bool {
    let (mark, mark_color) = match t.status {
        TaskStatus::Ok => ("✓", theme::ok()),
        TaskStatus::Warn => ("!", theme::warning()),
        TaskStatus::Todo => ("○", theme::text_dim()),
    };
    let shown = egui::Frame::NONE
        .fill(theme::window())
        .stroke(Stroke::new(1.0, theme::border()))
        .corner_radius(theme::RADIUS)
        .inner_margin(Margin::symmetric(10, 8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                ui.allocate_ui_with_layout(Vec2::new(18.0, 18.0), Layout::top_down(Align::Center), |ui| {
                    ui.add(
                        egui::Label::new(RichText::new(mark).font(theme::strong(13.0)).color(mark_color))
                            .selectable(false),
                    );
                });
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 3.0;
                    ui.add(
                        egui::Label::new(RichText::new(t.title).font(theme::strong(13.0)))
                            .wrap()
                            .selectable(false),
                    );
                    if (open || t.status != TaskStatus::Ok) && !t.issues.is_empty() {
                        let limit = if open { 20 } else { 2 };
                        for issue in t.issues.iter().take(limit) {
                            ui.add(
                                egui::Label::new(
                                    RichText::new(format!("• {issue}"))
                                        .size(12.0)
                                        .color(theme::text()),
                                )
                                .wrap()
                                .selectable(false),
                            );
                        }
                        if !open && t.issues.len() > 2 {
                            ui.add(
                                egui::Label::new(
                                    RichText::new(format!("…ещё {}", t.issues.len() - 2))
                                        .size(12.0)
                                        .color(theme::text_dim()),
                                )
                                .selectable(false),
                            );
                        }
                    }
                    if open {
                        ui.add(
                            egui::Label::new(RichText::new(t.why).size(12.0).color(theme::text_dim()))
                                .wrap()
                                .selectable(false),
                        );
                    }
                });
            });
        });
    let rect = shown.response.rect;
    if t.status == TaskStatus::Todo {
        ui.painter().rect_filled(
            egui::Rect::from_min_size(rect.min, Vec2::new(3.0, rect.height())),
            egui::CornerRadius {
                nw: 6,
                sw: 6,
                ne: 0,
                se: 0,
            },
            theme::warning(),
        );
    }
    let response = ui.interact(rect, ui.make_persistent_id(("rf-task", t.id)), Sense::click());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::accesskit::Role::Button, true, t.title));
    response.clicked()
}

/// Что видит база, с которой работают: кого слышит, уровни на антеннах, порог, pilot, помехи.
fn diag(ui: &mut Ui, bench: &mut Bench) {
    let idx = bench
        .scene
        .receivers
        .iter()
        .position(|r| r.id == bench.active_rx)
        .unwrap_or(0);
    section(
        ui,
        &format!("Что видит база {}", idx + 1),
        None,
        |ui| {
            let Some(res) = bench.sim.as_ref().and_then(|s| s.receivers.get(idx)) else {
                return;
            };
            let rx = &bench.scene.receivers[idx];
            let heard = res
                .tx
                .as_ref()
                .and_then(|id| bench.scene.txs.iter().find(|t| t.id == *id));
            let mine = bench.scene.txs.get(idx);
            let why = match res.mute {
                Some(MuteWhy::Squelch) if res.tx.is_some() => Some("сигнал ниже порога squelch"),
                Some(MuteWhy::Squelch) => Some("нет передатчика, шум ниже порога — так и надо"),
                Some(MuteWhy::Pilot) => Some("нет pilot-тона от передатчика"),
                Some(MuteWhy::TxMute) => Some("на передатчике нажат MUTE"),
                None => None,
            };
            let plain = |size: f32, c: Color32| TextFormat::simple(FontId::proportional(size), c);
            let bold = |size: f32, c: Color32| TextFormat::simple(theme::strong(size), c);
            let mut job = LayoutJob::default();
            job.append("Слышит: ", 0.0, plain(13.0, theme::text()));
            match heard {
                Some(t) => {
                    let own = mine.is_some_and(|m| m.id == t.id);
                    let text = if own {
                        t.name.clone()
                    } else {
                        format!("{} — чужой!", t.name)
                    };
                    job.append(
                        &text,
                        0.0,
                        bold(13.0, if own { theme::text() } else { theme::error() }),
                    );
                }
                None => job.append("никого", 0.0, plain(13.0, theme::text_dim())),
            }
            job.append(" · звук: ", 0.0, plain(13.0, theme::text()));
            let audio = match res.audio {
                AudioState::Clean => theme::ok(),
                AudioState::Muted => theme::text(),
                _ => theme::warning(),
            };
            job.append(audio_text(res.audio), 0.0, bold(13.0, audio));
            if let Some(why) = why {
                job.append(&format!(" ({why})"), 0.0, plain(13.0, theme::text_dim()));
            }
            job.wrap.max_width = ui.available_width();
            ui.add(egui::Label::new(job).wrap());

            let dbuv = |dbm: f64| {
                if dbm.is_finite() {
                    format!("{} дБмкВ", num(js_round(meter_dbuv(dbm))))
                } else {
                    "—".into()
                }
            };
            egui::Grid::new("rf-diag-table")
                .num_columns(4)
                .spacing(Vec2::new(14.0, 3.0))
                .show(ui, |ui| {
                    let branches = std::iter::once((mixpilot_rf::model::Ab::A, &res.a))
                        .chain(res.b.as_ref().map(|b| (mixpilot_rf::model::Ab::B, b)));
                    for (which, b) in branches {
                        let sel = res.selected == which;
                        let name = format!("Антенна {}{}", b.antenna, if sel { " ◀" } else { "" });
                        ui.label(if sel {
                            RichText::new(name).size(12.0).strong()
                        } else {
                            RichText::new(name).size(12.0)
                        });
                        let c = if b.wanted_dbm > -20.0 {
                            theme::error()
                        } else if b.wanted_dbm < -60.0 {
                            theme::warning()
                        } else {
                            theme::text()
                        };
                        ui.label(RichText::new(fmt_dbm(b.wanted_dbm)).size(12.0).color(c));
                        ui.label(
                            RichText::new(dbuv(b.wanted_dbm))
                                .size(12.0)
                                .color(theme::text_dim()),
                        );
                        ui.label(
                            RichText::new(format!("шум {}", fmt_dbm(b.noise_dbm)))
                                .size(12.0)
                                .color(theme::text_dim()),
                        );
                        ui.end_row();
                    }
                });

            let mut job = LayoutJob::default();
            job.append("Сигнал над шумом (C/N): ", 0.0, plain(12.0, theme::text()));
            let cnr = if res.cnr_db.is_finite() {
                format!("{} дБ", num(js_round(res.cnr_db)))
            } else {
                "—".into()
            };
            job.append(&cnr, 0.0, bold(12.0, theme::text()));
            let squelch = rx
                .squelch_dbuv
                .map_or("выкл".to_string(), |s| format!("{} дБмкВ", num(s)));
            let pilot = match res.pilot_ok {
                None => "выкл на базе",
                Some(true) => "есть",
                Some(false) => "нет",
            };
            let mut rest = format!(
                " · squelch {squelch} — {} · pilot {pilot}",
                if res.squelch_open {
                    "открыт"
                } else {
                    "закрыт"
                }
            );
            if let Some(m) = res.modulation_db {
                rest.push_str(&format!(
                    " · пики {} дБ{}",
                    sgn(m, 0),
                    if res.peak { " (PEAK)" } else { "" }
                ));
            }
            if let (Some(c), false) = (res.console_dbfs, res.audio == AudioState::Muted) {
                rest.push_str(&format!(" · на пульте {} dBFS", sgn(c, 0)));
            }
            job.append(&rest, 0.0, plain(12.0, theme::text()));
            if res.overload {
                job.append(" · перегруз входа", 0.0, plain(12.0, theme::error()));
            }
            job.wrap.max_width = ui.available_width();
            ui.add(egui::Label::new(job).wrap());
            for i in res.interferers.iter().take(4) {
                ui.label(
                    RichText::new(format!("• {}: {}", i.label, fmt_dbm(i.dbm)))
                        .size(12.0)
                        .color(theme::warning()),
                );
            }
            let theirs = match mine {
                Some(m) if tx_on_air(m) => format!(
                    "её передатчик «{}» — {}, {} мВт",
                    m.name,
                    fmt_mhz_unit(m.freq_mhz),
                    num(m.power_mw)
                ),
                Some(m) => format!("её передатчик «{}» — не в эфире", m.name),
                None => "своего передатчика у неё нет".into(),
            };
            ui.add(
                egui::Label::new(
                    RichText::new(format!(
                        "База {} МГц ({}); {theirs}.",
                        fmt_mhz(rx.freq_mhz),
                        preset_label(rx.preset)
                    ))
                    .size(12.0)
                    .color(theme::text_dim()),
                )
                .wrap(),
            );
        },
    );
}

/// Sync: какой передатчик поднесли к базе.
fn sync_dialog(ui: &mut Ui, bench: &mut Bench) {
    let Some(rx_id) = bench.sync_for.clone() else {
        return;
    };
    let Some(n) = bench.scene.receivers.iter().position(|r| r.id == rx_id) else {
        bench.sync_for = None;
        return;
    };
    let preset = preset_label(bench.scene.receivers[n].preset);
    let txs = bench.scene.txs.clone();
    let mut chosen = None;
    let mut cancel = false;
    let modal = egui::Modal::new(Id::unique("rf-sync")).show(ui.ctx(), |ui| {
        ui.set_max_width(460.0);
        ui.label(
            RichText::new(format!("Sync: какой передатчик поднесли к базе {}?", n + 1))
                .font(theme::strong(15.0)),
        );
        ui.add(
            egui::Label::new(
                RichText::new(format!(
                    "База передаст ему частоту ({preset}), имя и pilot. Передатчик должен быть включён."
                ))
                .size(12.0)
                .color(theme::text_dim()),
            )
            .wrap(),
        );
        ui.add_space(6.0);
        for t in &txs {
            let state = if t.on {
                fmt_mhz_unit(t.freq_mhz)
            } else {
                "выключен".to_string()
            };
            let button = egui::Button::new(RichText::new(format!("     {}   ·   {state}", t.name)))
                .min_size(Vec2::new(ui.available_width(), 30.0));
            let response = ui.add(button);
            let label = format!("{} · {state}", t.name);
            response.widget_info(|| egui::WidgetInfo::labeled(egui::accesskit::Role::Button, true, &label));
            ui.painter().circle(
                egui::Pos2::new(response.rect.left() + 14.0, response.rect.center().y),
                5.0,
                color(&t.color),
                Stroke::new(1.0, Color32::from_gray(102)),
            );
            if response.clicked() {
                chosen = Some(t.id.clone());
            }
        }
        ui.add_space(4.0);
        if ui.link("отмена").clicked() {
            cancel = true;
        }
    });
    if let Some(tx) = chosen {
        bench.sync(&rx_id, &tx);
    } else if cancel || modal.should_close() {
        bench.sync_for = None;
    }
}
