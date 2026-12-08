//! Вход через MChat в окне ученика: кто занимается и как войти, как у страницы ученика
//! (`app/ui/src/components/Account.tsx` программы MixPilot).
//!
//! С MixPilot 0.9.0 вход обязателен: пока никто не вошёл, дальше экрана входа программа не
//! пускает. Ученик подтверждает вход со своего телефона — QR-код или восемь цифр на странице
//! сайта, — ни пароль, ни сессия MChat на этот компьютер не попадают. Кто уже входил здесь,
//! выбирает себя из списка, и так занимаются без интернета. Состояние входа приходит от программы
//! вместе с её состоянием, а кнопки — запросы к ней (`/api/account/…`).

use crate::app::{Action, StudentApp};
use crate::link::AccountCall;
use crate::model::{Account, LessonResult, Outbox, Profile, Status};
use crate::screens::{centered, muted, primary, small, tinted, title};
use crate::{journal, qr};
use egui::{vec2, Align, Button, Id, Label, Layout, RichText, Role, Sense, Stroke, Ui, WidgetInfo};
use mixpilot_ui::theme;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// Сторона QR-кода входа, точек.
const QR_SIDE: f32 = 196.0;
/// Длиннее этого список учеников получает поиск.
const FIND_AFTER: usize = 8;

/// Что окно помнит о входе между кадрами: какая кнопка ждёт ответа и что не вышло.
#[derive(Debug, Default)]
pub(crate) struct SignIn {
    /// Кнопка, на которую программа ещё не ответила.
    pub(crate) busy: Option<AccountCall>,
    pub(crate) error: Option<String>,
    /// Ученик убран здесь, а сайт об этом не узнал.
    pub(crate) note: Option<String>,
    /// Поиск себя в длинном списке.
    pub(crate) find: String,
    /// Кого убрать с этого компьютера: ждёт подтверждения.
    pub(crate) forget: Option<Forget>,
}

/// Ученик, которого просят убрать с компьютера.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Forget {
    pub(crate) user: String,
    pub(crate) name: String,
}

/// Слова, когда ученика убрали здесь, а до сайта не достучались.
pub(crate) const NOT_UNLINKED: &str =
    "Здесь ученик убран, но до MChat достучаться не вышло: в профиле на сайте этот \
     компьютер остался в списке «Подключённые компьютеры» — отключи его там.";

/// Адрес для чтения глазами: без «https://» и косой черты в конце.
fn bare(url: &str) -> &str {
    let url = url.trim();
    let url = ["https://", "http://", "HTTPS://", "HTTP://"]
        .iter()
        .find_map(|scheme| url.strip_prefix(scheme))
        .unwrap_or(url);
    url.trim_end_matches('/')
}

/// «4:05» — сколько осталось до конца срока кода.
fn mss(ms: f64) -> String {
    let s = (ms / 1000.0).ceil().max(0.0) as u64;
    format!("{}:{:02}", s / 60, s % 60)
}

/// Сейчас, мс с 1970 года: так программа пишет срок кода.
fn now_ms() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64() * 1000.0)
}

/// Первый экран MixPilot, пока никто не вошёл: ни выбора режима, ни уроков до входа. Строка
/// состояния над экраном остаётся.
pub(crate) fn screen(app: &mut StudentApp, ui: &mut Ui, account: &Account, actions: &mut Vec<Action>) {
    centered(ui, 600.0, |ui| {
        title(ui);
        muted(
            ui,
            "Сначала войди через свой аккаунт MChat: так уроки и экзамены запишутся на тебя, а итоги попадут \
             в твой журнал на сайте.",
        );
        ui.add_space(12.0);
        panel(app, ui, account, actions);
        ui.add_space(12.0);
        // журнал работы уходит и до входа: об этом говорит строка панели, выключатель — здесь
        journal::line(app, ui, actions, true);
    });
}

/// Блок «Ученик»: кто вошёл, а если никто — список тех, кто уже занимался на этом компьютере, и
/// «Войти через MChat».
pub(crate) fn panel(app: &mut StudentApp, ui: &mut Ui, account: &Account, actions: &mut Vec<Action>) {
    theme::tile_frame()
        .inner_margin(egui::Margin::symmetric(16, 14))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            if let Some(who) = &account.active {
                signed_in(app, ui, account, who, actions);
            } else if matches!(account.link.phase.as_str(), "starting" | "waiting") {
                code(app, ui, account, actions);
            } else {
                choose(app, ui, account, actions);
            }
        });
}

