//! Окна поверх экранов Studio: обновление, «Сообщить о проблеме», журнал работы, «убрать человека».

use super::shell::{Act, Window};
use mixpilot_mchat::cloud::Cloud;
use mixpilot_mchat::issue::{Attached, Part as Attachment, Report, Sent};
use mixpilot_mchat::text;
use mixpilot_mchat::update::{Phase, Update};
use mixpilot_mchat::upload::Sending;
use mixpilot_ui::page::{dialog, muted, notice, primary, progress_line, small, tinted, Part};
use mixpilot_ui::{markdown, os, people, theme};

use egui::{
    Align, Button, Context, Label, Layout, RichText, TextEdit, TextStyle, TextWrapMode, Ui, WidgetText,
};
use std::path::PathBuf;

/// Что в журнале есть.
const WHAT: &str =
    "запуск, скорость и сбои программы, начало и конец уроков, запись и экспорт, звуковая карта, \
                    обновления и загрузка записей";
/// Чего в журнале нет.
const NOT: &str =
    "Имён, оценок, названий проектов и файлов, звука, имени компьютера и его пользователя в журнале \
                   нет: пути к папкам заменены метками. После входа в нём есть номер вашего аккаунта MChat.";
/// Что в нём есть о чате с ИИ у того, кому он открыт.
const CHAT: &str =
    "О чате с ИИ записывается вид просьбы (послушать, нарезать, сдвинуть край), сколько он работал и что вы \
     поправили после нарезки. Самих слов, ваших и с записи, в журнале нет.";
/// То же у того, чьи просьбы сайт разрешил записывать.
const CHAT_WORDS: &str =
    "Исключение — чат с ИИ: ваши просьбы записываются дословно, вместе с именами в них. Видит их только \
     владелец MixPilot. Ещё записывается, сколько чат работал и что вы поправили после нарезки. Слов с записи в \
     журнале нет.";

// ---------------------------------------------------------------- человек

/// Убрать человека с этого компьютера?
pub(super) fn forget(ctx: &Context, user: &str, name: &str, acts: &mut Vec<Act>) {
    let title = format!("Убрать «{name}» с этого компьютера?");
    let closed = dialog(ctx, "studio-forget", 460.0, &title, |ui, part| match part {
        Part::Body => {
            let words = "Компьютер отключится от аккаунта в MChat, имя исчезнет из списка. Отчёты и проекты на \
                         диске останутся. Итоги уроков, которые ещё не ушли в MChat, будут ждать следующего входа \
                         этого человека.";
            ui.add(Label::new(words).wrap());
        }
        Part::Foot => {
            if ui.add(primary("Убрать")).clicked() {
                acts.push(Act::Forget(user.to_string()));
                acts.push(Act::Close);
            }
            if ui.button("Отмена").clicked() {
                acts.push(Act::Close);
            }
        }
    });
    if closed {
        acts.push(Act::Close);
    }
}

// ---------------------------------------------------------------- что не вышло

/// Что не вышло в прошлый раз. Крестик убирает.
pub(super) fn trouble(ui: &mut Ui, trouble: &str, acts: &mut Vec<Act>) {
    notice(ui, theme::error(), |ui| {
        ui.horizontal_top(|ui| {
            // справа от текста — крестик; одна строка стоит посередине него
            let width = ui.available_width() - people::CROSS - ui.spacing().item_spacing.x;
            let words =
                WidgetText::from(trouble).into_galley(ui, Some(TextWrapMode::Wrap), width, TextStyle::Body);
            ui.vertical(|ui| {
                ui.set_width(width);
                ui.add_space(((people::CROSS - words.size().y) / 2.0).max(0.0));
                ui.add(Label::new(words));
            });
            if people::cross_button(ui, true, "Убрать сообщение").clicked() {
                acts.push(Act::ForgetTrouble);
            }
        });
    });
    ui.add_space(10.0);
}

// ---------------------------------------------------------------- журнал

/// Что журнал знает о разговоре с ИИ. `None` — чат человеку не открыт.
pub(super) fn about_chat(cloud: &Cloud) -> Option<&'static str> {
    let words = || if cloud.words_kept() { CHAT_WORDS } else { CHAT };
    cloud.chat_open().then(words)
}

