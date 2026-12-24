//! Текст урока на экране: абзацы, списки, заголовки, полужирный и `код`.
//!
//! Задания и теория курса написаны простым Markdown. Из него здесь разбирается ровно то, что в
//! уроках встречается; остальное показывается как написано.

use crate::{os, theme};
use egui::text::LayoutJob;
use egui::{vec2, Align, Color32, FontId, Layout, TextFormat, Ui};

/// Кусок текста.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Block {
    Heading(String),
    Paragraph(String),
    /// Пункт списка: метка («1.», «•») и текст.
    Item(String, String),
}

/// Отрезок строки с одним начертанием.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Span<'a> {
    Plain(&'a str),
    Bold(&'a str),
    Code(&'a str),
}

/// Метка пункта списка в начале строки и текст после неё.
fn item_start(line: &str) -> Option<(String, &str)> {
    let line = line.trim_start();
    for bullet in ["- ", "* ", "• "] {
        if let Some(rest) = line.strip_prefix(bullet) {
            return Some(("•".into(), rest.trim_start()));
        }
    }
    let digits = line.chars().take_while(char::is_ascii_digit).count();
    if (1..=3).contains(&digits) {
        let rest = &line[digits..];
        if let Some(rest) = rest.strip_prefix(". ").or_else(|| rest.strip_prefix(") ")) {
            return Some((format!("{}.", &line[..digits]), rest.trim_start()));
        }
    }
    None
}

/// Разобрать текст на абзацы, пункты и заголовки. Строки одного абзаца склеиваются: перенос
/// строки в файле урока — не перенос на экране.
pub fn blocks(text: &str) -> Vec<Block> {
    let mut out: Vec<Block> = Vec::new();
    // можно ли дописывать строку к последнему куску
    let mut open = false;
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            open = false;
            continue;
        }
        let heading = trimmed.trim_start_matches('#');
        if heading.len() < trimmed.len() && heading.starts_with(' ') {
            out.push(Block::Heading(heading.trim().to_string()));
            open = false;
        } else if let Some((marker, rest)) = item_start(line) {
            out.push(Block::Item(marker, rest.to_string()));
            open = true;
        } else {
            match out.last_mut() {
                Some(Block::Paragraph(text) | Block::Item(_, text)) if open => {
                    text.push(' ');
                    text.push_str(trimmed);
                }
                _ => {
                    out.push(Block::Paragraph(trimmed.to_string()));
                    open = true;
                }
            }
        }
    }
    out
}

/// Разобрать строку на отрезки: `**полужирный**` и `` `код` ``. Незакрытая метка остаётся
/// обычным текстом.
pub fn spans(text: &str) -> Vec<Span<'_>> {
    let mut out = Vec::new();
    // начало обычного текста, который ещё не отдан, и место, с которого ищется следующая метка
    let (mut plain, mut at) = (0, 0);
    while at < text.len() {
        let rest = &text[at..];
        let (offset, mark) = match (rest.find("**"), rest.find('`')) {
            (Some(bold), Some(code)) if bold < code => (bold, "**"),
            (_, Some(code)) => (code, "`"),
            (Some(bold), None) => (bold, "**"),
            (None, None) => break,
        };
        let start = at + offset;
        let inside = start + mark.len();
        match text[inside..].find(mark).filter(|length| *length > 0) {
            Some(length) => {
                if start > plain {
                    out.push(Span::Plain(&text[plain..start]));
                }
                let marked = &text[inside..inside + length];
                out.push(if mark == "`" {
                    Span::Code(marked)
                } else {
                    Span::Bold(marked)
                });
                at = inside + length + mark.len();
                plain = at;
            }
            // метка без пары — обычный текст
            None => at = inside,
        }
    }
    if plain < text.len() {
        out.push(Span::Plain(&text[plain..]));
    }
    out
}