/// Ученик вошёл: его имя, «Сменить ученика» и «Выйти и забыть на этом компьютере».
fn signed_in(
    app: &StudentApp,
    ui: &mut Ui,
    account: &Account,
    who: &crate::model::Person,
    actions: &mut Vec<Action>,
) {
    let enabled = app.connected && app.sign_in.busy.is_none();
    small(ui, "Ученик");
    ui.horizontal_wrapped(|ui| {
        ui.label(RichText::new(&who.display_name).font(theme::strong(18.0)));
        if let Some(username) = &who.username {
            muted(ui, format!("@{username}"));
        }
    });
    let site = account
        .site
        .as_deref()
        .map(|s| format!(" ({s})"))
        .unwrap_or_default();
    small(
        ui,
        format!("Вход через MChat{site}: итоги уроков уходят туда, в раздел «Практика в MixPilot»."),
    );
    ui.add_space(4.0);
    ui.horizontal_wrapped(|ui| {
        if ui
            .add_enabled(enabled, Button::new("Сменить ученика"))
            .on_hover_text("за компьютер садится другой ученик: он выберет себя из списка или войдёт по коду")
            .clicked()
        {
            actions.push(Action::Account(AccountCall::SignOut));
        }
        if ui
            .add_enabled(enabled, egui::Link::new("Выйти и забыть на этом компьютере"))
            .on_hover_text("отключить этот компьютер от аккаунта MChat и убрать имя из списка")
            .clicked()
        {
            actions.push(Action::AskForget {
                user: who.user_id.clone(),
                name: who.display_name.clone(),
            });
        }
    });
    errors(app, ui);
}

/// Код на экране: QR-код для телефона и восемь цифр для страницы сайта.
fn code(app: &StudentApp, ui: &mut Ui, account: &Account, actions: &mut Vec<Action>) {
    let link = &account.link;
    let waiting = link.phase == "waiting";
    ui.label(RichText::new("Вход через MChat").font(theme::strong(15.0)));
    ui.add_space(4.0);
    match link.url.as_deref().filter(|_| waiting) {
        None => {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label("Прошу код у MChat…");
            });
        }
        Some(url) => {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 16.0;
                qr::show(ui, url, QR_SIDE, "QR-код для входа через MChat");
                ui.vertical(|ui| {
                    ui.add(Label::new("Наведи камеру своего телефона на код и нажми «Подключить».").wrap());
                    ui.add_space(4.0);
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing.x = 0.0;
                        ui.label("Или открой ");
                        ui.label(
                            RichText::new(bare(link.manual_url.as_deref().unwrap_or("")))
                                .font(theme::strong(13.5)),
                        );
                        ui.label(" там, где ты уже вошёл в MChat, и введи код:");
                    });
                    ui.add_space(4.0);
                    if let Some(code) = &link.code {
                        let response = ui.label(
                            RichText::new(code)
                                .font(egui::FontId::monospace(26.0))
                                .color(theme::text()),
                        );
                        response.widget_info(|| {
                            WidgetInfo::labeled(Role::Label, true, format!("Код входа {code}"))
                        });
                    }
                    if let Some(expires) = link.expires_at {
                        let left = expires - now_ms();
                        // часы сайта и компьютера могут расходиться: нелепый остаток не показываем
                        if left <= 3_600_000.0 {
                            small(ui, format!("Код действует ещё {}.", mss(left)));
                        }
                        ui.ctx().request_repaint_after(Duration::from_millis(500));
                    }
                    if let Some(note) = &link.note {
                        tinted(ui, note, theme::warning());
                    }
                });
            });
        }
    }
    ui.add_space(6.0);
    small(
        ui,
        "Пароль на этом компьютере вводить не нужно: вход подтверждается на сайте, а здесь ученик появится сам.",
    );
    let cancelling = app.sign_in.busy == Some(AccountCall::Cancel);
    if ui
        .add_enabled(app.connected && !cancelling, Button::new("Отмена"))
        .clicked()
    {
        actions.push(Action::Account(AccountCall::Cancel));
    }
    errors(app, ui);
}

/// Почему вход по коду не вышел.
fn failure(account: &Account) -> Option<String> {
    let link = &account.link;
    Some(match link.phase.as_str() {
        "denied" => "На сайте нажали «Это не я» — вход отменён. Если это был ты, получи новый код.".into(),
        "expired" => "Код истёк: он действует десять минут. Получи новый.".into(),
        "closed" => {
            "В MChat этому аккаунту закрыт раздел «Обучение». Попроси преподавателя открыть доступ и \
                     войди ещё раз."
                .into()
        }
        "error" => link
            .note
            .clone()
            .unwrap_or_else(|| "MChat не выдал код — попробуй ещё раз.".into()),
        _ => return None,
    })
}

