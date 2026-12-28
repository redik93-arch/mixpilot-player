//! Чат в окне: панель справа от ленты.
//!
//! Панель ничего не решает сама: она показывает разговор ([`Chat`]) и возвращает, что сделал человек.
//! Сверху вниз: заголовок, разговор с карточкой плана, кнопки того, что пора сделать, и поле.

use super::{numbers_word, Act, Busy, Card, Chat, Entry, Hears, Row};
use crate::editor::Editor;
use crate::{markdown, theme};
use egui::text::LayoutJob;
use egui::{
    pos2, vec2, Align, Align2, Button, Color32, FontId, Frame, Key, KeyboardShortcut, Label, Layout, Margin,
    Modifiers, RichText, Role, ScrollArea, Sense, Spinner, TextEdit, TextFormat, TextStyle, Ui, WidgetInfo,
};
use mixpilot_assistant::map::clock;
use mixpilot_assistant::talk::TEXT_MAX;
use mixpilot_mchat::ears::{Ears, Phase};
use mixpilot_ui::{os, page};
use std::path::PathBuf;

/// Ширина панели: обычная и самая узкая.
pub const WIDTH: f32 = 380.0;
pub const WIDTH_LEAST: f32 = 320.0;
/// Реплика человека не шире этой доли панели: видно, что она справа.
const BUBBLE_MOST: f32 = 0.88;
/// Поле растёт вместе с набранным до этой высоты.
const FIELD_MOST: f32 = 132.0;
/// ИИ думает дольше этого, с, — видно, сколько уже.
const LONG: f64 = 10.0;
const EXAMPLES: [&str; 2] = ["Нарежь служение на номера", "Что ты умеешь?"];

/// Что сделал человек на панели.
#[derive(Debug, Clone, PartialEq)]
pub enum Pressed {
    Act(Act),
    /// Открыть папку с готовыми файлами.
    Folder(PathBuf),
    /// Убрать панель. Работа чата при этом идёт дальше.
    Close,
}

/// То, что помнит сама панель.
#[derive(Default)]
pub struct ChatPane {
    /// Что набрано в поле.
    draft: String,
    /// Чат только что открыли: поле просит клавиатуру.
    focus: bool,
    /// Сколько строк чата уже видели.
    seen: usize,
    /// Появилась новая строка: разговор прокручивается до конца, даже если человек читал начало.
    to_end: bool,
    /// Где у разговора конец: прокрутка до него, точек.
    end: f32,
}

impl ChatPane {
    /// Чат открыли: можно сразу писать.
    pub fn opened(&mut self) {
        self.focus = true;
    }

    /// Нарисовать панель. Возвращает, что нажали.
    pub fn show(&mut self, ui: &mut Ui, chat: &Chat, editor: &Editor) -> Vec<Pressed> {
        let mut pressed = Vec::new();
        // ползунок прокрутки виден и без указателя над ним: длинный план не помещается, и это
        // должно быть заметно
        ui.spacing_mut().scroll.dormant_handle_opacity = 0.45;
        ui.spacing_mut().scroll.floating_allocated_width = 6.0;
        egui::Panel::top("chat-head").show(ui, |ui| head(ui, chat, &mut pressed));
        egui::Panel::bottom("chat-foot").show(ui, |ui| self.foot(ui, chat, &mut pressed));
        egui::CentralPanel::default().show(ui, |ui| self.talk(ui, chat, editor, &mut pressed));
        pressed
    }

