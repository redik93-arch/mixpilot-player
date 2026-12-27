//! Воспроизведение проекта.
//!
//! Звук считает отдельный поток: он читает записи с диска, сводит проект и складывает готовое
//! стерео в очередь на шестую долю секунды вперёд. Обработчик звуковой карты только забирает из
//! очереди: в нём нет чтения диска, выделения памяти и ожиданий, поэтому занятый диск не даёт
//! щелчков.
//!
//! Пуск, стоп и перемотка начинают новую «эпоху»: очередь сбрасывается, звук считается с нового
//! места. Чтобы на стыке не щёлкало, старый звук сводится к нулю за несколько миллисекунд, а
//! новый так же плавно нарастает. Эффекты дорожек и мастера с нового места разгоняются на звуке
//! перед ним, но хвост ревербератора — не дольше полсекунды (быстрый пуск сведения): иначе пуск и
//! каждый оборот повтора ждали бы, пока просчитаются секунды звука.
//!
//! Правка проекта звук не прерывает: следующий блок считается уже по новому проекту, а на стыке
//! прежнее состояние плавно переходит в новое. Слышно правку через то время, на которое очередь
//! заполнена вперёд.
//!
//! Повтор тоже не прерывает звук: дойдя до конца отрезка повтора, поток сведения продолжает с его
//! начала, а о перескоке сообщает обработчику карты отдельной очередью, чтобы место
//! воспроизведения перескочило вместе со звуком.
//!
//! Пики для индикаторов уровня поток сведения считает вместе со звуком и кладёт в свою очередь
//! по блоку. Обработчик карты передаёт пики блока дальше, к экрану, когда отдал карте весь блок:
//! индикатор показывает то, что звучит, а не то, что лежит в очереди наготове.
//!
//! Под запись со входа звук пускает [`Player::play_through`]: он не останавливается в конце
//! проекта, а обработчик карты отмечает, в какой момент стал слышен первый кадр ([`Player::heard`]).
//! От этого момента отсчитывается место записи на ленте. Если на первых блоках карте не хватило
//! звука, музыка дальше идёт позже на весь пропуск, и момент это учитывает: играют под неё такую.

use crate::clock;
use crate::mix::{crossfade, Levels, Mixer, SourceBank};
use mixpilot_editor_core::{Project, Time};
use rtrb::{Consumer, Producer, RingBuffer};
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering::Relaxed, Ordering::SeqCst};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// Кадров за один проход сведения.
const BLOCK: usize = 1024;
/// За сколько кадров старый звук сводится к нулю при сбросе очереди.
const RAMP_FRAMES: usize = 256;
/// Пока звучат первые столько кадров эпохи, уточняется, когда слышно её начало: 200 мс, то есть всё,
/// что карта забирает из очереди сразу, и ещё немного.
fn opening_frames(rate: u32) -> u64 {
    u64::from(rate / 5)
}

/// Сколько кадров лежит в очереди наготове: 150 мс звука.
fn ring_frames(rate: u32) -> usize {
    (rate as usize * 3 / 20).max(BLOCK * 2)
}

/// Длина плавного перехода на стыках: 5 мс.
fn fade_frames(rate: u32) -> usize {
    (rate as usize / 200).clamp(1, BLOCK)
}

/// Самый короткий отрезок повтора: 20 мс, но не меньше блока сведения. Так в блок попадает не
/// больше одного перескока.
fn min_loop_frames(rate: u32) -> i64 {
    (rate as i64 / 50).max(BLOCK as i64)
}

/// Сколько перескоков повтора помещается в их очередь. Перескоков в очереди звука не больше, чем
/// в ней помещается самых коротких отрезков повтора, а это меньше десятка на любой частоте.
const JUMPS: usize = 64;

/// Сколько блоков пиков ждёт своего звука: по одному на каждый блок в очереди и запас.
fn meter_blocks(rate: u32) -> usize {
    ring_frames(rate) / BLOCK + 4
}

/// Сколько отрезков пиков ждёт, пока экран их заберёт: экран забирает их на каждом кадре, а
/// очередь вмещает больше секунды звука.
const HEARD: usize = 64;

/// Пики блока, который лежит в очереди звука: их отдают экрану, когда карта получила весь блок.
#[derive(Clone, Copy)]
struct BlockLevels {
    /// Сколько кадров эпохи будет в очереди вместе с этим блоком.
    end: u64,
    levels: Levels,
}

