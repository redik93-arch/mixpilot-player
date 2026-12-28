//! Задержка записи: окно «Задержка записи» измеряет её, а записи встают на место сами.
//!
//! Место записи на ленте считается по часам системы (`record.rs`), но драйвер карты часто сообщает
//! системе не всю свою задержку, и тогда запись ложится позже музыки. Узнать недостающее можно,
//! только проиграв известный звук: программа играет щелчки, слышит их через вход и находит, на
//! сколько они опоздали (`mixpilot_editor_audio::delay`). Измеренное число ждёт, пока его применят.
//! Поправка принадлежит паре «выход и вход»: на другой карте и на другой частоте она другая.
//!
//! Щелчки играет тот же плеер, что и музыку: у другого звукового потока, пусть и в ту же карту,
//! задержка бывает своя. На это время плеер переходит к измерению вместе с картой, а программе
//! достаётся [`Quiet`]: проект, курсор и повтор стоят, где стояли. Записанное лежит во временной
//! папке и удаляется, как только его сравнили: это звук с микрофона.

use super::{Editor, Happened};
use crate::delay::ms_text;
use mixpilot_editor_audio::clock;
use mixpilot_editor_audio::delay::{self, Delay, Unfound};
use mixpilot_editor_audio::{Cue, Library, Output, Player, Recorded, SampleFormat, Take, WavFile, WavWriter};
use mixpilot_editor_core::{Action, Project, Session, Time};
use std::fmt::{self, Display};
use std::ops::RangeInclusive;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
use std::sync::mpsc::{channel, Receiver, TryRecvError};
use std::time::{Duration, Instant};
use std::{env, fs, io, process};

/// Какой бывает поправка, мс: ту, что за краями, даёт только ошибка.
pub const DELAY_RANGE: RangeInclusive<f64> = -500.0..=1000.0;
/// Сколько ждать, пока щелчки дойдут до карты.
const SOUND_WAIT: Duration = Duration::from_secs(5);
/// Сколько пар помнится: больше у одного компьютера не бывает.
const ROUTES_MOST: usize = 64;

/// Путь звука, которому принадлежит поправка: куда играет музыка и откуда пишется звук. Смена
/// частоты меняет и запасы драйвера, поэтому частоты тоже его часть.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Route {
    pub output: String,
    pub output_rate: u32,
    pub input: String,
    pub input_rate: u32,
}

/// На сколько миллисекунд звук на этом пути приходит позже, чем говорит система.
#[derive(Debug, Clone, PartialEq)]
pub struct Correction {
    pub route: Route,
    pub ms: f64,
}

/// Одно ли это число для человека: на экране у него один знак после запятой.
fn alike(a: f64, b: f64) -> bool {
    (a * 10.0).round() == (b * 10.0).round()
}

/// Почему измерить не вышло.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DelayTrouble {
    /// Щелчков в записи не слышно.
    Quiet,
    /// Щелчки слышны, но каждый пришёл в своё время.
    Uneven,
    /// Играть их не во что: звук не идёт в карту.
    NoOutput,
    /// Вход не открыт или перестал работать.
    NoInput,
    Failed(String),
}

impl DelayTrouble {
    /// Причина одним словом: для журнала работы.
    fn code(&self) -> &'static str {
        match self {
            DelayTrouble::Quiet => "quiet",
            DelayTrouble::Uneven => "uneven",
            DelayTrouble::NoOutput => "output",
            DelayTrouble::NoInput => "input",
            DelayTrouble::Failed(_) => "error",
        }
    }
}

impl From<Unfound> for DelayTrouble {
    fn from(why: Unfound) -> DelayTrouble {
        match why {
            Unfound::Quiet => DelayTrouble::Quiet,
            Unfound::Uneven => DelayTrouble::Uneven,
        }
    }
}

