//! Управление плеером: принимает команды, держит песни в памяти, следит за звуковой картой и
//! рассказывает наружу, что происходит.
//!
//! Всё здесь живёт в одном обычном потоке. Со звуковым потоком он общается только через очередь
//! команд и снимок состояния ядра, файлы читают отдельные потоки-загрузчики.

use crate::device::{self, Clock, DeviceLost, Opened, ThreadPriority};
use crate::protocol::{LoadRequest, OpenRequest, Request, ToneRequest, TrackRequest, PROTOCOL};
use crate::{Msg, Out};
use mixpilot_console::{new_console, Change, Console, ConsoleControl};
use mixpilot_engine::song::MAX_TRACKS;
use mixpilot_engine::{db_to_gain, Command, ItemSpec, LoadError, Snapshot, Song, SongSpec, TrackSpec};
use serde_json::{json, Map, Value};
use std::collections::HashMap;
use std::sync::atomic::Ordering::Relaxed;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Драйвер столько не просил звук: считаем, что звуковая карта отвалилась.
const STALL_AFTER: Duration = Duration::from_secs(3);
/// Не чаще этого рассказываем о провалах в звуке.
const XRUN_REPORT_EVERY: Duration = Duration::from_secs(1);
/// Гейн дорожки выше этого не поднимается, дБ.
const MAX_GAIN_DB: f32 = 60.0;
/// Песня длиннее суток — это ошибка в описании, а не песня.
const MAX_SONG_SECONDS: f64 = 86_400.0;
/// Как часто отдавать кадр спектра (как страница ученика в браузере).
const RTA_EVERY: Duration = Duration::from_millis(100);
/// Такими кусками команда `render` считает звук пульта: между ними забирается звук для спектра.
const CONSOLE_RENDER_STEP: u64 = 4096;

pub struct Config {
    /// Сколько памяти можно занять песнями, байты.
    pub cache_bytes: u64,
    /// Как часто сообщать позицию.
    pub tick: Duration,
}

/// Ошибка команды: короткий код для программы и текст для человека.
#[derive(Debug)]
struct Fail {
    code: &'static str,
    message: String,
    extra: Map<String, Value>,
}

impl Fail {
    fn new(code: &'static str, message: impl Into<String>) -> Fail {
        Fail {
            code,
            message: message.into(),
            extra: Map::new(),
        }
    }

    fn with(mut self, key: &str, value: Value) -> Fail {
        self.extra.insert(key.into(), value);
        self
    }
}

type Reply = Result<Value, Fail>;

enum Outcome {
    Now(Reply),
    /// Ответ придёт позже (песня читается с диска).
    Later,
}

/// Песня в памяти.
struct Cached {
    song: Arc<Song>,
    /// Описание, по которому её читали: повторная загрузка того же самого ничего не читает.
    tracks: Vec<TrackRequest>,
    /// Длина из описания (`seconds`), если её задавали.
    seconds: Option<f64>,
    ids: Vec<u32>,
    bytes: u64,
    /// Когда песню включали в последний раз (счётчик, не время).
    used: u64,
}

struct TrackState {
    id: u32,
    gain_db: f32,
    mute: bool,
}

impl TrackState {
    fn gain(&self) -> f32 {
        if self.mute {
            0.0
        } else {
            db_to_gain(self.gain_db)
        }
    }
}

/// Текущая песня.
struct Active {
    name: String,
    tracks: Vec<TrackState>,
}

/// Итог чтения песни с диска.
pub struct LoadDone {
    id: Value,
    cmd: String,
    song: String,
    serial: u64,
    activate: bool,
    tracks: Vec<TrackRequest>,
    seconds: Option<f64>,
    ids: Vec<u32>,
    rate: u32,
    ms: u64,
    result: Result<Song, LoadError>,
}

#[derive(Default, Clone, Copy, PartialEq)]
struct Reported {
    playing: bool,
    ended: bool,
    pos: f64,
}

pub struct Player {
    out: Out,
    tx: Sender<Msg>,
    clock: Clock,
    config: Config,
    open: Option<Opened>,
    /// Номер открытия карты: сообщения от прежних потоков драйвера не трогают новую.
    open_serial: u64,
    songs: HashMap<String, Cached>,
    /// Какие песни сейчас читаются и какой загрузке верить.
    loading: HashMap<String, u64>,
    load_serial: u64,
    use_serial: u64,
    active: Option<Active>,
    loop_region: Option<(f64, f64)>,
    repeat: bool,
    /// Снимок ядра учитывает все команды транспорта, когда его счётчик дошёл до этого числа.
    gate: u64,
    last: Reported,
    /// Позиция (кадры), с которой песня продолжится после открытия карты заново.
    hold_pos: u64,
    /// Последний прыжок (перемотка, пуск): слышимая позиция не бывает раньше него, секунды.
    floor: Option<f64>,
    watch_callbacks: u64,
    watch_changed: Instant,
    /// Провалы драйвера, запросы с опозданием и блоки, которые считались слишком долго.
    xruns_seen: (u64, u64, u64),
    xruns_reported: Instant,
    /// Приоритет звукового потока, о котором уже рассказали (`ThreadPriority`).
    thread_seen: u8,
    /// Пульт домашнего режима: живёт дольше звуковой карты, при открытии новой отдаёт ей своё
    /// состояние.
    console: Option<ConsoleControl>,
    rta_sent: Instant,
    quit: bool,
}

fn round6(value: f64) -> f64 {
    (value * 1e6).round() / 1e6
}

