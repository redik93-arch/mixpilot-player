//! Окно «Задержка записи»: измерить, на сколько записанное отстаёт от музыки, и больше об этом не
//! думать. Пока её не измеряли, программа перед записью об этом напоминает. Само измерение — в
//! `editor/delay.rs`.

use crate::editor::{rate_text, DelayState, Editor, InputState, Reminder, DELAY_RANGE};
use crate::meters::{self, Channel};
use crate::theme;
use crate::timeline::{input_field, parse_db};
use egui::{
    vec2, Align, Button, Color32, DragValue, Label, Layout, ProgressBar, RichText, Sense, TextStyle,
    TextWrapMode, Ui, Vec2, WidgetInfo, WidgetText,
};

/// Название окна и пункта меню, который его открывает.
pub const TITLE: &str = "Задержка записи";
const WIDTH: f32 = 520.0;
/// Сколько места окно оставляет над собой и под собой, вместе со своими полями и кнопками.
const AROUND: f32 = 130.0;
/// Колонка с названиями строк и колонка с номерами шагов.
const NAMES: f32 = 68.0;
const NUMBERS: f32 = 14.0;
const FIELD: f32 = 26.0;
/// Ширина напоминания.
const REMINDER: f32 = 400.0;
/// Кнопки напоминания.
const ANSWER: Vec2 = vec2(96.0, 28.0);
/// Где потом найти измерение: об этом напоминание говорит, когда его просят больше не появляться.
const LATER: &str = "Настроить её всегда можно в меню «Транспорт».";

/// Что сделать, чтобы измерение вышло точным.
const STEPS: [&str; 3] = [
    "Поднесите микрофон вплотную к колонке или к наушнику. Ещё точнее — соединить выход карты с её \
     входом кабелем.",
    "Если на карте включено прослушивание входа (кнопка MON или Direct), на это время выключите его: \
     колонка может засвистеть.",
    "Нажмите «Измерить» и четыре секунды не двигайте микрофон. Прозвучат шесть коротких щелчков.",
];

/// Миллисекунды для показа: один знак после запятой, запятая и настоящий минус.
pub fn ms_text(ms: f64) -> String {
    let rounded = (ms * 10.0).round() / 10.0;
    let sign = if rounded < 0.0 { "−" } else { "" };
    format!("{sign}{:.1} мс", rounded.abs()).replace('.', ",")
}

/// Чем кончилось измерение.
fn verdict(ms: f64) -> String {
    let much = ms_text(ms.abs());
    if ms.abs() < 1.0 {
        format!("Готово. Карта сообщает свою задержку почти точно: разница {much}, программа учтёт и её.")
    } else {
        let way = if ms > 0.0 { "позже" } else { "раньше" };
        format!(
            "Готово. Записанное приходило на {much} {way} музыки, теперь программа сама ставит его на \
             место."
        )
    }
}

/// Два самых громких канала входа: в какой включён микрофон, человек ещё мог не выбрать.
fn loudest(levels: &[Channel]) -> [Channel; 2] {
    let mut levels = levels.to_vec();
    if levels.len() > 2 {
        levels.sort_by(|a, b| b.level_db.total_cmp(&a.level_db));
    }
    let first = levels.first().copied().unwrap_or_default();
    [first, levels.get(1).copied().unwrap_or(first)]
}

/// Строка окна: название слева, остальное правее.
fn row(ui: &mut Ui, name: &str, rest: impl FnOnce(&mut Ui)) {
    ui.horizontal(|ui| {
        ui.set_min_height(FIELD);
        let label = Label::new(RichText::new(name).color(theme::text_dim()));
        ui.allocate_ui_with_layout(vec2(NAMES, FIELD), Layout::left_to_right(Align::Center), |ui| {
            ui.set_min_width(NAMES);
            ui.add(label);
        });
        rest(ui);
    });
}

fn note(ui: &mut Ui, text: &str, color: Color32) {
    ui.add(Label::new(RichText::new(text).color(color)).wrap());
}

#[derive(Default)]
pub(crate) struct DelayWindow {
    /// Число в поле поправки, пока его меняют: в программу оно идёт, когда поле отпустили.
    typed: Option<f64>,
}

