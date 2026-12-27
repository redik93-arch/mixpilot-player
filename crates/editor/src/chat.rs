//! Чат с ИИ справа от ленты: человек пишет «нарежь служение», ИИ слушает запись, предлагает план
//! номеров, а после «да» программа раскладывает его по дорожкам и сохраняет в mp3.
//!
//! Здесь то, что делается по очереди, без рисования:
//! * человек пишет или жмёт кнопку ([`Chat::act`]);
//! * разговор уходит ИИ, и слова приходят по мере того, как он их пишет;
//! * просьбы ИИ исполняются по одной ([`tools`]), их результаты уходят ему следующим шагом;
//! * долгое (ответ ИИ, прослушивание, готовые файлы) идёт в своих потоках, готовое забирает
//!   [`Chat::tick`];
//! * запись, которую человек переложил на ленте, чат находит сам ([`find`]).
//!
//! Звук с компьютера не уходит: ИИ получает слова, которые услышала программа, их время, громкость,
//! план и имена дорожек.

mod corrections;
mod diary;
pub mod files;
mod find;
pub mod hearing;
mod keep;
pub mod pane;
mod tell;
mod tools;
mod tour;
pub mod work;

use crate::editor::Editor;
use crate::timeline::Listened;
use corrections::Marks;
use diary::Asked;
use files::{Job, Made};
use hearing::{Known, News, Progress, Shelf, Wanted};
use mixpilot_assistant::cut::Tape;
use mixpilot_assistant::names;
use mixpilot_assistant::plan::Plan;
use mixpilot_assistant::talk::{Answer, Call, Event, Stop, Talk};
use mixpilot_editor_core::SourceId;
use mixpilot_mchat::agent::SAYS_NO_ANSWER;
use mixpilot_mchat::ears::Ears;
use mixpilot_mchat::journal::seconds;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::sync::mpsc::{channel, Receiver, TryRecvError};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tour::Tour;
use work::{Now, Work};

/// Инструменты, которые умеет эта программа. Что они значат, ИИ объясняет сайт.
pub const TOOLS: [&str; 8] = [
    "listen_recording",
    "read_lines",
    "propose_plan",
    "edit_plan",
    "apply_plan",
    "make_files",
    "show_number",
    "undo",
];
/// Столько шагов подряд ИИ делает по одной просьбе человека. Больше — он ходит по кругу.
const STEPS_MOST: usize = 24;
/// Результат просьбы, которую человек остановил.
const STOPPED: &str = "Человек остановил это.";

/// Всё, что чату нужно снаружи окна: сайт, слух, папки. Настоящий мир — Studio с её входом через
/// MChat, в проверках он придуманный.
pub trait World: Send + Sync {
    /// Спросить ИИ: один шаг. События отдаются в `on` по одному, как приходят. `stop` стал `true` —
    /// ответ больше не нужен. Ошибка — слова для человека.
    fn step(&self, record: &Value, stop: &Arc<AtomicBool>, on: &mut dyn FnMut(Value)) -> Result<(), String>;
    /// Есть ли на компьютере слух и как он скачивается.
    fn ears(&self) -> Ears;
    fn download_ears(&self);
    fn stop_ears(&self);
    /// Послушать запись `wav` и записать услышанное в `out`. Ждёт до конца.
    fn listen(
        &self,
        wav: &Path,
        out: &Path,
        stop: &AtomicBool,
        on: &mut dyn FnMut(Progress),
    ) -> Result<(), String>;
    /// Папка данных Studio: услышанное и разговор о проекте без файла лежат в ней.
    fn home(&self) -> PathBuf;
    /// Событие для журнала работы. Слова человека в нём бывают, только если это разрешено.
    fn note(&self, code: &str, data: Value);
    /// Можно ли записать в журнал сам текст просьб вошедшего человека: это решает сайт.
    fn keeps_words(&self) -> bool {
        false
    }
}

/// Чем разбудить окно, когда поток что-то принёс.
pub type Wake = Arc<dyn Fn() + Send + Sync>;

