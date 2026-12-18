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
use egui::{
    pos2, vec2, Align, Button, Color32, Label, Layout, Rect, RichText, Role, Sense, Stroke, StrokeKind, Ui,
    WidgetInfo,
};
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
        .inner_margin(egui::Margin::symmetric(18, 16))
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
    ui.label(RichText::new("Ученик").font(theme::strong(crate::screens::TILE_TITLE)));
    ui.add_space(2.0);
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
    ui.label(RichText::new("Ученик: вход через MChat").font(theme::strong(crate::screens::TILE_TITLE + 2.0)));
    let failed = failure(account);
    if let Some(failed) = &failed {
        tinted(ui, failed, theme::warning());
    }
    if let Some(note) = &app.sign_in.note {
        tinted(ui, note, theme::warning());
    }
    let some = !account.profiles.is_empty();
    if some {
        ui.add_space(2.0);
        muted(
            ui,
            "Уже занимался на этом компьютере? Нажми на своё имя — интернет не нужен.",
        );
        ui.add_space(6.0);
        if account.profiles.len() > FIND_AFTER {
            ui.add(
                egui::TextEdit::singleline(&mut app.sign_in.find)
                    .hint_text("Найти себя по имени")
                    .desired_width(f32::INFINITY),
            );
            ui.add_space(4.0);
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
        ui.scope(|ui| {
            ui.spacing_mut().item_spacing.y = ROW_GAP;
            for profile in &shown {
                profile_row(ui, profile, busy, account.enabled, actions);
            }
        });
        if shown.is_empty() {
            small(ui, "никого с таким именем в списке нет");
        }
        ui.add_space(4.0);
        or_line(ui);
        ui.add_space(4.0);
    } else {
        ui.add_space(8.0);
    }
    let asking = app.sign_in.busy == Some(AccountCall::Link);
    let text = if asking {
        "Прошу код у MChat…"
    } else if failed.is_some() {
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
    if wide_button(ui, text, look, account.enabled && !busy, asking).clicked() {
        actions.push(Action::Account(AccountCall::Link));
    }
    ui.add_space(2.0);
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

/// Высота строки ученика в списке «уже занимались на этом компьютере».
const ROW_HEIGHT: f32 = 64.0;
/// Промежуток между строками списка.
const ROW_GAP: f32 = 8.0;
/// Сторона кружка с первыми буквами имени.
const AVATAR: f32 = 40.0;
/// Высота плашки «Войти» справа в строке ученика.
const PILL_HEIGHT: f32 = 36.0;
/// Высота крупной кнопки «Войти через MChat».
const WIDE_HEIGHT: f32 = 52.0;
/// Поля внутри строки ученика и крупной кнопки.
const PAD: f32 = 12.0;

/// Строка списка «уже занимались на этом компьютере».
fn profile_row(ui: &mut Ui, profile: &Profile, busy: bool, can_link: bool, actions: &mut Vec<Action>) {
    if profile.linked {
        if person_button(ui, profile, !busy).clicked() && !busy {
            actions.push(Action::Account(AccountCall::Select(profile.user_id.clone())));
        }
    } else {
        offline_row(ui, profile, busy, can_link, actions);
    }
}

/// Ученик, к которому компьютер подключён: вся строка — крупная кнопка. Слева кружок с первыми
/// буквами имени, имя и @ник, справа плашка «Войти →». Под мышью строка приподнимается и
/// обводится цветом акцента, указатель — рука.
fn person_button(ui: &mut Ui, profile: &Profile, enabled: bool) -> egui::Response {
    let name = profile.display_name.as_str();
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), ROW_HEIGHT), sense);
    response.widget_info(|| WidgetInfo::labeled(Role::Button, enabled, format!("Это я: {name}")));
    if ui.is_rect_visible(rect) {
        let hovered = enabled && response.hovered();
        let down = enabled && response.is_pointer_button_down_on();
        let mut painter = ui.painter().clone();
        if !enabled {
            painter.multiply_opacity(0.55);
        }
        // под мышью строка приподнимается: тень глубже, рисунок на точку выше
        let card = if hovered && !down {
            rect.translate(vec2(0.0, -1.0))
        } else {
            rect
        };
        let shadow = if hovered {
            theme::shadow_raised()
        } else {
            theme::shadow()
        };
        painter.add(shadow.as_shape(card, theme::RADIUS));
        let (fill, edge) = if down {
            (theme::accent_tint(), Stroke::new(1.5, theme::accent()))
        } else if hovered {
            (theme::button_hover(), Stroke::new(1.5, theme::accent()))
        } else {
            (theme::button(), Stroke::new(1.0, theme::field_edge()))
        };
        painter.rect(card, theme::RADIUS, fill, edge, StrokeKind::Inside);
        let middle = card.center().y;
        let avatar = Rect::from_center_size(
            pos2(card.left() + PAD + AVATAR / 2.0, middle),
            vec2(AVATAR, AVATAR),
        );
        paint_avatar(&painter, avatar, name, theme::accent_tint(), theme::accent());
        // плашка «Войти →» справа: залита акцентом, как главные кнопки
        let word = painter.layout_no_wrap("Войти  →".to_owned(), theme::strong(15.0), theme::on_accent());
        let pill_width = (word.size().x + 32.0).max(104.0);
        let pill = Rect::from_center_size(
            pos2(card.right() - PAD - pill_width / 2.0, middle),
            vec2(pill_width, PILL_HEIGHT),
        );
        let pill_fill = if hovered {
            theme::accent().lerp_to_gamma(theme::text(), 0.12)
        } else {
            theme::accent()
        };
        painter.rect_filled(pill, PILL_HEIGHT / 2.0, pill_fill);
        painter.galley(pill.center() - word.size() / 2.0, word, theme::on_accent());
        // имя крупно, под ним @ник; длинное обрезается многоточием
        let left = avatar.right() + 14.0;
        let room = (pill.left() - 12.0 - left).max(40.0);
        let title = one_line(&painter, name, theme::strong(18.0), theme::text(), room);
        let nick = profile.username.as_deref().filter(|u| !u.is_empty()).map(|u| {
            one_line(
                &painter,
                &format!("@{u}"),
                egui::FontId::proportional(14.0),
                theme::text_dim(),
                room,
            )
        });
        let height = title.size().y + nick.as_ref().map_or(0.0, |n| n.size().y + 1.0);
        let mut y = middle - height / 2.0;
        let title_height = title.size().y;
        painter.galley(pos2(left, y), title, theme::text());
        y += title_height + 1.0;
        if let Some(nick) = nick {
            painter.galley(pos2(left, y), nick, theme::text_dim());
        }
        if response.has_focus() {
            focus_ring(&painter, card);
        }
    }
    if enabled {
        response.on_hover_cursor(egui::CursorIcon::PointingHand)
    } else {
        response
    }
}

