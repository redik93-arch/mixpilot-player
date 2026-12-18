//! Окошко «Задать вопрос ИИ» внизу подсказки урока подсказками: ученик спрашивает, что значит
//! слово или как сделать шаг, читает ответ и может уточнить. У каждой подсказки свой разговор:
//! вернулся к объяснению — видно, о чём о нём спрашивал.
//!
//! Ответ приходит из другого потока (`ask.rs`): пока его нет, окно работает как обычно, а
//! подсказку можно листать. Ответа нет — под полем одна строка, почему, а вопрос возвращается в
//! поле: спросить ещё раз можно одной кнопкой.

use super::{body, dim, primary};
use crate::ask::{self, Place, Reply, Speaker, Transport, Turn};
use crate::{markdown, theme};
use egui::{
    Align, CornerRadius, Frame, Id, Key, Layout, Margin, RichText, ScrollArea, Spinner, TextEdit, Ui,
};
use std::collections::HashMap;
use std::sync::mpsc::{Receiver, TryRecvError};

/// Какая подсказка: номер шага и номер объяснения в нём; `None` — задание шага.
pub type HintKey = (usize, Option<usize>);

/// Разговоры с ИИ у подсказок урока.
#[derive(Default)]
pub struct Chats {
    /// Кому слать вопросы. Нет — нет и окошка.
    transport: Option<Transport>,
    talks: HashMap<HintKey, Talk>,
}

/// Разговор у одной подсказки.
#[derive(Default)]
struct Talk {
    /// Вопросы и ответы по порядку. Вопрос, на который ждут ответа, уже здесь.
    turns: Vec<Turn>,
    /// Что набрано в поле.
    draft: String,
    /// Вопрос ушёл, ответа ещё нет.
    waiting: Option<Receiver<Reply>>,
    /// Почему на последний вопрос нет ответа.
    failure: Option<String>,
    /// Появилась новая реплика: разговор прокручивается к ней.
    fresh: bool,
}

impl Chats {
    /// Разговоры с ИИ, вопросы которых уходят `transport`; без него окошка нет.
    pub fn new(transport: Option<Transport>) -> Chats {
        Chats {
            transport,
            talks: HashMap::new(),
        }
    }

    /// Есть ли кому задать вопрос.
    pub fn on(&self) -> bool {
        self.transport.is_some()
    }

    /// Те же вопросы, но без прежних разговоров: занятие начато заново.
    pub fn fresh(&self) -> Chats {
        Chats::new(self.transport.clone())
    }

    /// Реплики разговора у подсказки `key`.
    pub fn turns(&self, key: HintKey) -> &[Turn] {
        self.talks.get(&key).map_or(&[], |talk| &talk.turns)
    }

    /// Ждёт ли какой-нибудь вопрос ответа.
    pub fn waiting(&self) -> bool {
        self.talks.values().any(|talk| talk.waiting.is_some())
    }

    /// Забрать ответы, которые пришли: и у подсказок, которых сейчас не видно.
    pub fn poll(&mut self) {
        for talk in self.talks.values_mut() {
            talk.poll();
        }
    }