/// Напоминание, что задержку ещё не измеряли. Его можно просто убрать: запись, которая ждала ответа,
/// тогда начинается, а в следующий раз оно появится снова.
fn remind(ctx: &egui::Context, editor: &mut Editor, when: Reminder) {
    let mut measure = None;
    let modal = egui::Modal::new(egui::Id::unique("delay-reminder")).show(ctx, |ui| {
        ui.set_width(REMINDER);
        ui.heading("Задержка записи не настроена");
        ui.add_space(6.0);
        let (text, then) = match when {
            Reminder::Before => (
                "Новая запись может лечь чуть позже музыки. Измерьте задержку один раз, это займёт меньше \
                 минуты.",
                Some("После «Позже» запись начнётся сразу."),
            ),
            Reminder::After => (
                "Эта запись могла лечь чуть позже музыки. Измерьте задержку один раз, это займёт меньше \
                 минуты, и следующие лягут точно.",
                None,
            ),
        };
        ui.add(Label::new(text).wrap());
        if let Some(then) = then {
            ui.add_space(4.0);
            note(ui, then, theme::text_dim());
        }
        ui.add_space(12.0);
        ui.horizontal(|ui| {
            if ui
                .add(theme::primary_button("Измерить").min_size(ANSWER))
                .clicked()
            {
                measure = Some(true);
            }
            if ui.add(Button::new("Позже").min_size(ANSWER)).clicked() {
                measure = Some(false);
            }
        });
        ui.add_space(10.0);
        let mut quiet = !editor.reminds_of_delay();
        if theme::checkbox(ui, &mut quiet, "Больше не напоминать").changed() {
            editor.remind_of_delay(!quiet);
        }
        // место под эту строку есть и без галочки: от щелчка по ней ничего не сдвигается
        let later = WidgetText::from(RichText::new(LATER).color(theme::text_dim()));
        let later = later.into_galley(ui, Some(TextWrapMode::Wrap), REMINDER, TextStyle::Body);
        if quiet {
            ui.label(later);
        } else {
            ui.allocate_space(later.size());
        }
    });
    if modal.should_close() {
        measure = measure.or(Some(false));
    }
    match measure {
        Some(true) => editor.delay_now(),
        Some(false) => editor.delay_later(),
        None => {}
    }
}

impl DelayWindow {
    /// Нарисовать окно, если его открыли, или напоминание о нём.
    pub fn show(&mut self, ctx: &egui::Context, editor: &mut Editor) {
        if let Some(when) = editor.delay_reminder() {
            remind(ctx, editor, when);
        }
        if !editor.delay_open() {
            self.typed = None;
            return;
        }
        let measuring = editor.measuring_delay();
        let mut close = false;
        let modal = egui::Modal::new(egui::Id::unique("record-delay")).show(ctx, |ui| {
            ui.set_width(WIDTH);
            ui.heading(TITLE);
            ui.add_space(6.0);
            let room = (ctx.content_rect().height() - AROUND).max(120.0);
            egui::ScrollArea::vertical().max_height(room).show(ui, |ui| {
                self.body(ui, editor);
            });
            ui.add_space(12.0);
            close = ui.button("Закрыть").clicked();
        });
        // одной рукой держат микрофон: щелчок мимо окна измерение не бросает
        let missed = measuring && modal.backdrop_response.clicked();
        if close || modal.should_close() && !missed {
            editor.close_delay();
        }
    }

    fn body(&mut self, ui: &mut Ui, editor: &mut Editor) {
        note(
            ui,
            "Звуковая карта часто сообщает компьютеру не всю свою задержку, и тогда записанное отстаёт от \
             музыки. Измерьте её один раз, и каждая новая запись будет вставать точно под музыку.",
            theme::text_dim(),
        );
        ui.add_space(8.0);
        output_row(ui, editor);
        input_row(ui, editor);
        ui.add_space(8.0);
        for (index, step) in STEPS.iter().enumerate() {
            ui.horizontal_top(|ui| {
                let number = RichText::new(format!("{}.", index + 1)).color(theme::text_dim());
                let width = ui.label(number).rect.width();
                // строки шагов начинаются друг под другом, хотя единица уже тройки
                ui.add_space((NUMBERS - width).max(0.0));
                ui.add(Label::new(*step).wrap());
            });
        }
        ui.add_space(10.0);
        measuring_row(ui, editor);
        ui.add_space(6.0);
        ui.separator();
        self.correction_row(ui, editor);
    }

    /// Поправка числом: её видно, её можно задать самому или убрать.
    fn correction_row(&mut self, ui: &mut Ui, editor: &mut Editor) {
        let known = editor.delay_correction();
        let free = editor.delay_route().is_some() && !editor.measuring_delay();
        let mut value = self.typed.or(known).unwrap_or(0.0);
        row(ui, "Поправка", |ui| {
            let field = DragValue::new(&mut value)
                .range(DELAY_RANGE)
                .speed(0.1)
                .update_while_editing(false)
                .custom_formatter(|value, _| ms_text(value))
                .custom_parser(parse_db);
            let field = ui.add_enabled(free, field).on_hover_text(
                "На сколько раньше программа ставит новые записи. Потяните в сторону или щёлкните, чтобы \
                 ввести число",
            );
            field.widget_info(|| {
                let mut info = WidgetInfo::drag_value(free, value);
                info.label = Some("Поправка задержки записи".into());
                info
            });
            if field.changed() {
                self.typed = Some(value);
            }
            if !field.dragged() && !field.has_focus() {
                if let Some(ms) = self.typed.take() {
                    editor.set_delay_correction(Some(ms));
                }
            }
            let clear = ui.add_enabled(free && known.is_some(), Button::new("Убрать"));
            if clear.clicked() {
                self.typed = None;
                editor.set_delay_correction(None);
            }
            let about = match known {
                Some(_) => "для этих выхода и входа",
                None => "эти выход и вход ещё не измеряли",
            };
            ui.label(RichText::new(about).color(theme::text_dim()));
        });
        note(
            ui,
            "Действует на новые записи, а прежние остаются на своих местах. Если смените размер буфера в \
             настройках карты, измерьте ещё раз: вместе с ним меняется и задержка.",
            theme::text_dim(),
        );
        ui.add_space(4.0);
        let mut remind = editor.reminds_of_delay();
        if theme::checkbox(
            ui,
            &mut remind,
            "Напоминать перед записью, пока задержка не измерена",
        )
        .changed()
        {
            editor.remind_of_delay(remind);
        }
    }
}

