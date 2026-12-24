//! Записи уроков по сети: если на диске не хватает «Мультитреков» или «Материалов», в строке
//! состояния кнопка «Скачать записи уроков», а при запуске — сообщение со списком, как у страницы
//! ученика (`MediaBadge.tsx` программы MixPilot). Качает сама программа; окно только просит и
//! показывает, как идёт.

use crate::app::{Action, StudentApp};
use crate::link::Call;
use crate::model::Media;
use crate::screens::{muted, primary, small, tinted};
use egui::{Button, Label, RichText, Ui};
use mixpilot_ui::os::Os;
use mixpilot_ui::theme;

/// Что окно знает о записях сверх того, что говорит программа.
#[derive(Debug, Default)]
pub(crate) struct Board {
    /// Окно уже попросило программу сверить записи на диске: папки могли поменяться.
    pub(crate) checked: bool,
    /// Сообщение уже открывалось само: раз за запуск.
    pub(crate) shown: bool,
    pub(crate) dialog: bool,
    /// Кнопка не сработала.
    pub(crate) error: Option<String>,
}

/// «850 МБ», «1,4 ГБ».
pub(crate) fn size(bytes: f64) -> String {
    if bytes >= 1_073_741_824.0 {
        format!("{:.1} ГБ", bytes / 1_073_741_824.0).replace('.', ",")
    } else {
        format!("{} МБ", (bytes / 1_048_576.0).round().max(1.0))
    }
}

/// «2,5 МБ/с», «300 КБ/с».
fn speed(bytes_per_second: f64) -> String {
    if bytes_per_second >= 1_048_576.0 {
        format!("{:.1} МБ/с", bytes_per_second / 1_048_576.0).replace('.', ",")
    } else {
        format!("{} КБ/с", (bytes_per_second / 1024.0).round().max(1.0))
    }
}

/// « · осталось ~5 мин».
fn eta(left: f64, bytes_per_second: f64) -> String {
    let minutes = (left / bytes_per_second / 60.0).ceil();
    if minutes < 60.0 {
        format!(" · осталось ~{minutes} мин")
    } else {
        format!(" · осталось ~{} ч", (minutes / 60.0).round())
    }
}

/// Скачано, процентов.
fn percent(media: &Media) -> f64 {
    if media.need_bytes > 0.0 {
        (media.done_bytes / media.need_bytes * 100.0)
            .floor()
            .clamp(0.0, 100.0)
    } else {
        0.0
    }
}

/// Записи, о которых стоит сказать: адрес задан, и чего-то не хватает, они качаются или не вышло.
pub(crate) fn wanted(app: &StudentApp) -> Option<&Media> {
    app.status
        .as_ref()
        .and_then(|s| s.media.as_ref())
        .filter(|m| m.enabled && (m.phase == "downloading" || m.missing_files > 0 || m.phase == "error"))
}

/// Записи уроков одной строкой для плитки стартового экрана и надпись её кнопки.
pub(crate) fn summary(media: &Media) -> (String, &'static str) {
    if media.phase == "downloading" {
        (format!("скачиваю: {}%", percent(media)), "Подробнее")
    } else if media.phase == "error" {
        (
            media
                .error
                .clone()
                .unwrap_or_else(|| "записи не скачались".into()),
            "Подробнее",
        )
    } else {
        let n = media.missing_files;
        (
            format!(
                "не хватает {n} {} · {}",
                crate::screens::plural(n, "файла", "файлов", "файлов"),
                size(media.missing_bytes)
            ),
            "Скачать",
        )
    }
}

/// Кнопка в строке состояния.
pub(crate) fn badge(app: &StudentApp, ui: &mut Ui, actions: &mut Vec<Action>) {
    let Some(media) = wanted(app) else {
        return;
    };
    let busy = media.phase == "downloading";
    let (button, hint) = if busy {
        (
            Button::new(format!("Записи уроков: {}%", percent(media))).small(),
            media.current.clone().unwrap_or_default(),
        )
    } else if media.phase == "error" {
        (
            Button::new(RichText::new("Записи уроков: ошибка").color(theme::warning())).small(),
            media.error.clone().unwrap_or_default(),
        )
    } else {
        (
            primary(format!("Скачать записи уроков · {}", size(media.missing_bytes))).small(),
            "записи уроков скачиваются из интернета один раз".to_string(),
        )
    };
    let response = ui.add(button);
    let response = if hint.is_empty() {
        response
    } else {
        response.on_hover_text(hint)
    };
    if response.clicked() {
        actions.push(Action::MediaDialog(true));
    }
}

