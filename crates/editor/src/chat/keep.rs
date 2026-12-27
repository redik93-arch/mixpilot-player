//! Память чата: разговор, план и нарезка лежат рядом с проектом и возвращаются вместе с ним.
//!
//! У проекта с файлом это `Расшифровка/<проект>.chat.json`. Проект без файла держит разговор рядом со
//! своей копией автосохранения: вернули копию после сбоя — вернулся и разговор. Слова людей с записи
//! лежат только здесь: сайт разговора не хранит.

use super::corrections::Marks;
use super::hearing::{self, Known};
use super::work::{Cut, Work};
use super::{files::Made, Chat, Doing, Entry};
use crate::editor::Editor;
use mixpilot_assistant::cut::Tape;
use mixpilot_assistant::plan::Plan;
use mixpilot_assistant::talk::Talk;
use mixpilot_editor_core::SourceId;
use mixpilot_mchat::files;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

const VERSION: u32 = 1;
/// Окончание файла с разговором рядом с проектом и рядом с копией проекта без файла.
const BESIDE: &str = ".chat.json";
const COPY: &str = ".chat";
/// Чаще этого файл не переписывается.
const EVERY: Duration = Duration::from_secs(1);

#[derive(Serialize, Deserialize)]
struct Kept {
    v: u32,
    entries: Vec<Entry>,
    talk: Talk,
    #[serde(default)]
    work: Option<KeptWork>,
    #[serde(default)]
    made: Made,
    #[serde(default)]
    cover: Option<PathBuf>,
    #[serde(default)]
    cents: f64,
}

#[derive(Serialize, Deserialize)]
struct KeptWork {
    tape: Tape,
    /// Запись проекта и по чему узнаётся услышанное в ней.
    heard: Vec<(SourceId, String)>,
    offers: Vec<Plan>,
    #[serde(default)]
    cut: Option<Cut>,
}

/// Что и куда записать.
#[derive(Default)]
pub(super) struct Keeper {
    touched: bool,
    place: Option<PathBuf>,
    /// Текст файла, который ещё не записан.
    text: Option<String>,
    written: Option<Instant>,
}

impl Keeper {
    /// Есть что записать.
    pub fn touch(&mut self) {
        self.touched = true;
    }

    /// Записать то, что ждёт записи.
    pub fn save_now(&mut self) {
        if let (Some(place), Some(text)) = (&self.place, self.text.take()) {
            // не записалось — не беда для работы: разговор остаётся в окне
            let _ = files::write_whole(place, text.as_bytes());
            self.written = Some(Instant::now());
        }
    }
}

/// Где лежит разговор о проекте, который открыт в редакторе.
fn place(editor: &Editor) -> Option<PathBuf> {
    if let Some(file) = editor.session().file() {
        let name = file.file_stem()?.to_string_lossy();
        return Some(
            file.parent()?
                .join(hearing::FOLDER)
                .join(format!("{name}{BESIDE}")),
        );
    }
    let mut copy = editor.autosave().copy()?.as_os_str().to_owned();
    copy.push(COPY);
    Some(copy.into())
}

/// Убрать разговоры о проектах без файла, которых больше нет.
fn prune(dir: &Path) {
    for name in files::names(dir) {
        let copy = name.strip_suffix(COPY).filter(|copy| !copy.is_empty());
        if copy.is_some_and(|copy| !dir.join(copy).exists()) {
            let _ = std::fs::remove_file(dir.join(&name));
        }
    }
}

impl Chat {
    /// Открыли другой проект: прежний разговор записан, на экране разговор о новом.
    pub(super) fn open(&mut self, editor: &Editor) {
        self.keeper.save_now();
        match std::mem::replace(&mut self.doing, Doing::Nothing) {
            Doing::Nothing => {}
            Doing::Ears(_) => self.world.stop_ears(),
            Doing::Asking(asking) => asking.stop.store(true, std::sync::atomic::Ordering::SeqCst),
            Doing::Listening(listening) => listening.stop.store(true, std::sync::atomic::Ordering::SeqCst),
            Doing::Making(making) => making.stop.store(true, std::sync::atomic::Ordering::SeqCst),
        }
        self.tell_corrections();
        self.asked_over("stopped");
        self.marks = Marks::default();
        if self.epoch == 0 {
            if let Some(dir) = editor.autosave().dir() {
                prune(dir);
            }
        }
        self.epoch = editor.epoch();
        self.calls.clear();
        self.steps = 0;
        self.tour = None;
        self.card_of = None;
        self.entries.clear();
        self.talk = Talk::default();
        self.work = None;
        self.earlier.clear();
        self.followed = None;
        self.known.clear();
        self.made = Made::default();
        self.cover = None;
        self.cents = 0.0;
        self.keeper = Keeper {
            place: place(editor),
            ..Keeper::default()
        };
        self.version += 1;
        let kept = self.keeper.place.as_deref().and_then(read);
        if let Some(kept) = kept {
            self.remember(editor, kept);
        }
    }