/// Открытый выход на звуковую карту. Пока значение живо, карта просит звук.
pub trait Output: Send {
    /// Имя устройства для показа.
    fn name(&self) -> &str;
    fn rate(&self) -> u32;
    /// Что случилось с устройством, если оно не работает.
    fn problem(&self) -> Option<String> {
        None
    }
}

struct Control {
    project: Arc<Project>,
    bank: SourceBank,
    /// Растёт с каждой правкой проекта: звук переходит на новое состояние без остановки.
    revision: u64,
    playing: bool,
    /// С какого кадра считать звук в текущей эпохе. После стопа — кадр, на котором звук прервался.
    start: i64,
    /// Воспроизведение началось левее конца проекта: дойдя до конца, оно заканчивается.
    /// Запущенное правее конца играет тишину, пока его не остановят.
    stops_at_end: bool,
    /// Отрезок повтора в кадрах: начало и конец. Звук, который доходит до конца отрезка, идёт
    /// дальше с его начала; звук правее конца идёт как обычно.
    looping: Option<(i64, i64)>,
    /// Растёт с каждым пуском, стопом и перемоткой: очередь сбрасывается.
    epoch: u64,
    quit: bool,
}

/// Место воспроизведения, которое обработчик карты сообщает остальной программе. Пишет только
/// обработчик и никогда не ждёт; читатель повторяет чтение, если запись шла в этот самый момент.
struct Clock {
    /// Нечётное значение: запись идёт прямо сейчас.
    seq: AtomicU64,
    /// Первый кадр последнего блока, отданного карте.
    frame: AtomicI64,
    /// Сколько кадров этого блока пришло из очереди. Ноль, когда карта получала тишину.
    len: AtomicU64,
    /// Когда блок отдан: наносекунды от создания плеера.
    stamp: AtomicU64,
    /// Когда станет слышен его первый кадр, по общим часам звука.
    heard_at: AtomicU64,
}

/// Последний блок, отданный карте. Что в каком поле — см. [`Clock`].
#[derive(Clone, Copy, Default)]
struct Played {
    frame: i64,
    len: u64,
    stamp: u64,
    heard_at: u64,
}

impl Clock {
    fn publish(&self, block: Played) {
        self.seq.fetch_add(1, SeqCst);
        self.frame.store(block.frame, SeqCst);
        self.len.store(block.len, SeqCst);
        self.stamp.store(block.stamp, SeqCst);
        self.heard_at.store(block.heard_at, SeqCst);
        self.seq.fetch_add(1, SeqCst);
    }

    fn read(&self) -> Played {
        loop {
            let before = self.seq.load(SeqCst);
            if before & 1 == 0 {
                let block = Played {
                    frame: self.frame.load(SeqCst),
                    len: self.len.load(SeqCst),
                    stamp: self.stamp.load(SeqCst),
                    heard_at: self.heard_at.load(SeqCst),
                };
                if self.seq.load(SeqCst) == before {
                    return block;
                }
            }
            std::thread::yield_now();
        }
    }
}

/// На сколько кадров звук ушёл вперёд от начала блока, отданного карте `age` наносекунд назад.
/// Дальше конца блока место не уходит: следующий блок карта могла и не забрать.
fn ahead(len: u64, age: u64, rate: u32) -> u64 {
    (age as u128 * rate as u128 / 1_000_000_000).min(len as u128) as u64
}

struct Shared {
    control: Mutex<Control>,
    wake: Condvar,
    /// Эпоха, перед началом которой обработчик должен сбросить очередь.
    flush_request: AtomicU64,
    /// Эпоха, для которой очередь уже сброшена.
    flush_ack: AtomicU64,
    /// Номер состояния проекта, на которое поток сведения уже перешёл: записи более ранних
    /// состояний он отпустил.
    adopted: AtomicU64,
    /// Кадр, с которого начнётся звук после сброса.
    origin: AtomicI64,
    clock: Clock,
    /// Когда слышен первый кадр эпохи `heard_epoch`, по общим часам звука.
    heard_at: AtomicU64,
    heard_epoch: AtomicU64,
    /// Идёт воспроизведение: нехватка звука в очереди считается провалом.
    audible: AtomicBool,
    underruns: AtomicU64,
    born: Instant,
}

impl Shared {
    fn nanos(&self) -> u64 {
        self.born.elapsed().as_nanos() as u64
    }
}

/// Что сейчас слышно.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PlayerState {
    pub playing: bool,
    /// Место, которое сейчас звучит. После стопа — место, на котором звук прервался.
    pub position: Time,
    /// Воспроизведение дошло до конца проекта: пора нажать «стоп».
    pub at_end: bool,
    /// Сколько раз звуковой карте не хватило готового звука.
    pub underruns: u64,
}

