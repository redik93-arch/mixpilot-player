//! Тренажёр «Радиосистемы» в окне MixPilot: четыре базы Sennheiser EM 500 G3 в рэке, ручной передатчик
//! SKM 500 G3, план зала с антеннами и певцами, пульт, звук и проверка настройки по пунктам — то же,
//! что страница тренажёра в браузере.
//!
//! Модель радиосистем и звук считает крейт `mixpilot-rf`; площадки с готовыми комплектами и запись,
//! которую поют певцы, присылает программа MixPilot (`GET /api/rf/pack`). Что ученик настроил, окно
//! помнит в файле рядом со своими настройками, как страница — в хранилище браузера.

mod desk;
mod devices;
pub(crate) mod output;
mod paint;
mod plan;
pub mod song;
mod view;

pub(crate) use view::screen;

use crate::link::Request;
use mixpilot_rf::g3::{menu_key, rx_menu, scan_banks, sync_tx, tx_menu, Key, Nav};
use mixpilot_rf::model::{meter_dbuv, RxState, TxState};
use mixpilot_rf::pack::{check_scene, Start};
use mixpilot_rf::practice::{practice, PracticeTask};
use mixpilot_rf::sound::{params, virtual_levels, Desk, Engine, Levels, Mulberry32, Shared, Shown, Song};
use mixpilot_rf::{evaluate, Pack, Scene, SimResult};
use serde_json::{json, Value};
use song::{Loaded, SongAsk};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Файл тренажёра рядом с настройками окна.
pub const FILE: &str = "rf.json";
/// Экранов у базы на стандартном экране: параметры, группа и канал, Soundcheck.
pub const RX_VIEWS: usize = 3;
/// Модель площадки считается 10 раз в секунду.
const EVAL: Duration = Duration::from_millis(100);
/// Сканирование частот на базе.
pub const SCAN: Duration = Duration::from_millis(2500);
/// Короткое сообщение на дисплее.
const FLASH: Duration = Duration::from_millis(1400);
/// Через столько после правки площадка записывается в файл.
const SAVE_AFTER: Duration = Duration::from_millis(500);

/// Что окно делает с тренажёром по кнопке; выполняет окно в конце кадра.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Call {
    /// Открыть тренажёр (или спросить площадки у программы ещё раз).
    Open,
    /// Назад на первый экран MixPilot.
    Close,
    /// Начать заново: с чего и на какой площадке.
    Restart(Start, String),
    /// Включить или выключить звук.
    Sound(bool),
}

/// Площадки от программы.
pub(crate) enum PackState {
    Waiting,
    Ready(Pack),
    Failed(String),
}

/// Худший и лучший уровень на каждой антенне на экране Soundcheck и самый громкий AF.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Soundcheck {
    pub min_a: f64,
    pub max_a: f64,
    pub min_b: f64,
    pub max_b: f64,
    pub af_max: f64,
}

impl Default for Soundcheck {
    fn default() -> Soundcheck {
        Soundcheck {
            min_a: f64::INFINITY,
            max_a: f64::NEG_INFINITY,
            min_b: f64::INFINITY,
            max_b: f64::NEG_INFINITY,
            af_max: f64::NEG_INFINITY,
        }
    }
}

/// Куда идут клавиши: база в рэке или передатчик в руках.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Focus {
    Rx(String),
    Tx,
}

/// Что выбрано на плане зала.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Sel {
    Antenna(String),
    Performer(String),
}

/// Кнопка прибора, которую держат: что за кнопка, с какого времени, сработало ли удержание.
pub(crate) struct Hold {
    pub id: egui::Id,
    pub at: Instant,
    pub fired: bool,
    /// Что было в момент нажатия (у ON/OFF передатчика — был ли он включён).
    pub flag: bool,
}

/// Звук тренажёра.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum SoundState {
    Off,
    Loading { done: u32, total: u32 },
    On,
}

pub(crate) struct Sound {
    pub state: SoundState,
    song: Option<Arc<Song>>,
    /// Сколько голосов поёт синтезатор (известно после загрузки) и почему не записи.
    pub synth: Option<usize>,
    pub detail: Option<String>,
    pub error: Option<String>,
    config: Option<output::OutputConfig>,
    out: Option<output::Output>,
    shared: Option<Arc<Shared>>,
}

