//! Обновление программы: кнопка «Обновить до …» в строке состояния и сообщение о новой версии, как у
//! страницы ученика (`UpdateBadge.tsx` программы MixPilot). Скачивает и ставит новую версию сама
//! программа; окно только просит и показывает, как идёт. Пока ставится новая версия, программа
//! останавливается, и окно закрывается само: установщику нужно заменить и его файлы.

use crate::app::{Action, StudentApp};
use crate::link::Call;
use crate::model::Update;
use crate::screens::{muted, primary, tinted};
use egui::{Button, Label, RichText, Ui};
use mixpilot_ui::os::Os;
use mixpilot_ui::theme;

/// Что окно знает об обновлении сверх того, что говорит программа.
#[derive(Debug, Default)]
pub(crate) struct Board {
    /// Окно уже попросило программу проверить, нет ли новой версии: она работает в фоне и могла
    /// запуститься давно.
    pub(crate) checked: bool,
    /// Для какой версии сообщение уже открывалось само: раз за запуск.
    pub(crate) shown_for: Option<String>,
    pub(crate) dialog: bool,
    /// «Обновить сейчас» не вышло.
    pub(crate) error: Option<String>,
}

/// « · 85 МБ» — размер установщика, если он известен.
fn megabytes(bytes: Option<f64>) -> String {
    match bytes {
        Some(n) if n > 0.0 => format!(" · {} МБ", (n / 1_048_576.0).round()),
        _ => String::new(),
    }
}

/// Что делается сейчас — или что сделает кнопка.
fn label(update: &Update) -> String {
    match update.phase.as_str() {
        "downloading" => format!("Скачиваю… {}%", (update.progress * 100.0).round()),
        "starting" => "Подтверди установку в окне Windows".into(),
        "installing" => "Устанавливается — MixPilot перезапустится сам".into(),
        _ => format!("Обновить до {}", update.latest.as_deref().unwrap_or("")),
    }
}

/// Обновление, о котором стоит сказать: есть версия новее.
pub(crate) fn offered(app: &StudentApp) -> Option<&Update> {
    app.status
        .as_ref()
        .and_then(|s| s.update.as_ref())
        .filter(|u| u.enabled && u.available)
}

/// Ошибка обновления: своя (кнопка не сработала) или программы.
fn error(app: &StudentApp, update: &Update) -> Option<String> {
    app.update
        .error
        .clone()
        .or_else(|| (update.phase == "error").then(|| update.error.clone()).flatten())
}

/// Кнопка в строке состояния (строка идёт справа налево: сначала кнопка, потом ошибка).
pub(crate) fn badge(app: &StudentApp, ui: &mut Ui, actions: &mut Vec<Action>) {
    let Some(update) = offered(app) else {
        return;
    };
    let lesson = app.running();
    let busy = update.busy();
    let text = label(update);
    let button = if busy {
        Button::new(text).small()
    } else {
        primary(text).small()
    };
    let hint = if lesson {
        "идёт урок — обновить можно после него".to_string()
    } else {
        format!(
            "сейчас {}, доступна {}",
            update.current,
            update.latest.as_deref().unwrap_or("")
        )
    };
    if ui
        .add_enabled(!busy && !lesson, button)
        .on_hover_text(&hint)
        .on_disabled_hover_text(&hint)
        .clicked()
    {
        actions.push(Action::UpdateDialog(true));
    }
    if let Some(error) = error(app, update) {
        let response = ui
            .add(
                Label::new(RichText::new(&error).color(theme::error()))
                    .sense(egui::Sense::click())
                    .truncate(),
            )
            .on_hover_text(format!("{error}\nЩёлкните, чтобы закрыть"));
        if response.clicked() {
            actions.push(Action::DismissUpdateError);
        }
    }
}

/// Сообщение о новой версии: что нового, «Обновить сейчас», «Позже».
pub(crate) fn dialog(app: &StudentApp, ctx: &egui::Context, actions: &mut Vec<Action>) {
    if !app.update.dialog {
        return;
    }
    let Some(update) = offered(app) else {
        return;
    };
    let lesson = app.running();
    let busy = update.busy();
    let title = format!(
        "Вышла новая версия MixPilot {}",
        update.latest.as_deref().unwrap_or("")
    );
    let modal = crate::screens::dialog(ctx, "update", 540.0, &title, "", |ui, part| match part {
        crate::screens::Part::Body => {
            muted(
                ui,
                format!("Сейчас стоит {}{}", update.current, megabytes(update.size)),
            );
            if let Some(notes) = update.notes.as_deref().filter(|n| !n.trim().is_empty()) {
                ui.add_space(8.0);
                ui.label(RichText::new("Что нового").font(theme::strong(14.0)));
                ui.add(Label::new(notes).wrap());
            }
            ui.add_space(8.0);
            let install = match Os::HERE {
                Os::MacOs => "Обновление скачается и установится само.",
                _ => "Обновление скачается и установится само, Windows один раз спросит разрешение.",
            };
            muted(
                ui,
                format!(
                    "{install} Настройки, отчёты учеников и записи останутся на месте. MixPilot закроется на минуту \
                     и откроется снова."
                ),
            );
            if lesson {
                tinted(
                    ui,
                    "Сейчас идёт урок — обновить можно после него.",
                    theme::error(),
                );
            }
            if let Some(error) = error(app, update) {
                tinted(ui, error, theme::error());
            }
        }
        crate::screens::Part::Foot => {
            // справа налево: главная кнопка — с края
            let text = if busy {
                label(update)
            } else {
                "Обновить сейчас".into()
            };
            if ui.add_enabled(!busy && !lesson, primary(text)).clicked() {
                actions.push(Action::Call(Call::InstallUpdate));
            }
            if ui.button("Позже").clicked() {
                actions.push(Action::UpdateDialog(false));
            }
            if let Some(page) = &update.page {
                if ui
                    .link(RichText::new("страница загрузки").color(theme::accent()))
                    .on_hover_text(page)
                    .clicked()
                {
                    actions.push(Action::OpenSite(page.clone()));
                }
            }
        }
    });
    if modal.should_close() {
        actions.push(Action::UpdateDialog(false));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_button_says_what_happens() {
        let mut update = Update {
            latest: Some("0.11.0".into()),
            phase: "idle".into(),
            ..Update::default()
        };
        assert_eq!(label(&update), "Обновить до 0.11.0");
        update.phase = "downloading".into();
        update.progress = 0.426;
        assert_eq!(label(&update), "Скачиваю… 43%");
        assert_eq!(megabytes(Some(89_128_960.0)), " · 85 МБ");
        assert_eq!(megabytes(None), "");
    }
}