fn round2(value: f64) -> f64 {
    (value * 100.0).round() / 100.0
}

impl Player {
    pub fn new(config: Config, out: Out, tx: Sender<Msg>) -> Player {
        let now = Instant::now();
        Player {
            out,
            tx,
            clock: Clock::new(),
            config,
            open: None,
            open_serial: 0,
            songs: HashMap::new(),
            loading: HashMap::new(),
            load_serial: 0,
            use_serial: 0,
            active: None,
            loop_region: None,
            repeat: false,
            gate: 0,
            last: Reported::default(),
            hold_pos: 0,
            floor: None,
            watch_callbacks: 0,
            watch_changed: now,
            xruns_seen: (0, 0, 0),
            xruns_reported: now,
            thread_seen: 0,
            console: None,
            rta_sent: now,
            quit: false,
        }
    }

    /// Главный цикл. Возвращает код выхода программы.
    pub fn run(mut self, rx: Receiver<Msg>) -> i32 {
        let mut next_tick = Instant::now() + self.config.tick;
        loop {
            let realtime = self.open.as_ref().is_some_and(|o| !o.info.manual);
            let timeout = if realtime {
                next_tick.saturating_duration_since(Instant::now())
            } else {
                Duration::from_millis(500)
            };
            match rx.recv_timeout(timeout) {
                Ok(Msg::Line(line)) => self.handle_line(&line),
                Ok(Msg::Loaded(done)) => self.finish_load(*done),
                Ok(Msg::Device(lost)) => {
                    if lost.serial == self.open_serial {
                        self.device_lost(lost);
                    }
                }
                Ok(Msg::Eof) | Err(RecvTimeoutError::Disconnected) => break,
                Err(RecvTimeoutError::Timeout) => {}
            }
            if self.quit || self.out.dead() {
                break;
            }
            let now = Instant::now();
            if self.open.as_ref().is_some_and(|o| !o.info.manual) && now >= next_tick {
                self.tick();
                next_tick += self.config.tick;
                if next_tick < now {
                    next_tick = now + self.config.tick;
                }
            }
        }
        // приложение закрылось или попросило выйти: мягко остановиться и отпустить драйвер
        self.close_now();
        0
    }

    fn manual(&self) -> bool {
        self.open.as_ref().is_some_and(|o| o.info.manual)
    }

    fn handle_line(&mut self, line: &str) {
        let line = line.trim().trim_start_matches('\u{feff}');
        if line.is_empty() {
            return;
        }
        let value: Value = match serde_json::from_str(line) {
            Ok(value) => value,
            Err(e) => {
                self.out.send(&json!({
                    "event": "error",
                    "code": "bad-request",
                    "error": format!("строка не разобрана как JSON: {e}"),
                }));
                return;
            }
        };
        let id = value.get("id").cloned().unwrap_or(Value::Null);
        let cmd = value.get("cmd").and_then(Value::as_str).unwrap_or("").to_string();
        let outcome = match serde_json::from_value::<Request>(value) {
            Ok(request) => self.handle(request, &id, &cmd),
            Err(e) => Outcome::Now(Err(Fail::new(
                "bad-request",
                format!("команда не разобрана: {e}"),
            ))),
        };
        if let Outcome::Now(result) = outcome {
            self.settle_manual();
            self.finish(&id, &cmd, result);
        }
    }

    /// В ручном режиме часов нет: ядро принимает команды здесь, и события идут до ответа,
    /// в одном и том же порядке при каждом запуске.
    fn settle_manual(&mut self) {
        if self.manual() {
            if let Some(open) = self.open.as_mut() {
                let _ = open.device.render(0);
            }
            self.tick();
        }
    }

    /// Ответить на команду. Команда без `id` ответа не ждёт: о ней пишем, только если не вышло.
    fn finish(&self, id: &Value, cmd: &str, result: Reply) {
        let mut line = Map::new();
        match result {
            Ok(fields) => {
                if id.is_null() {
                    return;
                }
                line.insert("id".into(), id.clone());
                line.insert("ok".into(), Value::Bool(true));
                if let Value::Object(fields) = fields {
                    line.extend(fields);
                }
            }
            Err(fail) => {
                if id.is_null() {
                    line.insert("event".into(), "error".into());
                    line.insert("cmd".into(), cmd.into());
                } else {
                    line.insert("id".into(), id.clone());
                    line.insert("ok".into(), Value::Bool(false));
                }
                line.insert("code".into(), fail.code.into());
                line.insert("error".into(), fail.message.into());
                line.extend(fail.extra);
            }
        }
        self.out.send(&Value::Object(line));
    }

    fn handle(&mut self, request: Request, id: &Value, cmd: &str) -> Outcome {
        Outcome::Now(match request {
            Request::Hello => Ok(json!({
                "name": env!("CARGO_PKG_NAME"),
                "version": env!("CARGO_PKG_VERSION"),
                "protocol": PROTOCOL,
                "hosts": device::hosts(),
                "features": ["console", "fx-knobs", "master-fx", "fx-bass", "deesser"],
            })),
            Request::Devices => self.devices(),
            Request::Open(request) => self.open_device(request),
            Request::Close => {
                let warning = self.close_now();
                Ok(match warning {
                    Some(warning) => json!({ "warning": warning }),
                    None => json!({}),
                })
            }
            Request::Load(request) => return self.load(request, id, cmd),
            Request::Use { song } => self.activate(&song).map(|()| json!({ "song": song })),
            Request::Unload { song } => self.unload(&song),
            Request::Play => self.play(),
            Request::Stop => self.send(Command::Stop, true).map(|()| json!({})),
            Request::Seek { pos } => self.seek(pos),
            Request::Loop { start, end } => self.set_loop(start, end),
            Request::Repeat { on } => {
                self.repeat = on;
                self.send(Command::SetLoop(self.engine_loop()), false)
                    .map(|()| json!({}))
            }
            Request::Gain { track, db } => self.set_track(track, Some(db), None),
            Request::Mute { track, on } => self.set_track(track, None, Some(on)),
            Request::Tone(tone) => self.set_tone(tone),
            Request::Console { set } => self.console_set(set),
            Request::Meters => self.meters(),
            Request::Status => Ok(self.status()),
            Request::Render { frames } => self.render(frames),
            Request::Quit => {
                self.quit = true;
                Ok(json!({}))
            }
        })
    }

