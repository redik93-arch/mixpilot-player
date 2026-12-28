//! Просьбы ИИ: что программа делает по каждой и что отвечает.
//!
//! Ответы пишутся для ИИ: коротко, с числами и с тем, что поправить, если не вышло. Человеку о том же
//! говорит строка в чате.

use super::files::{self, Job};
use super::hearing::{self, Known, Wanted};
use super::tour::Edge;
use super::work::{self, Undone, Work};
use super::{
    at_place, name_of, numbers_word, start_hearing, start_making, Back, Chat, Doing, Listening, Making,
};
use crate::editor::Editor;
use mixpilot_assistant::cut::{Tape, REMOVED};
use mixpilot_assistant::map::{clock, Map};
use mixpilot_assistant::plan::{self, Plan};
use mixpilot_assistant::talk::{Call, Reply};
use mixpilot_editor_core::{Item, Project, SourceId, TrackId};
use mixpilot_mchat::journal::seconds;
use mixpilot_ui::page::plural;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::time::Instant;

/// Неназванный звук длиннее этого, с, — повод переспросить ИИ: не номер ли он пропустил.
const UNNAMED: f64 = 15.0;
/// Дорожка почти такой же длины, как послушанная, — скорее всего, та же запись с другого микрофона.
const AS_LONG: f64 = 0.8;
const NO_RECORDING: &str = "на ленте нет ни одной записи: её надо положить на дорожку";

/// Не вышло: ИИ читает почему и поправляется.
fn refused(why: impl AsRef<str>) -> Reply {
    format!("Ошибка: {}.", why.as_ref().trim_end_matches('.')).into()
}

/// Ответ с нынешним планом. Со следующей просьбой от него остаётся `head`: план к тому времени может
/// стать другим, и ИИ увидит его в сведениях о ленте.
fn with_plan(head: String, plan: &str) -> Reply {
    Reply {
        text: format!("{head}\n\nПлан теперь:\n{plan}"),
        later: head,
        ..Reply::default()
    }
}

impl Chat {
    /// Исполнить просьбу. `None` — она долгая: ответ придёт позже.
    pub(super) fn run(&mut self, editor: &mut Editor, call: &Call) -> Option<Reply> {
        let input = &call.input;
        let done = match call.name.as_str() {
            "listen_recording" => return self.listen(editor, call),
            "make_files" => match self.make_files(editor, input.get("numbers"), Some(call.clone())) {
                Ok(()) => return None,
                Err(why) => Err(why),
            },
            "read_lines" => self.read_lines(input),
            "propose_plan" => self.propose(editor, input),
            "edit_plan" => self.edit(editor, input),
            "apply_plan" => self.cut(editor).map(Reply::from),
            "show_number" => self.show_asked(editor, input).map(Reply::from),
            "undo" => self.go_back(editor),
            other => Err(format!("такой просьбы программа не знает: {other}")),
        };
        Some(done.unwrap_or_else(|why| {
            self.refused(&why);
            refused(why)
        }))
    }

    // ---- послушать ----

