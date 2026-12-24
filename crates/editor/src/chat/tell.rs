//! Что сейчас на ленте, словами для ИИ. Уходит с каждой репликой человека: между ними он мог всё
//! поменять руками.

use super::work::Now;
use super::{name_of, Chat};
use crate::editor::Editor;
use mixpilot_assistant::cut::Laid;
use mixpilot_assistant::map::clock;
use mixpilot_editor_core::{Project, Track, TrackId};
use std::fmt::Write as _;
use std::path::Path;

/// Больше стольких дорожек по одной не перечисляются.
const TRACKS_TOLD: usize = 60;

impl Chat {
    /// Сведения о ленте. Путей к папкам в них нет: в пути бывает имя человека.
    pub(super) fn state(&self, editor: &Editor) -> String {
        let project = editor.project();
        let mut text = String::new();
        let saved = match editor.session().file() {
            Some(_) if editor.session().is_dirty() => "есть несохранённые правки",
            Some(_) => "сохранён",
            None => "ещё не сохранён в файл",
        };
        let _ = writeln!(text, "Проект «{}», {saved}.", editor.project_name());
        let now = self.now(editor);
        let laid = now.as_ref().and_then(|now| now.laid.as_ref());
        tell_tracks(&mut text, project, laid);
        match &self.work {
            Some(work) => {
                let _ = writeln!(
                    text,
                    "Запись послушана: длина {}, строк {}.",
                    clock(work.map.seconds()),
                    work.map.lines().len()
                );
            }
            None => text.push_str("Запись ещё не послушана.\n"),
        }
        if let (Some(now), Some(work)) = (&now, &self.work) {
            let where_is = if now.laid.is_some() {
                "лежит на ленте"
            } else {
                "ещё не нарезан"
            };
            let _ = write!(text, "План ({where_is}):\n{}", now.plan.tell(&work.map));
            if !now.plan.album.is_empty() {
                let _ = writeln!(text, "Название набора: {}.", now.plan.album);
            }
        }
        self.tell_place(&mut text, editor, now.as_ref());
        self.tell_files(&mut text, now.as_ref());
        text
    }

    /// Куда человек смотрит: выбранный номер и курсор.
    fn tell_place(&self, text: &mut String, editor: &Editor, now: Option<&Now>) {
        let at = editor.now();
        let _ = write!(text, "Курсор на {}", clock(at.as_secs_f64()));
        if let (Some(now), Some(work)) = (now, &self.work) {
            let under = (1..).zip(&now.plan.numbers).find(|(_, number)| {
                let place = work.place(editor, now, number.id);
                place.is_some_and(|place| place.from <= at && at < place.to)
            });
            if let Some((place, _)) = under {
                let _ = write!(text, ", это номер {place}");
            }
            let chosen = editor.selected_track().and_then(|track| {
                let laid = now.laid.as_ref()?;
                let (id, _) = laid.numbers.iter().find(|(_, own)| *own == track)?;
                now.plan.numbers.iter().position(|number| number.id == *id)
            });
            if let Some(place) = chosen {
                let _ = write!(text, "; выбрана дорожка номера {}", place + 1);
            }
        }
        text.push_str(".\n");
    }

    fn tell_files(&self, text: &mut String, now: Option<&Now>) {
        match &self.made.folder {
            Some(folder) if !self.made.files.is_empty() => {
                let _ = write!(
                    text,
                    "Готовые mp3 лежат в папке «{}»: {} шт.",
                    name_of(folder),
                    self.made.files.len()
                );
                let numbers = now.map(|now| now.plan.numbers.as_slice()).unwrap_or_default();
                let without: Vec<String> = (1..)
                    .zip(numbers)
                    .filter(|(_, number)| !self.made.files.contains_key(&number.id))
                    .map(|(place, _)| place.to_string())
                    .collect();
                if !without.is_empty() {
                    let _ = write!(text, " Ещё нет файлов номеров {}.", without.join(", "));
                }
                text.push('\n');
            }
            _ => text.push_str("Готовых mp3 ещё нет.\n"),
        }
        let cover = self.cover.as_deref().map(name_of);
        let _ = match cover {
            Some(name) => writeln!(text, "Обложка для mp3 выбрана: {name}."),
            None => writeln!(text, "Обложки для mp3 нет: человек может бросить картинку в чат."),
        };
    }
}

fn tell_tracks(text: &mut String, project: &Project, laid: Option<&Laid>) {
    if project.tracks.is_empty() {
        text.push_str("На ленте пусто: записи ещё нет. Её можно бросить в окно мышью.\n");
        return;
    }
    let ours = |id: TrackId| laid.is_some_and(|laid| laid.numbers.iter().any(|(_, own)| *own == id));
    let removed = laid.and_then(|laid| laid.removed);
    let _ = writeln!(
        text,
        "Дорожек: {}, лента кончается на {}.",
        project.tracks.len(),
        clock(project.end().as_secs_f64())
    );
    let places: Vec<usize> = (1..)
        .zip(&project.tracks)
        .filter(|(_, track)| ours(track.id))
        .map(|(n, _)| n)
        .collect();
    if let (Some(first), Some(last)) = (places.first(), places.last()) {
        let _ = writeln!(text, "Дорожки {first}–{last}: номера плана, каждый на своей.");
    }
    let mut told = 0;
    for (place, track) in (1..).zip(&project.tracks) {
        if ours(track.id) {
            continue;
        }
        told += 1;
        if told > TRACKS_TOLD {
            text.push_str("Остальные дорожки не перечислены.\n");
            break;
        }
        let what = if removed == Some(track.id) {
            "всё, что в номера не вошло".to_string()
        } else {
            on_track(project, track)
        };
        let mute = if track.mute { ", заглушена" } else { "" };
        let _ = writeln!(text, "Дорожка {place} «{}»: {what}{mute}.", track.name);
    }
}

/// Что лежит на дорожке: записи, их длина и где они начинаются.
fn on_track(project: &Project, track: &Track) -> String {
    let (Some(first), Some(last)) = (track.items.first(), track.items.last()) else {
        return "пустая".into();
    };
    let mut names: Vec<String> = Vec::new();
    for item in &track.items {
        let path = project
            .source(item.source)
            .map(|source| source.path.as_str())
            .unwrap_or_default();
        let name = name_of(Path::new(path));
        if !names.contains(&name) {
            names.push(name);
        }
    }
    let count = names.len();
    names.truncate(6);
    let more = if count > names.len() {
        " и другие"
    } else {
        ""
    };
    format!(
        "{}{more}, с {} до {}",
        names.join(", "),
        clock(first.pos.as_secs_f64()),
        clock(last.end().as_secs_f64())
    )
}