/// Место проекта и момент, в который его стало слышно: под него ложится запись.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Cue {
    epoch: u64,
    /// Место проекта: оно ровно на кадре звуковой карты.
    pub from: Time,
    /// Момент, если он известен сразу. Иначе его скажет [`Player::heard`].
    heard: Option<u64>,
}

pub struct Player {
    shared: Arc<Shared>,
    rate: u32,
    /// Пики того, что прозвучало: их кладёт обработчик карты.
    heard: Mutex<Consumer<Levels>>,
    worker: Option<JoinHandle<()>>,
    output: Option<Box<dyn Output>>,
    /// Почему у плеера нет выхода совсем.
    fault: Option<String>,
}

impl Player {
    /// Плеер на частоте звуковой карты `rate`. Второе значение — обработчик, который нужно
    /// отдать звуковой карте (или вызывать самому, как делают тесты).
    pub fn new(rate: u32) -> (Player, AudioCallback) {
        let rate = rate.max(1);
        let (producer, consumer) = RingBuffer::new(ring_frames(rate) * 2);
        let (jump_producer, jumps) = RingBuffer::new(JUMPS);
        let (meter_producer, meters) = RingBuffer::new(meter_blocks(rate));
        let (heard_producer, heard) = RingBuffer::new(HEARD);
        let shared = Arc::new(Shared {
            control: Mutex::new(Control {
                project: Arc::new(Project::default()),
                bank: SourceBank::default(),
                revision: 0,
                playing: false,
                start: 0,
                stops_at_end: false,
                looping: None,
                epoch: 0,
                quit: false,
            }),
            wake: Condvar::new(),
            flush_request: AtomicU64::new(0),
            flush_ack: AtomicU64::new(0),
            adopted: AtomicU64::new(0),
            origin: AtomicI64::new(0),
            clock: Clock {
                seq: AtomicU64::new(0),
                frame: AtomicI64::new(0),
                len: AtomicU64::new(0),
                stamp: AtomicU64::new(0),
                heard_at: AtomicU64::new(0),
            },
            heard_at: AtomicU64::new(0),
            heard_epoch: AtomicU64::new(0),
            audible: AtomicBool::new(false),
            underruns: AtomicU64::new(0),
            born: Instant::now(),
        });
        let worker_shared = shared.clone();
        let worker = std::thread::Builder::new()
            .name("mixpilot-editor-mix".into())
            .spawn(move || run(worker_shared, producer, jump_producer, meter_producer, rate))
            .expect("поток сведения запускается");
        let callback = AudioCallback {
            rate,
            consumer,
            jumps,
            meters,
            heard: heard_producer,
            consumed: 0,
            shared: shared.clone(),
            next: 0,
            last: [0.0; 2],
            started: false,
            moving: false,
        };
        (
            Player {
                shared,
                rate,
                heard: Mutex::new(heard),
                worker: Some(worker),
                output: None,
                fault: None,
            },
            callback,
        )
    }

    /// Плеер, который играет в звуковую карту по умолчанию. Если карты нет или она не открылась,
    /// работает «карта без звука»: курсор едет, всё проверяется, только ничего не слышно, а
    /// причина видна в `output_problem`.
    pub fn open_default() -> Player {
        let config = crate::output::default_config();
        let rate = config.rate;
        Player::with_output(rate, |callback| crate::output::start(config, callback))
    }

    /// Плеер на частоте `rate`, выход которому открывает `open`: ей отдаётся обработчик карты.
    /// Если выход не открылся, работает «карта без звука», а причина видна в `output_problem`.
    pub fn with_output(
        rate: u32,
        open: impl FnOnce(AudioCallback) -> Result<Box<dyn Output>, String>,
    ) -> Player {
        let (mut player, callback) = Player::new(rate);
        let rate = player.rate;
        match open(callback) {
            Ok(output) => {
                player.output = Some(output);
                player
            }
            Err(why) => {
                // обработчик ушёл в неоткрывшуюся карту: начинаем заново, уже без звука
                drop(player);
                let (mut player, callback) = Player::new(rate);
                match crate::output::start(crate::output::silent(rate, Some(why.clone())), callback) {
                    Ok(output) => player.output = Some(output),
                    Err(second) => player.fault = Some(format!("{why}; {second}")),
                }
                player
            }
        }
    }

    pub fn rate(&self) -> u32 {
        self.rate
    }

