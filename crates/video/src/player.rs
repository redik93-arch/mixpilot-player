//! Ход видео за часами. Поток расшифровки держит несколько кадров впереди часов; окно в каждом
//! своём кадре берёт самый свежий кадр видео, которому пора на экран. Часы ушли назад или далеко
//! вперёд — источник перематывается, небольшой шаг вперёд поток догоняет сам. После перемотки на
//! экране сразу нужный кадр, без кадров от ключевого до него.

use crate::{Frame, Source};
use std::collections::VecDeque;
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// Сколько кадров держать расшифрованными впереди часов.
const QUEUE: usize = 6;
/// На сколько вперёд часов расшифровывать, с.
const LOOKAHEAD: f64 = 0.3;
/// Кадр, которому до экрана меньше этого, уже пора показывать: часы и время кадров — числа с
/// плавающей точкой, с.
const EARLY: f64 = 0.0005;
/// Пока видео идёт, показанный кадр впереди часов больше чем на столько — часы ушли назад,
/// перемотка, с. Меньший шаг назад — это часы звука чуть поправились, а не перемотка. На паузе
/// на экране ровно кадр часов.
const BACK: f64 = 0.1;
/// Часы впереди расшифрованного больше чем на столько — перемотка вместо догонялок, с.
const JUMP: f64 = 1.0;
/// Не чаще одной перемотки за столько.
const SEEK_GAP: Duration = Duration::from_millis(300);
/// После перемотки кадры от ключевого до нужного часам не показываются, пока поток догоняет часы
/// быстрее этого: на экране остаётся прежний кадр, потом сразу нужный.
const HOLD: Duration = Duration::from_millis(400);

/// Что с видео.
#[derive(Debug, Clone, PartialEq)]
pub enum State {
    /// Видео открывается.
    Opening,
    /// Открыто: размер кадра и длина видео, если она известна.
    Ready { size: (u32, u32), duration: Option<f64> },
    /// Не открылось или сломалось, и почему.
    Failed(String),
}

struct Inner {
    // окно → поток
    /// Где часы видео сейчас, с.
    target: f64,
    seek_to: Option<f64>,
    stop: bool,
    // поток → окно
    state: State,
    /// Расшифрованные кадры, которые ещё не показаны, по порядку.
    queue: VecDeque<Frame>,
    /// Перемотка заказана и ещё не дала ни кадра.
    seeking: bool,
    /// Источник дошёл до конца видео.
    ended: bool,
}

struct Shared {
    inner: Mutex<Inner>,
    wake: Condvar,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

/// Видео, которое идёт за часами. Источник открывается и живёт в своём потоке.
pub struct Player {
    shared: Arc<Shared>,
    /// Время показанного кадра.
    shown: Option<f64>,
    /// Куда перемотали в последний раз.
    sought: Option<f64>,
    last_seek: Option<Instant>,
    /// Перемотка нужна, но ждёт своей очереди (см. [`SEEK_GAP`]).
    deferred: bool,
}

enum Job {
    Seek(f64),
    Next,
}

impl Player {
    /// Открыть видео в своём потоке. `wake` будит окно: кадр готов, видео открылось или
    /// сломалось.
    pub fn start<F>(open: F, wake: Arc<dyn Fn() + Send + Sync>) -> Player
    where
        F: FnOnce() -> Result<Box<dyn Source>, String> + Send + 'static,
    {
        let shared = Arc::new(Shared {
            inner: Mutex::new(Inner {
                target: 0.0,
                seek_to: None,
                stop: false,
                state: State::Opening,
                queue: VecDeque::new(),
                seeking: false,
                ended: false,
            }),
            wake: Condvar::new(),
        });
        let thread = {
            let shared = shared.clone();
            std::thread::Builder::new()
                .name("видео урока".into())
                .spawn(move || run(&shared, open, &*wake))
        };
        if thread.is_err() {
            shared.lock().state = State::Failed("поток видео не запустился".into());
        }
        Player {
            shared,
            shown: None,
            sought: None,
            last_seek: None,
            deferred: false,
        }
    }

    pub fn state(&self) -> State {
        self.shared.lock().state.clone()
    }

    /// Время показанного кадра.
    pub fn shown(&self) -> Option<f64> {
        self.shown
    }