    /// Отправить команду звуковому потоку. Без открытой карты это не ошибка: состояние помним
    /// и передадим ядру, когда карта откроется.
    fn send(&mut self, command: Command, transport: bool) -> Result<(), Fail> {
        let Some(open) = self.open.as_mut() else {
            return Ok(());
        };
        open.controller.send(command).map_err(|_| {
            Fail::new(
                "stalled",
                "звуковая карта не забирает команды: драйвер остановился",
            )
        })?;
        if transport {
            self.gate = open.controller.sent();
        }
        Ok(())
    }

    /// Частота, в которой считаются позиции: у открытой карты или у текущей песни.
    fn rate(&self) -> Option<u32> {
        self.open.as_ref().map(|o| o.info.rate).or_else(|| {
            let active = self.active.as_ref()?;
            Some(self.songs.get(&active.name)?.song.sample_rate)
        })
    }

    fn frames(&self, seconds: f64) -> u64 {
        (seconds.max(0.0) * self.rate().unwrap_or(48_000) as f64).round() as u64
    }

    /// Петля, как её нужно знать ядру: есть, только если включён повтор.
    fn engine_loop(&self) -> Option<(u64, u64)> {
        let (start, end) = self.loop_region.filter(|_| self.repeat)?;
        let region = (self.frames(start), self.frames(end));
        (region.0 < region.1).then_some(region)
    }

    fn need_song(&self) -> Result<&Active, Fail> {
        self.active
            .as_ref()
            .ok_or_else(|| Fail::new("no-song", "песня не выбрана (load с activate или use)"))
    }

    fn devices(&mut self) -> Reply {
        if self.open.as_ref().is_some_and(|o| o.info.host != "null") {
            // перечисление по очереди загружает драйверы ASIO, а загружен может быть только один
            return Err(Fail::new(
                "busy",
                "звуковая карта открыта: список карт доступен после close",
            ));
        }
        let (devices, problems) = device::list();
        let devices: Vec<Value> = devices
            .iter()
            .map(|d| json!({ "host": d.host, "name": d.name, "outs": d.outs, "rate": d.rate, "format": d.format }))
            .collect();
        Ok(json!({ "devices": devices, "problems": problems }))
    }

    fn open_device(&mut self, request: OpenRequest) -> Reply {
        self.close_now();
        self.open_serial += 1;
        let console = request.console.then(|| self.console_for(request.rate));
        let opened =
            device::open(&request, self.clock, &self.tx, self.open_serial, console).map_err(|e| {
                let fail = Fail::new(e.code, e.message);
                if e.devices.is_empty() {
                    fail
                } else {
                    fail.with("devices", json!(e.devices))
                }
            })?;

        // песни, прочитанные под другую частоту, этой карте не годятся
        let rate = opened.info.rate;
        let mut dropped: Vec<String> = self
            .songs
            .iter()
            .filter(|(_, c)| c.song.sample_rate != rate)
            .map(|(name, _)| name.clone())
            .collect();
        dropped.sort();
        for name in &dropped {
            self.songs.remove(name);
        }
        if self.active.as_ref().is_some_and(|a| dropped.contains(&a.name)) {
            self.active = None;
            self.hold_pos = 0;
        }

        let mut reply = info_json(&opened);
        self.open = Some(opened);
        self.gate = 0;
        self.watch_callbacks = 0;
        self.watch_changed = Instant::now();
        self.xruns_seen = (0, 0, 0);
        self.thread_seen = 0;
        self.restore()?;
        if !dropped.is_empty() {
            reply["dropped"] = json!(dropped);
        }
        Ok(reply)
    }

    /// Звуковой пульт для новой карты: с состоянием прежнего, если он уже был.
    fn console_for(&mut self, rate: u32) -> Console {
        match self.console.as_mut() {
            Some(control) => control.rebuild(rate),
            None => {
                let (console, control) = new_console(rate);
                self.console = Some(control);
                console
            }
        }
    }

    /// Применить изменения на пульте по порядку. Без открытой карты они запоминаются, и пульт
    /// новой карты начнёт с них. На первом негодном изменении остановиться: оно и следующие
    /// не применены.
    fn console_set(&mut self, set: Vec<Value>) -> Reply {
        let control = self.console.get_or_insert_with(|| new_console(48_000).1);
        let count = set.len();
        for (index, value) in set.into_iter().enumerate() {
            let bad = |text: String| {
                Fail::new("bad-request", format!("изменение {}: {text}", index + 1))
                    .with("index", json!(index))
            };
            let change: Change = serde_json::from_value(value).map_err(|e| bad(e.to_string()))?;
            control.apply(&change).map_err(|e| bad(e.to_string()))?;
        }
        Ok(json!({ "applied": count }))
    }

