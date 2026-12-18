//! Звуковое ядро: раскладывает дорожки песни по выходам звуковой карты.
//!
//! `Engine` живёт в звуковом потоке драйвера, поэтому в `render` нет ни ожиданий, ни выделения
//! памяти, ни обращений к диску. Команды приходят через очередь без блокировок, состояние
//! (позиция, идёт ли воспроизведение) наружу отдаётся атомарными числами.
//!
//! Все дорожки берутся из памяти по одному и тому же счётчику кадров, поэтому между собой они
//! синхронны с точностью до сэмпла. Пуск, стоп, перемотка и край петли идут через короткое
//! затухание, чтобы не было щелчков; при гейне 0 дБ и установившемся воспроизведении сэмплы
//! уходят в драйвер без изменений.

use crate::song::{Song, MAX_TRACKS};
use rtrb::{Consumer, Producer, RingBuffer};
use std::sync::atomic::{AtomicU64, Ordering::SeqCst};
use std::sync::Arc;

/// Самый большой кусок, который сводится за один проход (кадров).
pub const MAX_BLOCK: usize = 4096;
/// Затухание при пуске, стопе, перемотке и на краю петли.
pub const FADE_SECONDS: f64 = 0.005;
/// За сколько гейн дорожки доходит до нового значения.
pub const GAIN_RAMP_SECONDS: f64 = 0.020;

const NO_OUT: usize = usize::MAX;

/// Команды звуковому потоку. Время и позиции — в кадрах.
#[derive(Debug)]
pub enum Command {
    /// Новая песня: позиция 0, стоп, гейны из песни, петли нет. Если прежняя песня звучит,
    /// она сначала затухает; команды, отправленные после этой, ждут и относятся уже к новой.
    SetSong(Arc<Song>),
    Play,
    /// Остановиться на месте (позиция сохраняется).
    Stop,
    Seek(u64),
    /// Гейн дорожки, линейный множитель.
    SetGain {
        track: usize,
        gain: f32,
    },
    /// Петля `[начало, конец)`. `None` — без петли.
    SetLoop(Option<(u64, u64)>),
    /// Останавливаться ли в конце песни (по умолчанию да).
    SetStopAtEnd(bool),
    /// Тестовый тон в один выход, независимо от песни. `out: None` выключает.
    Tone {
        out: Option<usize>,
        freq: f32,
        gain: f32,
    },
}

/// Состояние, которое звуковой поток публикует после каждого блока.
#[derive(Debug, Default)]
pub struct Shared {
    seq: AtomicU64,
    pos: AtomicU64,
    playback_ns: AtomicU64,
    flags: AtomicU64,
    rendered: AtomicU64,
    commands: AtomicU64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Snapshot {
    /// Позиция в песне сразу после последнего отданного блока, кадры.
    pub pos: u64,
    pub playing: bool,
    /// Песня доиграла до конца и остановилась.
    pub ended: bool,
    /// Порядковый номер песни: растёт с каждой `SetSong`, дошедшей до звукового потока.
    pub song_serial: u32,
    /// Момент, когда кадр `pos` дойдёт до выхода звуковой карты (часы бэкенда, наносекунды).
    pub playback_ns: u64,
    /// Сколько всего кадров отдано драйверу с запуска.
    pub rendered: u64,
    /// Сколько команд звуковой поток уже принял (сравнивается с `Controller::sent`).
    pub commands: u64,
    /// Идёт затухание перед стопом, перемоткой или сменой песни: состояние вот-вот изменится.
    pub busy: bool,
}

impl Shared {
    /// Согласованный снимок: пишет только звуковой поток, читатель перечитывает, если попал
    /// на середину записи.
    pub fn snapshot(&self) -> Snapshot {
        loop {
            let before = self.seq.load(SeqCst);
            if before & 1 == 1 {
                std::hint::spin_loop();
                continue;
            }
            let pos = self.pos.load(SeqCst);
            let playback_ns = self.playback_ns.load(SeqCst);
            let flags = self.flags.load(SeqCst);
            let rendered = self.rendered.load(SeqCst);
            let commands = self.commands.load(SeqCst);
            if self.seq.load(SeqCst) == before {
                return Snapshot {
                    pos,
                    playing: flags & 1 != 0,
                    ended: flags & 2 != 0,
                    song_serial: (flags >> 32) as u32,
                    playback_ns,
                    rendered,
                    commands,
                    busy: flags & 4 != 0,
                };
            }
        }
    }
}

/// Плавный переход значения за заданное число кадров. После перехода значение в точности
/// равно цели: при гейне 1.0 сэмплы не меняются.
#[derive(Debug, Clone, Copy)]
struct Ramp {
    cur: f32,
    target: f32,
    step: f32,
    left: u32,
}

impl Ramp {
    fn fixed(value: f32) -> Ramp {
        Ramp {
            cur: value,
            target: value,
            step: 0.0,
            left: 0,
        }
    }

