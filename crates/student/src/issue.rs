//! «Сообщить о проблеме»: человек пишет, что случилось, видит, что уйдёт вместе с текстом, и
//! получает номер обращения — как у страницы ученика (`IssueDialog.tsx` программы MixPilot). Нет
//! связи — обращение уйдёт само, когда она появится, а пока его можно сохранить папкой на рабочий
//! стол. Кнопка — в строке состояния и на экране проверки (там к обращению прикладывается её
//! итог). Собирает и отправляет обращение программа; окно только пишет текст и показывает ответ.

use crate::app::{Action, StudentApp};
use crate::journal;
use crate::link::Issue;
use crate::model::{IssueDraft, IssueState, Outbox};
use crate::screens::{muted, primary, small, tinted, Part};
use egui::{Label, RichText, Ui};
use mixpilot_ui::{os, theme};
use serde_json::Value;
use std::time::{Duration, Instant};

/// Как скоро спросить о только что отправленном обращении.
pub(crate) const FIRST_LOOK: Duration = Duration::from_millis(500);
/// Как часто спрашивать потом, пока оно не ушло.
pub(crate) const LOOK_EVERY: Duration = Duration::from_millis(1500);

/// Открытое окно обращения.
#[derive(Debug, Default)]
pub(crate) struct Dialog {
    /// Итог проверки, если обращение пишут с её экрана.
    pub(crate) selfcheck: Option<Value>,
    /// Что можно приложить; `None` — программа ещё не ответила.
    pub(crate) draft: Option<IssueDraft>,
    pub(crate) text: String,
    pub(crate) contact: String,
    /// Приложить журнал работы.
    pub(crate) journal: bool,
    /// Приложить текстовый лог.
    pub(crate) log: bool,
    /// Приложить итог проверки.
    pub(crate) with_check: bool,
    /// Номер обращения в программе, когда оно отправлено.
    pub(crate) id: Option<String>,
    pub(crate) state: Option<IssueState>,
    pub(crate) outbox: Option<Outbox>,
    /// Ждём ответа программы на кнопку.
    pub(crate) busy: bool,
    pub(crate) error: Option<String>,
    /// Куда сохранилось обращение.
    pub(crate) saved: Option<String>,
    /// Когда спросить программу, что с обращением; `None` — уже спросили или спрашивать нечего.
    pub(crate) look_at: Option<Instant>,
    /// Поле «Что случилось» уже получило фокус.
    focused: bool,
}

impl Dialog {
    pub(crate) fn new(selfcheck: Option<Value>) -> Dialog {
        Dialog {
            selfcheck,
            journal: true,
            log: true,
            with_check: true,
            ..Dialog::default()
        }
    }

    /// Обращение со всем, что выбрано.
    pub(crate) fn issue(&self) -> Issue {
        let has = |key: &str| {
            self.draft
                .as_ref()
                .is_some_and(|d| d.files.iter().any(|f| f.key == key))
        };
        Issue {
            text: self.text.trim().to_string(),
            contact: self.contact.trim().to_string(),
            journal: self.journal && has("journal"),
            log: self.log && has("log"),
            selfcheck: self.selfcheck.clone().filter(|_| self.with_check),
        }
    }

    /// Программа приняла обращение: дальше следим, что с ним.
    pub(crate) fn sent(&mut self, answer: &Value) {
        self.id = answer.get("id").and_then(Value::as_str).map(str::to_string);
        self.state = answer
            .get("state")
            .and_then(|s| serde_json::from_value(s.clone()).ok());
        self.outbox = answer
            .get("outbox")
            .and_then(|o| serde_json::from_value(o.clone()).ok());
        self.look_at = self.id.as_ref().map(|_| Instant::now() + FIRST_LOOK);
        if self.id.is_none() {
            self.error = Some("программа не дала обращению номера".into());
        }
    }