/// Чего в журнале нет и что в нём есть о чате.
fn privacy(ui: &mut Ui, chat: Option<&str>) {
    small(ui, NOT);
    if let Some(chat) = chat {
        ui.add_space(2.0);
        small(ui, chat);
    }
}

/// Предупреждение об отправке журнала: пока его не закрыли и только когда журнал уходит.
pub(super) fn journal_notice(ui: &mut Ui, sending: &Sending, chat: Option<&str>, acts: &mut Vec<Act>) {
    if !sending.enabled || !sending.on || sending.notice_seen {
        return;
    }
    notice(ui, theme::accent(), |ui| {
        ui.label(RichText::new("Studio отправляет в MChat журнал своей работы").font(theme::strong(14.0)));
        ui.add(
            Label::new(format!(
                "Это короткие технические записи: {WHAT}. По ним видно, всё ли работает, и сбой можно исправить \
                 раньше, чем о нём напишут."
            ))
            .wrap(),
        );
        privacy(ui, chat);
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            if ui.add(primary("Понятно")).clicked() {
                acts.push(Act::JournalSeen);
            }
            if ui.button("Не отправлять").clicked() {
                acts.push(Act::Sending(false));
                acts.push(Act::JournalSeen);
            }
        });
    });
    ui.add_space(10.0);
}

/// Уходит ли журнал и что с ним сейчас.
fn journal_state(sending: &Sending) -> String {
    if !sending.enabled {
        return "Отправка в MChat выключена в настройках (config.json: mchatUrl). Журнал остаётся на этом \
                компьютере."
            .into();
    }
    if !sending.on {
        return "Журнал остаётся на этом компьютере.".into();
    }
    match (sending.last_sent_at, sending.trouble.is_empty()) {
        (_, false) => format!("Сейчас не уходит: {}. Программа попробует ещё.", sending.trouble),
        (Some(at), true) => format!("Последний раз ушёл {}.", text::when(at)),
        (None, true) => "Уйдёт в ближайшие минуты.".into(),
    }
}

pub(super) fn journal(ctx: &Context, sending: &Sending, chat: Option<&str>, acts: &mut Vec<Act>) {
    let closed = dialog(
        ctx,
        "studio-journal",
        540.0,
        "Журнал работы программы",
        |ui, part| match part {
            Part::Body => {
                ui.add(
                    Label::new(format!(
                        "О своей работе Studio пишет короткие технические записи: {WHAT}. По ним видно, всё ли \
                         работает, и сбой можно исправить раньше, чем о нём напишут."
                    ))
                    .wrap(),
                );
                ui.add_space(4.0);
                privacy(ui, chat);
                ui.add_space(8.0);
                let mut on = sending.on;
                let switch = theme::checkbox(ui, &mut on, "Отправлять журнал в MChat");
                if switch.changed() {
                    acts.push(Act::Sending(on));
                }
                small(ui, journal_state(sending));
            }
            Part::Foot => {
                if ui.add(primary("Готово")).clicked() {
                    acts.push(Act::JournalSeen);
                    acts.push(Act::Close);
                }
            }
        },
    );
    if closed {
        acts.push(Act::JournalSeen);
        acts.push(Act::Close);
    }
}

// ---------------------------------------------------------------- обновление

/// Первый запуск после обновления: какая версия встала и где прочитать, что в ней нового.
pub(super) fn updated_notice(ui: &mut Ui, update: &Update, acts: &mut Vec<Act>) {
    if !update.installed {
        return;
    }
    notice(ui, theme::ok(), |ui| {
        // строка сразу высотой с крестик: иначе слова встают выше него
        ui.spacing_mut().interact_size.y = people::CROSS;
        ui.horizontal(|ui| {
            ui.label(format!("Studio обновилась до версии {}.", update.current));
            if ui.link("Что нового").clicked() {
                acts.push(Act::UpdateSeen);
                acts.push(Act::Show(Window::Update));
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if people::cross_button(ui, true, "Убрать сообщение").clicked() {
                    acts.push(Act::UpdateSeen);
                }
            });
        });
    });
    ui.add_space(10.0);
}

/// Что нового в версии: раздел из списка изменений.
fn notes(ui: &mut Ui, notes: &str) {
    ui.add_space(8.0);
    ui.label(RichText::new("Что нового").font(theme::strong(14.0)));
    markdown::show(ui, notes);
}