    /// Метры пульта в формате страницы ученика и кадр спектра (`null`, если спектр выключен).
    fn meters(&mut self) -> Reply {
        if !self.open.as_ref().is_some_and(|o| o.info.console) {
            return Err(Fail::new(
                "no-console",
                "метры есть только у пульта: открой карту с console: true",
            ));
        }
        let control = self
            .console
            .as_mut()
            .expect("карта с пультом открыта, значит пульт есть");
        control.poll();
        let meters = control.meters();
        let rta = control.rta_frame().map(|frame| frame.to_vec());
        Ok(json!({ "inputs": meters.inputs, "fx": meters.fx, "master": meters.master, "rta": rta }))
    }

    /// Передать только что открытой карте то, что было до неё: песню, позицию, гейны, петлю.
    /// Воспроизведение само не продолжается.
    fn restore(&mut self) -> Result<(), Fail> {
        let Some(active) = self.active.as_ref() else {
            return Ok(());
        };
        let Some(cached) = self.songs.get(&active.name) else {
            return Ok(());
        };
        let song = cached.song.clone();
        let gains: Vec<(usize, f32)> = active
            .tracks
            .iter()
            .enumerate()
            .map(|(index, track)| (index, track.gain()))
            .filter(|&(index, gain)| song.tracks.get(index).is_some_and(|t| t.gain != gain))
            .collect();
        let pos = self.hold_pos;
        let region = self.engine_loop();
        self.floor = Some(pos as f64 / song.sample_rate as f64);
        self.send(Command::SetSong(song), true)?;
        for (track, gain) in gains {
            self.send(Command::SetGain { track, gain }, false)?;
        }
        if pos > 0 {
            self.send(Command::Seek(pos), true)?;
        }
        if region.is_some() {
            self.send(Command::SetLoop(region), false)?;
        }
        Ok(())
    }

    /// Мягко остановить звук и закрыть карту. Песни остаются в памяти.
    fn close_now(&mut self) -> Option<String> {
        let mut open = self.open.take()?;
        if open.controller.snapshot().playing && open.controller.send(Command::Stop).is_ok() {
            self.gate = open.controller.sent();
            if open.info.manual {
                let _ = open.device.render(2048);
            } else {
                let deadline = Instant::now() + Duration::from_millis(200);
                while open.controller.snapshot().playing && Instant::now() < deadline {
                    std::thread::sleep(Duration::from_millis(2));
                }
            }
        } else if open.info.manual {
            let _ = open.device.render(0);
        }
        let snap = open.controller.snapshot();
        if snap.commands >= self.gate && !snap.busy {
            self.hold_pos = snap.pos;
        }
        let pos = round6(self.hold_pos as f64 / open.info.rate as f64);
        let warning = open.device.close();
        drop(open.controller);
        if self.last.playing {
            self.out
                .send(&json!({ "event": "state", "playing": false, "ended": false, "pos": pos }));
        }
        self.last = Reported {
            playing: false,
            ended: false,
            pos,
        };
        self.gate = 0;
        warning
    }

    fn device_lost(&mut self, lost: DeviceLost) {
        if self.open.is_none() {
            return;
        }
        let open = self.open.take().expect("проверено строкой выше");
        let snap = open.controller.snapshot();
        if snap.commands >= self.gate && !snap.busy {
            self.hold_pos = snap.pos;
        }
        let pos = round6(self.hold_pos as f64 / open.info.rate as f64);
        drop(open);
        if self.last.playing {
            self.out
                .send(&json!({ "event": "state", "playing": false, "ended": false, "pos": pos }));
        }
        self.last = Reported {
            playing: false,
            ended: false,
            pos,
        };
        self.gate = 0;
        self.out.send(&json!({
            "event": "device",
            "state": "lost",
            "code": lost.code,
            "error": lost.message,
        }));
    }