impl Display for DelayTrouble {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            DelayTrouble::Quiet => {
                "Щелчков не слышно. Сделайте колонку громче или поднесите микрофон ближе и измерьте ещё раз"
            }
            DelayTrouble::Uneven => {
                "Щелчки пришли не в своё время: звук прерывался. Закройте лишние программы и измерьте ещё раз"
            }
            DelayTrouble::NoOutput => {
                "Щелчки не прозвучали: звук не идёт в карту. Проверьте, подключена ли она"
            }
            DelayTrouble::NoInput => "Вход перестал работать, и щелчки не дослушаны",
            DelayTrouble::Failed(why) => return write!(f, "Измерить не вышло: {why}"),
        })
    }
}

/// Что сейчас с измерением.
#[derive(Debug, Clone, PartialEq)]
pub enum DelayState {
    /// Ещё не начинали.
    Idle,
    /// Щелчки звучат, и программа их слушает: какая доля уже прошла.
    Listening(f32),
    /// Щелчки отзвучали, программа ищет их в записи.
    Searching,
    /// Измерено: запись приходила позже на столько миллисекунд.
    Done(f64),
    Failed(DelayTrouble),
}

/// Напоминание, что задержка записи ещё не настроена.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reminder {
    /// Дорожку подготовили к записи: сама запись ещё впереди.
    Armed,
    /// Запись включили, и она начнётся, как только человек ответит.
    Before,
    /// Её включили под музыку, которая уже играла: тут ждать ответа нельзя, и напоминание пришло
    /// после записи.
    After,
}

/// Временная папка измерения. Исчезает вместе со звуком, который в ней лежит.
struct Scratch(PathBuf);