/// Что отменяет «Отменить» у сделанного шага.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Back {
    /// Правку ленты: проект сразу после неё был в этом состоянии.
    Tape(u64),
    /// Правку предложения: столько их стало вместе с ней.
    Offer(usize),
}

/// Строка чата.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Entry {
    /// Сказал человек.
    Person { text: String },
    /// Сказал ИИ.
    Ai { text: String },
    /// Программа что-то сделала.
    Step {
        text: String,
        /// Папка, которую можно открыть.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        folder: Option<PathBuf>,
        #[serde(skip)]
        back: Option<Back>,
    },
    /// Карточка плана. Она в чате одна и показывает план, каким он стоит сейчас.
    Plan,
    /// Не вышло, и почему.
    Trouble { text: String },
}

/// Что сделал человек в чате.
#[derive(Debug, Clone, PartialEq)]
pub enum Act {
    Say(String),
    Stop,
    /// Спросить ИИ ещё раз: в прошлый раз ответа не было.
    Again,
    /// «Да, делай»: нарезать по плану.
    Cut,
    /// Проиграть подряд края всех номеров.
    Edges,
    /// Показать номер на ленте и проиграть его.
    Show(u32),
    /// Больше не играть.
    Quiet,
    /// Сделать mp3 всех номеров.
    Files,
    Back(Back),
    /// Скачать слух или не сейчас.
    Download,
    NotNow,
    /// Картинка для обложки; `None` — без обложки.
    Cover(Option<PathBuf>),
    /// Начать разговор заново. План и лента остаются.
    Fresh,
}

/// Карточка плана.
#[derive(Debug, Clone, PartialEq)]
pub struct Card {
    pub album: String,
    pub rows: Vec<Row>,
    /// План лежит на ленте.
    pub cut: bool,
    /// Что убрано, словами.
    pub rest: String,
    /// Сколько звучат все номера, с.
    pub seconds: f64,
}

/// Номер на карточке.
#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    pub id: u32,
    pub kind: String,
    pub title: String,
    pub performer: String,
    pub seconds: f64,
}

/// Чем чат занят.
#[derive(Debug, Clone, PartialEq)]
pub enum Busy {
    /// ИИ отвечает: что уже написал и какую просьбу составляет.
    Thinking {
        text: String,
        tool: Option<String>,
        seconds: f64,
    },
    /// Нужен слух: скачать его или он уже скачивается.
    Ears(Ears),
    Listening(Hears),
    /// Делаются готовые файлы: доля от 0 до 1 и их число.
    Making {
        done: f32,
        files: usize,
    },
}

/// Ход прослушивания.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Hears {
    /// Послушано и всего, с.
    pub done: f64,
    pub of: f64,
    /// Последние слова.
    pub words: String,
    /// Сколько осталось, с. `None` — ещё не понять.
    pub left: Option<f64>,
}

impl Hears {
    pub fn share(&self) -> f32 {
        (self.done / self.of.max(1.0)).clamp(0.0, 1.0) as f32
    }
}

enum Doing {
    Nothing,
    Asking(Asking),
    /// Послушать запись просят, а слуха ещё нет: ждём, пока его скачают.
    Ears(Call),
    Listening(Listening),
    Making(Making),
}

/// ИИ отвечает.
struct Asking {
    stop: Arc<AtomicBool>,
    news: Receiver<FromSite>,
    since: Instant,
    /// Через сколько он отозвался.
    first: Option<Duration>,
    /// Что он уже написал.
    text: String,
    tool: Option<String>,
    answer: Option<Answer>,
    /// Почему ответа не будет: причина для журнала.
    failed: Option<String>,
}

enum FromSite {
    Event(Value),
    End(Result<(), String>),
}

struct Listening {
    call: Call,
    /// Лента, какой она была, когда начали.
    tape: Tape,
    stop: Arc<AtomicBool>,
    news: Receiver<News>,
    since: Instant,
    shown: Hears,
}

struct Making {
    /// Просьба ИИ. `None` — человек нажал кнопку.
    call: Option<Call>,
    files: usize,
    stop: Arc<AtomicBool>,
    news: Receiver<files::News>,
    since: Instant,
    done: f32,
}