    fn load(&mut self, request: LoadRequest, id: &Value, cmd: &str) -> Outcome {
        let Some(open) = self.open.as_ref() else {
            return Outcome::Now(Err(Fail::new(
                "no-device",
                "сначала открой звуковую карту (open): песня читается под её частоту",
            )));
        };
        let rate = open.info.rate;
        if request.song.is_empty() {
            return Outcome::Now(Err(Fail::new("bad-request", "у песни должно быть имя (song)")));
        }
        if request.tracks.len() > MAX_TRACKS {
            return Outcome::Now(Err(Fail::new(
                "bad-request",
                format!(
                    "в песне {} дорожек, плеер держит не больше {MAX_TRACKS}",
                    request.tracks.len()
                ),
            )));
        }
        let ids: Vec<u32> = request
            .tracks
            .iter()
            .enumerate()
            .map(|(i, t)| t.id.unwrap_or(i as u32 + 1))
            .collect();
        for (i, id) in ids.iter().enumerate() {
            if ids[..i].contains(id) {
                return Outcome::Now(Err(Fail::new(
                    "bad-request",
                    format!("номер дорожки {id} встречается дважды"),
                )));
            }
        }
        if request.tracks.iter().any(|t| t.out == 0) {
            return Outcome::Now(Err(Fail::new(
                "bad-request",
                "выходы звуковой карты считаются с единицы",
            )));
        }
        if request
            .seconds
            .is_some_and(|s| !s.is_finite() || !(0.0..=MAX_SONG_SECONDS).contains(&s))
        {
            return Outcome::Now(Err(Fail::new(
                "bad-request",
                "длина песни (seconds) должна быть от нуля до суток",
            )));
        }

        // та же песня уже в памяти: файлы не читаем
        if !request.reload && !self.loading.contains_key(&request.song) {
            if let Some(cached) = self.songs.get(&request.song) {
                if cached.tracks == request.tracks
                    && cached.seconds == request.seconds
                    && cached.song.sample_rate == rate
                {
                    let reply = song_json(&request.song, cached);
                    let result = if request.activate {
                        self.activate(&request.song)
                    } else {
                        Ok(())
                    };
                    let active = self.is_active(&request.song);
                    return Outcome::Now(result.map(|()| {
                        let mut reply = reply;
                        reply["cached"] = json!(true);
                        reply["active"] = json!(active);
                        reply["ms"] = json!(0);
                        reply
                    }));
                }
            }
        }

        self.load_serial += 1;
        let serial = self.load_serial;
        self.loading.insert(request.song.clone(), serial);
        let spec = SongSpec {
            tracks: request
                .tracks
                .iter()
                .map(|t| TrackSpec {
                    name: t.name.clone(),
                    out: t.out - 1,
                    gain_db: t.gain_db.min(MAX_GAIN_DB),
                    items: t
                        .items
                        .iter()
                        .map(|i| ItemSpec {
                            file: i.file.clone(),
                            channel: i.channel,
                            position: i.position,
                            soffs: i.soffs,
                            length: i.length,
                            gain_db: i.gain_db.min(MAX_GAIN_DB),
                        })
                        .collect(),
                })
                .collect(),
            seconds: request.seconds,
        };
        let (tx, out) = (self.tx.clone(), self.out.clone());
        let (id, cmd, song) = (id.clone(), cmd.to_string(), request.song.clone());
        let (activate, tracks, seconds) = (request.activate, request.tracks, request.seconds);
        let spawned = std::thread::Builder::new()
            .name("mixpilot-loader".into())
            .spawn(move || {
                let started = Instant::now();
                let progress = |done: usize, total: usize| {
                    out.send(&json!({ "event": "loading", "song": song, "done": done, "total": total }));
                };
                let result = Song::load(&spec, rate, &progress);
                let ms = started.elapsed().as_millis() as u64;
                let done = LoadDone {
                    id,
                    cmd,
                    song: song.clone(),
                    serial,
                    activate,
                    tracks,
                    seconds,
                    ids,
                    rate,
                    ms,
                    result,
                };
                let _ = tx.send(Msg::Loaded(Box::new(done)));
            });
        match spawned {
            Ok(_) => Outcome::Later,
            Err(e) => {
                self.loading.remove(&request.song);
                Outcome::Now(Err(Fail::new(
                    "load",
                    format!("не запустился поток чтения файлов: {e}"),
                )))
            }
        }
    }

    fn finish_load(&mut self, done: LoadDone) {
        let (id, cmd) = (done.id.clone(), done.cmd.clone());
        let result = self.accept_load(done);
        self.settle_manual();
        self.finish(&id, &cmd, result);
    }

    fn accept_load(&mut self, done: LoadDone) -> Reply {
        if self.loading.get(&done.song) != Some(&done.serial) {
            return Err(Fail::new(
                "superseded",
                "песню с этим именем начали читать заново, эта загрузка отменена",
            ));
        }
        self.loading.remove(&done.song);
        let song = done.result.map_err(|error| {
            let fail = match &error {
                LoadError::File { file, .. } => {
                    Fail::new("file", error.to_string()).with("file", json!(file.display().to_string()))
                }
                LoadError::SampleRate { file, file_rate, .. } => Fail::new("rate", error.to_string())
                    .with("file", json!(file.display().to_string()))
                    .with("fileRate", json!(file_rate)),
                LoadError::TooManyTracks(_) => Fail::new("bad-request", error.to_string()),
            };
            fail.with("song", json!(done.song))
        })?;
        if self.open.as_ref().is_some_and(|o| o.info.rate != done.rate) {
            return Err(Fail::new(
                "rate",
                "пока песня читалась, звуковую карту открыли заново с другой частотой: загрузи песню ещё раз",
            ));
        }

        let was_active = self.is_active(&done.song);
        self.use_serial += 1;
        let cached = Cached {
            bytes: song.bytes(),
            song: Arc::new(song),
            tracks: done.tracks,
            seconds: done.seconds,
            ids: done.ids,
            used: self.use_serial,
        };
        let mut reply = song_json(&done.song, &cached);
        self.songs.insert(done.song.clone(), cached);
        // песню, которая сейчас включена, заменили другой с тем же именем: включаем новую
        if done.activate || was_active {
            self.activate(&done.song)?;
        }
        let evicted = self.evict();
        reply["cached"] = json!(false);
        reply["active"] = json!(self.is_active(&done.song));
        reply["ms"] = json!(done.ms);
        if !evicted.is_empty() {
            reply["evicted"] = json!(evicted);
        }
        Ok(reply)
    }

    /// Освободить память: пока песни занимают больше разрешённого, убрать те, что включали
    /// давнее всех. Текущую не трогаем.
    fn evict(&mut self) -> Vec<String> {
        let mut evicted = Vec::new();
        loop {
            let total: u64 = self.songs.values().map(|c| c.bytes).sum();
            if total <= self.config.cache_bytes {
                break;
            }
            let oldest = self
                .songs
                .iter()
                .filter(|(name, _)| !self.is_active(name))
                .min_by_key(|(_, cached)| cached.used)
                .map(|(name, _)| name.clone());
            let Some(name) = oldest else { break };
            self.songs.remove(&name);
            evicted.push(name);
        }
        evicted
    }