/// Сообщение о записях: чего не хватает и «Скачать» — или как идёт скачивание.
pub(crate) fn dialog(app: &StudentApp, ctx: &egui::Context, actions: &mut Vec<Action>) {
    if !app.media.dialog {
        return;
    }
    let Some(media) = app.status.as_ref().and_then(|s| s.media.as_ref()) else {
        return;
    };
    let busy = media.phase == "downloading";
    let error = app.media.error.clone().or_else(|| media.error.clone());
    let title = if busy {
        "Скачиваю записи уроков"
    } else {
        "Не хватает записей для уроков"
    };
    let modal = crate::screens::dialog(ctx, "media", 540.0, title, "", |ui, part| match (part, busy) {
        (crate::screens::Part::Body, true) => {
            ui.add_space(2.0);
            let pct = percent(media);
            ui.add(egui::ProgressBar::new((pct / 100.0) as f32).desired_height(8.0));
            let pace = media
                .speed
                .filter(|s| *s > 0.0)
                .map(|s| format!(" · {}{}", speed(s), eta(media.need_bytes - media.done_bytes, s)))
                .unwrap_or_default();
            muted(
                ui,
                format!("{} из {}{pace}", size(media.done_bytes), size(media.need_bytes)),
            );
            if let Some(retry) = &media.retry {
                tinted(ui, retry, theme::warning());
            }
            if media.speed.is_some_and(|s| s > 0.0 && s < 200.0 * 1024.0) {
                let folder = match Os::HERE {
                    Os::MacOs => {
                        "~/Library/Application Support/MixPilot (в Finder: «Переход» → «Переход к папке…»)"
                    }
                    _ => "C:\\ProgramData\\MixPilot",
                };
                small(
                    ui,
                    format!(
                        "Интернет здесь медленный. Быстрее принести записи на флешке: скопировать папки \
                         «Мультитреки» и «Материалы» в {folder} — уже скопированное программа не качает."
                    ),
                );
            }
            small(
                ui,
                "Это сообщение можно закрыть и заниматься дальше: скачивание идёт само. Если прервётся, \
                 продолжится с того же места.",
            );
        }
        (crate::screens::Part::Foot, true) => {
            if ui.add(primary("Закрыть")).clicked() {
                actions.push(Action::MediaDialog(false));
            }
            if ui.button("Остановить").clicked() {
                actions.push(Action::Call(Call::CancelMedia));
            }
        }
        (crate::screens::Part::Body, false) => {
            ui.add(
                Label::new(
                    "Мультитреки и записи для уроков скачиваются из интернета один раз, потом лежат на этом \
                     компьютере. Без них уроки с этими песнями не откроются.",
                )
                .wrap(),
            );
            if !media.missing.is_empty() {
                ui.add_space(6.0);
                for group in &media.missing {
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing.x = 0.0;
                        ui.label(format!("•  {}", group.group.replace('/', " — ")));
                        ui.label(
                            RichText::new(format!(" · {}", size(group.bytes))).color(theme::text_faint()),
                        );
                    });
                }
            }
            if let Some(error) = &error {
                ui.add_space(4.0);
                tinted(ui, error, theme::error());
            }
        }
        (crate::screens::Part::Foot, false) => {
            if media.missing_files > 0
                && ui
                    .add(primary(format!("Скачать · {}", size(media.missing_bytes))))
                    .clicked()
            {
                actions.push(Action::Call(Call::DownloadMedia));
            }
            if media.phase == "error" && ui.button("Проверить ещё раз").clicked() {
                actions.push(Action::Call(Call::CheckMedia));
            }
            if ui.button("Позже").clicked() {
                actions.push(Action::MediaDialog(false));
            }
        }
    });
    if modal.should_close() {
        actions.push(Action::MediaDialog(false));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_speeds_and_time_left_in_words() {
        assert_eq!(size(1_610_612_736.0), "1,5 ГБ");
        assert_eq!(size(891_289_600.0), "850 МБ");
        assert_eq!(size(10.0), "1 МБ");
        assert_eq!(speed(2_621_440.0), "2,5 МБ/с");
        assert_eq!(speed(307_200.0), "300 КБ/с");
        assert_eq!(eta(600.0 * 1_048_576.0, 1_048_576.0), " · осталось ~10 мин");
        assert_eq!(eta(7200.0 * 1_048_576.0, 1_048_576.0), " · осталось ~2 ч");
        let media = Media {
            done_bytes: 333.0,
            need_bytes: 1000.0,
            ..Media::default()
        };
        assert_eq!(percent(&media), 33.0);
    }
}