    /// Имя звуковой карты, в которую идёт звук.
    pub fn output_name(&self) -> Option<&str> {
        self.output.as_deref().map(|o| o.name())
    }

    /// Что случилось со звуковой картой, если она не работает.
    pub fn output_problem(&self) -> Option<String> {
        self.fault
            .clone()
            .or_else(|| self.output.as_deref().and_then(|o| o.problem()))
    }

    /// Кадр, который сейчас звучит.
    fn position(&self, control: &Control) -> i64 {
        if !control.playing || self.shared.flush_ack.load(SeqCst) != control.epoch {
            // звук стоит или новая эпоха ещё не дошла до карты: место известно точно
            return control.start;
        }
        let block = self.shared.clock.read();
        let age = self.shared.nanos().saturating_sub(block.stamp);
        block.frame + ahead(block.len, age, self.rate) as i64
    }

    fn change(&self, edit: impl FnOnce(&mut Control, i64)) {
        let mut control = self.shared.control.lock().expect("замок плеера");
        let position = self.position(&control);
        edit(&mut control, position);
        drop(control);
        self.shared.wake.notify_all();
    }

    /// Новое состояние проекта. Если звук идёт, он не прерывается.
    pub fn set_project(&self, project: Arc<Project>, bank: SourceBank) {
        self.change(|control, _| {
            control.project = project;
            control.bank = bank;
            control.revision += 1;
        });
    }

    /// Дождаться, пока поток сведения перейдёт на последнее состояние проекта. После этого
    /// записи прежнего проекта плеер не держит: их можно заменить или удалить (в Windows открытый
    /// файл нельзя ни то, ни другое). Нужно при смене проекта; пока звук идёт, прежнее состояние
    /// ещё доигрывает переход, поэтому сначала стоп.
    ///
    /// Обычно это доли миллисекунды. Если поток застрял (читает запись с диска, который не
    /// отвечает), через секунду ждать перестаём и возвращаем `false`.
    pub fn release_old_project(&self) -> bool {
        let wanted = self.shared.control.lock().expect("замок плеера").revision;
        let deadline = Instant::now() + Duration::from_secs(1);
        while self.shared.adopted.load(SeqCst) < wanted {
            if Instant::now() >= deadline {
                return false;
            }
            self.shared.wake.notify_all();
            std::thread::sleep(Duration::from_micros(100));
        }
        true
    }

    /// Играть с момента `from`. Если звук уже идёт, он перескакивает на это место.
    pub fn play(&self, from: Time) {
        let from = from.max(Time::ZERO);
        self.begin(from, |project| from < project.sound_end());
    }

    /// Играть с момента `from`, пока не остановят: и после конца проекта. Так звук идёт под
    /// запись со входа. Когда станет слышен первый кадр, скажет [`Player::heard`].
    pub fn play_through(&self, from: Time) -> Cue {
        let from = from.max(Time::ZERO);
        Cue {
            epoch: self.begin(from, |_| false),
            from: Time::from_frames(from.to_frames_round(self.rate), self.rate),
            heard: None,
        }
    }

    /// Звук, который уже идёт, идёт дальше, пока не остановят: и после конца проекта. Так запись
    /// начинают на ходу, не прерывая музыку. `None` — звук стоит или ходит по кругу: тогда запись
    /// начинают пуском [`Player::play_through`].
    pub fn play_on(&self) -> Option<Cue> {
        let mut control = self.shared.control.lock().expect("замок плеера");
        if !control.playing || control.looping.is_some() {
            return None;
        }
        control.stops_at_end = false;
        let epoch = control.epoch;
        let mut cue = Cue {
            epoch,
            from: Time::from_frames(control.start, self.rate),
            heard: None,
        };
        if self.shared.flush_ack.load(SeqCst) == epoch {
            // место берём у последнего блока, а не у пуска: часы системы и карты идут чуть
            // по-разному, и за долгое прослушивание между ними набегают миллисекунды
            let block = self.shared.clock.read();
            if block.len > 0 {
                cue.from = Time::from_frames(block.frame, self.rate);
                cue.heard = Some(block.heard_at);
            }
        }
        drop(control);
        self.shared.wake.notify_all();
        Some(cue)
    }

    /// Начать новую эпоху с момента `from` и вернуть её номер.
    fn begin(&self, from: Time, stops_at_end: impl FnOnce(&Project) -> bool) -> u64 {
        let start = from.to_frames_round(self.rate);
        let mut epoch = 0;
        self.change(|control, _| {
            control.playing = true;
            control.start = start;
            control.stops_at_end = stops_at_end(&control.project);
            control.epoch += 1;
            epoch = control.epoch;
        });
        epoch
    }

