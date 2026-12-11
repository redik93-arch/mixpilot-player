//! Журнал работы программы в MChat: предупреждение на первом экране, пока его не закрыли, и
//! строка с выключателем под ним — как у страницы ученика (`JournalSend.tsx` программы MixPilot).
//! Отправляет журнал сама программа; окно только показывает, уходит ли он, и передаёт выбор.

use crate::app::{Action, StudentApp};
use crate::link::JournalCall;
use crate::screens::{notice, primary, small, tinted};
use egui::{Button, Label, RichText, Ui};
use mixpilot_ui::theme;

/// Что в журнале есть — те же слова, что в предупреждении страницы, в окне обращения и в
/// установщике.
const WHAT: &str =
    "короткие технические записи: запуск и сбои программы, связь с пультом и плеером, итог проверки \
                    стенда, обновления";
/// Чего в журнале нет.
pub(crate) const NOT: &str =
    "Имён учеников, оценок, имени компьютера и пользователя Windows, названий и паролей Wi-Fi, звука и \
                   файлов в журнале нет: пути к папкам заменены метками.";

/// Текст с большой буквы.
fn capitalized(text: &str) -> String {
    let mut chars = text.chars();
    chars
        .next()
        .map(|first| first.to_uppercase().chain(chars).collect())
        .unwrap_or_default()
}

/// Предупреждение об отправке: пока его не закрыли и только когда журнал действительно уходит.
pub(crate) fn notice_box(app: &StudentApp, ui: &mut Ui, actions: &mut Vec<Action>) {
    let Some(journal) = app.status.as_ref().and_then(|s| s.journal.as_ref()) else {
        return;
    };
    if !journal.enabled || !journal.on || journal.notice_seen {
        return;
    }
    let enabled = app.connected && !app.journal_busy;
    notice(ui, theme::accent(), |ui| {
        ui.label(RichText::new("MixPilot отправляет в MChat журнал работы").font(theme::strong(14.0)));
        ui.add(
            Label::new(format!(
                "Это {WHAT}. По ним видно, всё ли работает, и сбой можно исправить раньше, чем о нём напишут."
            ))
            .wrap(),
        );
        small(ui, NOT);
        if let Some(error) = &app.journal_error {
            tinted(ui, error, theme::error());
        }
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            if ui.add_enabled(enabled, primary("Понятно")).clicked() {
                actions.push(Action::Journal(JournalCall::Seen));
            }
            if ui.add_enabled(enabled, Button::new("Не отправлять")).clicked() {
                actions.push(Action::Journal(JournalCall::Refuse));
            }
        });
    });
    ui.add_space(10.0);
}

/// Строка под первым экраном: уходит ли журнал, и выключатель. Обычно она появляется, когда
/// предупреждение закрыли; `always` — сразу (на экране входа предупреждения нет, об отправке там
/// говорит панель входа).
pub(crate) fn line(app: &StudentApp, ui: &mut Ui, actions: &mut Vec<Action>, always: bool) {
    let Some(journal) = app.status.as_ref().and_then(|s| s.journal.as_ref()) else {
        return;
    };
    if !journal.enabled || (journal.on && !journal.notice_seen && !always) {
        return;
    }
    let what = format!("{}. {NOT}", capitalized(WHAT));
    let enabled = app.connected && !app.journal_busy;
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        let size = theme::body_size(ui.style()) - 1.5;
        let text = if journal.on {
            if journal.error.is_some() {
                "Журнал работы программы уходит в MChat (сейчас нет связи — уйдёт позже)"
            } else {
                "Журнал работы программы уходит в MChat"
            }
        } else {
            "Журнал работы программы в MChat не отправляется"
        };
        let hint = match journal.last_sent_at.as_deref().filter(|_| journal.on) {
            Some(last) => format!("{what} Последний раз ушёл {}.", crate::courses::when(last)),
            None => what,
        };
        ui.label(RichText::new(text).color(theme::text_faint()).size(size))
            .on_hover_text(hint);
        ui.label(RichText::new(" · ").color(theme::text_faint()).size(size));
        let switch = if journal.on {
            "не отправлять"
        } else {
            "отправлять"
        };
        if ui
            .add_enabled(
                enabled,
                egui::Link::new(RichText::new(switch).size(size).color(theme::accent())),
            )
            .clicked()
        {
            actions.push(Action::Journal(JournalCall::Send(!journal.on)));
        }
    });
    if let Some(error) = &app.journal_error {
        if !journal.on || journal.notice_seen || always {
            tinted(ui, error, theme::error());
        }
    }
}
