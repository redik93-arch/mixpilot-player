//! Работа с открытым проектом: история отмены, журнал действий, отметка «сохранено».

use crate::action::{Action, ActionError, Outcome};
use crate::model::Project;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Сколько шагов отмены помнит история.
pub const UNDO_DEPTH: usize = 1000;

/// Запись журнала. Журнал нужен урокам (что именно сделал ученик) и разбору занятия.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JournalEntry {
    /// Номер записи по порядку, с единицы.
    pub seq: u64,
    /// Время от начала работы, миллисекунды.
    pub ms: u64,
    #[serde(flatten)]
    pub event: JournalEvent,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "kebab-case")]
pub enum JournalEvent {
    /// Действие над проектом. `code` — его короткое имя, `error` — почему оно не выполнилось.
    Do {
        code: String,
        action: Action,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        error: Option<String>,
    },
    Undo {
        code: String,
    },
    Redo {
        code: String,
    },
    /// Всё, что проект не меняет: пуск, стоп, перемотка, выделение, сохранение.
    Note {
        code: String,
    },
}

struct Step {
    project: Arc<Project>,
    serial: u64,
    code: &'static str,
    label: &'static str,
}

pub struct Session {
    project: Arc<Project>,
    /// Номер состояния проекта. У каждого нового состояния свой; отмена возвращает прежний.
    serial: u64,
    next_serial: u64,
    saved_serial: Option<u64>,
    undo: Vec<Step>,
    redo: Vec<Step>,
    /// Состояния, которые выпали из слишком длинной истории: вернуться к ним уже нельзя, но нынешнее
    /// пришло из них.
    passed: Vec<u64>,
    journal: Vec<JournalEntry>,
    file: Option<PathBuf>,
    /// Время для журнала. Его выставляет программа; ядро на часы не смотрит, чтобы одни и те же
    /// действия всегда давали один и тот же журнал.
    pub now_ms: u64,
}

impl Default for Session {
    fn default() -> Self {
        Session::new(Project::default())
    }
}

impl Session {
    /// Новый проект, ещё не сохранённый. Пустой проект несохранённой работой не считается.
    pub fn new(project: Project) -> Session {
        Session {
            project: Arc::new(project),
            serial: 0,
            next_serial: 1,
            saved_serial: Some(0),
            undo: Vec::new(),
            redo: Vec::new(),
            passed: Vec::new(),
            journal: Vec::new(),
            file: None,
            now_ms: 0,
        }
    }

    /// Проект, открытый из файла.
    pub fn opened(project: Project, file: PathBuf) -> Session {
        let mut session = Session::new(project);
        session.file = Some(file);
        session
    }

    /// Проект, восстановленный из автосохранения. Его правок нет ни в каком файле, поэтому он
    /// с самого начала считается несохранённым. `file` — файл проекта, куда его сохранит
    /// «Сохранить», если он у проекта уже был.
    pub fn restored(project: Project, file: Option<PathBuf>) -> Session {
        let mut session = Session::new(project);
        session.file = file;
        session.saved_serial = None;
        session.note("restore");
        session
    }

    pub fn project(&self) -> &Project {
        &self.project
    }

    /// Неизменяемый снимок проекта: его берут звуковой движок и фоновые задачи.
    pub fn snapshot(&self) -> Arc<Project> {
        self.project.clone()
    }

    /// Номер состояния проекта: по нему видно, что проект изменился.
    pub fn serial(&self) -> u64 {
        self.serial
    }

    /// Проект сейчас в состоянии `serial` или пришёл из него: сделанное тогда не отменено.
    pub fn came_through(&self, serial: u64) -> bool {
        self.serial == serial
            || self.undo.iter().any(|step| step.serial == serial)
            || self.passed.contains(&serial)
    }

    pub fn file(&self) -> Option<&Path> {
        self.file.as_deref()
    }

    /// Есть несохранённые правки.
    pub fn is_dirty(&self) -> bool {
        self.saved_serial != Some(self.serial)
    }

    /// Проект записан в файл в нынешнем состоянии.
    pub fn mark_saved(&mut self, file: PathBuf) {
        self.file = Some(file);
        self.saved_serial = Some(self.serial);
        self.note("save");
    }