    fn is_active(&self, song: &str) -> bool {
        self.active.as_ref().is_some_and(|a| a.name == song)
    }

    /// Сделать песню текущей: позиция 0, стоп, гейны как в описании песни, петли нет.
    fn activate(&mut self, name: &str) -> Result<(), Fail> {
        let cached = self
            .songs
            .get_mut(name)
            .ok_or_else(|| Fail::new("no-song", format!("песня «{name}» не загружена")))?;
        self.use_serial += 1;
        cached.used = self.use_serial;
        let song = cached.song.clone();
        let tracks: Vec<TrackState> = cached
            .tracks
            .iter()
            .zip(&cached.ids)
            .map(|(track, &id)| TrackState {
                id,
                gain_db: track.gain_db.min(MAX_GAIN_DB),
                mute: track.mute,
            })
            .collect();
        let muted: Vec<usize> = tracks
            .iter()
            .enumerate()
            .filter(|(_, t)| t.mute)
            .map(|(i, _)| i)
            .collect();
        self.active = Some(Active {
            name: name.to_string(),
            tracks,
        });
        self.loop_region = None;
        self.repeat = false;
        self.hold_pos = 0;
        self.floor = Some(0.0);
        self.send(Command::SetSong(song), true)?;
        for track in muted {
            self.send(Command::SetGain { track, gain: 0.0 }, false)?;
        }
        Ok(())
    }

    fn unload(&mut self, name: &str) -> Reply {
        if self.is_active(name) {
            return Err(Fail::new(
                "active",
                format!("песня «{name}» сейчас включена: сначала включи другую"),
            ));
        }
        self.loading.remove(name);
        match self.songs.remove(name) {
            Some(_) => Ok(json!({ "song": name })),
            None => Err(Fail::new("no-song", format!("песня «{name}» не загружена"))),
        }
    }

    fn play(&mut self) -> Reply {
        if self.open.is_none() {
            return Err(Fail::new("no-device", "звуковая карта не открыта"));
        }
        self.need_song()?;
        // позиция не покажется раньше места, с которого пошёл звук
        if let Some(open) = self.open.as_ref() {
            let snap = open.controller.snapshot();
            if !snap.playing && snap.commands >= self.gate && !snap.busy {
                self.floor = Some(snap.pos as f64 / open.info.rate as f64);
            }
        }
        self.send(Command::Play, true)?;
        Ok(json!({}))
    }

    fn seek(&mut self, pos: f64) -> Reply {
        if !pos.is_finite() {
            return Err(Fail::new("bad-request", "позиция должна быть числом секунд"));
        }
        self.need_song()?;
        let frames = self.frames(pos);
        let seconds = frames as f64 / self.rate().unwrap_or(48_000) as f64;
        self.hold_pos = frames;
        self.floor = Some(seconds);
        self.send(Command::Seek(frames), true)?;
        Ok(json!({ "pos": round6(seconds) }))
    }

    fn set_loop(&mut self, start: f64, end: f64) -> Reply {
        if !start.is_finite() || !end.is_finite() {
            return Err(Fail::new(
                "bad-request",
                "границы петли должны быть числами секунд",
            ));
        }
        // пустая или перевёрнутая петля значит «петли нет»
        self.loop_region = (end > start).then_some((start.max(0.0), end));
        if self.repeat {
            self.send(Command::SetLoop(self.engine_loop()), false)?;
        }
        Ok(json!({}))
    }

    fn set_track(&mut self, id: u32, db: Option<f32>, mute: Option<bool>) -> Reply {
        self.need_song()?;
        let active = self.active.as_mut().expect("проверено строкой выше");
        let Some(index) = active.tracks.iter().position(|t| t.id == id) else {
            return Err(Fail::new("no-track", format!("в песне нет дорожки {id}")));
        };
        let track = &mut active.tracks[index];
        if let Some(db) = db {
            track.gain_db = db.min(MAX_GAIN_DB);
        }
        if let Some(mute) = mute {
            track.mute = mute;
        }
        let (gain, db, mute) = (track.gain(), track.gain_db, track.mute);
        self.send(Command::SetGain { track: index, gain }, false)?;
        Ok(json!({ "track": id, "db": db, "mute": mute }))
    }

    fn set_tone(&mut self, tone: ToneRequest) -> Reply {
        let Some(open) = self.open.as_ref() else {
            return Err(Fail::new("no-device", "звуковая карта не открыта"));
        };
        let outs = open.info.outs;
        match tone.out {
            Some(out) if out == 0 || out > outs => Err(Fail::new(
                "bad-request",
                format!("выхода {out} нет: плеер играет в выходы 1–{outs}"),
            )),
            Some(out) => {
                if !tone.freq.is_finite() || !tone.db.is_finite() {
                    return Err(Fail::new(
                        "bad-request",
                        "частота и уровень тона должны быть числами",
                    ));
                }
                let (freq, db) = (tone.freq.clamp(20.0, 20_000.0), tone.db.min(0.0));
                self.send(
                    Command::Tone {
                        out: Some(out - 1),
                        freq,
                        gain: db_to_gain(db),
                    },
                    false,
                )?;
                Ok(json!({ "out": out, "freq": freq, "db": db }))
            }
            None => {
                self.send(
                    Command::Tone {
                        out: None,
                        freq: 1000.0,
                        gain: 0.0,
                    },
                    false,
                )?;
                Ok(json!({ "out": null }))
            }
        }
    }

