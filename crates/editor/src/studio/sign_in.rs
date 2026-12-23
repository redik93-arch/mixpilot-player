//! Экран входа: кто садится за Studio.
//!
//! Вход обязателен, и он тот же, что у MixPilot: человек подтверждает код со своего телефона или на
//! сайте, пароль на этот компьютер не попадает. Кто уже входил здесь, выбирает себя из списка —
//! для этого интернет не нужен.

use super::shell::{Act, Window};
use super::windows;
use mixpilot_mchat::account::Known;
use mixpilot_mchat::files;
use mixpilot_mchat::signin::Link;
use mixpilot_mchat::update::Update;
use mixpilot_ui::page::{centered, muted, small, tinted, SCREEN_TITLE};
use mixpilot_ui::people::{self, Again, Look};
use mixpilot_ui::{qr, theme};

use egui::{FontId, Label, RichText, Role, TextEdit, Ui, WidgetInfo};
use std::time::Duration;

/// Сторона QR-кода входа.
const QR_SIDE: f32 = 196.0;
/// Длиннее этого список людей получает поиск.
const FIND_AFTER: usize = 8;
/// Код действует десять минут. Остаток больше часа — это разошлись часы сайта и компьютера, и
/// показывать его незачем.
const ODD_LEFT_MS: i64 = 3_600_000;

/// Что экран показывает.
pub(super) struct View<'a> {
    pub known: &'a [Known],
    pub link: &'a Link,
    /// Адрес MChat для глаз. `None` — вход выключен в настройках.
    pub site: Option<&'a str>,
    /// Почему человек снова здесь: его отключили на сайте.
    pub note: Option<&'a str>,
    /// Что откроется сразу после входа: программу запустили файлом проекта.
    pub errand: Option<&'a str>,
    /// Что не вышло в прошлый раз: обновление не встало.
    pub trouble: Option<&'a str>,
    /// Уходит ли журнал работы в MChat.
    pub journal_sent: bool,
    pub update: &'a Update,
    pub about: &'a str,
}

/// Экран входа. `find` — что набрано в поиске по списку.
pub(super) fn show(ui: &mut Ui, view: &View, find: &mut String, acts: &mut Vec<Act>) {
    windows::bar(ui, |ui| {
        windows::help(ui, view.about, acts);
        windows::update_button(ui, view.update, acts);
    });
    egui::CentralPanel::default()
        .frame(egui::Frame::NONE.fill(theme::window()))
        .show(ui, |ui| centre(ui, view, find, acts));
}

fn centre(ui: &mut Ui, view: &View, find: &mut String, acts: &mut Vec<Act>) {
    centered(ui, 600.0, |ui| {
        ui.add(Label::new(
            RichText::new("Вход").font(theme::heavy(SCREEN_TITLE + 3.0)),
        ));
        muted(
            ui,
            "Studio — монтаж записей и уроки по нему. Войдите через свой аккаунт MChat: пройденные уроки \
             запишутся на вас и будут видны в курсе.",
        );
        if let Some(errand) = view.errand {
            muted(ui, errand);
        }
        ui.add_space(12.0);
        if let Some(trouble) = view.trouble {
            windows::trouble(ui, trouble, acts);
        }
        theme::tile_frame()
            .inner_margin(egui::Margin::symmetric(18, 16))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                match view.link {
                    Link::Starting | Link::Waiting { .. } => code(ui, view.link, acts),
                    _ => choose(ui, view, find, acts),
                }
            });
    });
}

/// Код на экране: QR-код для телефона и восемь цифр для страницы сайта.
fn code(ui: &mut Ui, link: &Link, acts: &mut Vec<Act>) {
    ui.label(RichText::new("Вход через MChat").font(theme::strong(18.0)));
    ui.add_space(6.0);
    let Link::Waiting {
        code,
        url,
        manual_url,
        expires_at,
        offline,
    } = link
    else {
        ui.horizontal(|ui| {
            ui.spinner();
            ui.label("Прошу код у MChat…");
        });
        ui.add_space(6.0);
        cancel(ui, acts);
        return;
    };
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 18.0;
        qr::show(ui, url, QR_SIDE, "QR-код для входа через MChat");
        ui.vertical(|ui| {
            ui.add(Label::new("Наведите камеру телефона на код и нажмите «Подключить».").wrap());
            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                ui.label("Или откройте ");
                let page = RichText::new(people::bare(manual_url)).font(theme::strong(13.5));
                if ui.link(page).clicked() {
                    acts.push(Act::OpenUrl(manual_url.clone()));
                }
                ui.label(" там, где вы уже вошли в MChat, и введите код:");
            });
            ui.add_space(4.0);
            let digits = RichText::new(code)
                .font(FontId::monospace(26.0))
                .color(theme::text());
            ui.label(digits)
                .widget_info(|| WidgetInfo::labeled(Role::Label, true, format!("Код входа {code}")));
            let left = expires_at - files::now_ms();
            if left <= ODD_LEFT_MS {
                small(ui, format!("Код действует ещё {}.", people::left(left)));
            }
            ui.ctx().request_repaint_after(Duration::from_millis(500));
            if *offline {
                tinted(
                    ui,
                    "Связь с MChat пропала. Код ещё действует: как только она вернётся, вход закончится сам.",
                    theme::warning(),
                );
            }
        });
    });
    ui.add_space(8.0);
    small(
        ui,
        "Пароль на этом компьютере вводить не нужно: вход подтверждается на сайте, а Studio откроется сама.",
    );
    ui.add_space(4.0);
    cancel(ui, acts);
}

