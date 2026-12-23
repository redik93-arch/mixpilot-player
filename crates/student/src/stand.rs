//! Стенд с пультом Ui24R в окне: адрес пульта и его звуковая карта на стартовом экране стенда,
//! тревога, когда пульт перестал получать звук с компьютера по USB. Как у страницы ученика
//! (`Start.tsx` и `App.tsx` программы MixPilot): адрес записывает и применяет программа, окно
//! только просит и показывает её ответ.

use crate::app::{Action, StudentApp};
use crate::courses::hhmm;
use crate::model::{Status, UsbSilent};
use crate::screens::{small, tinted};
use egui::{Button, Key, Label, RichText, Ui};
use mixpilot_ui::theme;

/// Что окно знает о стенде сверх того, что говорит программа.
#[derive(Debug, Default)]
pub(crate) struct Board {
    /// Адрес пульта правят: что набрано. `None` — показана строка с адресом.
    pub(crate) host: Option<String>,
    /// Программа сохраняет адрес пульта.
    pub(crate) host_busy: bool,
    /// Адрес не сохранился: почему.
    pub(crate) host_error: Option<String>,
    /// Поле адреса только что открылось: курсор — в него.
    pub(crate) host_focus: bool,
    /// Ученик попросил вести стенд на странице в браузере: окно отдаёт урок ей до следующего
    /// запуска MixPilot.
    pub(crate) to_browser: bool,
}

/// Строка из мелких кусков с переносом: текст, выделенное слово, ссылка.
fn flow(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        add(ui);
    });
}

fn part(ui: &mut Ui, text: impl Into<String>) {
    let size = theme::body_size(ui.style()) - 1.5;
    ui.label(RichText::new(text.into()).color(theme::text_faint()).size(size));
}

fn bold(ui: &mut Ui, text: impl Into<String>) {
    let size = theme::body_size(ui.style()) - 1.5;
    ui.label(RichText::new(text.into()).font(theme::strong(size)));
}

/// Ссылка цвета ссылок: у `Link` с `RichText` без цвета текст выходит белым.
fn link(ui: &mut Ui, text: &str, enabled: bool) -> bool {
    let size = theme::body_size(ui.style()) - 1.5;
    let text = RichText::new(text).size(size).color(theme::accent());
    ui.add_enabled(enabled, egui::Link::new(text)).clicked()
}

/// Адрес пульта на стартовом экране стенда: строка «Пульт 192.168.0.101 на связи · изменить адрес»
/// или поле, где его правят. Пульт переподключается сразу.
pub(crate) fn mixer_address(app: &mut StudentApp, ui: &mut Ui, status: &Status, actions: &mut Vec<Action>) {
    let enabled = app.connected && !app.busy && !app.saving;
    let busy = app.stand.host_busy;
    let Some(value) = app.stand.host.as_mut() else {
        let host = status.mixer_host.clone().filter(|h| !h.trim().is_empty());
        flow(ui, |ui| {
            part(ui, "Пульт ");
            bold(ui, host.as_deref().unwrap_or("не задан"));
            part(ui, " ");
            let (text, color) = if status.mixer {
                ("на связи", theme::ok())
            } else {
                ("нет связи", theme::error())
            };
            let size = theme::body_size(ui.style()) - 1.5;
            ui.label(RichText::new(text).color(color).size(size));
            part(ui, " · ");
            if link(ui, "изменить адрес", enabled) {
                actions.push(Action::EditMixerHost(Some(host.clone().unwrap_or_default())));
            }
        });
        return;
    };
    ui.label("Адрес пульта Ui24R");
    let mut save = false;
    let mut cancel = false;
    ui.horizontal(|ui| {
        let field = ui.add_enabled(
            !busy,
            egui::TextEdit::singleline(value)
                .hint_text("192.168.1.10")
                .desired_width((ui.available_width() - 190.0).max(120.0)),
        );
        // поле открылось — курсор сразу в нём, как `autoFocus` на странице
        if std::mem::take(&mut app.stand.host_focus) {
            field.request_focus();
        }
        if field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
            save = true;
        }
        let text = if busy {
            "Сохраняю…"
        } else {
            "Сохранить"
        };
        if ui
            .add_enabled(!busy && !value.trim().is_empty(), Button::new(text))
            .clicked()
        {
            save = true;
        }
        if ui.add_enabled(!busy, Button::new("Отмена")).clicked() {
            cancel = true;
        }
    });
    small(
        ui,
        "Адрес виден в настройках сети пульта или в списке устройств роутера. Компьютер и пульт должны \
         быть в одной сети.",
    );
    if let Some(error) = &app.stand.host_error {
        tinted(ui, error.clone(), theme::error());
    }
    if save && !busy && !value.trim().is_empty() {
        actions.push(Action::MixerHost(value.trim().to_string()));
    } else if cancel {
        actions.push(Action::EditMixerHost(None));
    }
}