    fn render(&mut self, frames: u64) -> Reply {
        let Some(open) = self.open.as_mut() else {
            return Err(Fail::new("no-device", "звуковая карта не открыта"));
        };
        // У пульта звук для спектра копит управляющий поток, а очередь к нему — на треть
        // секунды: длинный кусок считаем частями и забираем звук между ними.
        let step = if open.info.console {
            CONSOLE_RENDER_STEP
        } else {
            frames.max(1)
        };
        let mut left = frames;
        let mut peak: Vec<f32> = Vec::new();
        let mut squares: Vec<f64> = Vec::new();
        loop {
            let n = left.min(step);
            let report = open
                .device
                .render(n)
                .map_err(|message| Fail::new("bad-request", message))?;
            peak.resize(report.peak.len(), 0.0);
            squares.resize(report.rms.len(), 0.0);
            for (p, &v) in peak.iter_mut().zip(&report.peak) {
                *p = p.max(v);
            }
            for (s, &v) in squares.iter_mut().zip(&report.rms) {
                *s += v * v * report.frames as f64;
            }
            if open.info.console {
                if let Some(control) = self.console.as_mut() {
                    control.poll();
                }
            }
            left -= n;
            if left == 0 {
                break;
            }
        }
        let rms: Vec<f64> = squares
            .iter()
            .map(|s| {
                if frames > 0 {
                    (s / frames as f64).sqrt()
                } else {
                    0.0
                }
            })
            .collect();
        Ok(json!({ "frames": frames, "peak": peak, "rms": rms }))
    }

    /// Снимок ядра, если он уже учитывает все команды транспорта.
    fn settled(&self) -> Option<Snapshot> {
        let snap = self.open.as_ref()?.controller.snapshot();
        (snap.commands >= self.gate && !snap.busy).then_some(snap)
    }

    /// Какая позиция слышна сейчас, секунды.
    fn heard(&self, snap: &Snapshot) -> f64 {
        let Some(open) = self.open.as_ref() else {
            return 0.0;
        };
        let pos = snap.pos as f64 / open.info.rate as f64;
        if open.info.manual || !snap.playing {
            return pos;
        }
        // ядро уже отдало драйверу звук до `pos`, а прозвучит он в `playback_ns`
        let ahead = (snap.playback_ns as f64 - self.clock.now_ns() as f64) / 1e9;
        let mut heard = pos - ahead.clamp(0.0, 0.5);
        // после прыжка (перемотка, пуск, край петли) слышно уже новое место, а не то, что перед ним
        let mut floor = self.floor.filter(|&f| f <= pos);
        if let Some((start, end)) = self.loop_region.filter(|_| self.repeat) {
            if pos >= start && pos < end {
                floor = Some(floor.map_or(start, |f| f.max(start)));
            }
        }
        if let Some(floor) = floor {
            heard = heard.max(floor);
        }
        heard.max(0.0)
    }

    /// Раз в тик: освободить заменённые песни, присмотреть за драйвером, рассказать позицию.
    fn tick(&mut self) {
        self.tick_console();
        let Some(open) = self.open.as_mut() else { return };
        open.controller.collect_garbage();
        if !open.info.manual {
            let callbacks = open.stats.callbacks.load(Relaxed);
            if callbacks != self.watch_callbacks {
                self.watch_callbacks = callbacks;
                self.watch_changed = Instant::now();
            } else if self.watch_changed.elapsed() > STALL_AFTER {
                let serial = self.open_serial;
                self.device_lost(DeviceLost {
                    serial,
                    code: "stalled",
                    message: "драйвер перестал забирать звук".into(),
                });
                return;
            }
            // карта по умолчанию сменилась (её выдернули или выбрали другую в Windows)
            if let Some((code, message)) = open.device.check() {
                let serial = self.open_serial;
                self.device_lost(DeviceLost {
                    serial,
                    code,
                    message,
                });
                return;
            }
            let stats = &open.stats;
            let xruns = (
                stats.xruns.load(Relaxed),
                stats.late.load(Relaxed),
                stats.slow.load(Relaxed),
            );
            if xruns != self.xruns_seen && self.xruns_reported.elapsed() >= XRUN_REPORT_EVERY {
                self.xruns_seen = xruns;
                self.xruns_reported = Instant::now();
                self.out
                    .send(&json!({ "event": "xrun", "xruns": xruns.0, "late": xruns.1, "slow": xruns.2 }));
            }
            let thread = stats.thread.load(Relaxed);
            if thread != self.thread_seen {
                self.thread_seen = thread;
                if let Some(priority) = ThreadPriority::from_u8(thread).name() {
                    self.out.send(&json!({ "event": "thread", "priority": priority }));
                }
            }
        }

        let Some(snap) = self.settled() else { return };
        let now = Reported {
            playing: snap.playing,
            ended: snap.ended,
            pos: round6(self.heard(&snap)),
        };
        if now.playing != self.last.playing || now.ended != self.last.ended {
            self.out.send(
                &json!({ "event": "state", "playing": now.playing, "ended": now.ended, "pos": now.pos }),
            );
        } else if now.playing || now.pos != self.last.pos {
            self.out.send(&json!({ "event": "pos", "pos": now.pos }));
        }
        self.last = now;
    }