    fn listen(&mut self, editor: &Editor, call: &Call) -> Option<Reply> {
        let project = editor.project();
        let place = call.input.get("track").and_then(whole);
        let work = self.work.as_ref().filter(|work| work.is_cut(editor));
        let cut = work.and_then(|work| work.cut(editor));
        let track = match place {
            Some(place) => match place.checked_sub(1).and_then(|n| project.tracks.get(n)) {
                Some(track) => track.id,
                None => {
                    let count = project.tracks.len();
                    return Some(refused(format!("дорожки {place} нет, всего их {count}")));
                }
            },
            // нарезанную запись слушать незачем: её расшифровка есть
            None if cut.is_some() => return self.lines_of_work(editor),
            None => match self.recording(project) {
                Some(track) => track,
                None => return Some(refused(NO_RECORDING)),
            },
        };
        let laid = |cut: &work::Cut| {
            let numbers = cut.laid.numbers.iter().map(|(_, id)| *id);
            numbers.chain(cut.laid.removed).any(|id| id == track)
        };
        if cut.is_some_and(laid) {
            return self.lines_of_work(editor);
        }
        let Some(tape) = tape_of(editor, track) else {
            return Some(refused("на этой дорожке нет записи"));
        };
        let mut wanted = Vec::new();
        for source in tape.sources() {
            let path = project
                .source(source)
                .map(|source| PathBuf::from(&source.path))
                .unwrap_or_default();
            let Some(file) = editor.file_of(source) else {
                return Some(refused(unopened(editor, source, &path)));
            };
            let info = file.info();
            wanted.push(Wanted {
                source,
                path,
                sound: file.path().to_path_buf(),
                seconds: info.frames as f64 / f64::from(info.sample_rate.max(1)),
            });
        }
        let shown = super::Hears::default();
        let (stop, news) = start_hearing(&self.world, &self.wake, self.shelf(editor), wanted);
        self.doing = Doing::Listening(Listening {
            call: call.clone(),
            tape,
            stop,
            news,
            since: Instant::now(),
            shown,
        });
        None
    }

    /// Дорожка с записью, если её не назвали: та, с которой уже работают, а без неё самая длинная.
    fn recording(&self, project: &Project) -> Option<TrackId> {
        if let Some(work) = self.work.as_ref().filter(|work| work.tape.still_there(project)) {
            return Some(work.tape.track);
        }
        let tracks = project.tracks.iter().filter(|track| track.name != REMOVED);
        let longest = tracks.max_by(|a, b| length(project, a.id).total_cmp(&length(project, b.id)))?;
        (length(project, longest.id) > 0.0).then_some(longest.id)
    }

    /// Прослушивание кончилось. `None` — слушать некому: слуха на компьютере ещё нет.
    pub(super) fn heard(
        &mut self,
        editor: &mut Editor,
        listening: Listening,
        end: Option<Result<Vec<Known>, String>>,
    ) {
        let Listening {
            call,
            tape,
            since,
            shown,
            ..
        } = listening;
        let Some(end) = end else {
            // карточка спросит человека, скачать ли слух
            self.waits_for_person();
            self.doing = Doing::Ears(call);
            return self.changed();
        };
        let reply = match end {
            Err(why) => {
                self.world.note("chat.hear_failed", json!({ "why": why }));
                self.trouble(&format!("Запись не послушана: {why}"));
                refused(why)
            }
            Ok(known) => {
                self.known
                    .extend(known.into_iter().map(|known| (known.source, known)));
                let took = since.elapsed().as_secs_f64();
                self.note_heard(editor, tape.track, shown.of, took)
            }
        };
        self.talk.result(&call, reply);
        self.go_on(editor);
    }

    /// Запись послушана: составить её карту и отдать расшифровку.
    fn note_heard(&mut self, editor: &Editor, track: TrackId, seconds: f64, took: f64) -> Reply {
        // пока слушали, на дорожке могло стать другое
        let tape = tape_of(editor, track);
        let all = |tape: &Tape| {
            tape.sources()
                .iter()
                .all(|source| self.known.contains_key(source))
        };
        let Some(tape) = tape.filter(all) else {
            return refused("пока запись слушали, она на дорожке сменилась: послушай ещё раз");
        };
        if self.work.as_ref().is_none_or(|work| work.tape != tape) {
            self.take_up(editor, tape);
        }
        let Some(work) = &self.work else {
            return refused("карта записи не составилась");
        };
        let map = work.map.clone();
        let words = map.words().len();
        if seconds > 0.0 {
            let data = json!({ "seconds": seconds.round(), "took": took.round(), "words": words });
            self.world.note("chat.heard", data);
        }
        self.step_done(&format!(
            "Запись послушана: {}, {words} {}",
            clock(map.seconds()),
            plural(words, "слово", "слова", "слов")
        ));
        self.lines(editor, &map)
    }