impl Scratch {
    fn new() -> io::Result<Scratch> {
        static NUMBER: AtomicU32 = AtomicU32::new(0);
        let number = NUMBER.fetch_add(1, Relaxed);
        let path = env::temp_dir().join(format!("mixpilot-studio-delay-{}-{number}", process::id()));
        // такая папка могла остаться от программы с тем же номером, которая оборвалась
        let _ = fs::remove_dir_all(&path);
        fs::create_dir(&path)?;
        Ok(Scratch(path))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Карта, которая для программы та же, что была, только ничего не играет: настоящая занята
/// щелчками.
struct Quiet {
    name: String,
    rate: u32,
}

impl Output for Quiet {
    fn name(&self) -> &str {
        &self.name
    }

    fn rate(&self) -> u32 {
        self.rate
    }
}

/// Щелчки, которые сейчас звучат и пишутся со входа. Плеер идёт раньше папки: пока он жив, файл со
/// щелчками открыт.
struct Clicks {
    player: Player,
    cue: Cue,
    route: Route,
    asked: Instant,
    /// Когда стало слышно начало сигнала, по общим часам звука.
    heard: Option<u64>,
    folder: Scratch,
}

impl Clicks {
    /// Какая доля измерения прошла. Больше единицы — дослушивать нечего.
    fn passed(&self) -> f64 {
        self.heard.map_or(0.0, |heard| {
            clock::now().saturating_sub(heard) as f64 / 1e9 / delay::LISTEN
        })
    }
}

type Answer = Result<Delay, DelayTrouble>;

#[derive(Default)]
enum Step {
    #[default]
    Idle,
    Listening(Clicks),
    Searching {
        route: Route,
        answer: Receiver<Answer>,
    },
    Done(Correction),
    Failed(DelayTrouble),
}

/// Окно «Задержка записи» и поправки, которые помнит программа.
#[derive(Default)]
pub(super) struct Tuning {
    open: bool,
    step: Step,
    /// Число, которое измерили или набрали руками, но ещё не применили.
    draft: Option<Correction>,
    corrections: Vec<Correction>,
    /// Напоминание, на которое ещё не ответили, и путь, о котором оно.
    reminder: Option<(Reminder, Route)>,
    /// Об этом пути ответили «Позже»: пока вход открыт, второй раз о нём не напоминаем.
    put_off: Option<Route>,
    /// Просили больше не напоминать.
    silent: bool,
}

/// Начало сигнала стало слышно в момент `heard`: найти его в записи.
fn search(recorded: &Recorded, heard: u64) -> Answer {
    let failed = |why: &dyn Display| DelayTrouble::Failed(why.to_string());
    // со входа ничего не пришло: пустых файлов запись не оставляет
    let file = recorded.files.first().ok_or(DelayTrouble::NoInput)?;
    let sound = WavFile::open(&file.path).map_err(|e| failed(&e))?;
    let channels = usize::from(file.channels);
    let mut samples = vec![0.0; file.frames as usize * channels];
    sound
        .read(0, &mut samples, &mut Vec::new())
        .map_err(|e| failed(&e))?;
    let origin = (heard as i64 - recorded.started as i64) as f64 / 1e9;
    Ok(delay::find(&samples, channels, recorded.rate, origin)?)
}

/// Проект, в котором только сигнал: начинается он ровно в начале, на частоте карты.
fn signal_project(folder: &Path, rate: u32) -> Result<Session, String> {
    let path = folder.join("clicks.wav");
    let mut file = WavWriter::create(&path, rate, 1, SampleFormat::Float32).map_err(|e| e.to_string())?;
    let frames = file
        .write(&delay::signal(rate))
        .and_then(|()| file.finish())
        .map_err(|e| e.to_string())?;
    let mut session = Session::new(Project::new(rate));
    session
        .apply(Action::ImportFile {
            path: path.to_string_lossy().into_owned(),
            sample_rate: rate,
            channels: 1,
            frames,
            track: None,
            pos: Time::ZERO,
        })
        .map_err(|e| e.to_string())?;
    Ok(session)
}

impl Editor {
    // ---- окно ----

    /// Открыть окно «Задержка записи». Музыка останавливается, а вход открывается, даже если ни
    /// одна дорожка его не ждёт: в окне виден его уровень.
    pub fn open_delay(&mut self) {
        if self.delay.open || self.held_by_recording() {
            return;
        }
        self.cancel_drag();
        self.end_preview();
        if self.playing() {
            self.toggle_play();
        }
        self.delay.open = true;
        self.delay.step = Step::Idle;
        // за задержку взялись: если до дела не дойдёт, о ней снова напомним
        self.delay.put_off = None;
        self.open_input_for_delay();
    }

    pub fn delay_open(&self) -> bool {
        self.delay.open
    }

    /// Закрыть окно. Измерение, которое не кончилось, бросается, как и число, которое не применили,
    /// а вход закрывается, если больше никому не нужен.
    pub fn close_delay(&mut self) {
        self.forget_measured();
        self.delay.open = false;
        self.close_idle_input();
    }

    // ---- измерение ----

    pub fn delay_state(&self) -> DelayState {
        match &self.delay.step {
            Step::Idle => DelayState::Idle,
            Step::Listening(clicks) => DelayState::Listening(clicks.passed().min(1.0) as f32),
            Step::Searching { .. } => DelayState::Searching,
            Step::Done(found) if self.delay_route().as_ref() == Some(&found.route) => {
                DelayState::Done(found.ms)
            }
            // карту сменили: на этом пути ещё не измеряли
            Step::Done(_) => DelayState::Idle,
            Step::Failed(why) => DelayState::Failed(why.clone()),
        }
    }

    /// Идёт ли измерение.
    pub fn measuring_delay(&self) -> bool {
        matches!(self.delay.step, Step::Listening(_) | Step::Searching { .. })
    }

    /// Проиграть щелчки, услышать их через вход и узнать, на сколько они опоздали.
    pub fn measure_delay(&mut self) {
        if !self.delay.open || self.measuring_delay() {
            return;
        }
        match self.start_clicks() {
            Ok(clicks) => self.delay.step = Step::Listening(clicks),
            Err(why) => self.delay_failed(why),
        }
    }

    /// Бросить измерение, которое идёт.
    pub fn stop_measuring(&mut self) {
        if self.measuring_delay() {
            self.drop_clicks();
            self.delay.step = Step::Idle;
        }
    }

    /// Бросить измерение и то, что оно нашло, вместе с числом, которое не применили. Поправка, с
    /// которой встают записи, остаётся.
    pub(super) fn forget_measured(&mut self) {
        self.stop_measuring();
        self.delay.step = Step::Idle;
        self.delay.draft = None;
    }

    /// Вход, через который слушали щелчки, перестал работать и сейчас закроется.
    pub(super) fn delay_lost_input(&mut self) {
        if matches!(self.delay.step, Step::Listening(_)) {
            self.drop_clicks();
            self.delay_failed(DelayTrouble::NoInput);
        }
    }

    fn delay_failed(&mut self, why: DelayTrouble) {
        self.tell(Happened::DelayFailed(why.code()));
        self.delay.step = Step::Failed(why);
    }

    fn start_clicks(&mut self) -> Result<Clicks, DelayTrouble> {
        if !self.input_open() {
            return Err(DelayTrouble::NoInput);
        }
        let route = self.delay_route().ok_or(DelayTrouble::NoOutput)?;
        let folder = Scratch::new().map_err(|e| DelayTrouble::Failed(e.to_string()))?;
        let session = signal_project(&folder.0, route.output_rate).map_err(DelayTrouble::Failed)?;
        let project = session.snapshot();
        let (bank, missing) = Library::default().bank(&project);
        if let Some((_, why)) = missing.into_iter().next() {
            return Err(DelayTrouble::Failed(why.why().to_string()));
        }

        let input = self.line_input().ok_or(DelayTrouble::NoInput)?;
        // пишутся все каналы: в какой из них включён микрофон, найдёт само сравнение
        let take = Take {
            path: folder.0.join("heard.wav"),
            channels: (0..input.channels()).collect(),
        };
        input
            .record(vec![take])
            .map_err(|e| DelayTrouble::Failed(e.to_string()))?;

        let quiet = Quiet {
            name: route.output.clone(),
            rate: route.output_rate,
        };
        let quiet = Player::with_output(route.output_rate, |_| Ok(Box::new(quiet)));
        let player = std::mem::replace(&mut self.player, quiet);
        player.set_loop(None);
        player.set_project(project, bank);
        let cue = player.play_through(Time::ZERO);
        Ok(Clicks {
            player,
            cue,
            route,
            asked: Instant::now(),
            heard: None,
            folder,
        })
    }

    /// Щелчки больше не нужны: плеер и карта возвращаются к проекту.
    fn return_player(&mut self, player: Player) {
        player.stop();
        // уровни щелчков к индикаторам проекта не относятся
        let _ = player.take_levels();
        self.replace_player(player);
        // файл со щелчками закрывается, и его папку можно удалить
        self.player.release_old_project();
    }

    /// Остановить щелчки и запись, которая их слушает. Папка исчезает вместе с ними.
    fn drop_clicks(&mut self) {
        if let Step::Listening(clicks) = std::mem::take(&mut self.delay.step) {
            let Clicks { player, folder, .. } = clicks;
            self.return_player(player);
            if let Some(input) = self.line_input() {
                let _ = input.finish();
            }
            drop(folder);
        }
    }

    /// Каждый кадр: дослушать щелчки, забрать ответ.
    pub(super) fn delay_tick(&mut self) {
        match &mut self.delay.step {
            Step::Listening(clicks) => {
                // на первых блоках плеер этот момент уточняет, поэтому спрашиваем каждый раз
                clicks.heard = clicks.player.heard(&clicks.cue).or(clicks.heard);
                let silent = clicks.heard.is_none() && clicks.asked.elapsed() > SOUND_WAIT;
                if silent || clicks.player.output_problem().is_some() {
                    self.drop_clicks();
                    self.delay_failed(DelayTrouble::NoOutput);
                } else if let Some(heard) = clicks.heard.filter(|_| clicks.passed() >= 1.0) {
                    self.search_clicks(heard);
                }
            }
            Step::Searching { route, answer } => {
                let answer = match answer.try_recv() {
                    Ok(answer) => answer,
                    Err(TryRecvError::Empty) => return,
                    Err(TryRecvError::Disconnected) => {
                        Err(DelayTrouble::Failed("запись не прочиталась".into()))
                    }
                };
                let route = route.clone();
                match answer {
                    Ok(found) => {
                        let ms = found.secs * 1000.0;
                        self.tell(Happened::DelayMeasured(ms));
                        let found = Correction { route, ms };
                        self.delay.draft = Some(found.clone());
                        self.delay.step = Step::Done(found);
                    }
                    Err(why) => self.delay_failed(why),
                }
            }
            Step::Idle | Step::Done(_) | Step::Failed(_) => {}
        }
    }

    /// Щелчки отзвучали, начало сигнала было слышно в момент `heard`: закончить запись и искать их
    /// в ней. Поиск идёт в своём потоке: на медленном компьютере он длиннее кадра.
    fn search_clicks(&mut self, heard: u64) {
        let Step::Listening(clicks) = std::mem::take(&mut self.delay.step) else {
            return;
        };
        let Clicks {
            player,
            route,
            folder,
            ..
        } = clicks;
        self.return_player(player);
        let Some(recorded) = self.line_input().and_then(|input| input.finish()) else {
            return self.delay_failed(DelayTrouble::NoInput);
        };
        let (reply, answer) = channel();
        let started = std::thread::Builder::new()
            .name("mixpilot-editor-delay".into())
            .spawn(move || {
                let found = search(&recorded, heard);
                // звук с микрофона исчезает раньше, чем программа отвечает
                drop(folder);
                let _ = reply.send(found);
            });
        match started {
            Ok(_) => self.delay.step = Step::Searching { route, answer },
            Err(e) => self.delay_failed(DelayTrouble::Failed(e.to_string())),
        }
    }

    // ---- поправки ----

    /// Путь, по которому сейчас шла бы запись под музыку. `None` — вход закрыт или звук не идёт в
    /// настоящую карту.
    pub fn delay_route(&self) -> Option<Route> {
        if self.player.output_problem().is_some() {
            return None;
        }
        let (input, input_rate) = self.input_line()?;
        Some(Route {
            output: self.player.output_name()?.to_string(),
            output_rate: self.player.rate(),
            input,
            input_rate,
        })
    }

    fn correction_of(&self, route: &Route) -> Option<f64> {
        let known = self.delay.corrections.iter();
        known
            .filter(|correction| correction.route == *route)
            .map(|correction| correction.ms)
            .next()
    }

    /// Поправка пути, по которому сейчас шла бы запись, мс. `None` — она не настроена.
    pub fn delay_correction(&self) -> Option<f64> {
        self.correction_of(&self.delay_route()?)
    }

    /// Поправка, с которой встанет следующая запись, насколько это известно заранее: свою частоту
    /// знает только открытый вход, и пока он закрыт, подходит самая свежая из его поправок.
    pub fn expected_correction(&self) -> Option<&Correction> {
        if self.player.output_problem().is_some() {
            return None;
        }
        let output = self.player.output_name()?;
        let line = self.input_line();
        let (input, rate) = match &line {
            Some((name, rate)) => (name.as_str(), Some(*rate)),
            None => (self.next_input()?, None),
        };
        self.delay.corrections.iter().find(|Correction { route, .. }| {
            route.output == output
                && route.output_rate == self.player.rate()
                && route.input == input
                && rate.is_none_or(|rate| route.input_rate == rate)
        })
    }

    /// Число, которое ждёт, пока его применят, мс: измеренное или набранное. `None` — ждать нечему,
    /// или такое же уже применено.
    pub fn delay_draft(&self) -> Option<f64> {
        let Correction { route, ms } = self.delay.draft.as_ref()?;
        let applied = self.correction_of(route).is_some_and(|known| alike(known, *ms));
        (!applied && self.delay_route().as_ref() == Some(route)).then_some(*ms)
    }

    /// Набрать это число руками.
    pub fn set_delay_draft(&mut self, ms: f64) {
        if let Some(route) = self.delay_route() {
            self.delay.draft = Some(Correction { route, ms });
        }
    }

    /// Применить его: с этой поправкой встаёт каждая новая запись на этом пути.
    pub fn apply_delay(&mut self) {
        let (Some(ms), Some(route)) = (self.delay_draft(), self.delay_route()) else {
            return;
        };
        self.delay.draft = None;
        self.keep_correction(route, Some(ms));
        self.info(format!(
            "Задержка записи {} применена: новые записи встают точно под музыку",
            ms_text(ms)
        ));
    }

    /// Убрать поправку этого пути: записи снова встают так, как говорит система.
    pub fn clear_delay(&mut self) {
        self.forget_measured();
        if let Some(route) = self.delay_route() {
            self.keep_correction(route, None);
        }
    }

    fn keep_correction(&mut self, route: Route, ms: Option<f64>) {
        let known = &mut self.delay.corrections;
        known.retain(|correction| correction.route != route);
        if let Some(ms) = ms.filter(|ms| ms.is_finite()) {
            // до сотой: точнее не измерить, а число остаётся коротким
            let ms = (ms * 100.0).round() / 100.0;
            let ms = ms.clamp(*DELAY_RANGE.start(), *DELAY_RANGE.end());
            // свежая — первой: когда места не хватит, забудется самая старая
            known.insert(0, Correction { route, ms });
            known.truncate(ROUTES_MOST);
        }
    }

    /// Все поправки, которые помнит программа.
    pub fn delay_corrections(&self) -> &[Correction] {
        &self.delay.corrections
    }

    /// Вернуть поправки, которые программа запомнила раньше.
    pub fn set_delay_corrections(&mut self, corrections: Vec<Correction>) {
        self.delay.corrections.clear();
        for Correction { route, ms } in corrections.into_iter().rev() {
            self.keep_correction(route, Some(ms));
        }
    }

    /// Поправка записи, которая начинается, наносекунды.
    pub(super) fn record_lateness(&self) -> i64 {
        (self.delay_correction().unwrap_or(0.0) * 1e6).round() as i64
    }

    // ---- напоминание ----

    /// Напоминает ли программа о задержке, которая не настроена.
    pub fn reminds_of_delay(&self) -> bool {
        !self.delay.silent
    }

    /// Напоминать о ней или больше не напоминать.
    pub fn remind_of_delay(&mut self, on: bool) {
        self.delay.silent = !on;
    }

    /// Напоминание, на которое ждут ответа.
    pub fn delay_reminder(&self) -> Option<Reminder> {
        self.delay.reminder.as_ref().map(|(when, _)| *when)
    }

    /// Путь, о котором оно напоминает.
    pub fn reminded_route(&self) -> Option<&Route> {
        self.delay.reminder.as_ref().map(|(_, route)| route)
    }

    /// Показать напоминание, если задержка на этом пути не настроена. Возвращает, показано ли оно.
    pub(super) fn remind(&mut self, when: Reminder) -> bool {
        let route = self.delay_route().filter(|route| {
            !self.delay.silent
                && self.delay.put_off.as_ref() != Some(route)
                && self.correction_of(route).is_none()
        });
        self.delay.reminder = route.map(|route| (when, route));
        self.delay.reminder.is_some()
    }

    /// Напоминание больше не нужно, а запись, которая ждала ответа, не начнётся.
    pub(super) fn drop_reminder(&mut self) {
        self.delay.reminder = None;
    }

    /// Вход закрыли: дорожек, готовых к записи, больше нет. Когда их подготовят снова, снова
    /// напомним и о задержке.
    pub(super) fn renew_reminder(&mut self) {
        self.delay.put_off = None;
        if self.delay_reminder() == Some(Reminder::Armed) {
            self.drop_reminder();
        }
    }

    /// Ответить на напоминание «Позже»: запись, которая его ждала, начинается. Пока вход открыт, о
    /// том же второй раз не напоминаем.
    pub fn delay_later(&mut self) {
        let Some((when, route)) = self.delay.reminder.take() else {
            return;
        };
        if self.delay_route().as_ref() == Some(&route) {
            self.delay.put_off = Some(route);
        }
        if when == Reminder::Before {
            self.begin_awaited();
        }
    }

    /// Ответить «Измерить»: открыть окно «Задержка записи». Запись, которая ждала ответа, включают
    /// заново, когда задержка настроена.
    pub fn delay_now(&mut self) {
        self.drop_reminder();
        self.open_delay();
    }
}