/// Что делается с обновлением сейчас — или что сделает кнопка.
pub(super) fn update_label(update: &Update) -> String {
    match update.phase {
        Phase::Downloading => format!("Скачиваю… {:.0} %", update.progress * 100.0),
        Phase::Installing => "Устанавливаю…".into(),
        Phase::Ready => format!("Установить {}", update.latest),
        Phase::Idle | Phase::Checking => format!("Обновить до {}", update.latest),
    }
}

pub(super) fn update(ctx: &Context, update: &Update, acts: &mut Vec<Act>) {
    let title = if update.available {
        format!("Вышла новая версия Studio {}", update.latest)
    } else {
        "Обновление Studio".to_string()
    };
    let busy = matches!(update.phase, Phase::Downloading | Phase::Installing);
    let closed = dialog(ctx, "studio-update", 540.0, &title, |ui, part| match part {
        Part::Body if update.available => new_version(ui, update),
        Part::Body => last_version(ui, update, acts),
        Part::Foot if update.available => {
            let word = if busy {
                update_label(update)
            } else {
                "Обновить сейчас".to_string()
            };
            if ui.add_enabled(!busy, primary(word)).clicked() {
                acts.push(Act::Update);
            }
            if ui.button(if busy { "Свернуть" } else { "Позже" }).clicked() {
                acts.push(Act::Close);
            }
            if let Some(page) = &update.page {
                if ui.link("Страница загрузки").on_hover_text(page).clicked() {
                    acts.push(Act::OpenUrl(page.clone()));
                }
            }
        }
        Part::Foot => {
            if ui.add(primary("Закрыть")).clicked() {
                acts.push(Act::Close);
            }
        }
    });
    if closed {
        acts.push(Act::Close);
    }
}

fn new_version(ui: &mut Ui, update: &Update) {
    let size = if update.size > 0 {
        format!(" · {}", text::size(update.size))
    } else {
        String::new()
    };
    muted(ui, format!("Сейчас стоит {}{size}", update.current));
    if !update.notes.is_empty() {
        notes(ui, &update.notes);
    }
    ui.add_space(8.0);
    muted(
        ui,
        "Обновление скачается и установится само. Уроки, отчёты, проекты, записи и настройки останутся на месте. \
         Studio закроется на минуту и откроется снова.",
    );
    if update.phase == Phase::Downloading {
        ui.add_space(6.0);
        progress_line(ui, update.progress, theme::accent(), "Скачивание обновления");
    }
    if !update.error.is_empty() {
        ui.add_space(4.0);
        tinted(ui, &update.error, theme::error());
    }
}

fn last_version(ui: &mut Ui, update: &Update, acts: &mut Vec<Act>) {
    if !update.enabled {
        muted(
            ui,
            "Обновления выключены в настройках этой программы (config.json: updateUrl).",
        );
        return;
    }
    let checking = update.phase == Phase::Checking;
    if !update.check_error.is_empty() && !checking {
        tinted(ui, format!("{}.", update.check_error), theme::warning());
    } else if update.latest.is_empty() {
        muted(ui, "Узнаю, есть ли новая версия…");
    } else {
        ui.label(format!("Стоит последняя версия, {}.", update.current));
    }
    if let Some(at) = update.checked_at {
        small(ui, format!("Проверено {}.", text::when(at)));
    }
    ui.add_space(6.0);
    let word = if checking {
        "Проверяю…"
    } else {
        "Проверить ещё раз"
    };
    if ui.add_enabled(!checking, Button::new(word)).clicked() {
        acts.push(Act::CheckUpdates);
    }
    if update.latest == update.current.version && !update.notes.is_empty() {
        notes(ui, &update.notes);
    }
}

// ---------------------------------------------------------------- «Сообщить о проблеме»

/// Обращение: черновик, а после отправки — что с ним.
#[derive(Debug)]
pub(super) struct Issue {
    text: String,
    contact: String,
    journal: bool,
    log: bool,
    /// Что можно приложить.
    parts: Vec<Attached>,
    /// Номер в очереди, когда обращение отправлено.
    pub id: Option<String>,
    pub error: Option<String>,
    /// Куда сохранилось.
    pub saved: Option<PathBuf>,
    focused: bool,
}

impl Issue {
    pub fn new(parts: Vec<Attached>) -> Issue {
        Issue {
            text: String::new(),
            contact: String::new(),
            journal: true,
            log: true,
            parts,
            id: None,
            error: None,
            saved: None,
            focused: false,
        }
    }