fn cancel(ui: &mut Ui, acts: &mut Vec<Act>) {
    if ui.button("Отмена").clicked() {
        acts.push(Act::CancelSignIn);
    }
}

/// Почему вход по коду не вышел.
fn failure(link: &Link) -> Option<String> {
    Some(match link {
        Link::Denied => {
            "На сайте нажали «Это не я», вход отменён. Если это были вы, получите новый код.".into()
        }
        Link::Expired => "Код истёк: он действует десять минут. Получите новый.".into(),
        Link::Closed => {
            "В MChat этому аккаунту закрыт раздел «Обучение». Попросите преподавателя открыть доступ и \
             войдите ещё раз."
                .into()
        }
        Link::Failed(why) => why.clone(),
        Link::Idle | Link::Starting | Link::Waiting { .. } => return None,
    })
}

/// Никто не вошёл: выбрать себя из списка или войти по коду.
fn choose(ui: &mut Ui, view: &View, find: &mut String, acts: &mut Vec<Act>) {
    ui.label(RichText::new("Кто занимается").font(theme::strong(18.0)));
    let failed = failure(view.link);
    if let Some(text) = failed.as_deref().or(view.note) {
        tinted(ui, text, theme::warning());
    }
    let can_link = view.site.is_some();
    let some = !view.known.is_empty();
    if some {
        muted(
            ui,
            "Уже входили на этом компьютере? Нажмите на своё имя, интернет не нужен.",
        );
        ui.add_space(6.0);
        people(ui, view.known, can_link, find, acts);
        ui.add_space(4.0);
        people::or_line(ui);
        ui.add_space(4.0);
    } else {
        ui.add_space(6.0);
    }
    let text = if failed.is_some() {
        "Получить новый код"
    } else if some {
        "Меня нет в списке — войти через MChat"
    } else {
        "Войти через MChat"
    };
    // рядом со списком главное — своё имя, поэтому вход по коду там второй: с каймой, без заливки
    let look = if some && failed.is_none() {
        Look::Second
    } else {
        Look::Main
    };
    if people::code_button(ui, text, look, can_link, false).clicked() {
        acts.push(Act::SignIn);
    }
    ui.add_space(2.0);
    match view.site {
        Some(site) => {
            small(
                ui,
                format!(
                    "Появится QR-код: вход подтверждается с телефона на {}, пароль здесь вводить не нужно. Для \
                     первого входа нужны интернет и аккаунт MChat.",
                    people::bare(site)
                ),
            );
        }
        None => {
            tinted(
                ui,
                "Вход через MChat выключен в настройках этой программы (config.json: mchatUrl). Верните туда адрес \
                 MChat и перезапустите Studio.",
                theme::warning(),
            );
        }
    }
    ui.add_space(6.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        small(
            ui,
            if view.journal_sent {
                "О своей работе программа пишет журнал и отправляет его в MChat. "
            } else {
                "О своей работе программа пишет журнал, он остаётся на этом компьютере. "
            },
        );
        let more = RichText::new("Что в нём").size(theme::body_size(ui.style()) - 1.5);
        if ui.link(more).clicked() {
            acts.push(Act::Show(Window::Journal));
        }
    });
}

/// Список тех, кто уже входил на этом компьютере.
fn people(ui: &mut Ui, known: &[Known], can_link: bool, find: &mut String, acts: &mut Vec<Act>) {
    if known.len() > FIND_AFTER {
        ui.add(
            TextEdit::singleline(find)
                .hint_text("Найти себя по имени")
                .desired_width(f32::INFINITY),
        );
        ui.add_space(4.0);
    } else {
        find.clear();
    }
    let wanted = find.trim().to_lowercase();
    let mut shown = 0;
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.y = people::ROW_GAP;
        for known in known {
            let (profile, nick) = (&known.profile, known.profile.username.as_deref());
            let line = format!("{} {}", profile.display_name, nick.unwrap_or_default()).to_lowercase();
            if !line.contains(&wanted) {
                continue;
            }
            shown += 1;
            if known.linked {
                if people::person_button(ui, &profile.display_name, nick, true).clicked() {
                    acts.push(Act::Select(profile.user_id.clone()));
                }
                continue;
            }
            match people::person_again(ui, &profile.display_name, false, can_link) {
                Some(Again::SignIn) => acts.push(Act::SignIn),
                Some(Again::Forget) => acts.push(Act::Show(Window::Forget {
                    user: profile.user_id.clone(),
                    name: profile.display_name.clone(),
                })),
                None => {}
            }
        }
    });
    if shown == 0 {
        small(ui, "Никого с таким именем в списке нет.");
    }
}