    fn set(&mut self, target: f32, frames: u32) {
        self.target = target;
        if frames == 0 || target == self.cur {
            self.cur = target;
            self.left = 0;
        } else {
            self.step = (target - self.cur) / frames as f32;
            self.left = frames;
        }
    }

    #[inline]
    fn next(&mut self) -> f32 {
        if self.left > 0 {
            self.left -= 1;
            if self.left == 0 {
                self.cur = self.target;
            } else {
                self.cur += self.step;
            }
        }
        self.cur
    }

    fn advance(&mut self, frames: usize) {
        if self.left as usize <= frames {
            self.cur = self.target;
            self.left = 0;
        } else {
            self.cur += self.step * frames as f32;
            self.left -= frames as u32;
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Pending {
    None,
    Stop,
    /// Остановиться и встать на позицию.
    StopAt(u64),
    /// Перемотка на ходу: затухли, прыгнули, играем дальше.
    Seek(u64),
    /// Смена песни на ходу: затухли и поставили песню из `next_song`.
    Swap,
}

#[derive(Debug)]
struct Tone {
    out: usize,
    freq: f32,
    amp: f32,
    want_out: usize,
    want_freq: f32,
    want_amp: f32,
    phase: f32,
    gain: f32,
}

pub struct Engine {
    outs: usize,
    rate: f32,
    fade_frames: u32,
    gain_frames: u32,
    fade_step: f32,
    song: Option<Arc<Song>>,
    /// Песня, которая ждёт, пока затихнет прежняя.
    next_song: Option<Arc<Song>>,
    /// Заменённая песня: уходит управляющему потоку в конце блока.
    retired: Option<Arc<Song>>,
    serial: u32,
    gains: Vec<Ramp>,
    pos: u64,
    playing: bool,
    ended: bool,
    fade: f32,
    pending: Pending,
    loop_region: Option<(u64, u64)>,
    stop_at_end: bool,
    tone: Tone,
    env: Vec<f32>,
    gain_buf: Vec<f32>,
    rendered: u64,
    commands_done: u64,
    commands: Consumer<Command>,
    trash: Producer<Arc<Song>>,
    shared: Arc<Shared>,
}

/// Сторона управления: живёт в обычном потоке.
pub struct Controller {
    commands: Producer<Command>,
    trash: Consumer<Arc<Song>>,
    shared: Arc<Shared>,
    sent: u64,
}

impl Controller {
    /// Отправить команду звуковому потоку. `Err` — очередь полна (звуковой поток не забирает
    /// команды: драйвер остановлен).
    pub fn send(&mut self, command: Command) -> Result<(), Command> {
        self.commands
            .push(command)
            .map_err(|rtrb::PushError::Full(c)| c)?;
        self.sent += 1;
        Ok(())
    }

    /// Сколько команд отправлено. Когда `Snapshot::commands` дошёл до этого числа и `busy` снят,
    /// снимок уже учитывает все команды.
    pub fn sent(&self) -> u64 {
        self.sent
    }

    /// Освободить песни, которые звуковой поток заменил. Память освобождается здесь, а не в
    /// звуковом потоке. Возвращает, сколько песен освобождено.
    pub fn collect_garbage(&mut self) -> usize {
        let mut count = 0;
        while self.trash.pop().is_ok() {
            count += 1;
        }
        count
    }

    pub fn snapshot(&self) -> Snapshot {
        self.shared.snapshot()
    }

    pub fn shared(&self) -> Arc<Shared> {
        self.shared.clone()
    }
}

/// Создать ядро для звуковой карты с `outs` выходами и частотой `sample_rate`.
pub fn new_engine(sample_rate: u32, outs: usize) -> (Engine, Controller) {
    let (command_tx, command_rx) = RingBuffer::new(256);
    let (trash_tx, trash_rx) = RingBuffer::new(16);
    let shared = Arc::new(Shared::default());
    let fade_frames = ((sample_rate as f64 * FADE_SECONDS).round() as u32).max(1);
    let engine = Engine {
        outs: outs.max(1),
        rate: sample_rate as f32,
        fade_frames,
        gain_frames: ((sample_rate as f64 * GAIN_RAMP_SECONDS).round() as u32).max(1),
        fade_step: 1.0 / fade_frames as f32,
        song: None,
        next_song: None,
        retired: None,
        serial: 0,
        gains: Vec::with_capacity(MAX_TRACKS),
        pos: 0,
        playing: false,
        ended: false,
        fade: 0.0,
        pending: Pending::None,
        loop_region: None,
        stop_at_end: true,
        tone: Tone {
            out: NO_OUT,
            freq: 1000.0,
            amp: 0.0,
            want_out: NO_OUT,
            want_freq: 1000.0,
            want_amp: 0.0,
            phase: 0.0,
            gain: 0.0,
        },
        env: vec![0.0; MAX_BLOCK],
        gain_buf: vec![0.0; MAX_BLOCK],
        rendered: 0,
        commands_done: 0,
        commands: command_rx,
        trash: trash_tx,
        shared: shared.clone(),
    };
    let controller = Controller {
        commands: command_tx,
        trash: trash_rx,
        shared,
        sent: 0,
    };
    (engine, controller)
}

impl Engine {
    pub fn outs(&self) -> usize {
        self.outs
    }

    pub fn sample_rate(&self) -> u32 {
        self.rate as u32
    }

    /// Песня звучит: играет или ещё затухает после стопа.
    pub fn audible(&self) -> bool {
        self.playing || self.fade > 0.0
    }

    /// Отметить выходы, куда назначены дорожки текущей песни. Для пульта домашнего режима: в
    /// канал без дорожки звук не идёт вовсе, как в браузере, где у такого канала нет источника.
    pub fn fill_routes(&self, routed: &mut [bool]) {
        routed.fill(false);
        if let Some(song) = &self.song {
            for track in song.tracks.iter().take(MAX_TRACKS) {
                if let Some(r) = routed.get_mut(track.out) {
                    *r = true;
                }
            }
        }
    }

    /// Выходы, в которые идёт тестовый тон (пока он переходит в другой выход — оба).
    pub fn tone_outs(&self) -> [Option<usize>; 2] {
        [self.tone.out, self.tone.want_out].map(|out| (out != NO_OUT).then_some(out))
    }

    /// Поставить песню: позиция 0, стоп, гейны из песни, петли нет.
    fn install(&mut self, song: Arc<Song>) {
        self.gains.clear();
        self.gains
            .extend(song.tracks.iter().take(MAX_TRACKS).map(|t| Ramp::fixed(t.gain)));
        let old = self.song.replace(song);
        self.retire(old);
        self.serial = self.serial.wrapping_add(1);
        self.pos = 0;
        self.playing = false;
        self.ended = false;
        self.fade = 0.0;
        self.pending = Pending::None;
        self.loop_region = None;
    }

    /// Освобождать сотни мегабайт в звуковом потоке нельзя: заменённая песня уходит управляющему
    /// потоку. Сразу в очередь её класть рано: пока идёт блок, на неё ещё есть ссылка отсюда, и
    /// последней должна остаться не она.
    fn retire(&mut self, old: Option<Arc<Song>>) {
        if let Some(old) = old {
            if let Some(stuck) = self.retired.replace(old) {
                let _ = self.trash.push(stuck);
            }
        }
    }

    fn flush_retired(&mut self) {
        if let Some(old) = self.retired.take() {
            if let Err(rtrb::PushError::Full(old)) = self.trash.push(old) {
                self.retired = Some(old); // управляющий поток не забирает: попробуем в следующем блоке
            }
        }
    }

    fn drain_commands(&mut self) {
        // пока прежняя песня затухает перед сменой, остальные команды ждут: они уже для новой
        while self.pending != Pending::Swap {
            let Ok(command) = self.commands.pop() else { break };
            self.commands_done += 1;
            match command {
                Command::SetSong(song) => {
                    if self.audible() {
                        let skipped = self.next_song.replace(song);
                        self.retire(skipped);
                        self.pending = Pending::Swap;
                    } else {
                        self.install(song);
                    }
                }
                Command::Play => {
                    if self.song.is_some() {
                        self.playing = true;
                        self.ended = false;
                        self.pending = match self.pending {
                            Pending::Stop => Pending::None,
                            Pending::StopAt(p) => Pending::Seek(p),
                            other => other,
                        };
                    }
                }
                Command::Stop => {
                    if self.playing {
                        self.pending = match self.pending {
                            Pending::Seek(p) | Pending::StopAt(p) => Pending::StopAt(p),
                            _ => Pending::Stop,
                        };
                    }
                }
                Command::Seek(position) => {
                    self.ended = false;
                    if self.audible() {
                        self.pending = match self.pending {
                            Pending::Stop | Pending::StopAt(_) => Pending::StopAt(position),
                            _ => Pending::Seek(position),
                        };
                    } else {
                        self.pos = position;
                    }
                }
                Command::SetGain { track, gain } => {
                    let frames = if self.audible() { self.gain_frames } else { 0 };
                    if let Some(ramp) = self.gains.get_mut(track) {
                        ramp.set(gain.max(0.0), frames);
                    }
                }
                Command::SetLoop(region) => {
                    self.loop_region = region.filter(|&(start, end)| start < end);
                }
                Command::SetStopAtEnd(value) => self.stop_at_end = value,
                Command::Tone { out, freq, gain } => {
                    self.tone.want_out = out.filter(|&o| o < self.outs).unwrap_or(NO_OUT);
                    self.tone.want_freq = freq.clamp(20.0, 20_000.0);
                    self.tone.want_amp = gain.clamp(0.0, 1.0);
                }
            }
        }
    }

    fn apply_pending(&mut self) {
        match std::mem::replace(&mut self.pending, Pending::None) {
            Pending::None => {}
            Pending::Stop => self.playing = false,
            Pending::StopAt(position) => {
                self.playing = false;
                self.pos = position;
            }
            Pending::Seek(position) => self.pos = position,
            Pending::Swap => {
                if let Some(song) = self.next_song.take() {
                    self.install(song);
                }
            }
        }
        self.fade = 0.0;
    }

    /// Свести `seg` кадров песни, начиная с текущей позиции, в `out` со сдвигом `done` кадров.
    fn mix(&mut self, song: &Song, out: &mut [f32], done: usize, seg: usize) {
        let outs = self.outs;
        let fading_out = self.pending != Pending::None;
        let loop_end = match self.loop_region {
            Some((_, end)) if !fading_out && self.pos < end => Some(end),
            _ => None,
        };
        let fade_frames = self.fade_frames as u64;

        // огибающая транспорта на этот кусок
        for (i, e) in self.env[..seg].iter_mut().enumerate() {
            if fading_out {
                self.fade = (self.fade - self.fade_step).max(0.0);
            } else if self.fade < 1.0 {
                self.fade = (self.fade + self.fade_step).min(1.0);
            }
            *e = self.fade;
            if let Some(end) = loop_end {
                // к концу петли звук затухает ровно к её последнему кадру
                let left = end - (self.pos + i as u64);
                if left <= fade_frames {
                    *e *= (left - 1) as f32 / fade_frames as f32;
                }
            }
        }

        let seg_start = self.pos;
        let seg_end = self.pos + seg as u64;
        for (index, track) in song.tracks.iter().enumerate().take(MAX_TRACKS) {
            let Some(ramp) = self.gains.get_mut(index) else {
                break;
            };
            if track.out >= outs {
                ramp.advance(seg);
                continue;
            }
            for (g, e) in self.gain_buf[..seg].iter_mut().zip(&self.env[..seg]) {
                *g = ramp.next() * *e;
            }
            for clip in &track.clips {
                let clip_end = clip.start + clip.len as u64;
                let from = seg_start.max(clip.start);
                let to = seg_end.min(clip_end);
                if from >= to {
                    continue;
                }
                let src_from = clip.offset + (from - clip.start) as usize;
                let src = &clip.data[src_from..src_from + (to - from) as usize];
                let first = (from - seg_start) as usize;
                let gains = &self.gain_buf[first..first + src.len()];
                let dst = out[(done + first) * outs..].chunks_exact_mut(outs);
                // громкость куска 1 ничего не меняет: при гейне 0 дБ сэмплы уходят как есть
                let clip_gain = clip.gain;
                for ((frame, &sample), &gain) in dst.zip(src).zip(gains) {
                    frame[track.out] += sample * (gain * clip_gain);
                }
            }
        }
        self.pos = seg_end;
    }

    fn mix_tone(&mut self, out: &mut [f32]) {
        let tone = &mut self.tone;
        if tone.out == NO_OUT && tone.want_out == NO_OUT {
            return;
        }
        let outs = self.outs;
        for frame in out.chunks_exact_mut(outs) {
            if tone.out != tone.want_out {
                tone.gain = (tone.gain - self.fade_step).max(0.0);
                if tone.gain == 0.0 {
                    tone.out = tone.want_out;
                    tone.freq = tone.want_freq;
                    tone.amp = tone.want_amp;
                }
            } else if tone.out != NO_OUT {
                tone.freq = tone.want_freq;
                tone.amp = tone.want_amp;
                if tone.gain < 1.0 {
                    tone.gain = (tone.gain + self.fade_step).min(1.0);
                }
            }
            if tone.out != NO_OUT {
                frame[tone.out] += (tone.phase * std::f32::consts::TAU).sin() * tone.amp * tone.gain;
            }
            tone.phase += tone.freq / self.rate;
            if tone.phase >= 1.0 {
                tone.phase -= 1.0;
            }
        }
    }

    /// Заполнить блок для драйвера. `out` — кадры подряд, в каждом по `outs` сэмплов.
    /// `playback_ns` — когда первый кадр блока дойдёт до выхода (любые монотонные часы).
    pub fn render(&mut self, out: &mut [f32], playback_ns: u64) {
        self.drain_commands();
        out.fill(0.0);
        let frames = out.len() / self.outs;

        let mut done = 0;
        let mut turns = 0;
        // Клон счётчика ссылок: песню не освободит никто, пока она же лежит в self.song.
        while let Some(song) = self.song.clone() {
            let serial = self.serial;
            while done < frames && self.audible() && self.serial == serial {
                turns += 1;
                if turns > frames + 64 {
                    break; // страховка: звуковой поток не должен зависнуть ни при какой ошибке
                }
                let mut seg = (frames - done).min(MAX_BLOCK);
                if self.pending != Pending::None {
                    let left = (self.fade / self.fade_step).ceil() as usize;
                    if left == 0 {
                        self.apply_pending();
                        continue;
                    }
                    seg = seg.min(left);
                } else {
                    let loop_end = match self.loop_region {
                        Some((_, end)) if self.pos < end => Some(end),
                        _ => None,
                    };
                    if let Some(end) = loop_end {
                        seg = seg.min((end - self.pos) as usize);
                    } else if self.pos < song.frames {
                        seg = seg.min((song.frames - self.pos) as usize);
                    } else if self.stop_at_end {
                        self.playing = false;
                        self.fade = 0.0;
                        self.ended = true;
                        break;
                    }
                }
                self.mix(&song, out, done, seg);
                done += seg;

                if self.pending != Pending::None {
                    if self.fade <= 0.0 {
                        self.apply_pending();
                    }
                } else if let Some((start, end)) = self.loop_region {
                    if self.pos == end {
                        self.pos = start;
                        self.fade = 0.0;
                    }
                }
            }
            // блок кончился ровно с песней: об этом узнают сейчас, а не со следующим блоком
            let looping = matches!(self.loop_region, Some((_, end)) if self.pos < end);
            if self.playing
                && self.pending == Pending::None
                && !looping
                && self.stop_at_end
                && self.serial == serial
                && self.pos >= song.frames
            {
                self.playing = false;
                self.fade = 0.0;
                self.ended = true;
            }
            drop(song);
            if self.serial == serial || turns > frames + 64 {
                break;
            }
            // песня сменилась посреди блока: команды, которые ждали за ней, относятся к новой
            self.drain_commands();
        }
        self.flush_retired();

        self.mix_tone(out);
        self.rendered += frames as u64;
        let block_ns = (frames as f64 * 1e9 / self.rate as f64) as u64;
        self.publish(playback_ns + block_ns);
    }

    fn publish(&self, playback_ns: u64) {
        let shared = &self.shared;
        shared.seq.fetch_add(1, SeqCst);
        shared.pos.store(self.pos, SeqCst);
        shared.playback_ns.store(playback_ns, SeqCst);
        shared.flags.store(
            self.playing as u64
                | (self.ended as u64) << 1
                | ((self.pending != Pending::None) as u64) << 2
                | (self.serial as u64) << 32,
            SeqCst,
        );
        shared.rendered.store(self.rendered, SeqCst);
        shared.commands.store(self.commands_done, SeqCst);
        shared.seq.fetch_add(1, SeqCst);
    }
}