    /// Обращение с тем, что выбрано.
    pub fn report(&self) -> Report {
        let has = |part: Attachment| self.parts.iter().any(|attached| attached.part == part);
        Report {
            text: self.text.trim().to_string(),
            contact: self.contact.trim().to_string(),
            journal: self.journal && has(Attachment::Journal),
            log: self.log && has(Attachment::Log),
        }
    }
}

/// `sent` — что с отправленным обращением, `offline` — почему очередь стоит (пусто — связь есть),
/// `site` — отправка включена.
pub(super) fn issue(
    ctx: &Context,
    issue: &mut Issue,
    sent: &Sent,
    offline: &str,
    site: bool,
    acts: &mut Vec<Act>,
) {
    // у отправленного обращения своё окно: иначе оно осталось бы высотой с черновик
    let id = if issue.id.is_none() {
        "studio-issue"
    } else {
        "studio-issue-sent"
    };
    let closed = dialog(
        ctx,
        id,
        560.0,
        "Сообщить о проблеме",
        |ui, part| match (part, issue.id.is_none()) {
            (Part::Body, true) => write(ui, issue, site),
            (Part::Foot, true) => {
                let ready = !issue.text.trim().is_empty();
                let word = if site {
                    "Отправить"
                } else {
                    "Подготовить"
                };
                if ui.add_enabled(ready, primary(word)).clicked() {
                    acts.push(Act::SendIssue);
                }
                if ui.button("Отмена").clicked() {
                    acts.push(Act::Close);
                }
            }
            (Part::Body, false) => answer(ui, issue, sent, offline, site, acts),
            (Part::Foot, false) => {
                if ui.add(primary("Закрыть")).clicked() {
                    acts.push(Act::Close);
                }
            }
        },
    );
    if closed {
        acts.push(Act::Close);
    }
}

/// Обращение ещё пишут.
fn write(ui: &mut Ui, issue: &mut Issue, site: bool) {
    muted(
        ui,
        "Напишите, что делали, чего ждали и что получилось. Обращение уйдёт в MChat вместе с журналом работы \
         программы: по нему проще найти причину.",
    );
    ui.add_space(8.0);
    let caption = ui.label("Что случилось");
    let text = ui
        .add(
            TextEdit::multiline(&mut issue.text)
                .desired_rows(4)
                .char_limit(4000)
                .desired_width(f32::INFINITY)
                .hint_text("Например: после «Экспорт…» файл не появляется, хотя полоса дошла до конца"),
        )
        .labelled_by(caption.id);
    if !issue.focused {
        issue.focused = true;
        text.request_focus();
    }
    ui.add_space(6.0);
    let caption = ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        let caption = ui.label("Как с вами связаться ");
        ui.label(RichText::new("(необязательно)").color(theme::text_faint()));
        caption.id
    });
    ui.add(
        TextEdit::singleline(&mut issue.contact)
            .char_limit(200)
            .desired_width(f32::INFINITY)
            .hint_text("почта, телефон или имя в MChat"),
    )
    .labelled_by(caption.inner);
    ui.add_space(10.0);
    ui.label(RichText::new("Что уйдёт вместе с текстом").font(theme::strong(14.0)));
    small(
        ui,
        format!(
            "Сведения о программе: версия, {}, звук, очередь и связь.",
            os::NAME
        ),
    );
    let of = |part: Attachment| -> Vec<&Attached> {
        issue
            .parts
            .iter()
            .filter(|attached| attached.part == part)
            .collect()
    };
    let (journal, logs) = (of(Attachment::Journal), of(Attachment::Log));
    if !journal.is_empty() {
        let bytes = journal.iter().map(|attached| attached.bytes).sum();
        let label = format!("Журнал работы за неделю · {}", text::size(bytes));
        theme::checkbox(ui, &mut issue.journal, label);
        small(ui, NOT);
    }
    if !logs.is_empty() {
        let names: Vec<String> = logs
            .iter()
            .map(|log| format!("{} ({})", log.name, text::size(log.bytes)))
            .collect();
        let label = format!("Текстовый лог программы · {}", names.join(", "));
        theme::checkbox(ui, &mut issue.log, label);
        tinted(
            ui,
            "В нём бывают имена и пути к папкам на этом компьютере.",
            theme::warning(),
        );
    }
    if !site {
        ui.add_space(4.0);
        small(
            ui,
            "Отправка в MChat выключена в настройках (config.json: mchatUrl). Обращение можно сохранить на рабочий \
             стол и переслать.",
        );
    }
    if let Some(error) = &issue.error {
        ui.add_space(4.0);
        tinted(ui, error, theme::error());
    }
}