    /// Пульт: дослать команды, освободить старые эффекты, забрать звук для спектра; с часами —
    /// рассказать метры (по каждому новому кадру, около 20 раз в секунду) и спектр.
    fn tick_console(&mut self) {
        let Some(open) = self.open.as_ref().filter(|o| o.info.console) else {
            return;
        };
        let manual = open.info.manual;
        let Some(control) = self.console.as_mut() else {
            return;
        };
        control.poll();
        control.flush();
        control.collect_garbage();
        if manual {
            return;
        }
        if let Some(meters) = control.fresh_meters() {
            self.out.send(&json!({
                "event": "meters",
                "inputs": meters.inputs,
                "fx": meters.fx,
                "master": meters.master,
            }));
        }
        if self.rta_sent.elapsed() >= RTA_EVERY {
            if let Some(frame) = control.rta_frame() {
                self.rta_sent = Instant::now();
                self.out.send(&json!({ "event": "rta", "bands": frame.to_vec() }));
            }
        }
    }

    fn status(&self) -> Value {
        let snap = self.settled();
        let rate = self.rate().unwrap_or(48_000) as f64;
        let pos = match (&snap, &self.open) {
            (Some(snap), _) => self.heard(snap),
            // ядро ещё не приняло последние команды или карта закрыта: место, куда встанем
            _ => self.hold_pos as f64 / rate,
        };
        let device = self.open.as_ref().map(|open| {
            let stats = &open.stats;
            let mut device = info_json(open);
            device["audio"] = json!({
                "callbacks": stats.callbacks.load(Relaxed),
                "block": stats.block.load(Relaxed),
                "latencyMs": round2(stats.latency_us.load(Relaxed) as f64 / 1000.0),
                "maxGapMs": round2(stats.max_gap_us.swap(0, Relaxed) as f64 / 1000.0),
                "late": stats.late.load(Relaxed),
                "xruns": stats.xruns.load(Relaxed),
                "renderMaxMs": round2(stats.render_max_us.swap(0, Relaxed) as f64 / 1000.0),
                "slow": stats.slow.load(Relaxed),
                "thread": ThreadPriority::from_u8(stats.thread.load(Relaxed)).name(),
            });
            device
        });
        let active = self.active.as_ref();
        let tracks: Vec<Value> = active
            .map(|a| {
                let cached = self.songs.get(&a.name);
                a.tracks
                    .iter()
                    .enumerate()
                    .map(|(index, t)| {
                        let source = cached.and_then(|c| c.tracks.get(index));
                        json!({
                            "id": t.id,
                            "name": source.map(|s| s.name.as_str()).unwrap_or(""),
                            "out": source.map(|s| s.out).unwrap_or(0),
                            "gainDb": t.gain_db,
                            "mute": t.mute,
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();
        let mut songs: Vec<(&String, &Cached)> = self.songs.iter().collect();
        songs.sort_by_key(|(name, _)| name.as_str());
        let mut loading: Vec<&String> = self.loading.keys().collect();
        loading.sort();
        json!({
            "device": device,
            "song": active.map(|a| a.name.as_str()),
            "seconds": active.and_then(|a| self.songs.get(&a.name)).map(|c| round6(c.song.frames as f64 / c.song.sample_rate as f64)),
            "pos": round6(pos),
            "playing": snap.map_or(self.last.playing, |s| s.playing),
            "ended": snap.map_or(self.last.ended, |s| s.ended),
            "settled": snap.is_some() || self.open.is_none(),
            "loop": self.loop_region.map(|(start, end)| json!({ "start": start, "end": end })),
            "repeat": self.repeat,
            "tracks": tracks,
            "songs": songs.iter().map(|(name, cached)| {
                let mut song = song_json(name, cached);
                song["active"] = json!(self.is_active(name));
                song
            }).collect::<Vec<_>>(),
            "loading": loading,
            "cacheBytes": self.songs.values().map(|c| c.bytes).sum::<u64>(),
            "cacheLimit": self.config.cache_bytes,
        })
    }
}

fn info_json(open: &Opened) -> Value {
    let info = &open.info;
    json!({
        "host": info.host,
        "device": info.device,
        "outs": info.outs,
        "deviceOuts": info.device_outs,
        "rate": info.rate,
        "buffer": info.buffer,
        "format": info.format,
        "manual": info.manual,
        "console": info.console,
    })
}

fn song_json(name: &str, cached: &Cached) -> Value {
    let song = &cached.song;
    json!({
        "song": name,
        "seconds": round6(song.frames as f64 / song.sample_rate as f64),
        "frames": song.frames,
        "tracks": song.tracks.len(),
        "bytes": cached.bytes,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::device::{AudioStats, Device, OpenInfo};

    /// Карта, у которой Windows уже выбрала по умолчанию другую (так `CpalDevice::check` отвечает,
    /// когда USB-карту выдернули).
    struct Switched;

    impl Device for Switched {
        fn check(&mut self) -> Option<(&'static str, String)> {
            Some((
                "default-changed",
                "Windows выбрала по умолчанию другую карту".into(),
            ))
        }
    }

    #[test]
    fn default_card_change_closes_the_card() {
        let (tx, _rx) = std::sync::mpsc::channel();
        let config = Config {
            cache_bytes: 1 << 20,
            tick: Duration::from_millis(20),
        };
        let mut player = Player::new(config, Out::new(), tx);
        let (_source, controller, outs) = device::source(48_000, 2, None);
        player.open = Some(Opened {
            device: Box::new(Switched),
            controller,
            info: OpenInfo {
                host: "wasapi".into(),
                device: "USB".into(),
                outs,
                device_outs: 2,
                rate: 48_000,
                buffer: None,
                format: "f32".into(),
                manual: false,
                console: false,
            },
            stats: Arc::new(AudioStats::default()),
        });
        player.tick();
        assert!(
            player.open.is_none(),
            "карта закрыта: приложение откроет ту, что теперь по умолчанию"
        );
    }
}