pub struct Chat {
    world: Arc<dyn World>,
    wake: Wake,
    entries: Vec<Entry>,
    talk: Talk,
    work: Option<Work>,
    /// Прежние работы, нарезку которых ещё можно вернуть отменой.
    earlier: Vec<Work>,
    /// В каком состоянии проекта чат уже искал свою запись.
    followed: Option<u64>,
    doing: Doing,
    /// Просьбы ИИ, до которых ещё не дошло.
    calls: VecDeque<Call>,
    /// Который шаг ИИ делает по последней просьбе человека.
    steps: usize,
    /// Она сама, пока на неё не ответили.
    asked: Option<Asked>,
    marks: Marks,
    tour: Option<Tour>,
    /// Услышанное записей проекта.
    known: BTreeMap<SourceId, Known>,
    made: Made,
    cover: Option<PathBuf>,
    /// Сколько стоил разговор, центов США.
    cents: f64,
    /// Проект, о котором разговор: другой проект — другой разговор.
    epoch: u64,
    keeper: keep::Keeper,
    card: Option<Card>,
    /// Для какого состояния проекта и плана нарисована карточка.
    card_of: Option<(u64, u64)>,
    /// Растёт с каждой переменой плана.
    version: u64,
}

impl Chat {
    pub fn new(world: Arc<dyn World>, wake: Wake) -> Chat {
        Chat {
            world,
            wake,
            entries: Vec::new(),
            talk: Talk::default(),
            work: None,
            earlier: Vec::new(),
            followed: None,
            doing: Doing::Nothing,
            calls: VecDeque::new(),
            steps: 0,
            asked: None,
            marks: Marks::default(),
            tour: None,
            known: BTreeMap::new(),
            made: Made::default(),
            cover: None,
            cents: 0.0,
            epoch: 0,
            keeper: keep::Keeper::default(),
            card: None,
            card_of: None,
            version: 0,
        }
    }

    // ---- что видно ----

    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    pub fn card(&self) -> Option<&Card> {
        self.card.as_ref()
    }

    /// Номер, который сейчас играет из чата.
    pub fn playing(&self) -> Option<u32> {
        self.tour.as_ref().and_then(Tour::number)
    }

    /// Его участок на ленте. Он виден целиком и тогда, когда слушают один край.
    pub fn listened(&self) -> Option<Listened> {
        let place = self.tour.as_ref()?.place();
        let rows = &self.card.as_ref()?.rows;
        let at = rows.iter().position(|row| Some(row.id) == self.playing())?;
        Some(Listened {
            from: place.from,
            to: place.to,
            name: names::track(at + 1, &rows[at].kind),
        })
    }

    pub fn cover(&self) -> Option<&Path> {
        self.cover.as_deref()
    }

    /// Сколько стоил разговор, центов США.
    pub fn cents(&self) -> f64 {
        self.cents
    }

    /// Чем чат занят. `None` — ждёт человека.
    pub fn busy(&self) -> Option<Busy> {
        Some(match &self.doing {
            Doing::Nothing => return None,
            Doing::Asking(asking) => Busy::Thinking {
                text: asking.text.clone(),
                tool: asking.tool.clone(),
                seconds: asking.since.elapsed().as_secs_f64(),
            },
            Doing::Ears(_) => Busy::Ears(self.world.ears()),
            Doing::Listening(listening) => Busy::Listening(listening.shown.clone()),
            Doing::Making(making) => Busy::Making {
                done: making.done,
                files: making.files,
            },
        })
    }

    /// Последний ответ не пришёл: его можно спросить ещё раз.
    pub fn can_ask_again(&self) -> bool {
        let failed = matches!(self.entries.last(), Some(Entry::Trouble { .. }));
        failed && matches!(self.doing, Doing::Nothing) && self.talk.waits()
    }