    /// Разговор: последнее внизу и на виду.
    fn talk(&mut self, ui: &mut Ui, chat: &Chat, editor: &Editor, pressed: &mut Vec<Pressed>) {
        let entries = chat.entries();
        let busy = chat.busy();
        self.to_end |= self.seen != entries.len();
        self.seen = entries.len();
        let mut talk = ScrollArea::vertical()
            .id_salt("chat-talk")
            .auto_shrink([false, false])
            .stick_to_bottom(true);
        if self.to_end {
            talk = talk.vertical_scroll_offset(self.end);
        }
        let shown = talk.show(ui, |ui| {
            ui.set_width(ui.available_width());
            if entries.is_empty() && busy.is_none() {
                welcome(ui, editor, pressed);
            }
            for entry in entries {
                match entry {
                    Entry::Person { text } => bubble(ui, text),
                    Entry::Ai { text } => markdown::show(ui, text),
                    Entry::Step { text, folder, back } => {
                        let back = back.filter(|back| chat.can_go_back(editor, *back)).map(Act::Back);
                        step(ui, text, folder.as_ref(), back, pressed);
                    }
                    Entry::Plan => {
                        if let Some(card) = chat.card() {
                            plan(ui, card, chat.playing(), pressed);
                        }
                    }
                    Entry::Trouble { text } => {
                        page::notice(ui, theme::warning(), |ui| {
                            ui.add(Label::new(text).wrap());
                            if chat.can_ask_again() && ui.button("Повторить").clicked() {
                                pressed.push(Pressed::Act(Act::Again));
                            }
                        });
                    }
                }
                ui.add_space(6.0);
            }
            match &busy {
                Some(Busy::Thinking { text, tool, seconds }) => thinking(ui, text, tool.as_deref(), *seconds),
                Some(Busy::Ears(ears)) => download(ui, ears, pressed),
                Some(Busy::Listening(hears)) => listening(ui, hears),
                Some(Busy::Making { done, files }) => making(ui, *done, *files),
                None => {}
            }
        });
        // где конец, известно только теперь: прокрутка встаёт туда на следующем кадре, а дальше
        // держится за него сама, пока человек не прокрутит вверх
        self.end = (shown.content_size.y - shown.inner_rect.height()).max(0.0);
        if self.to_end {
            self.to_end = (shown.state.clamped_offset().y - self.end).abs() > 0.5;
            ui.ctx().request_repaint();
        }
    }

    /// Кнопки того, что пора сделать, и поле.
    fn foot(&mut self, ui: &mut Ui, chat: &Chat, pressed: &mut Vec<Pressed>) {
        let busy = chat.busy().is_some();
        ui.add_space(6.0);
        if let Some(card) = chat.card() {
            next(ui, chat, card, busy, pressed);
            ui.add_space(4.0);
        }
        let hint = if chat.card().is_some() {
            "Напишите, что поправить"
        } else {
            "Напишите, что сделать"
        };
        let enter = KeyboardShortcut::new(Modifiers::SHIFT, Key::Enter);
        let field = ScrollArea::vertical()
            .id_salt("chat-field")
            .max_height(FIELD_MOST)
            .show(ui, |ui| {
                ui.add(
                    TextEdit::multiline(&mut self.draft)
                        .id(egui::Id::unique("chat-draft"))
                        .hint_text(hint)
                        .desired_rows(2)
                        .desired_width(f32::INFINITY)
                        .char_limit(TEXT_MAX)
                        .return_key(enter),
                )
            })
            .inner;
        // подсказка в пустом поле для экранного диктора ещё не имя
        ui.ctx()
            .accesskit_node_builder(field.id, |node| node.set_label(hint));
        if std::mem::take(&mut self.focus) {
            field.request_focus();
        }
        let entered = field.has_focus() && ui.input(|i| i.key_pressed(Key::Enter) && !i.modifiers.shift);
        let ready = !busy && !self.draft.trim().is_empty();
        let mut send = entered && ready;
        ui.horizontal(|ui| {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if busy {
                    if ui
                        .button("Стоп")
                        .on_hover_text("Остановить то, что сейчас делается")
                        .clicked()
                    {
                        pressed.push(Pressed::Act(Act::Stop));
                    }
                } else {
                    send |= ui.add_enabled(ready, page::primary("Отправить")).clicked();
                }
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    let keys = os::keys("Shift+Enter — новая строка");
                    ui.add(Label::new(RichText::new(keys).small().color(theme::text_faint())).truncate());
                });
            });
        });
        ui.add_space(4.0);
        if send {
            pressed.push(Pressed::Act(Act::Say(std::mem::take(&mut self.draft))));
            field.request_focus();
        }
    }
}

fn head(ui: &mut Ui, chat: &Chat, pressed: &mut Vec<Pressed>) {
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        ui.label(RichText::new("Чат с ИИ").font(theme::strong(page::TILE_TITLE)));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let close = ui
                .add(Button::new("×").frame(false))
                .on_hover_text(os::keys("Убрать чат (Ctrl+L). То, что он делает, не прервётся"));
            close.widget_info(|| WidgetInfo::labeled(Role::Button, true, "Убрать чат"));
            if close.clicked() {
                pressed.push(Pressed::Close);
            }
            if chat.entries().iter().any(|entry| *entry != Entry::Plan) {
                let button = ui.add_enabled(chat.busy().is_none(), Button::new("Новый разговор").small());
                if button
                    .on_hover_text("Начать разговор заново. План и лента останутся")
                    .clicked()
                {
                    pressed.push(Pressed::Act(Act::Fresh));
                }
            }
            if chat.cents() >= 0.5 {
                let cents = format!("{:.0} ¢", chat.cents());
                ui.label(RichText::new(cents).small().color(theme::text_faint()))
                    .on_hover_text("Столько этот разговор стоил у ИИ, в центах США");
            }
        });
    });
    ui.add_space(2.0);
}