/// Ученик, от которого компьютер отключили на сайте: строка не нажимается, справа — «Войти»
/// (вход по коду заново) и крестик «убрать из списка».
fn offline_row(ui: &mut Ui, profile: &Profile, busy: bool, can_link: bool, actions: &mut Vec<Action>) {
    let name = profile.display_name.clone();
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), ROW_HEIGHT), Sense::hover());
    ui.painter().rect(
        rect,
        theme::RADIUS,
        theme::window(),
        Stroke::new(1.0, theme::border()),
        StrokeKind::Inside,
    );
    let inner = rect.shrink2(vec2(PAD, 0.0));
    let mut row = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(inner)
            .layout(Layout::left_to_right(Align::Center)),
    );
    row.spacing_mut().item_spacing.x = 14.0;
    let (avatar, _) = row.allocate_exact_size(vec2(AVATAR, AVATAR), Sense::hover());
    paint_avatar(row.painter(), avatar, &name, theme::rail(), theme::text_faint());
    row.with_layout(Layout::right_to_left(Align::Center), |ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        let cross = cross_button(
            ui,
            !busy,
            &format!("Убрать «{name}» из списка на этом компьютере"),
        )
        .on_hover_text("убрать из списка на этом компьютере");
        if cross.clicked() {
            actions.push(Action::AskForget {
                user: profile.user_id.clone(),
                name: name.clone(),
            });
        }
        let enabled = !busy && can_link;
        let again = ui.add_enabled(enabled, second_pill("Войти"));
        again.widget_info(|| WidgetInfo::labeled(Role::Button, enabled, format!("Войти заново: {name}")));
        let again = if enabled {
            again.on_hover_cursor(egui::CursorIcon::PointingHand)
        } else {
            again
        };
        if again.clicked() {
            actions.push(Action::Account(AccountCall::Link));
        }
        ui.with_layout(Layout::top_down(Align::Min), |ui| {
            ui.spacing_mut().item_spacing.y = 1.0;
            // по высоте строки: имя и пометка — посередине
            let height = 22.0 + 18.0;
            ui.add_space(((ui.available_height() - height) / 2.0).max(0.0));
            ui.add(
                Label::new(
                    RichText::new(&name)
                        .font(theme::strong(16.0))
                        .color(theme::text_dim()),
                )
                .truncate(),
            );
            small(ui, "нужно войти заново");
        })
        .response
        .on_hover_text(
            "этот компьютер отключили от ученика в MChat (или убрали токен): нужно войти по коду заново",
        );
    });
}

