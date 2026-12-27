//! Работа чата над одной записью: что в ней услышано, какой у неё план и как он лежит на ленте.
//!
//! Пока запись не нарезана, план — предложение: правки словами ленту не трогают, а «отменить»
//! возвращает предложение, которое было до них. После нарезки план — это то, что лежит на дорожках,
//! вместе со всем, что человек сделал там руками, и правка словами сразу меняет ленту одним шагом
//! отмены.

use super::corrections::{looks, History};
use crate::editor::Editor;
use mixpilot_assistant::cut::{Laid, Tape};
use mixpilot_assistant::map::Map;
use mixpilot_assistant::plan::{Made, Plan};
use mixpilot_editor_core::{Time, TrackId};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::sync::Arc;

pub const NO_PLAN: &str = "плана ещё нет: сначала его надо предложить (propose_plan)";
pub const MOVED: &str = "дорожка с записью изменилась с тех пор, как её слушали: послушай запись ещё раз \
                         (listen_recording) и предложи план заново";
const NOTHING_BACK: &str = "отменять нечего";

/// План, разложенный по дорожкам.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Cut {
    pub plan: Plan,
    pub laid: Laid,
    /// Сколько предложений было к этому времени: следующие новее нарезки.
    pub offers: usize,
    /// Каким номера положил ИИ и что с ними было потом: для журнала работы.
    #[serde(default)]
    pub history: History,
    /// Состояние проекта сразу после неё. Живёт, пока открыта программа: история отмены в файл не
    /// пишется.
    #[serde(skip)]
    pub serial: u64,
}

/// План, каким его сейчас видит человек.
#[derive(Debug, Clone, PartialEq)]
pub struct Now {
    pub plan: Plan,
    /// Где он лежит. `None` — на ленте его ещё нет.
    pub laid: Option<Laid>,
}

/// Где номер звучит на ленте.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Place {
    pub track: TrackId,
    pub from: Time,
    pub to: Time,
}

/// Что изменила отмена.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Undone {
    /// Лента вернулась на шаг назад.
    Tape,
    /// Вернулось прежнее предложение.
    Offer,
}

pub struct Work {
    pub tape: Tape,
    pub map: Arc<Map>,
    /// Предложения по порядку, нынешнее последнее.
    offers: Vec<Plan>,
    cuts: Vec<Cut>,
}

impl Work {
    pub fn new(tape: Tape, map: Map) -> Work {
        Work {
            tape,
            map: Arc::new(map),
            offers: Vec::new(),
            cuts: Vec::new(),
        }
    }

    /// Работа, какой её запомнили в прошлый раз. Нарезка настоящая, только если её дорожки есть в
    /// проекте: его могли закрыть, не сохранив.
    pub fn restored(tape: Tape, map: Map, offers: Vec<Plan>, cut: Option<Cut>, editor: &Editor) -> Work {
        let mut work = Work {
            offers,
            ..Work::new(tape, map)
        };
        if let Some(cut) = cut {
            let project = editor.project();
            let numbers = cut
                .laid
                .numbers
                .iter()
                .filter(|(_, track)| project.track(*track).is_some());
            let there = cut
                .laid
                .removed
                .is_some_and(|track| project.track(track).is_some())
                && 2 * numbers.count() > cut.laid.numbers.len()
                && !work.tape.still_there(project);
            if there {
                let serial = editor.session().serial();
                work.cuts.push(Cut { serial, ..cut });
            } else {
                work.offer_again(&cut);
            }
        }
        work
    }

    /// Работа над той же записью, которая теперь лежит на ленте иначе: `tape` — где она, `map` — её карта,
    /// `by` — на сколько она сдвинута. План остаётся предложением: нарезать его надо заново.
    pub fn moved(&self, editor: &Editor, tape: Tape, map: Map, by: Time) -> Work {
        let mut work = Work {
            offers: self.offers.clone(),
            ..Work::new(tape, map)
        };
        if let Some(cut) = self.cut(editor) {
            work.offer_again(cut);
        }
        if by != Time::ZERO {
            let by = by.as_secs_f64();
            work.offers = work.offers.into_iter().map(|plan| plan.shifted(by)).collect();
        }
        work
    }