/// Разговора ещё не было: что умеет чат и с чего начать.
fn welcome(ui: &mut Ui, editor: &Editor, pressed: &mut Vec<Pressed>) {
    ui.add_space(8.0);
    ui.label(RichText::new("Что сделать с записью?").font(theme::strong(theme::body_size(ui.style()) + 1.0)));
    ui.add_space(2.0);
    page::muted(
        ui,
        "ИИ послушает её, предложит номера, а после вашего «да» разложит их по дорожкам и сделает mp3. \
         Звук с этого компьютера не уходит: ИИ получает слова и измерения.",
    );
    ui.add_space(8.0);
    if editor.project().sources.is_empty() {
        page::notice(ui, theme::accent(), |ui| {
            ui.add(Label::new("Сначала перетащите запись на ленту").wrap());
        });
        return;
    }
    for text in EXAMPLES {
        if ui.button(text).clicked() {
            pressed.push(Pressed::Act(Act::Say(text.into())));
        }
    }
}

/// Реплика человека: плашка справа, не шире своих слов.
fn bubble(ui: &mut Ui, text: &str) {
    let margin = Margin::symmetric(10, 6);
    let sides = f32::from(margin.left + margin.right);
    let room = ui.available_width();
    let font = TextStyle::Body.resolve(ui.style());
    let words = ui
        .painter()
        .layout(text.to_owned(), font, theme::text(), room * BUBBLE_MOST - sides);
    let width = words.size().x.ceil() + 1.0;
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        ui.add_space((room - width - sides).max(0.0));
        Frame::new()
            .fill(theme::accent().gamma_multiply(0.22))
            .corner_radius(theme::RADIUS)
            .inner_margin(margin)
            .show(ui, |ui| {
                ui.set_max_width(width);
                ui.add(Label::new(text).wrap());
            });
    });
}

/// Сделанный шаг: что сделано и кнопки к нему.
fn step(ui: &mut Ui, text: &str, folder: Option<&PathBuf>, back: Option<Act>, pressed: &mut Vec<Pressed>) {
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        ui.label(RichText::new("✓").color(theme::ok()));
        ui.vertical(|ui| {
            page::muted(ui, text);
            if folder.is_none() && back.is_none() {
                return;
            }
            ui.horizontal(|ui| {
                if let Some(folder) = folder {
                    if ui.add(Button::new("Открыть папку").small()).clicked() {
                        pressed.push(Pressed::Folder(folder.clone()));
                    }
                }
                if let Some(back) = back {
                    if ui.add(Button::new("Отменить").small()).clicked() {
                        pressed.push(Pressed::Act(back));
                    }
                }
            });
        });
    });
}

// ---- план ----

/// Карточка плана: номера строками, щелчок по строке показывает номер на ленте и играет его.
fn plan(ui: &mut Ui, card: &Card, playing: Option<u32>, pressed: &mut Vec<Pressed>) {
    theme::tile_frame()
        .inner_margin(Margin::symmetric(8, 10))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 1.0;
            let title = if card.album.is_empty() {
                "План"
            } else {
                &card.album
            };
            ui.horizontal(|ui| {
                ui.add_space(6.0);
                ui.vertical(|ui| {
                    ui.add(
                        Label::new(RichText::new(title).font(theme::strong(theme::body_size(ui.style()))))
                            .wrap(),
                    );
                    let count = card.rows.len();
                    let place = if card.cut {
                        "на ленте"
                    } else {
                        "предложение"
                    };
                    let what = format!(
                        "{count} {}, {}, {place}",
                        numbers_word(count),
                        clock(card.seconds)
                    );
                    page::small(ui, what);
                });
            });
            ui.add_space(4.0);
            for (place, one) in (1..).zip(&card.rows) {
                if row(ui, place, one, playing == Some(one.id)) {
                    let act = if playing == Some(one.id) {
                        Act::Quiet
                    } else {
                        Act::Show(one.id)
                    };
                    pressed.push(Pressed::Act(act));
                }
            }
            if !card.rest.is_empty() {
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    ui.add_space(6.0);
                    page::small(ui, format!("Убрано: {}", card.rest));
                });
            }
        });
}