    pub(super) fn map_of(&self, tape: &Tape) -> Map {
        tape.map(|source| self.known.get(&source).map(|known| &*known.hearing))
    }

    fn lines_of_work(&self, editor: &Editor) -> Option<Reply> {
        let map = self.work.as_ref()?.map.clone();
        Some(self.lines(editor, &map))
    }

    /// Вся расшифровка.
    fn lines(&self, editor: &Editor, map: &Map) -> Reply {
        let count = map.lines().len();
        let mut text = format!(
            "Запись послушана: длина {}, строк {count}.\n",
            clock(map.seconds())
        );
        if let Some(work) = &self.work {
            let project = editor.project();
            let own = work.tape.seconds();
            let like = |id: TrackId| id != work.tape.track && length(project, id) > AS_LONG * own;
            let places: Vec<String> = (1..)
                .zip(&project.tracks)
                .filter(|(_, track)| track.name != REMOVED && like(track.id))
                .map(|(place, track)| format!("{place} «{}»", track.name))
                .collect();
            if !places.is_empty() {
                text += &format!(
                    "На ленте есть ещё дорожки такой же длины: {}. Нарезка их не тронет: скажи об этом \
                     человеку.\n",
                    places.join(", ")
                );
            }
        }
        text.push('\n');
        text += &map.read(0..count);
        Reply {
            text,
            heard: true,
            ..Reply::default()
        }
    }

    fn read_lines(&self, input: &Value) -> Result<Reply, String> {
        let work = self
            .work
            .as_ref()
            .ok_or("запись ещё не послушана: сначала listen_recording")?;
        let count = work.map.lines().len();
        let line = |key: &str| {
            input
                .get(key)
                .and_then(whole)
                .ok_or(format!("не названа строка {key}"))
        };
        let (from, to) = (line("from_line")?.max(1), line("to_line")?.min(count));
        if from > to {
            return Err(format!("таких строк нет, всего их {count}"));
        }
        Ok(Reply {
            text: work.map.read(from - 1..to),
            later: format!("Здесь были строки {from}–{to}; их можно перечитать."),
            ..Reply::default()
        })
    }

    // ---- план ----

    fn propose(&mut self, editor: &Editor, input: &Value) -> Result<Reply, String> {
        let work = self
            .work
            .as_mut()
            .ok_or("запись ещё не послушана: сначала listen_recording")?;
        let made = work.propose(editor, input)?;
        let count = made.plan.numbers.len();
        let head = format!("План показан человеку: {count} {}.", numbers_word(count));
        let text = format!("{head}\n{}", told(work, &made.plan, &made.remarks));
        self.show_plan();
        Ok(Reply {
            text,
            later: head,
            ..Reply::default()
        })
    }

    fn edit(&mut self, editor: &mut Editor, input: &Value) -> Result<Reply, String> {
        let work = self.work.as_mut().ok_or(work::NO_PLAN)?;
        let before = editor.session().serial();
        let made = work.edit(editor, input)?;
        let serial = editor.session().serial();
        let back = match serial {
            // менялся только исполнитель или альбом: отменять на ленте нечего
            same if same == before
                && work
                    .cut(editor)
                    .is_some_and(|cut| cut.offers >= work.offers().len()) =>
            {
                None
            }
            same if same == before => Some(Back::Offer(work.offers().len())),
            other => Some(Back::Tape(other)),
        };
        let mut changes = made.changes.join(". ");
        if changes.is_empty() {
            changes = "Название набора изменено".into();
        }
        let plan = told(work, &made.plan, &made.remarks);
        self.push_step(&changes, None, back);
        self.show_plan();
        Ok(with_plan(format!("Сделано: {changes}."), &plan))
    }