impl Default for Sound {
    fn default() -> Sound {
        Sound {
            state: SoundState::Off,
            song: None,
            synth: None,
            detail: None,
            error: None,
            config: None,
            out: None,
            shared: None,
        }
    }
}

impl Sound {
    /// Куда идёт звук, на какой частоте и почему без звука, если так.
    pub fn device(&self) -> Option<(&str, u32, Option<&str>)> {
        self.out
            .as_ref()
            .map(|o| (o.name.as_str(), o.rate, o.note.as_deref()))
    }
}

/// Площадка, на которой занимается ученик, и всё, что с ней на экране.
pub(crate) struct Bench {
    pub start: Start,
    pub scene: Scene,
    pub desk: Desk,
    pub rx_nav: HashMap<String, Nav<RxState>>,
    pub tx_nav: HashMap<String, Nav<TxState>>,
    /// Сообщения на дисплеях: какое и с какого времени (ключ — `rx:<id>` или `tx:<id>`).
    flashes: HashMap<String, (String, Instant)>,
    pub active_rx: String,
    pub hand_tx: String,
    pub focus: Option<Focus>,
    pub sel: Option<Sel>,
    pub sim: Option<SimResult>,
    prev_open: HashMap<String, bool>,
    pub scanning: HashMap<String, Instant>,
    pub sync_for: Option<String>,
    pub confirm: Option<(Start, String)>,
    pub shown: Shown,
    pub sc: HashMap<String, Soundcheck>,
    last_eval: Option<Instant>,
    changed: Option<Instant>,
    /// Пульт сдвинули: звук получает новые параметры сразу, не дожидаясь расчёта.
    desk_moved: bool,
    pub plan: plan::PlanState,
    pub open_task: Option<&'static str>,
    pub hold: Option<Hold>,
    /// Колесо мыши над ручкой базы или корпусом передатчика: щелчки, которые ещё не повернули.
    wheel: f32,
    /// Проверка настройки по пунктам — после каждого расчёта площадки.
    pub tasks: Vec<PracticeTask>,
    rng: Mulberry32,
    born: Instant,
}

pub(crate) struct Trainer {
    file: Option<PathBuf>,
    /// Что было сохранено: ставится, когда придут площадки.
    saved: Option<Value>,
    pub intro: bool,
    pub pack: PackState,
    pub bench: Option<Bench>,
    pub sound: Sound,
}

fn nav_key(rx: bool, id: &str) -> String {
    format!("{}:{id}", if rx { "rx" } else { "tx" })
}

impl Bench {
    fn new(start: Start, scene: Scene, desk: Desk) -> Bench {
        let active_rx = scene.receivers.first().map(|r| r.id.clone()).unwrap_or_default();
        let hand_tx = scene.txs.first().map(|t| t.id.clone()).unwrap_or_default();
        Bench {
            start,
            scene,
            desk,
            rx_nav: HashMap::new(),
            tx_nav: HashMap::new(),
            flashes: HashMap::new(),
            active_rx,
            hand_tx,
            focus: None,
            sel: None,
            sim: None,
            prev_open: HashMap::new(),
            scanning: HashMap::new(),
            sync_for: None,
            confirm: None,
            shown: Shown::new(),
            sc: HashMap::new(),
            last_eval: None,
            changed: None,
            desk_moved: false,
            plan: plan::PlanState::default(),
            open_task: None,
            hold: None,
            wheel: 0.0,
            tasks: Vec::new(),
            rng: Mulberry32::new(17),
            born: Instant::now(),
        }
    }

    /// Секунды с открытия тренажёра: время модели (медленное «дыхание» уровня от людей в зале).
    pub fn t(&self) -> f64 {
        self.born.elapsed().as_secs_f64()
    }

    pub fn now_ms(&self) -> f64 {
        self.born.elapsed().as_secs_f64() * 1000.0
    }

    /// Площадку поправили: запомнить через полсекунды.
    pub fn touched(&mut self) {
        self.changed = Some(Instant::now());
    }

    /// Пульт поправили.
    pub fn desk_touched(&mut self) {
        self.desk_moved = true;
        self.touched();
    }

    pub fn nav_rx(&self, id: &str) -> Nav<RxState> {
        self.rx_nav.get(id).cloned().unwrap_or_default()
    }

    pub fn nav_tx(&self, id: &str) -> Nav<TxState> {
        self.tx_nav.get(id).cloned().unwrap_or_default()
    }