    /// Программа сказала, что с обращением.
    pub(crate) fn heard(&mut self, result: Result<IssueState, String>) {
        match result {
            Ok(state) => {
                if state.outbox.is_some() {
                    self.outbox = state.outbox.clone();
                }
                let done = matches!(state.state.as_str(), "sent" | "failed" | "unknown");
                self.state = Some(state);
                self.look_at = (!done).then(|| Instant::now() + LOOK_EVERY);
            }
            // программа перезапускается — спросим ещё
            Err(_) => self.look_at = Some(Instant::now() + LOOK_EVERY),
        }
    }

    /// Пора спросить, что с обращением: номер обращения, если пора.
    pub(crate) fn due(&mut self) -> Option<String> {
        let at = self.look_at?;
        if Instant::now() < at {
            return None;
        }
        self.look_at = None;
        self.id.clone()
    }

    /// Обращение не уходит: нет связи с MChat или отправка выключена.
    fn offline(&self) -> bool {
        self.outbox.as_ref().is_some_and(|o| o.error.is_some())
            || self.draft.as_ref().is_some_and(|d| !d.enabled)
    }
}

/// «12 КБ», «1,3 МБ».
fn size(bytes: f64) -> String {
    if bytes >= 1_048_576.0 {
        format!("{:.1} МБ", bytes / 1_048_576.0).replace('.', ",")
    } else {
        format!("{} КБ", (bytes / 1024.0).round().max(1.0))
    }
}

/// Текст с большой буквы.
fn upper(text: &str) -> String {
    let mut chars = text.chars();
    chars
        .next()
        .map(|first| first.to_uppercase().chain(chars).collect())
        .unwrap_or_default()
}

/// Кнопка «Сообщить о проблеме» в строке состояния.
pub(crate) fn button(ui: &mut Ui, actions: &mut Vec<Action>) {
    if ui
        .add(egui::Button::new("Сообщить о проблеме").small())
        .on_hover_text("написать о сбое: текст, журнал работы и логи уйдут в MChat")
        .clicked()
    {
        actions.push(Action::OpenIssue(None));
    }
}

/// Окно обращения.
pub(crate) fn dialog(app: &mut StudentApp, ctx: &egui::Context, actions: &mut Vec<Action>) {
    let connected = app.connected;
    let Some(dialog) = app.issue.as_mut() else {
        return;
    };
    let modal = crate::screens::dialog(
        ctx,
        "issue",
        560.0,
        "Сообщить о проблеме",
        "",
        |ui, part| match (part, dialog.id.is_none()) {
            (Part::Body, true) => write(ui, dialog),
            (Part::Foot, true) => send_buttons(ui, dialog, connected, actions),
            (Part::Body, false) => answer(ui, dialog, connected, actions),
            (Part::Foot, false) => {
                let close = if dialog.state.as_ref().is_some_and(|s| s.state == "sent") {
                    "Готово"
                } else {
                    "Закрыть"
                };
                if ui.add(primary(close)).clicked() {
                    actions.push(Action::CloseIssue);
                }
            }
        },
    );
    if modal.should_close() {
        actions.push(Action::CloseIssue);
    }
}

