//! Окно «Задержка записи»: измерить, на сколько записанное отстаёт от музыки, применить это число и
//! больше об этом не думать. Пока задержка не настроена, программа о ней напоминает: когда дорожку
//! готовят к записи и перед самой записью. Само измерение — в `editor/delay.rs`.

use crate::editor::{rate_text, DelayState, Editor, InputState, Reminder, Route, DELAY_RANGE};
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
/// Кнопка «Применить задержку»: на её же месте видно, что задержка применена.
const APPLY: Vec2 = vec2(166.0, FIELD);
/// Ширина напоминания.
const REMINDER: f32 = 400.0;
/// Кнопки напоминания.
const ANSWER: Vec2 = vec2(96.0, 28.0);
/// Где потом найти измерение: об этом напоминание говорит, когда его просят больше не появляться.
const LATER: &str = "Настроить её всегда можно в меню «Транспорт».";
/// Чья задержка, когда выход и вход — разные карты.
const PAIR: &str = "этих выхода и входа";

/// Что сделать, чтобы измерение вышло точным.
const STEPS: [&str; 3] = [
    "Поднесите микрофон вплотную к колонке или к наушнику. Ещё точнее — соединить выход карты с её \
     входом кабелем.",
    "Если на карте включено прослушивание входа (кнопка MON или Direct), на это время выключите его: \
     колонка может засвистеть.",
    "Нажмите «Измерить»: прозвучат шесть щелчков. Микрофон не двигайте.",
];

/// Миллисекунды для показа: один знак после запятой, запятая и настоящий минус.
pub fn ms_text(ms: f64) -> String {
    let rounded = (ms * 10.0).round() / 10.0;
    let sign = if rounded < 0.0 { "−" } else { "" };
    format!("{sign}{:.1} мс", rounded.abs()).replace('.', ",")
}

/// Что показало измерение.
fn verdict(ms: f64) -> String {
    let much = ms_text(ms.abs());
    if ms.abs() < 1.0 {
        format!("Измерено: карта сообщает свою задержку почти точно, разница {much}.")
    } else {
        let way = if ms > 0.0 { "позже" } else { "раньше" };
        format!("Измерено: записанное приходит на {much} {way} музыки.")
    }
}

/// Имя карты в названии её выхода или входа. Windows пишет его в скобках: «Динамики (Realtek(R)
/// Audio)», а у второй такой же карты перед именем ещё и номер: «2- USB Audio Device». На Mac
/// название — это и есть имя карты.
fn card_name(device: &str) -> &str {
    let card = device
        .split_once(" (")
        .and_then(|(_, card)| card.strip_suffix(')'))
        .unwrap_or(device);
    match card.split_once("- ") {
        Some((number, name)) if number.parse::<u32>().is_ok() => name,
        _ => card,
    }
}

/// Чья это задержка: карты, если и выход, и вход — её, а иначе этой пары. Имя карты на две строки не
/// рвётся.
pub(crate) fn owner(route: &Route) -> String {
    let card = card_name(&route.output);
    if card == card_name(&route.input) {
        card.replace(' ', "\u{a0}")
    } else {
        PAIR.into()
    }
}