/// Строка с разметкой, готовая к показу: на Mac — с его клавишами ([`os::keys`]). `size` — кегль,
/// `color` — цвет обычного текста.
pub fn job(text: &str, size: f32, color: Color32) -> LayoutJob {
    let mut job = LayoutJob::default();
    for span in spans(text) {
        let (text, format) = match span {
            Span::Plain(text) => (text, TextFormat::simple(FontId::proportional(size), color)),
            Span::Bold(text) => (text, TextFormat::simple(theme::strong(size), theme::text())),
            Span::Code(text) => (
                text,
                TextFormat {
                    background: theme::window(),
                    ..TextFormat::simple(FontId::monospace(size - 0.5), theme::text())
                },
            ),
        };
        job.append(&os::keys(text), 0.0, format);
    }
    job
}

/// Показать текст урока во всю ширину места. Кегль — кегль обычного текста этого места: на
/// крупной панели урока и текст крупный.
pub fn show(ui: &mut Ui, text: &str) {
    let size = theme::body_size(ui.style());
    for block in blocks(text) {
        match block {
            Block::Heading(text) => {
                ui.add_space((size * 0.15).round());
                ui.label(strong(job(&text, size * 1.15, theme::text())));
            }
            Block::Paragraph(text) => {
                ui.label(job(&text, size, theme::text()));
            }
            Block::Item(marker, text) => {
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = (size * 0.45).round();
                    let mark = vec2(size * 1.35, size * 1.35).round();
                    ui.allocate_ui_with_layout(mark, Layout::right_to_left(Align::Min), |ui| {
                        ui.label(egui::RichText::new(marker).color(theme::text_dim()));
                    });
                    ui.vertical(|ui| ui.label(job(&text, size, theme::text())));
                });
            }
        }
    }
}

/// Весь текст полужирным: заголовок.
fn strong(mut job: LayoutJob) -> LayoutJob {
    for section in &mut job.sections {
        section.format.font_id = theme::strong(section.format.font_id.size);
    }
    job
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lesson_text_is_split_into_paragraphs_and_items() {
        let text = "Руками:\n\n1. Нажми пробел, послушай **начало**\n   и поставь маркер.\n2. Нажми End.\n\n\
                    - первый\n* второй\n\n# Заголовок\nАбзац в две\nстроки.";
        assert_eq!(
            blocks(text),
            [
                Block::Paragraph("Руками:".into()),
                Block::Item(
                    "1.".into(),
                    "Нажми пробел, послушай **начало** и поставь маркер.".into()
                ),
                Block::Item("2.".into(), "Нажми End.".into()),
                Block::Item("•".into(), "первый".into()),
                Block::Item("•".into(), "второй".into()),
                Block::Heading("Заголовок".into()),
                Block::Paragraph("Абзац в две строки.".into()),
            ]
        );
        // число с точкой посреди текста и год в начале строки — не список
        assert_eq!(
            blocks("2026. год\n1.5 секунды"),
            [Block::Paragraph("2026. год 1.5 секунды".into())]
        );
        // решётка без пробела — не заголовок
        assert_eq!(blocks("#тег"), [Block::Paragraph("#тег".into())]);
        assert!(blocks("\n \n").is_empty());
    }

    #[test]
    fn bold_and_code_are_found_in_a_line() {
        assert_eq!(
            spans("нажми **M**, имя `начало` и **конец**."),
            [
                Span::Plain("нажми "),
                Span::Bold("M"),
                Span::Plain(", имя "),
                Span::Code("начало"),
                Span::Plain(" и "),
                Span::Bold("конец"),
                Span::Plain("."),
            ]
        );
        // метка без пары остаётся текстом, пустая пара тоже
        assert_eq!(spans("2 ** 3 = 8"), [Span::Plain("2 ** 3 = 8")]);
        assert_eq!(spans("цена `5"), [Span::Plain("цена `5")]);
        assert_eq!(
            spans("цена `5 и **много**"),
            [Span::Plain("цена `5 и "), Span::Bold("много")]
        );
        assert_eq!(spans("****"), [Span::Plain("****")]);
        assert_eq!(spans(""), []);
        // звёздочки внутри кода — не полужирный
        assert_eq!(
            spans("`a ** b` **c**"),
            [Span::Code("a ** b"), Span::Plain(" "), Span::Bold("c")]
        );
    }
}