    /// Когда стало слышно место `cue`, по общим часам звука ([`clock::now`]). `None` — звук до
    /// карты ещё не дошёл или после пуска была другая команда.
    pub fn heard(&self, cue: &Cue) -> Option<u64> {
        cue.heard.or_else(|| {
            // сначала эпоха, потом время: обработчик карты пишет их в обратном порядке
            (self.shared.heard_epoch.load(SeqCst) == cue.epoch).then(|| self.shared.heard_at.load(SeqCst))
        })
    }

    /// Повтор отрезка `range`: дойдя до его конца, звук продолжается с начала, без паузы и без
    /// сброса очереди. Звук, который идёт правее конца отрезка, идёт как обычно. `None` — без
    /// повтора. Отрезок короче 20 мс не повторяется. Новый отрезок слышен с того звука, который
    /// ещё не посчитан, то есть через то время, на которое очередь заполнена вперёд.
    pub fn set_loop(&self, range: Option<(Time, Time)>) {
        let rate = self.rate;
        let looping = range.and_then(|(from, to)| {
            let from = from.max(Time::ZERO).to_frames_round(rate);
            let to = to.to_frames_round(rate);
            (to - from >= min_loop_frames(rate)).then_some((from, to))
        });
        self.change(|control, _| control.looping = looping);
    }

    /// Отрезок, который повторяется, если повтор включён.
    pub fn loop_range(&self) -> Option<(Time, Time)> {
        let control = self.shared.control.lock().expect("замок плеера");
        control.looping.map(|(from, to)| {
            (
                Time::from_frames(from, self.rate),
                Time::from_frames(to, self.rate),
            )
        })
    }

    /// Остановить. Место остаётся там, где звук прервался.
    pub fn stop(&self) {
        self.change(|control, position| {
            if control.playing {
                control.playing = false;
                control.start = position;
                control.epoch += 1;
            }
        });
    }

    /// Последняя команда (пуск, стоп, перескок) дошла до звуковой карты: очередь сброшена, и
    /// дальше из неё идёт звук уже с нового места.
    pub fn settled(&self) -> bool {
        let control = self.shared.control.lock().expect("замок плеера");
        self.shared.flush_ack.load(SeqCst) == control.epoch
    }

    pub fn state(&self) -> PlayerState {
        let (frames, playing, stops_at_end, end, looping) = {
            let control = self.shared.control.lock().expect("замок плеера");
            (
                self.position(&control),
                control.playing,
                control.stops_at_end,
                control.project.sound_end(),
                control.looping,
            )
        };
        let position = Time::from_frames(frames, self.rate);
        // звук, который идёт по кругу, сам не кончается, даже если конец повтора — конец проекта
        let round = looping.is_some_and(|(_, to)| frames <= to);
        PlayerState {
            playing,
            position,
            at_end: playing && stops_at_end && !round && position >= end,
            underruns: self.shared.underruns.load(Relaxed),
        }
    }
}