/// Строка номера: номер, вид, название с исполнителем и длина. `true` — по ней щёлкнули.
fn row(ui: &mut Ui, place: usize, row: &Row, playing: bool) -> bool {
    let (pad, gap) = (vec2(6.0, 3.0), 8.0);
    let size = theme::body_size(ui.style());
    let normal = FontId::proportional(size);
    let width = ui.available_width();
    let long = ui
        .painter()
        .layout_no_wrap(clock(row.seconds), normal.clone(), Color32::PLACEHOLDER);
    let number = ui
        .painter()
        .layout_no_wrap("00".into(), normal.clone(), Color32::PLACEHOLDER)
        .size()
        .x;
    let left = pad.x + number + gap;

    let ink = if playing { theme::accent() } else { theme::text() };
    let format = |font: FontId, color: Color32| TextFormat::simple(font, color);
    let mut job = LayoutJob::default();
    job.wrap.max_width = (width - left - gap - long.size().x - pad.x).max(40.0);
    let font = if playing {
        theme::strong(size)
    } else {
        normal.clone()
    };
    job.append(&row.kind, 0.0, format(font, ink));
    let mut about = row.title.clone();
    if !row.performer.is_empty() {
        about = if about.is_empty() {
            row.performer.clone()
        } else {
            format!("{about} · {}", row.performer)
        };
    }
    if !about.is_empty() {
        job.append(&about, 6.0, format(normal.clone(), theme::text_dim()));
    }
    let words = ui.painter().layout_job(job);
    let height = words.size().y + 2.0 * pad.y;
    let (rect, response) = ui.allocate_exact_size(vec2(width, height), Sense::click());
    let what = format!("{} {about}", row.kind);
    let name = format!("Номер {place}: {}, {}", what.trim_end(), clock(row.seconds));
    response.widget_info(|| WidgetInfo::labeled(Role::Button, true, &name));
    if ui.is_rect_visible(rect) {
        let fill = if playing {
            Some(theme::accent().gamma_multiply(0.16))
        } else if response.hovered() || response.has_focus() {
            Some(theme::button_hover())
        } else {
            None
        };
        let painter = ui.painter();
        if let Some(fill) = fill {
            painter.rect_filled(rect, 6.0, fill);
        }
        let top = rect.top() + pad.y;
        painter.text(
            pos2(rect.left() + pad.x, top),
            Align2::LEFT_TOP,
            format!("{place:02}"),
            normal,
            if playing { ink } else { theme::text_faint() },
        );
        painter.galley(pos2(rect.left() + left, top), words, ink);
        painter.galley(
            pos2(rect.right() - pad.x - long.size().x, top),
            long,
            if playing { ink } else { theme::text_dim() },
        );
    }
    let hint = if playing {
        "Остановить"
    } else {
        "Показать на ленте и проиграть"
    };
    response.on_hover_text(hint).clicked()
}

/// Кнопки того, что пора сделать с планом.
fn next(ui: &mut Ui, chat: &Chat, card: &Card, busy: bool, pressed: &mut Vec<Pressed>) {
    ui.horizontal_wrapped(|ui| {
        let (text, hint, act) = if card.cut {
            (
                "Сделать mp3",
                "Каждый номер — отдельным файлом рядом с проектом",
                Act::Files,
            )
        } else {
            (
                "Да, делай",
                "Разложить номера по дорожкам. Отменить можно одним шагом",
                Act::Cut,
            )
        };
        if ui
            .add_enabled(!busy, page::primary(text))
            .on_hover_text(hint)
            .clicked()
        {
            pressed.push(Pressed::Act(act));
        }
        if chat.playing().is_some() {
            if ui
                .button("Остановить")
                .on_hover_text("Больше не играть")
                .clicked()
            {
                pressed.push(Pressed::Act(Act::Quiet));
            }
        } else {
            let hint = "Проиграть подряд начало и конец каждого номера";
            if ui.button("Послушать края").on_hover_text(hint).clicked() {
                pressed.push(Pressed::Act(Act::Edges));
            }
        }
    });
    if !card.cut {
        return;
    }
    ui.horizontal(|ui| match chat.cover() {
        Some(cover) => {
            let text = format!("Обложка: {}", super::name_of(cover));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let without = ui.add_enabled(!busy, Button::new("Убрать").small());
                if without.on_hover_text("Сделать mp3 без обложки").clicked() {
                    pressed.push(Pressed::Act(Act::Cover(None)));
                }
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    ui.add(Label::new(RichText::new(text).small().color(theme::text_dim())).truncate());
                });
            });
        }
        None => {
            page::small(ui, "Обложка для mp3: перетащите картинку в окно");
        }
    });
}

// ---- чем занят чат ----