    pub fn apply(&mut self, action: Action) -> Result<Outcome, ActionError> {
        let result = self.project.applied(&action);
        let (code, label) = (action.code(), action.label_in(&self.project));
        let error = result.as_ref().err().map(|e| e.to_string());
        self.push_journal(JournalEvent::Do {
            code: code.into(),
            action,
            error,
        });
        let (next, outcome) = result?;
        self.commit(next, code, label);
        Ok(outcome)
    }

    /// Несколько действий одним шагом: выполняются либо все, либо ни одно, а «Отменить»
    /// возвращает проект к состоянию до первого из них. Шаг называется по первому действию, а
    /// удаление нескольких дорожек — «Удалить дорожки».
    /// В журнал каждое действие идёт своей записью; если одно не выполнилось, записано только оно
    /// со своей ошибкой.
    pub fn apply_all(&mut self, actions: Vec<Action>) -> Result<Vec<Outcome>, ActionError> {
        let Some(first) = actions.first() else {
            return Ok(Vec::new());
        };
        let removal = |action: &Action| matches!(action, Action::RemoveTrack { .. });
        let label = if actions.len() > 1 && actions.iter().all(removal) {
            "Удалить дорожки"
        } else {
            first.label_in(&self.project)
        };
        let code = first.code();
        let mut project = (*self.project).clone();
        let mut outcomes = Vec::with_capacity(actions.len());
        for action in &actions {
            match project.applied(action) {
                Ok((next, outcome)) => {
                    project = next;
                    outcomes.push(outcome);
                }
                Err(error) => {
                    self.push_journal(JournalEvent::Do {
                        code: action.code().into(),
                        action: action.clone(),
                        error: Some(error.to_string()),
                    });
                    return Err(error);
                }
            }
        }
        for action in actions {
            self.push_journal(JournalEvent::Do {
                code: action.code().into(),
                action,
                error: None,
            });
        }
        self.commit(project, code, label);
        Ok(outcomes)
    }

    /// Новое состояние проекта становится текущим, прежнее уходит в историю отмены.
    fn commit(&mut self, next: Project, code: &'static str, label: &'static str) {
        let before = std::mem::replace(&mut self.project, Arc::new(next));
        self.undo.push(Step {
            project: before,
            serial: self.serial,
            code,
            label,
        });
        if self.undo.len() > UNDO_DEPTH {
            self.passed.push(self.undo.remove(0).serial);
        }
        self.redo.clear();
        self.serial = self.next_serial;
        self.next_serial += 1;
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    /// Название действия, которое отменит «Отменить».
    pub fn undo_label(&self) -> Option<&'static str> {
        self.undo.last().map(|s| s.label)
    }

    pub fn redo_label(&self) -> Option<&'static str> {
        self.redo.last().map(|s| s.label)
    }

    pub fn undo(&mut self) -> bool {
        let Some(step) = self.undo.pop() else {
            return false;
        };
        let current = std::mem::replace(&mut self.project, step.project);
        self.redo.push(Step {
            project: current,
            serial: self.serial,
            code: step.code,
            label: step.label,
        });
        self.serial = step.serial;
        self.push_journal(JournalEvent::Undo {
            code: step.code.into(),
        });
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some(step) = self.redo.pop() else {
            return false;
        };
        let current = std::mem::replace(&mut self.project, step.project);
        self.undo.push(Step {
            project: current,
            serial: self.serial,
            code: step.code,
            label: step.label,
        });
        self.serial = step.serial;
        self.push_journal(JournalEvent::Redo {
            code: step.code.into(),
        });
        true
    }

    /// Записать в журнал событие, которое проект не меняет.
    pub fn note(&mut self, code: &str) {
        self.push_journal(JournalEvent::Note { code: code.into() });
    }

    pub fn journal(&self) -> &[JournalEntry] {
        &self.journal
    }

    fn push_journal(&mut self, event: JournalEvent) {
        let seq = self.journal.len() as u64 + 1;
        self.journal.push(JournalEntry {
            seq,
            ms: self.now_ms,
            event,
        });
    }
}