    /// Нарезать по плану: по просьбе ИИ или по кнопке «Да, делай».
    pub(super) fn cut(&mut self, editor: &mut Editor) -> Result<String, String> {
        let since = Instant::now();
        let nothing = self.recording(editor.project()).is_none();
        let work = self.work.as_mut().ok_or(work::NO_PLAN)?;
        work.apply(editor).map_err(|why| {
            if nothing && why == work::MOVED {
                NO_RECORDING.into()
            } else {
                why
            }
        })?;
        let count = work.cut(editor).map_or(0, |cut| cut.plan.numbers.len());
        let back = Some(Back::Tape(editor.session().serial()));
        self.note_cut(editor, since);
        let word = numbers_word(count);
        let text =
            format!("Нарезано: {count} {word}, каждый на своей дорожке. Остальное — на дорожке «{REMOVED}»");
        self.push_step(&text, None, back);
        self.show_plan();
        editor.zoom_fit();
        Ok(format!(
            "Нарезано: {count} {word}, каждый на своей дорожке; остальное — на заглушенной дорожке «{REMOVED}»."
        ))
    }

    /// Отменить последнее, что сделал чат.
    pub(super) fn go_back(&mut self, editor: &mut Editor) -> Result<Reply, String> {
        let work = self.work.as_mut().ok_or("отменять нечего")?;
        let undone = work.back(editor)?;
        let now = work.now(editor);
        let cut = now.as_ref().is_some_and(|now| now.laid.is_some());
        let (person, told) = match (undone, cut) {
            (Undone::Tape, true) => (
                "Последняя правка отменена",
                "Последняя правка отменена, лента прежняя.",
            ),
            (Undone::Tape, false) => (
                "Нарезка отменена",
                "Нарезка отменена: запись снова целая, план остался.",
            ),
            (Undone::Offer, _) => ("Вернулся прежний план", "Вернулся прежний план."),
        };
        let plan = now.map(|now| now.plan.tell(&work.map)).unwrap_or_default();
        self.step_done(person);
        self.show_plan();
        Ok(with_plan(told.into(), &plan))
    }

    // ---- показать ----

    fn show_asked(&mut self, editor: &mut Editor, input: &Value) -> Result<String, String> {
        let place = input
            .get("number")
            .and_then(whole)
            .ok_or("не назван номер (number)")?;
        let now = self.now(editor).ok_or(work::NO_PLAN)?;
        let number = at_place(&now.plan, place)
            .ok_or_else(|| format!("номера {place} в плане нет, всего их {}", now.plan.numbers.len()))?;
        let edge = match input.get("edge").and_then(Value::as_str) {
            Some("end") => Edge::End,
            _ => Edge::Start,
        };
        self.show(editor, number, Some(edge));
        let edge = if edge == Edge::End {
            "конец"
        } else {
            "начало"
        };
        Ok(format!("Номер {place} показан на ленте, играет его {edge}."))
    }

    // ---- готовые файлы ----

    /// Сделать mp3: номеров `numbers` или всех. `call` — просьба ИИ, которая ждёт ответа.
    pub(super) fn make_files(
        &mut self,
        editor: &Editor,
        numbers: Option<&Value>,
        call: Option<Call>,
    ) -> Result<(), String> {
        let now = self.now(editor).ok_or(work::NO_PLAN)?;
        let work = self.work.as_ref().ok_or(work::NO_PLAN)?;
        if now.laid.is_none() {
            return Err("запись ещё не нарезана: сначала apply_plan".into());
        }
        let count = now.plan.numbers.len();
        let id = |value: &Value| {
            let place = whole(value).ok_or("номер в numbers должен быть числом")?;
            at_place(&now.plan, place).ok_or(format!("номера {place} в плане нет, всего их {count}"))
        };
        let list = numbers.and_then(Value::as_array).filter(|list| !list.is_empty());
        let wanted = list
            .map(|list| list.iter().map(id).collect::<Result<Vec<u32>, String>>())
            .transpose()?;
        let place = |id: u32| work.place(editor, &now, id);
        let cover = self.cover.as_deref();
        let job = Job::new(editor, &now.plan, wanted.as_deref(), &place, &self.made, cover)?;
        let files = job.count();
        let (stop, news) = start_making(&self.wake, job);
        self.doing = Doing::Making(Making {
            call,
            files,
            stop,
            news,
            since: Instant::now(),
            done: 0.0,
        });
        // за файлами приходят, когда всё поправлено
        self.tell_corrections();
        self.changed();
        Ok(())
    }