    /// Действует ли ещё «Отменить» у шага: правка должна быть последней.
    pub fn can_go_back(&self, editor: &Editor, back: Back) -> bool {
        let Some(work) = self
            .work
            .as_ref()
            .filter(|_| matches!(self.doing, Doing::Nothing))
        else {
            return false;
        };
        let last = work.cut(editor).filter(|cut| work.offers().len() <= cut.offers);
        match back {
            Back::Tape(serial) => last.is_some() && editor.session().serial() == serial,
            Back::Offer(count) => last.is_none() && work.offers().len() == count,
        }
    }

    // ---- что делает человек ----

    pub fn act(&mut self, editor: &mut Editor, act: Act) {
        let idle = matches!(self.doing, Doing::Nothing);
        match act {
            Act::Stop => self.stop(),
            Act::Quiet => self.quiet(editor),
            Act::Show(number) => self.show(editor, number, None),
            Act::Edges => self.play_edges(editor),
            Act::Download => self.world.download_ears(),
            Act::NotNow => self.not_now(editor),
            // пока чат занят, лента и разговор — его
            _ if !idle => {}
            Act::Say(text) => self.say(editor, &text),
            Act::Again => {
                self.forget_trouble();
                self.asked(true);
                self.ask();
            }
            Act::Cut => match self.cut(editor) {
                Ok(_) => {}
                Err(why) if why == work::MOVED => self.trouble(
                    "Дорожка с записью изменилась с тех пор, как её слушали. Попросите нарезать её ещё раз: \
                     второй раз слушать запись не придётся.",
                ),
                Err(why) => self.trouble(&capital(&why)),
            },
            Act::Files => {
                if let Err(why) = self.make_files(editor, None, None) {
                    self.trouble(&capital(&why));
                }
            }
            Act::Back(back) => {
                if self.can_go_back(editor, back) {
                    if let Err(why) = self.go_back(editor) {
                        self.trouble(&capital(&why));
                    }
                }
            }
            Act::Cover(cover) => {
                match &cover {
                    Some(path) => self.step_done(&format!("Обложка для mp3: {}", name_of(path))),
                    None => self.step_done("Готовые mp3 будут без обложки"),
                }
                self.cover = cover;
            }
            Act::Fresh => {
                self.entries.retain(|entry| *entry == Entry::Plan);
                self.talk = Talk::default();
                self.changed();
            }
        }
    }

    fn say(&mut self, editor: &Editor, text: &str) {
        let text = text.trim();
        if text.is_empty() {
            return;
        }
        self.forget_trouble();
        self.tell_corrections();
        self.entries.push(Entry::Person {
            text: text.to_string(),
        });
        self.asked(false);
        let planned = self.now(editor).is_some();
        let state = self.state(editor);
        self.talk.say(text, state, planned);
        self.steps = 0;
        self.ask();
    }

    /// Не дослушивать, не дописывать и дальше не продолжать.
    fn stop(&mut self) {
        match std::mem::replace(&mut self.doing, Doing::Nothing) {
            Doing::Nothing => return,
            Doing::Asking(asking) => {
                asking.stop.store(true, SeqCst);
                self.ai_was_awaited(&asking);
                let text = asking.text.trim();
                if !text.is_empty() {
                    let text = format!("{text}…");
                    self.talk.answer(&said(&text));
                    self.entries.push(Entry::Ai { text });
                }
            }
            Doing::Ears(call) => {
                self.world.stop_ears();
                self.calls.push_front(call);
            }
            Doing::Listening(listening) => {
                listening.stop.store(true, SeqCst);
                self.calls.push_front(listening.call);
            }
            Doing::Making(making) => {
                making.stop.store(true, SeqCst);
                // потоки смотрят на это по много раз в секунду: готовое надо забрать
                while let Ok(news) = making.news.recv() {
                    if let files::News::End(end) = news {
                        self.files_made(end, making.since);
                        break;
                    }
                }
                self.calls.extend(making.call);
            }
        }
        for call in std::mem::take(&mut self.calls) {
            self.talk.result(&call, STOPPED);
        }
        self.asked_over("stopped");
        self.step_done("Остановлено");
    }