/// Кнопка с каймой и надписью цвета акцента, скруглённая, как плашка «Войти» в строке ученика.
fn second_pill(text: &str) -> Button<'static> {
    Button::new(
        RichText::new(text)
            .font(theme::strong(15.0))
            .color(theme::accent()),
    )
    .fill(theme::tile())
    .stroke(Stroke::new(1.5, theme::accent()))
    .corner_radius(PILL_HEIGHT / 2.0)
    .min_size(vec2(96.0, PILL_HEIGHT))
}

/// Текст в одну строку не шире `width`: что не влезло, заменяется многоточием.
fn one_line(
    painter: &egui::Painter,
    text: &str,
    font: egui::FontId,
    color: Color32,
    width: f32,
) -> std::sync::Arc<egui::Galley> {
    let mut job = egui::text::LayoutJob::simple_singleline(text.to_owned(), font, color);
    job.wrap = egui::text::TextWrapping::truncate_at_width(width);
    painter.layout_job(job)
}

/// Первые буквы имени и фамилии для кружка в строке ученика: «Аня Смирнова» — «АС», «Боря» — «Б».
fn initials(name: &str) -> String {
    name.split_whitespace()
        .filter_map(|word| word.chars().find(|c| c.is_alphanumeric()))
        .take(2)
        .flat_map(char::to_uppercase)
        .collect()
}

/// Кружок с первыми буквами имени.
fn paint_avatar(painter: &egui::Painter, rect: Rect, name: &str, fill: Color32, ink: Color32) {
    painter.circle_filled(rect.center(), rect.width() / 2.0, fill);
    let letters = initials(name);
    if letters.is_empty() {
        return;
    }
    let galley = painter.layout_no_wrap(letters, theme::strong(16.0), ink);
    painter.galley(rect.center() - galley.size() / 2.0, galley, ink);
}

/// Черта с «или» посередине: выбрать себя из списка — или войти по коду.
fn or_line(ui: &mut Ui) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 22.0), Sense::hover());
    let painter = ui.painter();
    let galley = painter.layout_no_wrap(
        "или".to_owned(),
        egui::FontId::proportional(13.5),
        theme::text_faint(),
    );
    let middle = rect.center();
    let half = galley.size().x / 2.0 + 12.0;
    let line = Stroke::new(1.0, theme::border());
    painter.hline(rect.left()..=middle.x - half, middle.y, line);
    painter.hline(middle.x + half..=rect.right(), middle.y, line);
    painter.galley(middle - galley.size() / 2.0, galley, theme::text_faint());
}

/// Вид крупной кнопки входа.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Look {
    /// Залита акцентом: главное действие экрана.
    Main,
    /// Кайма и надпись цвета акцента: действие рядом с главным.
    Second,
}

/// Крупная кнопка во всю ширину блока: значок QR-кода и надпись посередине. Пока программа просит
/// код у MChat, вместо значка крутится колёсико.
fn wide_button(ui: &mut Ui, text: &str, look: Look, enabled: bool, waiting: bool) -> egui::Response {
    let width = ui.available_width();
    let (icon, gap) = (22.0, 12.0);
    // надпись переносится, только если не влезает в узкую колонку
    let galley = ui.painter().layout(
        text.to_owned(),
        theme::strong(16.0),
        Color32::PLACEHOLDER,
        (width - 2.0 * PAD - icon - gap).max(80.0),
    );
    let height = WIDE_HEIGHT.max(galley.size().y + 20.0);
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let (rect, response) = ui.allocate_exact_size(vec2(width, height), sense);
    response.widget_info(|| WidgetInfo::labeled(Role::Button, enabled, text));
    if ui.is_rect_visible(rect) {
        let hovered = enabled && response.hovered();
        let down = enabled && response.is_pointer_button_down_on();
        let (fill, edge, ink) = match (look, enabled) {
            (_, false) => (
                theme::rail(),
                Stroke::new(1.0, theme::border()),
                theme::text_faint(),
            ),
            (Look::Main, true) => {
                let fill = if down {
                    theme::accent().lerp_to_gamma(theme::window(), 0.18)
                } else if hovered {
                    theme::accent().lerp_to_gamma(theme::text(), 0.12)
                } else {
                    theme::accent()
                };
                (fill, Stroke::NONE, theme::on_accent())
            }
            (Look::Second, true) => {
                let fill = if down {
                    theme::accent_tint().lerp_to_gamma(theme::accent(), 0.2)
                } else if hovered {
                    theme::accent_tint()
                } else {
                    theme::button()
                };
                let edge = Stroke::new(if hovered { 2.0 } else { 1.5 }, theme::accent());
                (fill, edge, theme::accent())
            }
        };
        let painter = ui.painter();
        if enabled {
            painter.add(theme::shadow().as_shape(rect, theme::RADIUS));
        }
        painter.rect(rect, theme::RADIUS, fill, edge, StrokeKind::Inside);
        let total = icon + gap + galley.size().x;
        let left = (rect.center().x - total / 2.0).max(rect.left() + PAD);
        let mark = Rect::from_center_size(pos2(left + icon / 2.0, rect.center().y), vec2(icon, icon));
        if waiting {
            egui::Spinner::new().size(icon).color(ink).paint_at(ui, mark);
        } else {
            paint_qr_mark(painter, mark, ink);
        }
        let at = pos2(mark.right() + gap, rect.center().y - galley.size().y / 2.0);
        painter.galley(at, galley, ink);
        if response.has_focus() {
            focus_ring(painter, rect);
        }
    }
    if enabled {
        response.on_hover_cursor(egui::CursorIcon::PointingHand)
    } else {
        response
    }
}