fn output_row(ui: &mut Ui, editor: &Editor) {
    let player = editor.player();
    row(ui, "Выход", |ui| {
        match (player.output_problem(), player.output_name()) {
            (None, name) => {
                let name = name.unwrap_or("звуковая карта");
                let text = format!("{name}, {}", rate_text(player.rate()));
                ui.add(Label::new(text).truncate());
            }
            (Some(_), _) => {
                let text = "Звук не идёт в карту: подключите колонки или наушники";
                ui.label(RichText::new(text).color(theme::error()));
            }
        }
    });
}

/// Вход и его уровень: видно, что микрофон включён и слышит.
fn input_row(ui: &mut Ui, editor: &mut Editor) {
    row(ui, "Вход", |ui| {
        let place = ui.allocate_space(vec2(ui.available_width(), FIELD)).1;
        let free = !editor.measuring_delay();
        input_field(ui, editor, place, "Вход для измерения".into(), free);
    });
    row(ui, "", |ui| match editor.input_state() {
        InputState::Open { rate, .. } => {
            let (place, bar) = ui.allocate_exact_size(vec2(240.0, 11.0), Sense::hover());
            meters::draw(ui.painter(), place, loudest(editor.input_levels()), false);
            bar.on_hover_text("Уровень входа: когда микрофон слышит щелчки, полоска движется");
            ui.label(RichText::new(rate_text(rate)).color(theme::text_dim()));
        }
        InputState::Closed => {}
        InputState::Opening => {
            ui.label(RichText::new("Открываю вход…").color(theme::text_dim()));
        }
        InputState::Asking => {
            let text = "macOS спрашивает, можно ли программе слушать микрофон: разрешите";
            ui.label(RichText::new(text).color(theme::warning()));
        }
        InputState::Failed(why) => note(ui, &editor.input_trouble(&why), theme::error()),
    });
}

/// Кнопка «Измерить», ход измерения и чем оно кончилось.
fn measuring_row(ui: &mut Ui, editor: &mut Editor) {
    let state = editor.delay_state();
    ui.horizontal(|ui| {
        ui.set_min_height(FIELD + 4.0);
        let part = match state {
            DelayState::Listening(part) => part,
            DelayState::Searching => 1.0,
            _ => {
                let ready = editor.delay_route().is_some();
                let text = match state {
                    DelayState::Idle => "Измерить",
                    _ => "Измерить ещё раз",
                };
                let button = theme::primary_button(text).min_size(vec2(120.0, FIELD + 4.0));
                if ui.add_enabled(ready, button).clicked() {
                    editor.measure_delay();
                }
                return;
            }
        };
        let bar = ProgressBar::new(part).desired_width(300.0).text("Слушаю щелчки…");
        ui.add(bar);
        if ui.button("Остановить").clicked() {
            editor.stop_measuring();
        }
    });
    match editor.delay_state() {
        DelayState::Done(ms) => note(ui, &verdict(ms), theme::ok()),
        DelayState::Failed(why) => note(ui, &format!("{why}."), theme::error()),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn milliseconds_are_written_for_people() {
        assert_eq!(ms_text(41.94), "41,9 мс");
        assert_eq!(ms_text(0.04), "0,0 мс");
        assert_eq!(ms_text(-0.04), "0,0 мс", "не «−0,0»");
        assert_eq!(ms_text(-3.25), "−3,3 мс");
    }

    #[test]
    fn the_verdict_says_which_way_the_sound_was_off() {
        assert!(verdict(41.94).contains("на 41,9 мс позже музыки"));
        assert!(verdict(-3.2).contains("на 3,2 мс раньше музыки"));
        assert!(verdict(0.3).contains("почти точно: разница 0,3 мс"));
        assert!(verdict(-0.3).contains("почти точно: разница 0,3 мс"));
    }

    #[test]
    fn the_bar_shows_the_channel_with_the_microphone() {
        let channel = |level_db: f32| Channel {
            level_db,
            ..Channel::default()
        };
        assert_eq!(loudest(&[]), [Channel::default(); 2]);
        assert_eq!(loudest(&[channel(-9.0)]), [channel(-9.0); 2]);
        // у стереовхода каналы на своих местах
        assert_eq!(
            loudest(&[channel(-30.0), channel(-9.0)]),
            [channel(-30.0), channel(-9.0)]
        );
        let many = [channel(-60.0), channel(-50.0), channel(-9.0), channel(-40.0)];
        assert_eq!(loudest(&many), [channel(-9.0), channel(-40.0)]);
    }
}