    fn flash_rx(&mut self, id: &str, text: &str) {
        self.rx_nav.entry(id.to_string()).or_default().flash = Some(text.to_string());
    }

    fn flash_tx(&mut self, id: &str, text: &str) {
        self.tx_nav.entry(id.to_string()).or_default().flash = Some(text.to_string());
    }

    /// Колесо мыши повернули на `notches` щелчков (вверх — больше нуля): клавиша, когда набрался
    /// целый щелчок.
    pub fn turn(&mut self, notches: f32) -> Option<Key> {
        if notches == 0.0 {
            return None;
        }
        self.wheel += notches;
        if self.wheel.abs() < 0.99 {
            return None;
        }
        let key = if self.wheel > 0.0 { Key::Up } else { Key::Down };
        self.wheel = 0.0;
        Some(key)
    }

    /// Кнопка базы.
    pub fn rx_key(&mut self, id: &str, key: Key) {
        if self.scanning.contains_key(id) {
            return;
        }
        let Some(rx) = self.scene.receivers.iter().find(|r| r.id == id).cloned() else {
            return;
        };
        let nav = self.nav_rx(id);
        let r = menu_key(rx_menu(), &nav, &rx, key, RX_VIEWS);
        let soundcheck = nav.view != 2 && r.nav.view == 2 && r.nav.path.is_empty();
        self.rx_nav.insert(id.to_string(), r.nav);
        if r.dev != rx {
            if let Some(slot) = self.scene.receivers.iter_mut().find(|x| x.id == id) {
                *slot = r.dev;
            }
            self.touched();
        }
        if soundcheck {
            self.sc.insert(id.to_string(), Soundcheck::default());
        }
        match r.cmd {
            Some("scan") => {
                self.scanning.insert(id.to_string(), Instant::now());
            }
            Some("reset-list") => {
                if let Some(slot) = self.scene.receivers.iter_mut().find(|x| x.id == id) {
                    slot.busy = None;
                }
                self.flash_rx(id, "List reset");
                self.touched();
            }
            Some("sync") => self.sync_for = Some(id.to_string()),
            _ => {}
        }
    }

    /// Передатчик поднесли к базе `rx_id` для Sync.
    pub fn sync(&mut self, rx_id: &str, tx_id: &str) {
        self.sync_for = None;
        let (Some(rx), Some(tx)) = (
            self.scene.receivers.iter().find(|r| r.id == rx_id).cloned(),
            self.scene.txs.iter().find(|t| t.id == tx_id).cloned(),
        ) else {
            return;
        };
        if !tx.on {
            self.flash_rx(rx_id, "Sync failed");
            return;
        }
        let synced = sync_tx(&rx, &tx);
        if let Some(slot) = self.scene.txs.iter_mut().find(|t| t.id == tx_id) {
            *slot = synced;
        }
        self.flash_rx(rx_id, "Synced");
        self.flash_tx(tx_id, "Synced");
        self.hand_tx = tx_id.to_string();
        self.touched();
    }

    /// Кнопка передатчика.
    pub fn tx_key(&mut self, id: &str, key: Key) {
        let Some(tx) = self.scene.txs.iter().find(|t| t.id == id).cloned() else {
            return;
        };
        if !tx.on {
            return;
        }
        let nav = self.nav_tx(id);
        let r = menu_key(tx_menu(), &nav, &tx, key, 1);
        self.tx_nav.insert(id.to_string(), r.nav);
        if r.dev != tx {
            if let Some(slot) = self.scene.txs.iter_mut().find(|t| t.id == id) {
                *slot = r.dev;
            }
            self.touched();
        }
    }

    /// Включить или выключить передатчик.
    pub fn tx_power(&mut self, id: &str, on: bool) {
        let Some(tx) = self.scene.txs.iter_mut().find(|t| t.id == id) else {
            return;
        };
        tx.on = on;
        let name = tx.lcd_name.trim().to_string();
        let mut nav = Nav::default();
        if on {
            nav.flash = Some(if name.is_empty() { "ON".into() } else { name });
        }
        self.tx_nav.insert(id.to_string(), nav);
        self.touched();
    }