    fn not_now(&mut self, editor: &mut Editor) {
        if let Doing::Ears(call) = std::mem::replace(&mut self.doing, Doing::Nothing) {
            self.world.stop_ears();
            let text = "Человек пока не хочет скачивать слух. Без него запись не послушать.";
            self.talk.result(&call, text);
            self.go_on(editor);
        }
    }

    // ---- разговор с ИИ ----

    /// Отправить разговор и ждать следующего шага.
    fn ask(&mut self) {
        self.changed();
        self.steps += 1;
        if self.steps > STEPS_MOST {
            self.world
                .note("chat.failed", json!({ "why": "слишком много шагов подряд" }));
            self.asked_over("failed");
            return self
                .trouble("ИИ не справился за много шагов подряд. Скажите иначе или попросите по частям.");
        }
        let version = env!("CARGO_PKG_VERSION");
        let record = self.talk.record(&crate::ask::about(), &TOOLS, version, None);
        let (tell, news) = channel();
        let stop = Arc::new(AtomicBool::new(false));
        let (world, wake, stopped) = (self.world.clone(), self.wake.clone(), stop.clone());
        std::thread::spawn(move || {
            let result = world.step(&record, &stopped, &mut |event| {
                let _ = tell.send(FromSite::Event(event));
                wake();
            });
            let _ = tell.send(FromSite::End(result));
            wake();
        });
        self.doing = Doing::Asking(Asking {
            stop,
            news,
            since: Instant::now(),
            first: None,
            text: String::new(),
            tool: None,
            answer: None,
            failed: None,
        });
    }

    fn answered(&mut self, editor: &mut Editor, asking: Asking, end: Result<(), String>) {
        self.ai_was_awaited(&asking);
        let Some(answer) = asking.answer else {
            let words = end.err().unwrap_or(SAYS_NO_ANSWER.into());
            // причину отказа ИИ называет сайт, человеку она ни к чему
            let why = asking.failed.as_ref().unwrap_or(&words);
            let took = seconds(asking.since.elapsed());
            self.world
                .note("chat.failed", json!({ "why": why, "took": took }));
            self.asked_over("failed");
            return self.trouble(&words);
        };
        self.cents += answer.cents;
        self.talk.answer(&answer);
        if !answer.text.trim().is_empty() {
            self.entries.push(Entry::Ai {
                text: answer.text.trim().to_string(),
            });
        }
        // просьба, у которой оборвался конец, не вся: исполнять её нельзя
        if answer.stop != Stop::TooLong {
            self.calls = answer.calls.into();
        }
        self.go_on(editor);
    }

    /// Исполнить просьбы ИИ по одной, а когда исполнены все, отдать ему результаты.
    fn go_on(&mut self, editor: &mut Editor) {
        self.changed();
        while let Some(call) = self.calls.pop_front() {
            self.does(&call);
            match self.run(editor, &call) {
                Some(reply) => self.talk.result(&call, reply),
                // долгое: продолжит tick
                None => return,
            }
        }
        if self.talk.waits() {
            self.ask();
        } else {
            self.asked_over("done");
        }
    }

    // ---- каждый кадр ----

    /// Забрать то, что принесли потоки, и заметить, что открыли другой проект.
    pub fn tick(&mut self, editor: &mut Editor) {
        if editor.epoch() != self.epoch {
            self.open(editor);
        }
        self.follow_recording(editor);
        match &mut self.doing {
            Doing::Nothing => {}
            Doing::Asking(asking) => {
                if let Some(end) = asking.poll() {
                    if let Doing::Asking(asking) = std::mem::replace(&mut self.doing, Doing::Nothing) {
                        self.answered(editor, asking, end);
                    }
                }
            }
            Doing::Ears(call) => {
                if self.world.ears().ready {
                    let call = call.clone();
                    self.doing = Doing::Nothing;
                    self.calls.push_front(call);
                    self.go_on(editor);
                }
            }
            Doing::Listening(listening) => {
                if let Some(end) = listening.poll() {
                    if let Doing::Listening(listening) = std::mem::replace(&mut self.doing, Doing::Nothing) {
                        self.heard(editor, listening, end);
                    }
                }
            }
            Doing::Making(making) => {
                if let Some(end) = making.poll() {
                    if let Doing::Making(making) = std::mem::replace(&mut self.doing, Doing::Nothing) {
                        let text = self.files_made(end, making.since);
                        if let Some(call) = making.call {
                            self.talk.result(&call, text);
                            self.go_on(editor);
                        }
                    }
                }
            }
        }
        if let Some(tour) = &mut self.tour {
            if !tour.tick(editor) {
                self.tour = None;
            }
        }
        self.refresh_card(editor);
        self.keep(editor);
    }