    /// Часы видео стоят на `t`, видео идёт или стоит на паузе. Возвращает кадр, который пора
    /// показать вместо прежнего, если такой есть; заказывает перемотку, если часы прыгнули. До
    /// начала видео на экране первый кадр, после конца — последний.
    pub fn update(&mut self, t: f64, playing: bool) -> Option<Frame> {
        let now = Instant::now();
        let mut inner = self.shared.lock();
        let t = match inner.state {
            State::Ready {
                duration: Some(duration),
                ..
            } if t >= duration => (duration - 0.001).max(0.0),
            _ => t.max(0.0),
        };
        inner.target = t;
        let mut fresh = None;
        while inner.queue.front().is_some_and(|f| f.time <= t + EARLY) {
            fresh = inner.queue.pop_front();
        }
        // после перемотки источник может начать чуть позже часов: лучше этот кадр, чем прежний
        if fresh.is_none() && self.shown.is_none() && inner.queue.front().is_some_and(|f| f.time <= t + BACK)
        {
            fresh = inner.queue.pop_front();
        }
        if let Some(frame) = &fresh {
            self.shown = Some(frame.time);
        }
        let ready = matches!(inner.state, State::Ready { .. });
        let slack = if playing { BACK } else { EARLY };
        // часы ушли назад: на экране или первым в очереди — кадр из будущего
        let ahead = match self.shown {
            Some(shown) => shown > t + slack,
            None => inner.queue.front().is_some_and(|f| f.time > t + slack),
        };
        // туда уже перематывали, а кадры начинаются позже: перематывать снова незачем
        let there = self.sought.is_some_and(|s| (s - t).abs() <= slack);
        // часы ушли далеко вперёд того, что расшифровано (сначала поток читает с начала видео)
        let newest = inner
            .queue
            .back()
            .map(|f| f.time)
            .or(self.shown)
            .unwrap_or(self.sought.unwrap_or(0.0));
        let behind = t - newest > JUMP && !inner.ended;
        let calm = self.last_seek.is_none_or(|at| now - at >= SEEK_GAP);
        let wanted = ready && !inner.seeking && ((ahead && !there) || behind);
        self.deferred = wanted && !calm;
        if wanted && calm {
            inner.seek_to = Some(t);
            inner.queue.clear();
            inner.seeking = true;
            inner.ended = false;
            self.shown = None;
            self.sought = Some(t);
            self.last_seek = Some(now);
        }
        drop(inner);
        self.shared.wake.notify_one();
        fresh
    }

    /// Через сколько пора следующему кадру, если он уже расшифрован.
    pub fn next_in(&self) -> Option<Duration> {
        let inner = self.shared.lock();
        let next = inner.queue.front()?.time - inner.target;
        Some(Duration::from_secs_f64(next.max(0.0)))
    }

    /// Через сколько снова спросить кадр, даже если часы стоят: перемотка нужна, но ждёт своей
    /// очереди. Поток в это время спит, и разбудить окно некому.
    pub fn retry_in(&self) -> Option<Duration> {
        if !self.deferred {
            return None;
        }
        let since = self.last_seek.map_or(SEEK_GAP, |at| at.elapsed());
        Some(SEEK_GAP.saturating_sub(since))
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        // поток не ждём: он может сидеть в чтении файла; закончит сам, как только выйдет из него
        self.shared.lock().stop = true;
        self.shared.wake.notify_one();
    }
}

fn run<F>(shared: &Shared, open: F, wake: &(dyn Fn() + Send + Sync))
where
    F: FnOnce() -> Result<Box<dyn Source>, String>,
{
    let mut source = match open() {
        Ok(source) => source,
        Err(why) => {
            shared.lock().state = State::Failed(why);
            wake();
            return;
        }
    };
    shared.lock().state = State::Ready {
        size: source.size(),
        duration: source.duration(),
    };
    wake();
    // кадр, которому уже пора, пока поток после перемотки догоняет часы: покажется только
    // последний такой
    let mut held: Option<Frame> = None;
    let mut sought_at = Instant::now();
    loop {
        let job = {
            let mut inner = shared.lock();
            loop {
                if inner.stop {
                    return;
                }
                if let Some(t) = inner.seek_to.take() {
                    break Job::Seek(t);
                }
                let room = inner.queue.len() < QUEUE;
                let wanted = inner
                    .queue
                    .back()
                    .is_none_or(|f| f.time < inner.target + LOOKAHEAD);
                if !inner.ended && room && wanted {
                    break Job::Next;
                }
                inner = shared
                    .wake
                    .wait_timeout(inner, Duration::from_millis(50))
                    .unwrap_or_else(|poisoned| poisoned.into_inner())
                    .0;
            }
        };
        let broken = match job {
            Job::Seek(t) => {
                held = None;
                sought_at = Instant::now();
                source.seek(t).err()
            }
            Job::Next => {
                let next = source.next();
                let mut inner = shared.lock();
                // пока кадр расшифровывался, заказали перемотку: кадр уже не нужен
                if inner.seek_to.is_some() || inner.stop {
                    continue;
                }
                match next {
                    Ok(Some(frame)) => {
                        let due = frame.time <= inner.target + EARLY;
                        if due && inner.seeking && sought_at.elapsed() < HOLD {
                            held = Some(frame);
                            continue;
                        }
                        if due {
                            // кадры старше этого показывать уже поздно
                            inner.queue.clear();
                            held = None;
                        }
                        if let State::Ready { size, .. } = &mut inner.state {
                            *size = (frame.width, frame.height);
                        }
                        inner.queue.extend(held.take());
                        inner.queue.push_back(frame);
                        let first = std::mem::take(&mut inner.seeking);
                        drop(inner);
                        if due || first {
                            wake();
                        }
                        None
                    }
                    Ok(None) => {
                        inner.queue.extend(held.take());
                        inner.ended = true;
                        inner.seeking = false;
                        drop(inner);
                        wake();
                        None
                    }
                    Err(why) => Some(why),
                }
            }
        };
        if let Some(why) = broken {
            let mut inner = shared.lock();
            inner.state = State::Failed(why);
            inner.queue.clear();
            drop(inner);
            wake();
            return;
        }
    }
}