    /// Нарезки `cut` на ленте нет: её план снова предложение, если нового ещё не было.
    fn offer_again(&mut self, cut: &Cut) {
        if self.offers.len() <= cut.offers && self.offers.last() != Some(&cut.plan) {
            self.offers.push(cut.plan.clone());
        }
    }

    /// Лежит ли запись на ленте: целая, какой её слушали, или нарезанная.
    pub fn is_here(&self, editor: &Editor) -> bool {
        self.is_cut(editor) || self.tape.still_there(editor.project())
    }

    /// Лежат ли на ленте номера нарезки: их дорожки человек мог и удалить.
    pub fn is_cut(&self, editor: &Editor) -> bool {
        self.on_tape(editor).is_some()
    }

    /// Резали ли эту запись, хотя бы и отменили потом.
    pub fn was_cut(&self) -> bool {
        !self.cuts.is_empty()
    }

    pub fn offers(&self) -> &[Plan] {
        &self.offers
    }

    /// Нарезка, которая сейчас на ленте: самая новая из неотменённых.
    pub fn cut(&self, editor: &Editor) -> Option<&Cut> {
        self.cuts
            .iter()
            .rev()
            .find(|cut| editor.session().came_through(cut.serial))
    }

    fn cut_mut(&mut self, editor: &Editor) -> Option<&mut Cut> {
        let mut cuts = self.cuts.iter_mut().rev();
        cuts.find(|cut| editor.session().came_through(cut.serial))
    }

    /// План на ленте вместе с правками руками.
    fn on_tape(&self, editor: &Editor) -> Option<(&Cut, Plan)> {
        let cut = self.cut(editor)?;
        let plan = self.tape.follow(editor.project(), &cut.plan, &cut.laid);
        (!plan.numbers.is_empty()).then_some((cut, plan))
    }

    /// План, каким его видит человек. `None` — его ещё не предлагали.
    pub fn now(&self, editor: &Editor) -> Option<Now> {
        let last = self.cut(editor).filter(|cut| self.offers.len() <= cut.offers);
        let Some(last) = last else {
            let plan = self.offers.last()?.clone();
            return Some(Now { plan, laid: None });
        };
        Some(match self.on_tape(editor) {
            Some((cut, plan)) => Now {
                plan,
                laid: Some(cut.laid.clone()),
            },
            // дорожки номеров удалили, а план остался
            None => Now {
                plan: last.plan.clone(),
                laid: None,
            },
        })
    }

    /// ИИ предложил план заново.
    pub fn propose(&mut self, editor: &Editor, said: &Value) -> Result<Made, String> {
        let mut made = Plan::propose(&self.map, said)?;
        if let Some(now) = self.now(editor) {
            made.plan.keep_ids(&now.plan);
        }
        self.offers.push(made.plan.clone());
        Ok(made)
    }

    /// Правка словами. Нарезанная запись меняется на ленте сразу.
    pub fn edit(&mut self, editor: &mut Editor, said: &Value) -> Result<Made, String> {
        let now = self.now(editor).ok_or(NO_PLAN)?;
        let made = now.plan.edit(&self.map, said)?;
        let before = now
            .laid
            .as_ref()
            .map(|laid| looks(&now.plan, laid, editor.project()));
        let history = self.cut(editor).map(|cut| cut.history.clone());
        match now.laid {
            None => self.offers.push(made.plan.clone()),
            Some(_) if same_on_tape(&now.plan, &made.plan) => {
                // исполнителя и названия альбома на ленте нет: менять в ней нечего
                if let Some(cut) = self.cut_mut(editor) {
                    cut.plan = made.plan.clone();
                }
            }
            Some(laid) => self.lay(editor, &made.plan, Some((&now.plan, &laid)))?,
        }
        if let Some((before, cut)) = before.zip(self.cut_mut(editor)) {
            let after = looks(&cut.plan, &cut.laid, editor.project());
            cut.history = history.unwrap_or_default().said(&before, &after);
        }
        Ok(made)
    }