    /// Карточка плана для нынешнего состояния проекта.
    fn refresh_card(&mut self, editor: &Editor) {
        let key = (editor.session().serial(), self.version);
        if self.card_of == Some(key) {
            return;
        }
        self.card_of = Some(key);
        self.watch_corrections(editor);
        self.card = self.now(editor).zip(self.work.as_ref()).map(|(now, work)| Card {
            rows: now
                .plan
                .numbers
                .iter()
                .map(|number| Row {
                    id: number.id,
                    kind: number.kind.clone(),
                    title: number.title.clone(),
                    performer: number.performer.clone(),
                    seconds: number.seconds(),
                })
                .collect(),
            cut: now.laid.is_some(),
            rest: now.plan.rest_in_words(&work.map),
            seconds: now.plan.numbers.iter().map(|number| number.seconds()).sum(),
            album: now.plan.album,
        });
    }

    fn now(&self, editor: &Editor) -> Option<Now> {
        self.work.as_ref()?.now(editor)
    }

    /// Папки, где лежит услышанное: рядом с проектом и в данных Studio.
    fn shelf(&self, editor: &Editor) -> Shelf {
        let beside = editor.session().file().and_then(Path::parent);
        let home = self.world.home();
        let folders = beside.into_iter().chain([home.as_path()]);
        Shelf {
            folders: folders.map(|folder| folder.join(hearing::FOLDER)).collect(),
        }
    }

    // ---- записи чата ----

    /// Разговор или план изменились: карточку нарисовать заново, а разговор записать.
    fn changed(&mut self) {
        self.version += 1;
        self.keeper.touch();
    }

    fn step_done(&mut self, text: &str) {
        self.push_step(text, None, None);
    }

    fn push_step(&mut self, text: &str, folder: Option<PathBuf>, back: Option<Back>) {
        self.entries.push(Entry::Step {
            text: text.to_string(),
            folder,
            back,
        });
        self.changed();
    }

    /// Карточка плана встаёт последней: человек смотрит туда.
    fn show_plan(&mut self) {
        self.entries.retain(|entry| *entry != Entry::Plan);
        self.entries.push(Entry::Plan);
        self.changed();
    }

    fn trouble(&mut self, text: &str) {
        self.forget_trouble();
        self.entries.push(Entry::Trouble {
            text: text.to_string(),
        });
        self.changed();
    }

    fn forget_trouble(&mut self) {
        self.entries
            .retain(|entry| !matches!(entry, Entry::Trouble { .. }));
    }
}

impl Drop for Chat {
    fn drop(&mut self) {
        match &self.doing {
            Doing::Nothing | Doing::Ears(_) => {}
            Doing::Asking(asking) => asking.stop.store(true, SeqCst),
            Doing::Listening(listening) => listening.stop.store(true, SeqCst),
            Doing::Making(making) => making.stop.store(true, SeqCst),
        }
        self.keeper.save_now();
        self.tell_corrections();
        self.asked_over("stopped");
    }
}