    /// Файлы, которые начали делать в `since`, готовы, или работа остановлена. Возвращает, что сказать
    /// ИИ.
    pub(super) fn files_made(&mut self, end: files::End, since: Instant) -> String {
        let text = files::in_words(&end);
        let folder = end.made.as_ref().and_then(|made| made.folder.clone());
        if let Some(made) = end.made {
            self.made = made;
        }
        if end.written > 0 {
            let took = seconds(since.elapsed());
            let data = json!({ "files": end.written, "seconds": end.seconds.round(), "took": took });
            self.world.note("chat.files", data);
            self.push_step(&text, folder, None);
        }
        match end.failed {
            Some(why) => {
                self.world.note("chat.files_failed", json!({ "why": why }));
                self.trouble(&format!("Файлы mp3 сделаны не все. {why}"));
                format!("Ошибка: {why}. Записано файлов: {}.", end.written)
            }
            None => format!("{text}."),
        }
    }
}

/// План словами и всё, на что ИИ стоит посмотреть.
fn told(work: &Work, plan: &Plan, remarks: &[String]) -> String {
    let mut text = plan.tell(&work.map);
    let mut notes: Vec<String> = remarks.to_vec();
    for rest in plan.rest(&work.map) {
        if rest.what == plan::OTHER && rest.span.len() >= UNNAMED {
            notes.push(format!(
                "с {} до {} ({}) что-то звучит, а в плане не названо: {}. Это номер — добавь его, нет — скажи, \
                 что убирается",
                clock(rest.span.from),
                clock(rest.span.to),
                clock(rest.span.len()),
                plan::lines_of(&work.map, rest.span)
            ));
        }
    }
    if !notes.is_empty() {
        text += "\nПосмотри:";
        for note in notes {
            text += &format!("\n- {note}.");
        }
    }
    text
}

/// Почему звука записи `path` нет.
pub(super) fn unopened(editor: &Editor, source: SourceId, path: &Path) -> String {
    let name = name_of(path);
    if editor.preparing(source).is_some() {
        return format!("запись «{name}» ещё распаковывается: повторите через несколько секунд");
    }
    let why = editor.missing(source).unwrap_or("файла нет на месте");
    format!("запись «{name}» не открылась: {why}")
}

/// Запись на дорожке, с проверкой, где рекордер просто начал новый файл.
pub(super) fn tape_of(editor: &Editor, track: TrackId) -> Option<Tape> {
    let project = editor.project();
    let joined = |a: &Item, b: &Item| {
        let (Some(left), Some(right)) = (editor.file_of(a.source), editor.file_of(b.source)) else {
            return false;
        };
        let end = a.source_end().to_frames_round(left.info().sample_rate).max(0) as u64;
        let start = b.offset.to_frames_round(right.info().sample_rate).max(0) as u64;
        // тот же файл, разрезанный на месте, продолжается сам
        a.source == b.source && end == start || hearing::goes_on(left, end, right, start)
    };
    Tape::of(project, track, joined)
}

/// Сколько секунд записи лежит на дорожке.
fn length(project: &Project, track: TrackId) -> f64 {
    let items = project
        .track(track)
        .map(|track| track.items.as_slice())
        .unwrap_or_default();
    items
        .iter()
        .filter(|item| !item.mute)
        .map(|item| item.len.as_secs_f64())
        .sum()
}

/// Целое число: ИИ иногда пишет его строкой.
fn whole(value: &Value) -> Option<usize> {
    let number = match value {
        Value::String(text) => text.trim().parse().ok()?,
        other => other.as_f64()?,
    };
    (number >= 0.0 && number.fract() == 0.0).then_some(number as usize)
}