    /// Окошко у подсказки `key`: разговор, поле вопроса и «Спросить». Разговор не выше
    /// `talk_height` и того места, что осталось в подсказке под поле и строку под ним.
    pub fn show(&mut self, ui: &mut Ui, key: HintKey, place: Place, talk_height: f32) {
        let Some(transport) = self.transport.clone() else {
            return;
        };
        let talk = self.talks.entry(key).or_default();
        ui.label(RichText::new("Задать вопрос ИИ").font(theme::strong(body(ui))));
        if !talk.turns.is_empty() {
            let rows = ui.spacing().interact_size.y + body(ui) * 1.5 + 4.0 * ui.spacing().item_spacing.y;
            let room = (ui.available_height() - rows).max(body(ui) * 5.0);
            talk.history(ui, key, talk_height.min(room));
        }
        let waiting = talk.waiting.is_some();
        let mut asked = false;
        // строка высотой с поле: раскладка справа налево без неё заняла бы всю высоту подсказки
        ui.horizontal(|ui| {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let ready = !waiting && !talk.draft.trim().is_empty();
                let button = ui
                    .add_enabled(ready, primary("Спросить"))
                    .on_hover_text("ИИ отвечает о звуке и об этой программе")
                    .on_disabled_hover_text(if waiting {
                        "ИИ ещё отвечает на прошлый вопрос"
                    } else {
                        "Сначала напишите вопрос"
                    });
                let field = ui.add_enabled(
                    !waiting,
                    TextEdit::singleline(&mut talk.draft)
                        .id(Id::unique(("lesson-ask-field", key)))
                        .hint_text("Что непонятно? Спросите ИИ")
                        .char_limit(ask::QUESTION_MAX)
                        .desired_width(f32::INFINITY),
                );
                let entered = field.lost_focus() && ui.input(|input| input.key_pressed(Key::Enter));
                asked = button.clicked() || (entered && !waiting && !talk.draft.trim().is_empty());
            });
        });
        if asked {
            talk.ask(&transport, &place, ui.ctx());
        }
        if talk.waiting.is_some() {
            ui.horizontal(|ui| {
                ui.add(Spinner::new().size(body(ui)));
                ui.label(dim("ИИ думает…"));
            });
        } else if let Some(why) = &talk.failure {
            ui.label(RichText::new(why).color(theme::warning()));
        }
    }
}

impl Talk {
    /// Вопросы и ответы, последние внизу. Вопрос ученика — на цветной плашке, ответ под ним.
    /// Пришла новая реплика — разговор прокручивается к последнему вопросу: ответ читается с
    /// начала, а не с конца.
    fn history(&mut self, ui: &mut Ui, key: HintKey, height: f32) {
        let fresh = std::mem::take(&mut self.fresh);
        ScrollArea::vertical()
            .id_salt(("lesson-ask-talk", key))
            .max_height(height)
            .auto_shrink([false, true])
            .show(ui, |ui| {
                let mut last_question = None;
                for turn in &self.turns {
                    match turn.speaker {
                        Speaker::Student => {
                            let plate = Frame::new()
                                .fill(theme::accent().gamma_multiply(0.22))
                                .corner_radius(CornerRadius::same(6))
                                .inner_margin(Margin::symmetric(8, 4))
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.label(&turn.text);
                                });
                            last_question = Some(plate.response.rect);
                        }
                        Speaker::Ai => markdown::show(ui, &turn.text),
                    }
                    ui.add_space(4.0);
                }
                if let (true, Some(question)) = (fresh, last_question) {
                    ui.scroll_to_rect(question, Some(Align::TOP));
                }
            });
    }

    /// Задать вопрос, что набран в поле.
    fn ask(&mut self, transport: &Transport, place: &Place, ctx: &egui::Context) {
        let question = self.draft.trim().to_string();
        if question.is_empty() || self.waiting.is_some() {
            return;
        }
        let record = ask::record(place, &self.turns, &question);
        self.turns.push(Turn {
            speaker: Speaker::Student,
            text: question,
        });
        self.draft.clear();
        self.failure = None;
        self.fresh = true;
        let wake = ctx.clone();
        self.waiting = Some(ask::send(transport, record, move || wake.request_repaint()));
    }

    /// Забрать ответ, если он пришёл.
    fn poll(&mut self) {
        let Some(waiting) = &self.waiting else {
            return;
        };
        let reply = match waiting.try_recv() {
            Ok(reply) => reply,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => Reply::Failed(ask::NO_ANSWER.into()),
        };
        self.waiting = None;
        self.fresh = true;
        match reply {
            Reply::Answer { text, .. } => self.turns.push(Turn {
                speaker: Speaker::Ai,
                text,
            }),
            Reply::Failed(why) => {
                // вопрос без ответа возвращается в поле: спросить ещё раз — одной кнопкой
                if self
                    .turns
                    .last()
                    .is_some_and(|turn| turn.speaker == Speaker::Student)
                {
                    let question = self.turns.pop().map(|turn| turn.text).unwrap_or_default();
                    if self.draft.trim().is_empty() {
                        self.draft = question;
                    }
                }
                self.failure = Some(why);
            }
        }
    }
}