impl Asking {
    /// Забрать события. Ответ — чем кончился поток.
    fn poll(&mut self) -> Option<Result<(), String>> {
        loop {
            match self.news.try_recv() {
                Ok(FromSite::Event(event)) => {
                    let event = Event::read(&event);
                    if let Some(Event::Text(_) | Event::Tool(_)) = &event {
                        self.first.get_or_insert_with(|| self.since.elapsed());
                    }
                    match event {
                        Some(Event::Text(more)) => self.text.push_str(&more),
                        Some(Event::Tool(name)) => self.tool = Some(name),
                        Some(Event::End(answer)) => self.answer = Some(answer),
                        Some(Event::Failed(why)) => self.failed = Some(why),
                        Some(Event::Alive) | None => {}
                    }
                }
                Ok(FromSite::End(end)) => return Some(end),
                Err(TryRecvError::Empty) => return None,
                Err(TryRecvError::Disconnected) => return Some(Ok(())),
            }
        }
    }
}

impl Listening {
    /// Забрать ход прослушивания. Ответ — чем оно кончилось; `None` внутри — слуха ещё нет.
    fn poll(&mut self) -> Option<Option<Result<Vec<Known>, String>>> {
        loop {
            match self.news.try_recv() {
                Ok(News::Start(seconds)) => self.shown.of = seconds,
                Ok(News::Read(_)) => {}
                Ok(News::Heard { seconds, words }) => {
                    let took = self.since.elapsed().as_secs_f64();
                    self.shown.done = seconds;
                    if !words.is_empty() {
                        self.shown.words = words;
                    }
                    let left = took * (self.shown.of - seconds) / seconds.max(1.0);
                    // в начале скорость ещё не видна
                    self.shown.left = (took > 5.0).then_some(left.max(0.0));
                }
                Ok(News::NoEars) => return Some(None),
                Ok(News::End(end)) => return Some(Some(end)),
                Err(TryRecvError::Empty) => return None,
                Err(TryRecvError::Disconnected) => {
                    return Some(Some(Err("прослушивание оборвалось".into())));
                }
            }
        }
    }
}

impl Making {
    fn poll(&mut self) -> Option<files::End> {
        loop {
            match self.news.try_recv() {
                Ok(files::News::Done(share)) => self.done = share,
                Ok(files::News::End(end)) => return Some(end),
                Err(TryRecvError::Empty) => return None,
                Err(TryRecvError::Disconnected) => return Some(files::End::broken()),
            }
        }
    }
}

/// Ответ ИИ, который человек остановил на полуслове.
fn said(text: &str) -> Answer {
    Answer {
        text: text.to_string(),
        calls: Vec::new(),
        raw: Vec::new(),
        stop: Stop::Other,
        model: String::new(),
        cents: 0.0,
    }
}

fn name_of(path: &Path) -> String {
    path.file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy()
        .into_owned()
}

fn capital(text: &str) -> String {
    crate::editor::capitalize(text)
}

/// «номер», «номера» или «номеров».
fn numbers_word(count: usize) -> &'static str {
    mixpilot_ui::page::plural(count, "номер", "номера", "номеров")
}

/// Запустить прослушивание записей в своём потоке.
fn start_hearing(
    world: &Arc<dyn World>,
    wake: &Wake,
    shelf: Shelf,
    wanted: Vec<Wanted>,
) -> (Arc<AtomicBool>, Receiver<News>) {
    let (tell, news) = channel();
    let stop = Arc::new(AtomicBool::new(false));
    let (world, wake, stopped) = (world.clone(), wake.clone(), stop.clone());
    std::thread::spawn(move || {
        hearing::hear(&*world, &shelf, &wanted, &stopped, &mut |news| {
            let _ = tell.send(news);
            wake();
        });
    });
    (stop, news)
}

/// Запустить готовые файлы в своём потоке.
fn start_making(wake: &Wake, job: Job) -> (Arc<AtomicBool>, Receiver<files::News>) {
    let (tell, news) = channel();
    let stop = Arc::new(AtomicBool::new(false));
    let (wake, stopped) = (wake.clone(), stop.clone());
    std::thread::spawn(move || {
        files::make(job, &stopped, &|news| {
            let _ = tell.send(news);
            wake();
        });
    });
    (stop, news)
}

/// Номер плана по месту, которое видит человек: с единицы.
fn at_place(plan: &Plan, place: usize) -> Option<u32> {
    let number = plan.numbers.get(place.checked_sub(1)?)?;
    Some(number.id)
}