/// Звуковая карта пульта на стартовом экране стенда: открыта или почему нет. Другого пути записям в
/// пульт нет, поэтому причина видна сразу, а не после «Начать урок».
pub(crate) fn sound_card(ui: &mut Ui, status: &Status) {
    let Some(audio) = &status.audio else {
        return;
    };
    flow(ui, |ui| {
        part(ui, "Звуковая карта пульта ");
        if let Some(device) = &audio.device {
            bold(ui, device.as_str());
            part(ui, " ");
        }
        let (text, color) = if status.player {
            ("открыта", theme::ok())
        } else if audio.problem.is_some() {
            ("не открыта", theme::error())
        } else {
            ("открывается…", theme::text_faint())
        };
        let size = theme::body_size(ui.style()) - 1.5;
        ui.label(RichText::new(text).color(color).size(size));
    });
    if let Some(problem) = &audio.problem {
        tinted(ui, problem.clone(), theme::error());
    }
}

/// Внизу стартового экрана стенда, пока окно ведёт стенд проверочный срок: открыть урок на
/// странице в браузере, как раньше.
pub(crate) fn browser_line(app: &StudentApp, ui: &mut Ui, actions: &mut Vec<Action>) {
    // ссылка — целиком в одной строке: перенесённую ссылку трудно попасть мышью
    part(ui, "Стенд теперь в окне MixPilot.");
    flow(ui, |ui| {
        part(ui, "Если что-то не так, ");
        let size = theme::body_size(ui.style()) - 1.5;
        let text = RichText::new("открой урок на странице в браузере")
            .size(size)
            .color(theme::accent());
        if ui
            .add_enabled(app.connected && !app.busy, egui::Link::new(text))
            .on_hover_text("Это окно закроется, а в следующий запуск MixPilot откроет его снова.")
            .clicked()
        {
            actions.push(Action::ToBrowser);
        }
    });
}

/// Красная полоса под строкой состояния: записи играют, а входы пульта на USB молчат. Так Ui24R
/// бывает перестаёт принимать звук с компьютера, пока его не выключат по питанию.
pub(crate) fn usb_alarm(ui: &mut Ui, silent: &UsbSilent) {
    let since = hhmm(silent.since);
    let when = if since.is_empty() {
        "записи играют".to_string()
    } else {
        format!("с {since} записи играют")
    };
    let response = ui
        .horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            ui.label(
                RichText::new("Пульт не получает звук с компьютера: ")
                    .font(theme::strong(14.0))
                    .color(theme::error()),
            );
            ui.add(
                Label::new(format!(
                    "{when}, а входы пульта на USB молчат. Выключи и включи пульт по питанию: так Ui24R выходит \
                     из этого состояния. Перезагрузка компьютера и USB-кабель здесь не помогают."
                ))
                .wrap(),
            );
        })
        .response;
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::Role::Alert, true, "Пульт не получает звук с компьютера")
    });
}

/// Рамка полосы тревоги USB, как у страницы ученика (`.usb-alarm`): красная плашка под строкой
/// состояния во всю ширину окна.
pub(crate) fn alarm_frame() -> egui::Frame {
    theme::notice_frame(theme::bad_fill(), theme::bad_edge())
        .inner_margin(egui::Margin::symmetric(16, 8))
        .outer_margin(egui::Margin {
            left: 10,
            right: 10,
            top: 6,
            bottom: 0,
        })
}