    /// Расчёт площадки, сканирование, сообщения на дисплеях, индикаторы — раз в кадр.
    fn tick(&mut self, sound: &Sound) {
        let now = Instant::now();
        if self.last_eval.is_none_or(|at| now.duration_since(at) >= EVAL) {
            self.last_eval = Some(now);
            let r = evaluate(&self.scene, self.t(), Some(&self.prev_open));
            for x in &r.receivers {
                self.prev_open.insert(x.rx.clone(), x.squelch_open);
            }
            // Soundcheck: на третьем экране база запоминает худший и лучший уровень на каждой антенне
            for x in &r.receivers {
                if self.rx_nav.get(&x.rx).map_or(0, |n| n.view) != 2 {
                    continue;
                }
                let st = self.sc.entry(x.rx.clone()).or_default();
                let a = meter_dbuv(x.a.total_dbm);
                let b =
                    x.b.as_ref()
                        .map_or(f64::NEG_INFINITY, |b| meter_dbuv(b.total_dbm));
                st.min_a = st.min_a.min(a);
                st.max_a = st.max_a.max(a);
                st.min_b = st.min_b.min(b);
                st.max_b = st.max_b.max(b);
            }
            self.tasks = practice(&self.scene, &r);
            self.sim = Some(r);
            self.desk_moved = true;
        }
        if std::mem::take(&mut self.desk_moved) {
            if let (Some(shared), Some(sim)) = (&sound.shared, &self.sim) {
                shared.set(params(&self.scene, sim, &self.desk));
            }
        }
        // сканирование кончилось: занятые ячейки — в память базы
        let done: Vec<String> = self
            .scanning
            .iter()
            .filter(|(_, at)| now.duration_since(**at) >= SCAN)
            .map(|(id, _)| id.clone())
            .collect();
        for id in done {
            self.scanning.remove(&id);
            if let Some(res) = scan_banks(&self.scene, &id, self.t()) {
                if let Some(rx) = self.scene.receivers.iter_mut().find(|r| r.id == id) {
                    rx.busy = Some(res.busy);
                }
                let free: usize = res.free.iter().map(Vec::len).sum();
                self.flash_rx(&id, &format!("Free: {free}"));
                self.touched();
            }
        }
        // короткие сообщения на дисплеях гаснут сами
        let mut seen = Vec::new();
        expire(&mut self.rx_nav, true, &mut self.flashes, &mut seen, now);
        expire(&mut self.tx_nav, false, &mut self.flashes, &mut seen, now);
        self.flashes.retain(|key, _| seen.contains(key));
        // индикаторы: звук или огибающая слогов из модели
        let levels = self.levels(sound);
        let now_ms = self.now_ms();
        self.shown.update(&levels, now_ms);
        for (i, r) in self.scene.receivers.iter().enumerate() {
            if let (Some(st), Some(&v)) = (self.sc.get_mut(&r.id), levels.rx.get(i)) {
                if v.is_finite() {
                    st.af_max = st.af_max.max(v);
                }
            }
        }
    }

    fn levels(&mut self, sound: &Sound) -> Levels {
        match (&sound.shared, sound.state) {
            (Some(shared), SoundState::On) => shared.levels(self.scene.txs.len()),
            _ => {
                let t = self.t();
                virtual_levels(&self.scene, self.sim.as_ref(), t, &mut self.rng)
            }
        }
    }

    /// Что сохранить в файл.
    fn saved(&self, intro: bool) -> Value {
        let mut scene = serde_json::to_value(&self.scene).unwrap_or(Value::Null);
        if let Some(map) = scene.as_object_mut() {
            map.remove("venue");
        }
        json!({
            "start": self.start,
            "venue": self.scene.venue.id,
            "scene": scene,
            "desk": self.desk,
            "intro": intro,
        })
    }
}

/// Сообщение на дисплее гаснет через 1,4 с после того, как появилось. `seen` — какие сообщения ещё
/// горят (ключи `rx:<id>` и `tx:<id>`).
fn expire<D>(
    navs: &mut HashMap<String, Nav<D>>,
    rx: bool,
    flashes: &mut HashMap<String, (String, Instant)>,
    seen: &mut Vec<String>,
    now: Instant,
) {
    for (id, nav) in navs.iter_mut() {
        let Some(flash) = nav.flash.clone() else {
            continue;
        };
        let key = nav_key(rx, id);
        match flashes.get(&key) {
            Some((text, at)) if *text == flash => {
                if now.duration_since(*at) >= FLASH {
                    nav.flash = None;
                    flashes.remove(&key);
                    continue;
                }
            }
            _ => {
                flashes.insert(key.clone(), (flash, now));
            }
        }
        seen.push(key);
    }
}