/// Никто не вошёл: выбрать себя из списка или войти по коду.
fn choose(app: &mut StudentApp, ui: &mut Ui, account: &Account, actions: &mut Vec<Action>) {
    let busy = !app.connected || app.sign_in.busy.is_some();
    ui.label(RichText::new("Ученик: вход через MChat").font(theme::strong(15.0)));
    let failed = failure(account);
    if let Some(failed) = &failed {
        tinted(ui, failed, theme::warning());
    }
    if let Some(note) = &app.sign_in.note {
        tinted(ui, note, theme::warning());
    }
    let some = !account.profiles.is_empty();
    if some {
        ui.add_space(4.0);
        small(
            ui,
            "Уже занимался на этом компьютере? Выбери себя — интернет для этого не нужен.",
        );
        if account.profiles.len() > FIND_AFTER {
            ui.add(
                egui::TextEdit::singleline(&mut app.sign_in.find)
                    .hint_text("Найти себя по имени")
                    .desired_width(f32::INFINITY),
            );
        }
        let find = app.sign_in.find.trim().to_lowercase();
        let shown: Vec<&Profile> = account
            .profiles
            .iter()
            .filter(|p| {
                find.is_empty()
                    || format!("{} {}", p.display_name, p.username.as_deref().unwrap_or(""))
                        .to_lowercase()
                        .contains(&find)
            })
            .collect();
        for profile in &shown {
            profile_row(ui, profile, busy, account.enabled, actions);
        }
        if shown.is_empty() {
            small(ui, "никого с таким именем в списке нет");
        }
        ui.add_space(4.0);
    }
    let text = if app.sign_in.busy == Some(AccountCall::Link) {
        "Прошу код у MChat…"
    } else if failed.is_some() {
        "Получить новый код"
    } else if some {
        "Меня нет в списке — войти через MChat"
    } else {
        "Войти через MChat"
    };
    let button = if some && failed.is_none() {
        Button::new(text)
    } else {
        primary(text)
    };
    if ui
        .add_enabled(account.enabled && !busy, button.min_size(vec2(0.0, 30.0)))
        .clicked()
    {
        actions.push(Action::Account(AccountCall::Link));
    }
    if account.enabled {
        let site = account
            .site
            .as_deref()
            .map(|s| format!(" на {s}"))
            .unwrap_or_default();
        small(
            ui,
            format!(
                "Появится QR-код: вход подтверждается со своего телефона{site}, пароль здесь вводить не нужно. Для \
                 первого входа нужны интернет и аккаунт MChat. Без входа урок не начнётся."
            ),
        );
    } else {
        let rest = if some {
            ", новый ученик войти не сможет"
        } else {
            ", а без входа урок не начнётся"
        };
        tinted(
            ui,
            format!(
                "Вход через MChat выключен в настройках этой установки (config.json: mchatUrl){rest}. Верни адрес \
                 MChat в настройки и перезапусти MixPilot."
            ),
            theme::warning(),
        );
    }
    // что программа сама сообщает в MChat о своей работе — те же слова, что у страницы ученика
    if let Some(journal) = app.status.as_ref().and_then(|s| s.journal.as_ref()) {
        if journal.enabled && journal.on {
            small(
                ui,
                "MixPilot отправляет в MChat журнал работы программы: сбои, связь с пультом и плеером, итог \
                 проверки стенда. После входа в нём будет номер твоего аккаунта, но не имя. Имён учеников, оценок и \
                 файлов в журнале нет; выключить отправку можно строкой внизу экрана.",
            );
        }
    }
    errors(app, ui);
}