/// Рамка цвета акцента вокруг кнопки, до которой дошли клавишей Tab.
fn focus_ring(painter: &egui::Painter, rect: Rect) {
    painter.rect_stroke(
        rect.expand(3.0),
        theme::RADIUS + 3,
        Stroke::new(2.0, theme::accent()),
        StrokeKind::Outside,
    );
}

/// Значок QR-кода: три квадрата с точкой по углам и клетки между ними. Рисуется линиями: такого
/// знака в шрифтах окна нет. Рисунок задан в квадрате 22×22.
fn paint_qr_mark(painter: &egui::Painter, rect: Rect, color: Color32) {
    let k = rect.width() / 22.0;
    let at = |x: f32, y: f32| rect.min + vec2(x * k, y * k);
    let corner = |x: f32, y: f32| {
        painter.rect_stroke(
            Rect::from_min_size(at(x, y), vec2(9.0 * k, 9.0 * k)),
            1.0 * k,
            Stroke::new(1.8 * k, color),
            StrokeKind::Inside,
        );
        painter.rect_filled(
            Rect::from_min_size(at(x + 3.0, y + 3.0), vec2(3.0 * k, 3.0 * k)),
            0.0,
            color,
        );
    };
    corner(0.0, 0.0);
    corner(13.0, 0.0);
    corner(0.0, 13.0);
    for (x, y) in [
        (13.0, 13.0),
        (19.0, 13.0),
        (16.0, 16.0),
        (13.0, 19.0),
        (19.0, 19.0),
    ] {
        painter.rect_filled(Rect::from_min_size(at(x, y), vec2(3.0 * k, 3.0 * k)), 0.0, color);
    }
}

/// Кнопка-крестик: крестик нарисован линиями, в шрифтах окна такого знака нет.
fn cross_button(ui: &mut Ui, enabled: bool, name: &str) -> egui::Response {
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let (rect, response) = ui.allocate_exact_size(vec2(PILL_HEIGHT, PILL_HEIGHT), sense);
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
    painter.rect(
        rect,
        PILL_HEIGHT / 2.0,
        fill,
        Stroke::new(1.0, theme::field_edge()),
        StrokeKind::Inside,
    );
    let (c, d) = (rect.center(), 5.0);
    let stroke = Stroke::new(
        1.6,
        if enabled {
            theme::text()
        } else {
            theme::text_faint()
        },
    );
    painter.line_segment([c + vec2(-d, -d), c + vec2(d, d)], stroke);
    painter.line_segment([c + vec2(-d, d), c + vec2(d, -d)], stroke);
    if response.has_focus() {
        focus_ring(ui.painter(), rect);
    }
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
    let title = format!("Убрать «{}» с этого компьютера?", forget.name);
    let modal = crate::screens::dialog(ctx, "forget", 460.0, &title, "", |ui, part| match part {
        crate::screens::Part::Body => {
            ui.add(
                Label::new(
                    "Компьютер отключится от аккаунта в MChat, имя исчезнет из списка. Отчёты на диске останутся. \
                     Итоги, которые ещё не ушли в MChat, будут ждать следующего входа этого ученика.",
                )
                .wrap(),
            );
        }
        crate::screens::Part::Foot => {
            if ui.add(primary("Убрать")).clicked() {
                actions.push(Action::Account(AccountCall::Forget(forget.user.clone())));
                actions.push(Action::CloseForget);
            }
            if ui.button("Отмена").clicked() {
                actions.push(Action::CloseForget);
            }
        }
    });
    if modal.should_close() {
        actions.push(Action::CloseForget);
    }
}

/// Итоги уроков ждут отправки в MChat: слово в верхней строке. Имя вошедшего ученика стоит в
/// пути слева.
pub(crate) fn waiting(ui: &mut Ui, status: &Status) {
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

    #[test]
    fn letters_in_the_circle_of_a_student() {
        assert_eq!(initials("Аня Смирнова"), "АС");
        assert_eq!(initials("Боря"), "Б");
        assert_eq!(initials("  вера   павлова  младшая "), "ВП");
        assert_eq!(initials("«Лёва» Котов"), "ЛК");
        assert_eq!(initials(""), "");
    }
}