    /// Разложить предложение по дорожкам.
    pub fn apply(&mut self, editor: &mut Editor) -> Result<(), String> {
        let now = self.now(editor).ok_or(NO_PLAN)?;
        if now.laid.is_some() {
            return Err("запись уже нарезана по этому плану".into());
        }
        let before = self.on_tape(editor).map(|(cut, plan)| (plan, cut.laid.clone()));
        if before.is_none() && !self.tape.still_there(editor.project()) {
            return Err(MOVED.into());
        }
        self.lay(
            editor,
            &now.plan,
            before.as_ref().map(|(plan, laid)| (plan, laid)),
        )?;
        if let Some(cut) = self.cut_mut(editor) {
            cut.history = History::new(looks(&cut.plan, &cut.laid, editor.project()));
        }
        Ok(())
    }

    fn lay(
        &mut self,
        editor: &mut Editor,
        plan: &Plan,
        before: Option<(&Plan, &Laid)>,
    ) -> Result<(), String> {
        let action = self.tape.cut(editor.project(), &self.map, plan, before);
        let Some(outcome) = editor.apply(action) else {
            let why = editor.notice().map(|notice| notice.text.clone());
            return Err(why.unwrap_or("лента не изменилась".into()));
        };
        self.cuts.push(Cut {
            laid: Laid::new(plan, &outcome.tracks),
            plan: plan.clone(),
            offers: self.offers.len(),
            history: History::default(),
            serial: editor.session().serial(),
        });
        Ok(())
    }

    /// Отменить последнее, что сделал чат. Правку, которую человек сделал руками поверх, чат не
    /// трогает: ошибка говорит, что последней была она.
    pub fn back(&mut self, editor: &mut Editor) -> Result<Undone, String> {
        let cut = self.cut(editor).map(|cut| (cut.offers, cut.serial));
        match cut {
            Some((offers, serial)) if self.offers.len() <= offers => {
                let session = editor.session();
                if session.serial() != serial {
                    let label = session.undo_label().unwrap_or_default();
                    return Err(format!(
                        "последнее изменение на ленте человек сделал сам: «{label}». Отменить его — Ctrl+Z, и \
                         до нарезки можно дойти так же"
                    ));
                }
                editor.undo();
                if editor.session().serial() == serial {
                    // отменять не дала запись со входа или после открытия проекта истории нет
                    return Err(match editor.notice() {
                        Some(notice) => notice.text.clone(),
                        None => NOTHING_BACK.into(),
                    });
                }
                Ok(Undone::Tape)
            }
            cut => {
                let least = cut.map_or(1, |(offers, _)| offers);
                if self.offers.len() <= least {
                    return Err(NOTHING_BACK.into());
                }
                self.offers.pop();
                Ok(Undone::Offer)
            }
        }
    }

    /// Где номер звучит на ленте сейчас.
    pub fn place(&self, editor: &Editor, now: &Now, number: u32) -> Option<Place> {
        let Some(laid) = &now.laid else {
            let number = now.plan.numbers.iter().find(|n| n.id == number)?;
            return Some(Place {
                track: self.tape.track,
                from: Time::from_secs_f64(number.from()),
                to: Time::from_secs_f64(number.to()),
            });
        };
        let track = editor.project().track(laid.track(number)?)?;
        Some(Place {
            track: track.id,
            from: track.items.iter().map(|item| item.pos).min()?,
            to: track.items.iter().map(|item| item.end()).max()?,
        })
    }
}

/// Одинаково ли два плана лежат на ленте.
fn same_on_tape(a: &Plan, b: &Plan) -> bool {
    let shown = |plan: &Plan| -> Vec<_> {
        let numbers = plan.numbers.iter();
        numbers
            .map(|n| (n.id, n.kind.clone(), n.title.clone(), n.pieces.clone()))
            .collect()
    };
    a.notes == b.notes && shown(a) == shown(b)
}