/// Строка списка «уже занимались на этом компьютере».
fn profile_row(ui: &mut Ui, profile: &Profile, busy: bool, can_link: bool, actions: &mut Vec<Action>) {
    let name = profile.display_name.clone();
    if profile.linked {
        let response = ui
            .add_enabled_ui(!busy, |ui| {
                ui.scope_builder(egui::UiBuilder::new().sense(Sense::click()), |ui| {
                    let hovered = ui.response().hovered();
                    egui::Frame::NONE
                        .fill(if hovered && !busy {
                            theme::button_hover()
                        } else {
                            theme::button()
                        })
                        .stroke(Stroke::new(1.0, theme::field_edge()))
                        .corner_radius(theme::RADIUS)
                        .inner_margin(egui::Margin::symmetric(10, 6))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            // текст строки не выделяется: щелчок по имени выбирает ученика
                            ui.horizontal(|ui| {
                                ui.add(
                                    Label::new(RichText::new(&name).font(theme::strong(14.0)))
                                        .selectable(false),
                                );
                                if let Some(username) = &profile.username {
                                    ui.add(
                                        Label::new(
                                            RichText::new(format!("@{username}")).color(theme::text_dim()),
                                        )
                                        .selectable(false),
                                    );
                                }
                            });
                        });
                })
                .response
            })
            .inner;
        response.widget_info(|| WidgetInfo::labeled(Role::Button, !busy, format!("Это я: {name}")));
        if !busy && response.clicked() {
            actions.push(Action::Account(AccountCall::Select(profile.user_id.clone())));
        }
        return;
    }
    egui::Frame::NONE
        .fill(theme::window())
        .stroke(Stroke::new(1.0, theme::border()))
        .corner_radius(theme::RADIUS)
        .inner_margin(egui::Margin::symmetric(10, 6))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.label(RichText::new(&name).font(theme::strong(14.0)).color(theme::text_dim()));
                    small(ui, "нужно войти заново");
                })
                .response
                .on_hover_text(
                    "этот компьютер отключили от ученика в MChat (или убрали токен): нужно войти по коду заново",
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let cross = cross_button(ui, !busy, &format!("Убрать «{name}» из списка на этом компьютере"))
                        .on_hover_text("убрать из списка на этом компьютере");
                    if cross.clicked() {
                        actions.push(Action::AskForget {
                            user: profile.user_id.clone(),
                            name: name.clone(),
                        });
                    }
                    let again = ui.add_enabled(!busy && can_link, Button::new("Войти"));
                    again.widget_info(|| {
                        WidgetInfo::labeled(Role::Button, !busy && can_link, format!("Войти заново: {name}"))
                    });
                    if again.clicked() {
                        actions.push(Action::Account(AccountCall::Link));
                    }
                });
            });
        });
}

/// Кнопка-крестик: крестик нарисован линиями, в шрифтах окна такого знака нет.
fn cross_button(ui: &mut Ui, enabled: bool, name: &str) -> egui::Response {
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let (rect, response) = ui.allocate_exact_size(vec2(26.0, 24.0), sense);
    response.widget_info(|| WidgetInfo::labeled(Role::Button, enabled, name));
    let fill = if !enabled {
        theme::strip()
    } else if response.is_pointer_button_down_on() {
        theme::button_down()
    } else if response.hovered() {
        theme::button_hover()
    } else {
        theme::tool()
    };
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 4.0, fill);
    let (c, d) = (rect.center(), 4.0);
    let stroke = Stroke::new(
        1.5,
        if enabled {
            theme::text()
        } else {
            theme::text_faint()
        },
    );
    painter.line_segment([c + vec2(-d, -d), c + vec2(d, d)], stroke);
    painter.line_segment([c + vec2(-d, d), c + vec2(d, -d)], stroke);
    response
}

fn errors(app: &StudentApp, ui: &mut Ui) {
    if let Some(error) = &app.sign_in.error {
        tinted(ui, error, theme::error());
    }
}

/// Спросить, убрать ли ученика с компьютера. Пока окно открыто, клавиши урока молчат.
pub(crate) fn forget_dialog(app: &StudentApp, ctx: &egui::Context, actions: &mut Vec<Action>) {
    let Some(forget) = &app.sign_in.forget else {
        return;
    };
    let modal = egui::Modal::new(Id::unique("forget")).show(ctx, |ui| {
        ui.set_width(440.0_f32.min(ctx.content_rect().width() - 80.0));
        ui.label(
            RichText::new(format!("Убрать «{}» с этого компьютера?", forget.name)).font(theme::strong(16.0)),
        );
        ui.add_space(6.0);
        ui.add(
            Label::new(
                "Компьютер отключится от аккаунта в MChat, имя исчезнет из списка. Отчёты на диске останутся. \
                 Итоги, которые ещё не ушли в MChat, будут ждать следующего входа этого ученика.",
            )
            .wrap(),
        );
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            if ui.add(primary("Убрать")).clicked() {
                actions.push(Action::Account(AccountCall::Forget(forget.user.clone())));
                actions.push(Action::CloseForget);
            }
            if ui.button("Отмена").clicked() {
                actions.push(Action::CloseForget);
            }
        });
    });
    if modal.should_close() {
        actions.push(Action::CloseForget);
    }
}