/// Чья задержка не настроена. Когда у этой карты уже настроен другой вход или выход, речь только о
/// паре: сказать про всю карту «ещё не измеряли» было бы неправдой.
fn missing(editor: &Editor, route: &Route) -> String {
    let whose = owner(route);
    let mut known = editor.delay_corrections().iter();
    if known.any(|applied| owner(&applied.route) == whose) {
        PAIR.into()
    } else {
        whose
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

/// То же на месте в `lines` строк, даже если текст короче или его нет вовсе: когда он меняется,
/// кнопки вокруг него стоят, где стояли.
fn steady_note(ui: &mut Ui, lines: u8, text: &str, color: Color32) {
    ui.vertical(|ui| {
        ui.set_min_height(f32::from(lines) * ui.text_style_height(&TextStyle::Body));
        if !text.is_empty() {
            note(ui, text, color);
        }
    });
}

/// Напоминание, что задержка не настроена. Его можно просто убрать: запись, которая ждала ответа,
/// тогда начинается, а в другой раз оно появится снова.
fn remind(ctx: &egui::Context, editor: &mut Editor, when: Reminder) {
    let mut measure = None;
    let modal = egui::Modal::new(egui::Id::unique("delay-reminder")).show(ctx, |ui| {
        ui.set_width(REMINDER);
        ui.heading("Задержка записи не настроена");
        ui.add_space(6.0);
        let route = editor.reminded_route();
        let whose = route.map_or(PAIR.into(), |route| missing(editor, route));
        let (late, then) = match when {
            Reminder::Armed | Reminder::Before => (
                "записанное может лечь чуть позже музыки",
                "и будет учитывать во всех проектах",
            ),
            Reminder::After => (
                "эта запись могла лечь чуть позже музыки",
                "и следующие записи поставит точно",
            ),
        };
        ui.add(
            Label::new(format!(
                "Для {whose} задержку ещё не измеряли, и {late}. Измерьте её один раз, это займёт меньше \
                 минуты: Studio запомнит её {then}."
            ))
            .wrap(),
        );
        if when == Reminder::Before {
            ui.add_space(4.0);
            note(ui, "После «Позже» запись начнётся сразу.", theme::text_dim());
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

#[derive(Default)]
pub(crate) struct DelayWindow {
    /// Шло ли измерение в прошлом кадре: когда оно кончилось, число и его кнопка должны быть на
    /// виду.
    measuring: bool,
}

impl DelayWindow {
    /// Нарисовать окно, если его открыли, или напоминание о нём.
    pub fn show(&mut self, ctx: &egui::Context, editor: &mut Editor) {
        if let Some(when) = editor.delay_reminder() {
            remind(ctx, editor, when);
        }
        if !editor.delay_open() {
            self.measuring = false;
            return;
        }
        // с микрофоном в руке легко щёлкнуть мимо окна: ни измерение, ни число, которое ждёт кнопки,
        // от этого не пропадают
        let held = editor.measuring_delay() || editor.delay_draft().is_some();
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
            let text = match editor.delay_draft() {
                Some(_) => "Закрыть, не применяя",
                None => "Закрыть",
            };
            close = ui.button(text).clicked();
        });
        let missed = held && modal.backdrop_response.clicked();
        if close || modal.should_close() && !missed {
            editor.close_delay();
        }
    }

    fn body(&mut self, ui: &mut Ui, editor: &mut Editor) {
        note(
            ui,
            "Звуковая карта сообщает компьютеру не всю свою задержку, и записанное отстаёт от музыки. \
             Измерьте её один раз, и новые записи встанут точно.",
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
        let result = ui.scope(|ui| result_rows(ui, editor)).response;
        let measuring = editor.measuring_delay();
        if std::mem::replace(&mut self.measuring, measuring) && !measuring {
            result.scroll_to_me(None);
        }
        ui.add_space(4.0);
        let mut remind = editor.reminds_of_delay();
        if theme::checkbox(
            ui,
            &mut remind,
            "Напоминать перед записью, пока задержка не настроена",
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

/// Кнопка «Измерить», ход измерения и что оно показало.
fn measuring_row(ui: &mut Ui, editor: &mut Editor) {
    let state = editor.delay_state();
    ui.horizontal(|ui| {
        ui.set_min_height(FIELD + 4.0);
        let part = match state {
            DelayState::Listening(part) => part,
            DelayState::Searching => 1.0,
            _ => {
                let ready = editor.delay_route().is_some();
                let known = editor.delay_draft().or(editor.delay_correction()).is_some();
                let text = match state {
                    DelayState::Idle if !known => "Измерить",
                    _ => "Измерить заново",
                };
                // когда число уже есть, дальше нужна другая кнопка: та, что его применяет
                let button = if known {
                    Button::new(text)
                } else {
                    theme::primary_button(text)
                };
                let button = button.min_size(vec2(120.0, FIELD + 4.0));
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
    let (text, color) = match editor.delay_state() {
        DelayState::Done(ms) => (verdict(ms), theme::text()),
        DelayState::Failed(why) => (format!("{why}."), theme::error()),
        _ => (String::new(), theme::text()),
    };
    steady_note(ui, 1, &text, color);
}

/// Сама задержка: измеренная или набранная, кнопка, которая её применяет, и что из этого вышло.
fn result_rows(ui: &mut Ui, editor: &mut Editor) {
    let route = editor.delay_route();
    let known = editor.delay_correction();
    let draft = editor.delay_draft();
    let free = route.is_some() && !editor.measuring_delay();
    let mut value = draft.or(known).unwrap_or(0.0);
    row(ui, "Задержка", |ui| {
        let field = DragValue::new(&mut value)
            .range(DELAY_RANGE)
            .speed(0.1)
            .custom_formatter(|value, _| ms_text(value))
            .custom_parser(parse_db);
        let field = ui.add_enabled(free, field).on_hover_text(
            "На сколько раньше программа ставит новые записи. Потяните в сторону или щёлкните, чтобы ввести \
             число",
        );
        field.widget_info(|| {
            let mut info = WidgetInfo::drag_value(free, value);
            info.label = Some("Задержка записи, мс".into());
            info
        });
        if field.changed() {
            editor.set_delay_draft(value);
        }
        if known.is_some() && draft.is_none() {
            // на месте кнопки: она своё сделала
            ui.allocate_ui_with_layout(APPLY, Layout::left_to_right(Align::Center), |ui| {
                ui.set_min_width(APPLY.x);
                ui.label(RichText::new("✓ Применена").color(theme::ok()));
            });
        } else {
            let apply = theme::primary_button("Применить задержку").min_size(APPLY);
            if ui.add_enabled(free && draft.is_some(), apply).clicked() {
                editor.apply_delay();
            }
        }
        if ui
            .add_enabled(free && known.is_some(), Button::new("Убрать"))
            .clicked()
        {
            editor.clear_delay();
        }
    });
    let (text, color) = match (&route, draft, known) {
        (None, ..) => (String::new(), theme::text_dim()),
        (Some(_), Some(_), Some(known)) => (
            format!("Ещё не применена: пока действует прежняя, {}.", ms_text(known)),
            theme::warning(),
        ),
        (Some(_), Some(_), None) => (
            "Ещё не применена: нажмите «Применить задержку».".into(),
            theme::warning(),
        ),
        (Some(route), None, Some(_)) => {
            let whose = owner(route);
            (
                format!(
                    "Задержка сохранена в программе и действует по умолчанию для {whose} во всех проектах."
                ),
                theme::ok(),
            )
        }
        (Some(route), None, None) => (
            format!("Для {} задержку ещё не измеряли.", missing(editor, route)),
            theme::text_dim(),
        ),
    };
    steady_note(ui, 2, &text, color);
    note(
        ui,
        "Измерить заново нужно, только если смените вход, выход, размер буфера или подключите другое \
         аудиоустройство. Прежние записи остаются на местах.",
        theme::text_dim(),
    );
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
        assert!(verdict(0.3).contains("почти точно, разница 0,3 мс"));
        assert!(verdict(-0.3).contains("почти точно, разница 0,3 мс"));
    }

    #[test]
    fn the_delay_is_named_after_its_card() {
        let of = |output: &str, input: &str| {
            let (output, input) = (output.to_string(), input.to_string());
            let route = Route {
                output,
                output_rate: 48_000,
                input,
                input_rate: 48_000,
            };
            owner(&route).replace('\u{a0}', " ")
        };
        let motu = of("Out 1-2 (MOTU M Series)", "In 1-2 (MOTU M Series)");
        assert_eq!(motu, "MOTU M Series");
        let realtek = of("Динамики (Realtek(R) Audio)", "Микрофон (Realtek(R) Audio)");
        assert_eq!(realtek, "Realtek(R) Audio");
        let second = of("Динамики (2- USB Audio Device)", "Микрофон (2- USB Audio Device)");
        assert_eq!(second, "USB Audio Device");
        // на Mac выход и вход называются просто именем карты, и цифра в нём — его часть
        assert_eq!(of("Scarlett 2i2 USB", "Scarlett 2i2 USB"), "Scarlett 2i2 USB");
        assert_eq!(of("Out 1-2 (MOTU M Series)", "Микрофон (Realtek(R) Audio)"), PAIR);
        assert_eq!(of("MacBook Pro Speakers", "MacBook Pro Microphone"), PAIR);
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
