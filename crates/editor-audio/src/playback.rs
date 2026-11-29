//! Воспроизведение проекта.
//!
//! Звук считает отдельный поток: он читает записи с диска, сводит проект и складывает готовое
//! стерео в очередь на шестую долю секунды вперёд. Обработчик звуковой карты только забирает из
//! очереди: в нём нет чтения диска, выделения памяти и ожиданий, поэтому занятый диск не даёт
//! щелчков.
//!
//! Пуск, стоп и перемотка начинают новую «эпоху»: очередь сбрасывается, звук считается с нового
//! места. Чтобы на стыке не щёлкало, старый звук сводится к нулю за несколько миллисекунд, а
//! новый так же плавно нарастает.
//!
//! Правка проекта звук не прерывает: следующий блок считается уже по новому проекту, а на стыке
//! прежнее состояние плавно переходит в новое. Слышно правку через то время, на которое очередь
//! заполнена вперёд.

use crate::mix::{Mixer, SourceBank};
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

/// Сколько кадров лежит в очереди наготове: 150 мс звука.
fn ring_frames(rate: u32) -> usize {
    (rate as usize * 3 / 20).max(BLOCK * 2)
}

/// Длина плавного перехода на стыках: 5 мс.
fn fade_frames(rate: u32) -> usize {
    (rate as usize / 200).clamp(1, BLOCK)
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
}

impl Clock {
    fn publish(&self, frame: i64, len: u64, stamp: u64) {
        self.seq.fetch_add(1, SeqCst);
        self.frame.store(frame, SeqCst);
        self.len.store(len, SeqCst);
        self.stamp.store(stamp, SeqCst);
        self.seq.fetch_add(1, SeqCst);
    }

    fn read(&self) -> (i64, u64, u64) {
        loop {
            let before = self.seq.load(SeqCst);
            if before & 1 == 0 {
                let value = (
                    self.frame.load(SeqCst),
                    self.len.load(SeqCst),
                    self.stamp.load(SeqCst),
                );
                if self.seq.load(SeqCst) == before {
                    return value;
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

pub struct Player {
    shared: Arc<Shared>,
    rate: u32,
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
        let shared = Arc::new(Shared {
            control: Mutex::new(Control {
                project: Arc::new(Project::default()),
                bank: SourceBank::default(),
                revision: 0,
                playing: false,
                start: 0,
                stops_at_end: false,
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
            },
            audible: AtomicBool::new(false),
            underruns: AtomicU64::new(0),
            born: Instant::now(),
        });
        let worker_shared = shared.clone();
        let worker = std::thread::Builder::new()
            .name("mixpilot-editor-mix".into())
            .spawn(move || run(worker_shared, producer, rate))
            .expect("поток сведения запускается");
        let callback = AudioCallback {
            consumer,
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
        let (frame, len, stamp) = self.shared.clock.read();
        frame + ahead(len, self.shared.nanos().saturating_sub(stamp), self.rate) as i64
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
        let start = from.to_frames_round(self.rate);
        self.change(|control, _| {
            control.playing = true;
            control.start = start;
            control.stops_at_end = from < control.project.end();
            control.epoch += 1;
        });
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
        let (frames, playing, stops_at_end, end) = {
            let control = self.shared.control.lock().expect("замок плеера");
            (
                self.position(&control),
                control.playing,
                control.stops_at_end,
                control.project.end(),
            )
        };
        let position = Time::from_frames(frames, self.rate);
        PlayerState {
            playing,
            position,
            at_end: playing && stops_at_end && position >= end,
            underruns: self.shared.underruns.load(Relaxed),
        }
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

/// Поток сведения: держит очередь полной.
fn run(shared: Arc<Shared>, mut producer: Producer<f32>, rate: u32) {
    let mut mixer = Mixer::new(rate);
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
    let mut stops_at_end = false;
    let mut pos = 0i64;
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
                    end = project.end().to_frames_ceil(rate);
                }
                if control.epoch != epoch {
                    epoch = control.epoch;
                    playing = control.playing;
                    stops_at_end = control.stops_at_end;
                    pos = control.start;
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
                let active = playing && !(stops_at_end && pos >= end);
                shared.audible.store(active, Relaxed);
                if !active {
                    // делать нечего до следующей команды
                    control = shared.wake.wait(control).expect("замок плеера");
                } else if producer.slots() >= BLOCK * 2 {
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
        mixer.render(&project, &bank, pos, &mut block);
        if let Some((old_project, old_bank)) = previous.take() {
            if !fade_in {
                mixer.render(&old_project, &old_bank, pos, &mut before);
                for (k, (new, old)) in block
                    .chunks_exact_mut(2)
                    .zip(before.chunks_exact(2))
                    .take(fade)
                    .enumerate()
                {
                    // там, где правка звук не изменила, разность равна нулю и блок остаётся прежним
                    let g = (k + 1) as f32 / fade as f32;
                    new[0] = old[0] + (new[0] - old[0]) * g;
                    new[1] = old[1] + (new[1] - old[1]) * g;
                }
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
        // место в очереди проверено выше, а забирает из неё только обработчик: запись не откажет
        let _ = producer.push_entire_slice(&block);
        pos += BLOCK as i64;
    }
}

/// Обработчик звуковой карты: забирает готовый звук из очереди.
pub struct AudioCallback {
    consumer: Consumer<f32>,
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
        let channels = channels.max(1);
        let frames = out.len() / channels;
        let request = self.shared.flush_request.load(SeqCst);
        if request != self.shared.flush_ack.load(SeqCst) {
            let queued = self.consumer.slots();
            if let Ok(chunk) = self.consumer.read_chunk(queued) {
                chunk.commit_all();
            }
            self.next = self.shared.origin.load(SeqCst);
            self.started = false;
            self.moving = false;
            // сначала место, потом подтверждение: кто увидел подтверждение, видит и новое место
            self.shared.clock.publish(self.next, 0, 0);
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
        if ready > 0 || self.moving {
            self.shared
                .clock
                .publish(self.next, ready as u64, self.shared.nanos());
            self.moving = ready > 0;
        }
        self.next += ready as i64;
        if ready > 0 {
            self.started = true;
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