/// Обращение ещё пишут.
fn write(ui: &mut Ui, dialog: &mut Dialog) {
    muted(
        ui,
        "Напиши, что случилось: что делали, что ожидали и что получилось. Обращение уйдёт в MChat вместе с \
         журналом работы программы — по нему проще найти причину.",
    );
    ui.add_space(8.0);
    ui.label("Что случилось");
    let text = ui.add(
        egui::TextEdit::multiline(&mut dialog.text)
            .desired_rows(5)
            .char_limit(4000)
            .desired_width(f32::INFINITY)
            .hint_text("Например: нажимаю «Начать урок», музыка не идёт, хотя пульт подключён"),
    );
    if !dialog.focused {
        dialog.focused = true;
        text.request_focus();
    }
    ui.add_space(6.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        ui.label("Как связаться ");
        ui.label(RichText::new("(необязательно)").color(theme::text_faint()));
    });
    ui.add(
        egui::TextEdit::singleline(&mut dialog.contact)
            .char_limit(200)
            .desired_width(f32::INFINITY)
            .hint_text("почта, телефон или имя в MChat"),
    );
    ui.add_space(10.0);
    ui.label(RichText::new("Что уйдёт вместе с текстом").font(theme::strong(14.0)));
    small(
        ui,
        format!(
            "Сведения о программе: версия, режим, {}, состояние пульта, плеера и связи.",
            os::NAME
        ),
    );
    match &dialog.draft {
        None => {
            ui.horizontal(|ui| {
                ui.spinner();
                small(ui, "Собираю, что ещё можно приложить…");
            });
        }
        Some(draft) => {
            let files = draft.files.clone();
            if let Some(file) = files.iter().find(|f| f.key == "journal") {
                ui.checkbox(
                    &mut dialog.journal,
                    format!("Журнал работы за неделю · {}", size(file.bytes)),
                );
                small(ui, journal::NOT);
            }
            let logs: Vec<String> = files
                .iter()
                .filter(|f| f.key == "log")
                .map(|f| format!("{} ({})", f.name, size(f.bytes)))
                .collect();
            if !logs.is_empty() {
                ui.checkbox(
                    &mut dialog.log,
                    format!("Текстовый лог программы · {}", logs.join(", ")),
                );
                tinted(
                    ui,
                    "В нём бывают имена учеников и пути к папкам на этом компьютере.",
                    theme::warning(),
                );
            }
            if dialog.selfcheck.is_some() && files.iter().any(|f| f.key == "selfcheck") {
                ui.checkbox(&mut dialog.with_check, "Итог проверки стенда");
                small(ui, "то, что сейчас на экране проверки");
            }
        }
    }
    let off = dialog.draft.as_ref().is_some_and(|d| !d.enabled);
    if off {
        ui.add_space(4.0);
        small(
            ui,
            "Отправка в MChat выключена в настройках (config.json: mchatUrl). Обращение можно сохранить на \
             рабочий стол и переслать.",
        );
    }
    if let Some(error) = &dialog.error {
        ui.add_space(4.0);
        tinted(ui, error, theme::error());
    }
}

/// Кнопки обращения, которое ещё пишут: «Отправить» (или «Подготовить», если отправка
/// выключена) и «Отмена».
fn send_buttons(ui: &mut Ui, dialog: &Dialog, connected: bool, actions: &mut Vec<Action>) {
    let off = dialog.draft.as_ref().is_some_and(|d| !d.enabled);
    let text = if dialog.busy {
        "Собираю…"
    } else if off {
        "Подготовить"
    } else {
        "Отправить"
    };
    let ready = connected && !dialog.busy && !dialog.text.trim().is_empty();
    if ui.add_enabled(ready, primary(text)).clicked() {
        actions.push(Action::SendIssue);
    }
    if ui.button("Отмена").clicked() {
        actions.push(Action::CloseIssue);
    }
}