impl Trainer {
    /// Открыть тренажёр. `file` — где он помнит площадку.
    pub fn open(file: Option<PathBuf>) -> Trainer {
        let saved = file
            .as_deref()
            .and_then(|f| std::fs::read_to_string(f).ok())
            .and_then(|text| serde_json::from_str::<Value>(&text).ok());
        let intro = saved
            .as_ref()
            .and_then(|s| s.get("intro"))
            .and_then(Value::as_bool)
            .unwrap_or(true);
        Trainer {
            file,
            saved,
            intro,
            pack: PackState::Waiting,
            bench: None,
            sound: Sound::default(),
        }
    }

    /// Площадки пришли (или нет).
    pub fn pack_arrived(&mut self, result: Result<Pack, String>) {
        let pack = match result {
            Ok(pack) => pack,
            Err(why) => {
                self.pack = PackState::Failed(why);
                return;
            }
        };
        if pack.ready.is_empty() {
            self.pack = PackState::Failed("в программе MixPilot нет площадок тренажёра".into());
            return;
        }
        if let Err(why) = pack.ready.iter().try_for_each(check_scene) {
            self.pack = PackState::Failed(format!("площадка тренажёра не та: {why}"));
            return;
        }
        if self.bench.is_none() {
            self.bench = Some(restore(&pack, self.saved.take()));
        }
        self.pack = PackState::Ready(pack);
    }

    pub fn pack(&self) -> Option<&Pack> {
        match &self.pack {
            PackState::Ready(pack) => Some(pack),
            _ => None,
        }
    }

    /// Раз в кадр, до рисования.
    pub fn tick(&mut self) {
        let Some(bench) = &mut self.bench else {
            return;
        };
        bench.tick(&self.sound);
        if bench.changed.is_some_and(|at| at.elapsed() >= SAVE_AFTER) {
            bench.changed = None;
            self.save();
        }
    }

    /// Записать площадку в файл.
    pub fn save(&self) {
        let (Some(file), Some(bench)) = (&self.file, &self.bench) else {
            if let (Some(file), None) = (&self.file, &self.bench) {
                // площадок ещё нет: запомнить хотя бы, что вступление прочитано
                if !self.intro {
                    let mut saved = self.saved.clone().unwrap_or_else(|| json!({}));
                    saved["intro"] = json!(false);
                    write(file, &saved);
                }
            }
            return;
        };
        write(file, &bench.saved(self.intro));
    }

    /// «Понятно» во вступлении.
    pub fn hide_intro(&mut self) {
        self.intro = false;
        self.save();
    }

    /// Начать заново: готовый комплект или из коробки, на площадке `venue`.
    pub fn restart(&mut self, start: Start, venue: &str, server: &mut dyn crate::link::Server) {
        let Some(pack) = self.pack() else {
            return;
        };
        let Some(scene) = pack.fresh(start, venue) else {
            return;
        };
        let desk = Desk::fresh(&scene);
        let old = self.bench.take();
        let mut bench = Bench::new(start, scene, desk);
        if let Some(old) = &old {
            // база и передатчик в руках — те же, если они есть на новой площадке
            if bench.scene.receivers.iter().any(|r| r.id == old.active_rx) {
                bench.active_rx = old.active_rx.clone();
            }
            if bench.scene.txs.iter().any(|t| t.id == old.hand_tx) {
                bench.hand_tx = old.hand_tx.clone();
            }
            bench.plan = old.plan.reset();
        }
        bench.touched();
        self.bench = Some(bench);
        self.save();
        // другие певцы — другие голоса: звук загружается заново
        if self.sound.state == SoundState::On
            && self.order() != self.sound.song.as_ref().map(|s| s.order.clone())
        {
            self.sound_off();
            self.sound_on(server);
        }
    }

    /// Певцы по порядку передатчиков площадки.
    fn order(&self) -> Option<Vec<String>> {
        self.bench
            .as_ref()
            .map(|b| b.scene.txs.iter().map(|t| t.performer.clone()).collect())
    }

    /// «▶ Звук».
    pub fn sound_on(&mut self, server: &mut dyn crate::link::Server) {
        self.sound.error = None;
        let Some(order) = self.order() else {
            return;
        };
        let config = output::default_config();
        if let Some(song) = self.sound.song.clone() {
            if song.order == order && song.rate == config.rate {
                self.play(song, config);
                return;
            }
        }
        let recording = self.pack().and_then(|p| p.song.clone());
        self.sound.state = SoundState::Loading { done: 0, total: 0 };
        server.request(Request::RfSong(SongAsk {
            recording,
            order,
            rate: config.rate,
        }));
        self.sound.config = Some(config);
    }