/// Обращение отправлено: номер, очередь, «Сохранить на рабочий стол».
fn answer(ui: &mut Ui, issue: &Issue, sent: &Sent, offline: &str, site: bool, acts: &mut Vec<Act>) {
    let stuck = !site || !offline.is_empty();
    match sent {
        Sent::Sent { number } => {
            let head = match number {
                Some(number) => format!("Обращение № {number} принято"),
                None => "Обращение принято".to_string(),
            };
            ui.label(RichText::new(head).font(theme::strong(16.0)).color(theme::ok()));
            muted(
                ui,
                "Спасибо! Номер пригодится, если будете писать об этом ещё раз.",
            );
        }
        Sent::Failed(why) => {
            tinted(ui, format!("MChat не принял обращение: {why}"), theme::error());
        }
        Sent::Unknown => {
            tinted(
                ui,
                "Обращение потерялось в очереди. Напишите его ещё раз.",
                theme::error(),
            );
        }
        Sent::Queued { number: Some(number) } => {
            let head = format!("Обращение № {number} принято, досылаю файлы…");
            ui.label(RichText::new(head).font(theme::strong(15.0)));
        }
        Sent::Queued { number: None } if !site => {
            ui.label("Обращение собрано.");
        }
        Sent::Queued { number: None } if stuck => {
            let words = format!(
                "Связи с MChat сейчас нет ({offline}). Обращение лежит в очереди и уйдёт само, когда она появится, хоть \
                 при следующем запуске. Это окно можно закрыть."
            );
            ui.add(Label::new(words).wrap());
        }
        Sent::Queued { number: None } => {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label("Отправляю…");
            });
        }
    }
    let unsent = !matches!(sent, Sent::Sent { .. });
    if unsent && (stuck || matches!(sent, Sent::Failed(_))) {
        ui.add_space(8.0);
        small(
            ui,
            "Обращение можно сохранить папкой на рабочий стол и переслать любым способом: с другого компьютера, с \
             телефона или на флешке.",
        );
        match &issue.saved {
            Some(folder) => {
                tinted(ui, format!("Сохранено: {}", folder.display()), theme::ok());
            }
            None => {
                if ui.button("Сохранить на рабочий стол").clicked() {
                    acts.push(Act::SaveIssue);
                }
            }
        }
    }
    if let Some(error) = &issue.error {
        ui.add_space(4.0);
        tinted(ui, error, theme::error());
    }
}

// ---------------------------------------------------------------- верхняя строка экранов

/// Верхняя строка входа и начального экрана: слева название программы, справа — то, что рисует
/// `add`, справа налево.
pub(super) fn bar(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
    let frame = egui::Frame::NONE
        .fill(theme::bar())
        .inner_margin(egui::Margin::symmetric(16, 8));
    egui::Panel::top("studio-bar").frame(frame).show(ui, |ui| {
        ui.horizontal(|ui| {
            let name = RichText::new("MixPilot Studio").font(theme::heavy(17.0));
            ui.add(Label::new(name).selectable(false));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 10.0;
                add(ui);
            });
        });
    });
}

/// Меню «Справка»: окна программы и её версия.
pub(super) fn help(ui: &mut Ui, about: &str, acts: &mut Vec<Act>) {
    ui.menu_button("Справка", |ui| {
        for (words, window) in [
            ("Сообщить о проблеме…", Window::Report),
            ("Обновление…", Window::Update),
            ("Журнал работы…", Window::Journal),
        ] {
            if ui.button(words).clicked() {
                ui.close();
                acts.push(Act::Show(window));
            }
        }
        ui.separator();
        ui.label(RichText::new(about).small().color(theme::text_dim()));
    });
}

/// Вышла новая версия: кнопка, которая открывает окно обновления.
pub(super) fn update_button(ui: &mut Ui, update: &Update, acts: &mut Vec<Act>) {
    if !update.available {
        return;
    }
    let free = update.phase != Phase::Installing;
    if ui.add_enabled(free, primary(update_label(update))).clicked() {
        acts.push(Act::Show(Window::Update));
    }
}