impl Player {
    /// Пики того, что прозвучало с прошлого раза: по каждой дорожке и мастеру наибольшее.
    /// `None` — с прошлого раза в карту не ушло ни одного блока звука.
    pub fn take_levels(&self) -> Option<Levels> {
        let mut heard = self.heard.lock().ok()?;
        let mut sum: Option<Levels> = None;
        while let Ok(levels) = heard.pop() {
            match sum.as_mut() {
                Some(sum) => sum.merge(&levels),
                None => sum = Some(levels),
            }
        }
        sum
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        // сначала закрываем звуковую карту: её обработчик больше не придёт за звуком
        self.output = None;
        if let Ok(mut control) = self.shared.control.lock() {
            control.quit = true;
            // записи закрываются вместе с плеером, даже если обработчик карты его пережил:
            // в Windows открытый файл нельзя ни заменить, ни убрать вместе с папкой
            control.project = Arc::new(Project::default());
            control.bank = SourceBank::default();
        }
        self.shared.wake.notify_all();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

/// Свести блок с кадра `pos`. Если в блок попадает конец повтора, после него звук идёт с начала
/// повтора. Возвращает место после блока и перескок, если он был: номер кадра в блоке, с которого
/// звук идёт с начала повтора, и сам этот кадр проекта.
fn render_round(
    mixer: &mut Mixer,
    project: &Project,
    bank: &SourceBank,
    pos: i64,
    looping: Option<(i64, i64)>,
    out: &mut [f32],
) -> (i64, Option<(usize, i64)>) {
    let frames = (out.len() / 2) as i64;
    match looping {
        Some((from, to)) if pos < to && pos + frames >= to => {
            let head = (to - pos) as usize;
            mixer.render(project, bank, pos, &mut out[..head * 2]);
            mixer.render(project, bank, from, &mut out[head * 2..]);
            (from + frames - head as i64, Some((head, from)))
        }
        _ => {
            mixer.render(project, bank, pos, out);
            (pos + frames, None)
        }
    }
}

/// Поток сведения: держит очередь полной.
fn run(
    shared: Arc<Shared>,
    mut producer: Producer<f32>,
    mut jumps: Producer<(u64, i64)>,
    mut meters: Producer<BlockLevels>,
    rate: u32,
) {
    let mut mixer = Mixer::new(rate);
    mixer.set_metering(true);
    // пуск и перескок повтора не ждут, пока разгонится долгий ревербератор
    mixer.set_quick_start(true);
    let mut block = vec![0.0f32; BLOCK * 2];
    let mut before = vec![0.0f32; BLOCK * 2];
    let fade = fade_frames(rate);
    let mut epoch = 0u64;
    let mut revision = 0u64;
    let mut project = Arc::new(Project::default());
    let mut bank = SourceBank::default();
    // Состояние проекта до правки: первый блок после неё плавно переходит от него к новому.
    let mut previous: Option<(Arc<Project>, SourceBank)> = None;
    let mut playing = false;
    // отрезок повтора читается под замком перед каждым блоком
    let mut looping: Option<(i64, i64)>;
    let mut pos = 0i64;
    // сколько кадров эпохи уже лежит в очереди: по этому счёту обработчик узнаёт место перескока
    let mut produced = 0u64;
    let mut end = 0i64;
    // Эпоха объявлена обработчику, но очередь он ещё не сбросил: класть в неё новый звук рано.
    let mut asked: Option<Instant> = None;
    let mut fade_in = false;
    loop {
        {
            let mut control = shared.control.lock().expect("замок плеера");
            loop {
                if control.quit {
                    return;
                }
                if control.revision != revision {
                    revision = control.revision;
                    let old_project = std::mem::replace(&mut project, control.project.clone());
                    let old_bank = std::mem::replace(&mut bank, control.bank.clone());
                    if playing {
                        // несколько правок между блоками: переход идёт от того, что звучало
                        previous.get_or_insert((old_project, old_bank));
                    }
                    end = project.sound_end().to_frames_ceil(rate);
                }
                if control.epoch != epoch {
                    epoch = control.epoch;
                    playing = control.playing;
                    pos = control.start;
                    produced = 0;
                    previous = None;
                    shared.audible.store(false, Relaxed);
                    shared.origin.store(pos, SeqCst);
                    shared.flush_request.store(epoch, SeqCst);
                    asked = Some(Instant::now());
                }
                if previous.is_none() {
                    // прежних состояний у потока не осталось: их записи закрыты
                    shared.adopted.store(revision, SeqCst);
                }
                if let Some(since) = asked {
                    if shared.flush_ack.load(SeqCst) == epoch {
                        asked = None;
                        fade_in = true;
                        continue;
                    }
                    // карта отвечает за один свой блок; если молчит дольше, спрашиваем реже
                    let pause = if since.elapsed() < Duration::from_millis(500) {
                        1
                    } else {
                        50
                    };
                    control = shared
                        .wake
                        .wait_timeout(control, Duration::from_millis(pause))
                        .expect("замок плеера")
                        .0;
                    continue;
                }
                looping = control.looping;
                // звук, который дойдёт до конца повтора, идёт по кругу и за концом проекта
                let round = looping.is_some_and(|(_, to)| pos < to);
                let active = playing && (round || !(control.stops_at_end && pos >= end));
                shared.audible.store(active, Relaxed);
                if !active {
                    // делать нечего до следующей команды
                    control = shared.wake.wait(control).expect("замок плеера");
                } else if producer.slots() >= BLOCK * 2 && jumps.slots() > 0 {
                    break;
                } else {
                    // очередь полна: ждём, пока карта заберёт блок
                    control = shared
                        .wake
                        .wait_timeout(control, Duration::from_millis(4))
                        .expect("замок плеера")
                        .0;
                }
            }
        }
        // прежнее состояние доигрывает копия сведения: память эффектов нового звука не сбивается
        let mut old_mixer = (previous.is_some() && !fade_in).then(|| mixer.clone());
        if let (Some(_), Some((old_project, old_bank))) = (&old_mixer, &previous) {
            mixer.after_edit(old_project.clone(), old_bank.clone(), fade);
        }
        let (after, jump) = render_round(&mut mixer, &project, &bank, pos, looping, &mut block);
        let levels = mixer.take_levels();
        if let Some((old_project, old_bank)) = previous.take() {
            if let Some(old_mixer) = old_mixer.as_mut() {
                render_round(old_mixer, &old_project, &old_bank, pos, looping, &mut before);
                // там, где правка звук не изменила, блок остаётся прежним до бита
                crossfade(&mut block, &before, fade);
            }
        }
        if fade_in {
            for (k, frame) in block.chunks_exact_mut(2).take(fade).enumerate() {
                let g = k as f32 / fade as f32;
                frame[0] *= g;
                frame[1] *= g;
            }
            fade_in = false;
        }
        // перескок раньше звука: обработчик узнаёт о нём до того, как забирает этот блок. Место в
        // обеих очередях проверено выше, а забирает из них только обработчик: запись не откажет
        if let Some((at, to)) = jump {
            let _ = jumps.push((produced + at as u64, to));
        }
        let _ = producer.push_entire_slice(&block);
        produced += BLOCK as u64;
        // пики блока ждут, пока карта получит его целиком; очередь пиков длиннее очереди звука,
        // а если всё же полна, индикатор пропустит один блок
        let _ = meters.push(BlockLevels {
            end: produced,
            levels,
        });
        pos = after;
    }
}

/// Обработчик звуковой карты: забирает готовый звук из очереди.
pub struct AudioCallback {
    rate: u32,
    consumer: Consumer<f32>,
    /// Перескоки повтора: сколько кадров эпохи пройдёт до перескока и на какой кадр проекта.
    jumps: Consumer<(u64, i64)>,
    /// Пики блоков, которые лежат в очереди звука.
    meters: Consumer<BlockLevels>,
    /// Пики того, что карта уже получила: их забирает экран.
    heard: Producer<Levels>,
    /// Сколько кадров эпохи забрано из очереди.
    consumed: u64,
    shared: Arc<Shared>,
    /// Кадр проекта, который пойдёт в карту следующим.
    next: i64,
    /// Последний отданный кадр: от него звук сводится к нулю, когда очередь сброшена или пуста.
    last: [f32; 2],
    /// В текущей эпохе звук из очереди уже шёл: с этого момента пустая очередь значит провал.
    started: bool,
    /// Прошлый блок пришёл из очереди: место воспроизведения нужно обновлять.
    moving: bool,
}

impl AudioCallback {
    /// Заполнить блок звуковой карты. `out` — кадры подряд по `channels` сэмплов. Стерео идёт в
    /// первые два канала, остальные молчат; в моно идёт полусумма. Возвращает, сколько кадров
    /// пришло из очереди; остаток блока заполнен тишиной.
    pub fn fill(&mut self, out: &mut [f32], channels: usize) -> usize {
        self.fill_heard_at(out, channels, clock::now())
    }

    /// То же, когда известно, в какой момент (по общим часам звука) станет слышен первый кадр
    /// блока: карта держит у себя звук ещё несколько миллисекунд.
    pub fn fill_heard_at(&mut self, out: &mut [f32], channels: usize, heard_at: u64) -> usize {
        let channels = channels.max(1);
        let frames = out.len() / channels;
        let request = self.shared.flush_request.load(SeqCst);
        if request != self.shared.flush_ack.load(SeqCst) {
            let queued = self.consumer.slots();
            if let Ok(chunk) = self.consumer.read_chunk(queued) {
                chunk.commit_all();
            }
            // перескоки и пики сброшенного звука: поток сведения кладёт новые только после
            // подтверждения
            while self.jumps.pop().is_ok() {}
            while self.meters.pop().is_ok() {}
            self.consumed = 0;
            self.next = self.shared.origin.load(SeqCst);
            self.started = false;
            self.moving = false;
            // сначала место, потом подтверждение: кто увидел подтверждение, видит и новое место
            self.shared.clock.publish(Played {
                frame: self.next,
                ..Played::default()
            });
            self.shared.flush_ack.store(request, SeqCst);
            self.ramp_down(out, channels);
            return 0;
        }
        let wanted = (self.consumer.slots() / 2).min(frames);
        let mut ready = 0;
        if wanted > 0 {
            if let Ok(chunk) = self.consumer.read_chunk(wanted * 2) {
                let (head, tail) = chunk.as_slices();
                let mut samples = head.iter().chain(tail.iter()).copied();
                let mut last = self.last;
                for frame in out[..wanted * channels].chunks_exact_mut(channels) {
                    let l = samples.next().unwrap_or(0.0);
                    let r = samples.next().unwrap_or(0.0);
                    put(frame, l, r);
                    last = [l, r];
                }
                self.last = last;
                chunk.commit_all();
                ready = wanted;
            }
        }
        // перескок повтора ровно на начале блока: блок звучит уже с начала повтора
        while let Ok(&(at, to)) = self.jumps.peek() {
            if at > self.consumed {
                break;
            }
            self.next = to + (self.consumed - at) as i64;
            let _ = self.jumps.pop();
        }
        let start = self.next;
        // место идёт от начала блока до перескока внутри него, если он есть
        let mut steady = ready;
        let (mut mark, mut mark_frame) = (self.consumed, self.next);
        while let Ok(&(at, to)) = self.jumps.peek() {
            if at >= self.consumed + ready as u64 {
                break;
            }
            if steady == ready {
                steady = (at - self.consumed) as usize;
            }
            (mark, mark_frame) = (at, to);
            let _ = self.jumps.pop();
        }
        if ready > 0 || self.moving {
            self.shared.clock.publish(Played {
                frame: start,
                len: steady as u64,
                stamp: self.shared.nanos(),
                heard_at,
            });
            self.moving = ready > 0;
        }
        if ready > 0 && self.consumed <= opening_frames(self.rate) {
            let start = heard_at.saturating_sub(clock::frames_nanos(self.consumed, self.rate));
            self.shared.heard_at.store(start.max(1), SeqCst);
            self.shared.heard_epoch.store(request, SeqCst);
        }
        self.consumed += ready as u64;
        self.next = mark_frame + (self.consumed - mark) as i64;
        self.started |= ready > 0;
        // блоки, которые карта получила целиком: их пики — то, что звучит сейчас. Экран, который
        // не успевает забирать, пропускает пики, а карта не ждёт
        while let Ok(block) = self.meters.peek() {
            if block.end > self.consumed {
                break;
            }
            let levels = block.levels;
            let _ = self.meters.pop();
            let _ = self.heard.push(levels);
        }
        if ready < frames {
            if self.started && self.shared.audible.load(Relaxed) {
                self.shared.underruns.fetch_add(1, Relaxed);
            }
            self.ramp_down(&mut out[ready * channels..], channels);
        }
        ready
    }

    /// Сколько кадров лежит в очереди наготове.
    pub fn queued(&self) -> usize {
        self.consumer.slots() / 2
    }

    /// Свести звук от последнего отданного кадра к тишине.
    fn ramp_down(&mut self, out: &mut [f32], channels: usize) {
        let [l, r] = self.last;
        if l == 0.0 && r == 0.0 {
            out.fill(0.0);
            return;
        }
        let frames = out.len() / channels;
        let ramp = frames.min(RAMP_FRAMES);
        for (k, frame) in out.chunks_exact_mut(channels).enumerate() {
            if k < ramp {
                let g = 1.0 - (k + 1) as f32 / ramp as f32;
                put(frame, l * g, r * g);
            } else {
                frame.fill(0.0);
            }
        }
        if frames > 0 {
            self.last = [0.0; 2];
        }
    }
}

#[inline]
fn put(frame: &mut [f32], l: f32, r: f32) {
    match frame.len() {
        0 => {}
        1 => frame[0] = (l + r) * 0.5,
        _ => {
            frame[0] = l;
            frame[1] = r;
            frame[2..].fill(0.0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn position_runs_ahead_inside_the_block_only() {
        // блок в 480 кадров на 48 кГц звучит 10 мс
        assert_eq!(ahead(480, 0, 48_000), 0);
        assert_eq!(ahead(480, 5_000_000, 48_000), 240);
        assert_eq!(ahead(480, 10_000_000, 48_000), 480);
        assert_eq!(ahead(480, 3_600_000_000_000, 48_000), 480);
        // карта получала тишину: место стоит
        assert_eq!(ahead(0, 5_000_000, 48_000), 0);
    }

    #[test]
    fn queue_and_fades_fit_any_rate() {
        for rate in [8_000u32, 44_100, 48_000, 96_000, 192_000, 384_000] {
            assert!(ring_frames(rate) >= BLOCK * 2, "частота {rate}");
            assert!((1..=BLOCK).contains(&fade_frames(rate)), "частота {rate}");
        }
        assert_eq!(fade_frames(48_000), 240);
        assert_eq!(ring_frames(48_000), 7200);
    }
}