    /// Вернуть разговор из файла.
    fn remember(&mut self, editor: &Editor, kept: Kept) {
        self.entries = kept.entries;
        self.talk = kept.talk;
        self.talk
            .close_calls("Программу закрыли раньше, чем это сделалось.");
        self.made = kept.made;
        self.cover = kept.cover.filter(|cover| cover.is_file());
        self.cents = kept.cents;
        let Some(work) = kept.work else {
            return;
        };
        let shelf = self.shelf(editor);
        for (source, key) in work.heard {
            let Some((file, hearing)) = shelf.load(&key) else {
                self.entries.retain(|entry| *entry != Entry::Plan);
                self.step_done(&format!(
                    "Услышанного в записи нет на месте: оно лежало в папке «{}» рядом с проектом. Попросите \
                     послушать запись ещё раз",
                    hearing::FOLDER
                ));
                return;
            };
            let hearing = Arc::new(hearing);
            self.known.insert(
                source,
                Known {
                    source,
                    key,
                    hearing,
                    file,
                },
            );
        }
        let map = self.map_of(&work.tape);
        self.work = Some(Work::restored(work.tape, map, work.offers, work.cut, editor));
    }

    /// Проект сохранили: записать разговор о нём, не дожидаясь следующего кадра.
    pub fn saved(&mut self, editor: &Editor) {
        if self.epoch == editor.epoch() {
            self.keep(editor);
            self.keeper.save_now();
            self.tell_corrections();
        }
    }

    /// Записать разговор, если он изменился. Проект сохранили в файл — разговор и услышанное
    /// переезжают к нему.
    pub(super) fn keep(&mut self, editor: &Editor) {
        let place = place(editor);
        if place != self.keeper.place {
            self.keeper.save_now();
            self.keeper.place = place;
            self.keeper.touched = !self.entries.is_empty();
            if editor.session().file().is_some() {
                self.bring_hearing(editor);
            }
        }
        if let Some(place) = self.keeper.place.as_ref().filter(|_| self.keeper.touched) {
            // пустой разговор пишется только поверх прежнего: иначе вернулся бы прежний
            let nothing = self.entries.is_empty() && self.work.is_none();
            let text = (!nothing || place.exists()).then(|| self.kept(editor)).flatten();
            self.keeper.text = text;
            self.keeper.touched = false;
        }
        if self.keeper.written.is_none_or(|at| at.elapsed() >= EVERY) {
            self.keeper.save_now();
        }
    }

    fn kept(&self, editor: &Editor) -> Option<String> {
        let work = self.work.as_ref().map(|work| KeptWork {
            tape: work.tape.clone(),
            heard: self
                .known
                .iter()
                .map(|(source, known)| (*source, known.key.clone()))
                .collect(),
            offers: work.offers().to_vec(),
            cut: work.cut(editor).cloned(),
        });
        let kept = Kept {
            v: VERSION,
            entries: self
                .entries
                .iter()
                .filter(|entry| !matches!(entry, Entry::Trouble { .. }))
                .cloned()
                .collect(),
            talk: self.talk.to_keep(),
            work,
            made: self.made.clone(),
            cover: self.cover.clone(),
            cents: self.cents,
        };
        serde_json::to_string(&kept).ok()
    }

    /// Услышанное лежит в данных Studio, а у проекта теперь есть своя папка: положить копию туда.
    fn bring_hearing(&mut self, editor: &Editor) {
        let Some(folder) = self.shelf(editor).folders.into_iter().next() else {
            return;
        };
        for known in self.known.values_mut() {
            let Some(name) = known.file.file_name() else {
                continue;
            };
            let new = folder.join(name);
            if new == known.file || new.exists() {
                continue;
            }
            let copied = std::fs::create_dir_all(&folder).and_then(|()| std::fs::copy(&known.file, &new));
            if copied.is_ok() {
                known.file = new;
            }
        }
    }
}

fn read(place: &Path) -> Option<Kept> {
    let text = std::fs::read(place).ok()?;
    let kept: Kept = serde_json::from_slice(&text).ok()?;
    // запись новой программы эта может понять неверно
    (kept.v == VERSION).then_some(kept)
}