    /// «■ Звук».
    pub fn sound_off(&mut self) {
        self.sound.out = None;
        self.sound.shared = None;
        self.sound.config = None;
        self.sound.state = SoundState::Off;
    }

    pub fn song_progress(&mut self, done: u32, total: u32) {
        if let SoundState::Loading { .. } = self.sound.state {
            self.sound.state = SoundState::Loading { done, total };
        }
    }

    /// Голоса загрузились: играть, если звук всё ещё ждут.
    pub fn song_arrived(&mut self, loaded: Loaded) {
        self.sound.synth = Some(loaded.synth);
        self.sound.detail = loaded.detail;
        self.sound.song = Some(loaded.song.clone());
        if !matches!(self.sound.state, SoundState::Loading { .. }) {
            return;
        }
        let config = self.sound.config.take().unwrap_or_else(output::default_config);
        if config.rate != loaded.song.rate {
            self.sound.state = SoundState::Off;
            self.sound.error =
                Some("звуковая карта сменилась, пока грузились голоса — нажмите «▶ Звук» ещё раз".into());
            return;
        }
        self.play(loaded.song, config);
    }

    fn play(&mut self, song: Arc<Song>, config: output::OutputConfig) {
        let Some(bench) = &mut self.bench else {
            return;
        };
        let n = bench.scene.txs.len();
        let shared = Shared::new(n);
        if let Some(sim) = &bench.sim {
            shared.set(params(&bench.scene, sim, &bench.desk));
        }
        match output::start(config, Engine::new(song, shared.clone())) {
            Ok(out) => {
                self.sound.out = Some(out);
                self.sound.shared = Some(shared);
                self.sound.state = SoundState::On;
            }
            Err(why) => {
                self.sound.error = Some(why);
                self.sound.state = SoundState::Off;
            }
        }
    }
}

impl Drop for Trainer {
    fn drop(&mut self) {
        self.sound_off();
        if self.bench.as_ref().is_some_and(|b| b.changed.is_some()) {
            self.save();
        }
    }
}

fn write(file: &std::path::Path, value: &Value) {
    if let Some(dir) = file.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let _ = std::fs::write(file, format!("{value:#}\n"));
}

/// Сохранённая площадка, если её формат ещё тот; иначе — новая «из коробки» на первой площадке.
fn restore(pack: &Pack, saved: Option<Value>) -> Bench {
    let start = saved
        .as_ref()
        .and_then(|s| s.get("start"))
        .and_then(|v| serde_json::from_value::<Start>(v.clone()).ok())
        .unwrap_or(Start::Factory);
    let first = pack.ready[0].venue.id.clone();
    let venue = saved
        .as_ref()
        .and_then(|s| s.get("venue"))
        .and_then(Value::as_str)
        .filter(|id| pack.ready.iter().any(|r| r.venue.id == *id))
        .map(str::to_string);
    let fresh = pack
        .fresh(start, venue.as_deref().unwrap_or(&first))
        .expect("площадки есть");
    let scene = venue
        .as_ref()
        .and(saved.as_ref())
        .and_then(|s| s.get("scene"))
        .and_then(|scene| {
            let mut scene = scene.clone();
            scene
                .as_object_mut()?
                .insert("venue".into(), serde_json::to_value(&fresh.venue).ok()?);
            serde_json::from_value::<Scene>(scene).ok()
        })
        .filter(|s| {
            s.receivers.len() == fresh.receivers.len()
                && s.txs.len() == fresh.txs.len()
                && check_scene(s).is_ok()
        });
    let restored = scene.is_some();
    let scene = scene.unwrap_or(fresh);
    let desk = saved
        .as_ref()
        .filter(|_| restored)
        .and_then(|s| s.get("desk"))
        .and_then(|d| serde_json::from_value::<Desk>(d.clone()).ok())
        .map(|mut d| {
            for r in &scene.receivers {
                d.fader_db.entry(r.id.clone()).or_insert(0.0);
            }
            d
        })
        .unwrap_or_else(|| Desk::fresh(&scene));
    Bench::new(if restored { start } else { Start::Factory }, scene, desk)
}
