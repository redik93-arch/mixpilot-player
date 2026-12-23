//! MixPilot Studio — отдельная программа: монтаж записей и курс «Звукоредактор». Окно показывает её
//! карточкой первого экрана и строкой на стартовом, а задание этого курса открывает в ней сразу на
//! своём уроке. Стоит ли Studio на этом компьютере и откуда её скачать, говорит программа MixPilot;
//! она же её и запускает. Входит Studio в MChat сама, итоги своих уроков отправляет тоже сама.

use crate::app::{Action, StudentApp};
use crate::link::Call;
use crate::model::Studio;
use crate::screens::small;
use egui::{Button, Link, Role, Ui, WidgetInfo};

/// Что делает щелчок: открывает Studio (сразу на уроке, если он назван), а если её здесь нет —
/// страницу загрузки.
pub(crate) fn action(studio: &Studio, lesson: Option<&str>) -> Action {
    if studio.installed {
        Action::Call(Call::OpenStudio(lesson.map(str::to_string)))
    } else {
        Action::OpenSite(studio.url.clone())
    }
}

/// Можно ли щёлкнуть: открывает Studio программа MixPilot, страницу загрузки — само окно.
pub(crate) fn ready(app: &StudentApp, studio: &Studio) -> bool {
    !studio.installed || (app.connected && !app.studio_opening)
}

/// Что будет по щелчку, одним словом: на карточке первого экрана.
pub(crate) fn word(app: &StudentApp, studio: &Studio) -> &'static str {
    if !studio.installed {
        "Скачать"
    } else if app.studio_opening {
        "Открываем…"
    } else {
        "Открыть"
    }
}

/// Строка стартового экрана рядом с радиосистемами: до первого экрана с карточками доходят, только
/// когда режимов несколько.
pub(crate) fn line(app: &StudentApp, ui: &mut Ui, actions: &mut Vec<Action>) {
    let Some(studio) = app.status.as_ref().and_then(|s| s.studio.as_ref()) else {
        return;
    };
    let text = if studio.installed {
        "MixPilot Studio — монтаж и сведение записей"
    } else {
        "Скачать MixPilot Studio — монтаж и сведение записей"
    };
    let hint = match &studio.version {
        Some(version) => format!("отдельная программа с курсом «Звукоредактор», версия {version}"),
        None => "отдельная программа с курсом «Звукоредактор»".into(),
    };
    if ui
        .add_enabled(ready(app, studio), Link::new(text))
        .on_hover_text(hint)
        .clicked()
    {
        actions.push(action(studio, None));
    }
}

/// Задание курса «Звукоредактор» справа в его строке: кнопка открывает Studio на этом уроке.
pub(crate) fn task(app: &StudentApp, ui: &mut Ui, lesson: &str, name: &str, actions: &mut Vec<Action>) {
    let Some(studio) = app.status.as_ref().and_then(|s| s.studio.as_ref()) else {
        small(ui, "в MixPilot Studio");
        return;
    };
    let (text, label) = if studio.installed {
        ("Открыть в Studio", format!("Открыть в Studio: {name}"))
    } else {
        ("Скачать Studio", format!("Скачать Studio для урока: {name}"))
    };
    let enabled = ready(app, studio);
    let button = ui.add_enabled(enabled, Button::new(text));
    button.widget_info(|| WidgetInfo::labeled(Role::Button, enabled, &label));
    if button.clicked() {
        actions.push(action(studio, Some(lesson)));
    }
}