/// ИИ отвечает: что уже написал и чем занят.
fn thinking(ui: &mut Ui, text: &str, tool: Option<&str>, seconds: f64) {
    if !text.trim().is_empty() {
        markdown::show(ui, text);
    }
    let mut what = match tool {
        Some("listen_recording") => "ИИ просит послушать запись",
        Some("read_lines") => "ИИ перечитывает расшифровку",
        Some("propose_plan") => "ИИ составляет план",
        Some("edit_plan") => "ИИ правит план",
        Some("apply_plan") => "ИИ начинает нарезку",
        Some("make_files") => "ИИ начинает делать mp3",
        Some("undo") => "ИИ отменяет последнее",
        _ if text.trim().is_empty() => "ИИ думает",
        _ => "ИИ пишет",
    }
    .to_string();
    if seconds >= LONG {
        what += &format!(", {}", clock(seconds));
    }
    working(ui, &format!("{what}…"));
}

fn working(ui: &mut Ui, text: &str) {
    ui.horizontal(|ui| {
        ui.add(Spinner::new().size(theme::body_size(ui.style())));
        page::muted(ui, text);
    });
}

/// Слуха на компьютере ещё нет.
fn download(ui: &mut Ui, ears: &Ears, pressed: &mut Vec<Pressed>) {
    let megabytes = |bytes: u64| (bytes as f64 / 1e6).round() as u64;
    page::notice(ui, theme::accent(), |ui| match ears.phase {
        Phase::Idle | Phase::Stopping => {
            let size = megabytes(ears.need.saturating_sub(ears.done));
            ui.add(
                Label::new(format!(
                    "Чтобы слушать записи, Studio скачает слух: {size} МБ, один раз. Дальше он работает без \
                         интернета, а записи остаются на этом компьютере."
                ))
                .wrap(),
            );
            if !ears.error.is_empty() {
                page::tinted(ui, ears.error.as_str(), theme::error());
            }
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                let ready = ears.phase == Phase::Idle;
                let word = if ears.error.is_empty() {
                    "Скачать"
                } else {
                    "Скачать ещё раз"
                };
                if ui.add_enabled(ready, page::primary(word)).clicked() {
                    pressed.push(Pressed::Act(Act::Download));
                }
                if ui.button("Не сейчас").clicked() {
                    pressed.push(Pressed::Act(Act::NotNow));
                }
            });
        }
        Phase::Downloading => {
            let (done, need) = (megabytes(ears.done), megabytes(ears.need));
            ui.add(Label::new(format!("Скачиваю слух: {done} из {need} МБ")).wrap());
            page::progress_line(ui, ears.progress(), theme::accent(), "Слух скачивается");
            if !ears.retry.is_empty() {
                page::small(ui, ears.retry.as_str());
            } else if ears.speed > 0 {
                let speed = format!("{:.1}", ears.speed as f64 / 1e6).replace('.', ",");
                page::small(ui, format!("{speed} МБ/с. Потом запись послушается сама"));
            }
        }
        Phase::Unpacking => working(ui, "Распаковываю слух…"),
    });
}

fn listening(ui: &mut Ui, hears: &Hears) {
    if hears.done <= 0.0 {
        return working(ui, "Готовлюсь слушать запись…");
    }
    let left = hears
        .left
        .map(|left| format!(", осталось {}", about(left)))
        .unwrap_or_default();
    working(
        ui,
        &format!("Слушаю: {} из {}{left}", clock(hears.done), clock(hears.of)),
    );
    page::progress_line(ui, hears.share(), theme::accent(), "Запись слушается");
    if !hears.words.is_empty() {
        page::small(ui, format!("«…{}»", hears.words));
    }
}

fn making(ui: &mut Ui, done: f32, files: usize) {
    let word = page::plural(files, "файл", "файла", "файлов");
    working(ui, &format!("Делаю mp3: {files} {word}, {:.0} %", 100.0 * done));
    page::progress_line(ui, done, theme::accent(), "Файлы mp3 делаются");
}

/// Сколько осталось, на глаз: «около 3 минут».
fn about(seconds: f64) -> String {
    let minutes = (seconds / 60.0).round() as usize;
    match minutes {
        0 => "меньше минуты".into(),
        minutes => format!(
            "около {minutes} {}",
            if minutes % 10 == 1 && minutes % 100 != 11 {
                "минуты"
            } else {
                "минут"
            }
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::about;

    #[test]
    fn time_left_is_told_in_words() {
        let told = [10.0, 60.0, 170.0, 660.0, 1260.0].map(about);
        assert_eq!(
            told,
            [
                "меньше минуты",
                "около 1 минуты",
                "около 3 минут",
                "около 11 минут",
                "около 21 минуты"
            ]
        );
    }
}