/// Обращение отправлено: номер, очередь, что не ушло, «Сохранить на рабочий стол».
fn answer(ui: &mut Ui, dialog: &Dialog, connected: bool, actions: &mut Vec<Action>) {
    let state = dialog.state.as_ref();
    let word = state.map_or("queued", |s| s.state.as_str());
    let number = state
        .filter(|_| word == "sent" || word == "queued")
        .and_then(|s| s.number);
    let offline = dialog.offline();
    match word {
        "sent" => {
            let head = match number {
                Some(n) => format!("Обращение № {n} принято"),
                None => "Обращение принято".into(),
            };
            ui.label(RichText::new(head).font(theme::strong(16.0)).color(theme::ok()));
            let thanks = if number.is_some() {
                "Спасибо! Номер пригодится, если будешь писать об этом ещё раз."
            } else {
                "Спасибо!"
            };
            muted(ui, thanks);
            if let Some(state) = state.filter(|s| !s.skipped.is_empty()) {
                let skipped: Vec<String> = state
                    .skipped
                    .iter()
                    .map(|s| format!("{} ({})", s.name, s.why))
                    .collect();
                tinted(
                    ui,
                    format!("Не ушли файлы: {}", skipped.join("; ")),
                    theme::warning(),
                );
            }
        }
        "failed" => {
            let why = state.and_then(|s| s.error.clone()).unwrap_or_default();
            tinted(ui, format!("MChat не принял обращение: {why}"), theme::error());
        }
        "unknown" => {
            tinted(
                ui,
                "Обращение потерялось в очереди — напиши его ещё раз.",
                theme::error(),
            );
        }
        _ => {
            if let Some(n) = number {
                let files = state
                    .filter(|s| s.files_total > 0)
                    .map(|s| format!(" ({} из {})", s.files_sent, s.files_total))
                    .unwrap_or_default();
                ui.label(
                    RichText::new(format!("Обращение № {n} принято, досылаю файлы{files}…"))
                        .font(theme::strong(15.0)),
                );
            } else if offline {
                let text = if dialog.draft.as_ref().is_some_and(|d| !d.enabled) {
                    "Обращение собрано.".to_string()
                } else {
                    let why = dialog
                        .outbox
                        .as_ref()
                        .and_then(|o| o.error.clone())
                        .unwrap_or_else(|| "нет связи с MChat".into());
                    format!(
                        "{}. Обращение лежит в очереди и уйдёт само, когда появится связь, хоть при следующем \
                         запуске MixPilot. Это сообщение можно закрыть.",
                        upper(&why)
                    )
                };
                ui.add(Label::new(text).wrap());
            } else {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label("Отправляю…");
                });
            }
        }
    }
    let can_save = word != "sent";
    if can_save && (offline || word == "failed") {
        ui.add_space(8.0);
        small(
            ui,
            "Без интернета обращение можно сохранить папкой на рабочий стол и переслать любым способом: с другого \
             компьютера, с телефона или на флешке.",
        );
        match &dialog.saved {
            Some(folder) => {
                tinted(ui, format!("Сохранено: {folder}"), theme::ok());
            }
            None => {
                if ui
                    .add_enabled(
                        connected && !dialog.busy,
                        egui::Button::new("Сохранить на рабочий стол"),
                    )
                    .clicked()
                {
                    actions.push(Action::SaveIssue);
                }
            }
        }
    }
    if let Some(error) = &dialog.error {
        ui.add_space(4.0);
        tinted(ui, error, theme::error());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::IssueFile;
    use serde_json::json;

    #[test]
    fn only_what_is_there_and_chosen_goes_with_the_issue() {
        let mut dialog = Dialog::new(Some(json!({ "verdict": "стенд готов" })));
        dialog.text = "  музыка не идёт  ".into();
        dialog.draft = Some(IssueDraft {
            files: vec![IssueFile {
                key: "journal".into(),
                name: "journal.jsonl".into(),
                bytes: 2048.0,
            }],
            enabled: true,
        });
        dialog.with_check = false;
        let issue = dialog.issue();
        assert_eq!(issue.text, "музыка не идёт");
        assert!(issue.journal);
        assert!(!issue.log, "лога нет — не прикладывается");
        assert_eq!(issue.selfcheck, None);
    }

    #[test]
    fn the_dialog_asks_until_the_issue_is_settled() {
        let mut dialog = Dialog::new(None);
        dialog.sent(&json!({ "id": "abc", "state": { "state": "queued" }, "outbox": { "enabled": true, "error": "нет сети" } }));
        assert_eq!(dialog.id.as_deref(), Some("abc"));
        assert!(dialog.offline());
        assert_eq!(dialog.due(), None, "первый раз — через полсекунды");
        dialog.look_at = Some(Instant::now());
        assert_eq!(dialog.due().as_deref(), Some("abc"));
        assert_eq!(dialog.due(), None, "один вопрос за раз");
        dialog.heard(Ok(IssueState {
            state: "sent".into(),
            number: Some(42),
            ..IssueState::default()
        }));
        assert_eq!(dialog.look_at, None, "ушло — спрашивать нечего");
        assert_eq!(size(1536.0), "2 КБ");
        assert_eq!(size(1_363_148.8), "1,3 МБ");
        assert_eq!(upper("нет связи"), "Нет связи");
    }
}