/// Строка состояния: кто вошёл (пока урока нет — в уроке имя и так на виду) и что застряло по
/// дороге в MChat. Пока очередь просто отправляет, молчим.
pub(crate) fn badge(ui: &mut Ui, status: &Status, in_lesson: bool) {
    if let Some(who) = status.signed_in() {
        if !in_lesson {
            let hint = match &who.username {
                Some(username) => format!("ученик вошёл через MChat · @{username}"),
                None => "ученик вошёл через MChat".into(),
            };
            ui.label(&who.display_name).on_hover_text(hint);
        }
    }
    let Some(outbox) = status.outbox.as_ref().filter(|o| o.enabled && o.pending > 0) else {
        return;
    };
    let why = if outbox.waiting > 0 {
        "итоги ждут входа ученика через MChat: этот компьютер отключили от него на сайте".to_string()
    } else if let Some(error) = &outbox.error {
        format!("итоги ждут связи с MChat и уйдут сами: {error}")
    } else {
        return;
    };
    ui.label(RichText::new(format!("MChat: ждёт отправки {}", outbox.pending)).color(theme::warning()))
        .on_hover_text(why);
}

/// Что с итогом урока для MChat: строка на экране «Урок закончен». Урок шёл без входа — сказать
/// нечего.
pub(crate) fn result_line(ui: &mut Ui, result: Option<&LessonResult>, outbox: Option<&Outbox>) {
    let Some(result) = result else {
        return;
    };
    let (text, color) = match result.state.as_str() {
        "sent" => {
            let credit = match result.credited {
                None => String::new(),
                Some(c) if c.courses > 0 => {
                    let many = if c.courses > 1 {
                        format!(" (курсов: {})", c.courses)
                    } else {
                        String::new()
                    };
                    format!(" Практика засчитана, и курс пройден целиком{many}!")
                }
                Some(c) if c.lessons == 1 => " Практика засчитана: в курсе закрыт урок.".into(),
                Some(c) => format!(" Практика засчитана: в курсах закрыто уроков: {}.", c.lessons),
            };
            let text = format!("Итог урока отправлен в MChat — он в разделе «Практика в MixPilot».{credit}");
            ui.horizontal(|ui| {
                crate::steps::mark(ui, crate::model::CheckStatus::Ok);
                tinted(ui, text, theme::ok());
            });
            return;
        }
        "failed" => {
            let why = result
                .error
                .as_deref()
                .map(|e| format!(": {e}"))
                .unwrap_or_default();
            (
                format!(
                    "MChat не принял итог урока{why}. Отчёт сохранён на этом компьютере — покажи его преподавателю."
                ),
                theme::error(),
            )
        }
        _ => match outbox {
            Some(outbox) if !outbox.enabled => (
                "Итог урока сохранён на этом компьютере. Отправка в MChat выключена в настройках (config.json: \
                 mchatUrl)."
                    .into(),
                theme::warning(),
            ),
            None => (
                "Итог урока сохранён на этом компьютере. Отправка в MChat выключена в настройках (config.json: \
                 mchatUrl)."
                    .into(),
                theme::warning(),
            ),
            _ if result.needs_sign_in => (
                "Итог урока ждёт: этот компьютер отключили от ученика в MChat. Войди через MChat заново — итог \
                 уйдёт сам."
                    .into(),
                theme::warning(),
            ),
            Some(Outbox {
                error: Some(error), ..
            }) => (
                format!(
                    "Итог урока сохранён и уйдёт в MChat сам, как только появится связь ({error}). Программу можно \
                     закрыть: отправка продолжится при следующем запуске."
                ),
                theme::warning(),
            ),
            Some(_) => ("Отправляю итог урока в MChat…".into(), theme::text_dim()),
        },
    };
    tinted(ui, text, color);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_address_for_the_eyes_and_the_clock_of_the_code() {
        assert_eq!(bare("https://mchat-ai.com/link/"), "mchat-ai.com/link");
        assert_eq!(bare("mchat-ai.com"), "mchat-ai.com");
        assert_eq!(mss(600_000.0), "10:00");
        assert_eq!(mss(61_001.0), "1:02");
        assert_eq!(mss(-5.0), "0:00");
    }
}
