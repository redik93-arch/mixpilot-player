//! Sennheiser ew 500 G3 (диапазон B 626–668 МГц): группы частот, сканирование и синхронизация, полосы ГКРЧ,
//! заводской сброс и меню базы EM 500 G3 и передатчика SKM 500 G3.
//!
//! Сверено с инструкцией EM 500 G3: пункты главного меню и Advanced, Squelch 5–25 dBµV шагом 2 дБ
//! (выключается удержанием ручки влево 3 с на 5 дБ), AF Out −24…+24 дБ шагом 3 дБ, имя до 8 знаков,
//! 20 заводских групп и U1–U6, сканирование (Scan New List / Reset List / Current List), предупреждения,
//! мощность 10 и 30 мВт. Меню SKM 500 G3, варианты эквалайзера и заводские значения — допущения тренажёра.
//! Частоты в группах считает тренажёр (совместимые наборы), с заводскими таблицами они не совпадают.

use std::collections::{BTreeMap, HashSet};
use std::sync::OnceLock;

use crate::catalog::{rx_model, tx_model, Band, RANGE_B};
use crate::freq::{make_banks, DEFAULT_COMPAT};
use crate::model::{channel_level_dbm, prepare, Eq, MuteMode, Preset, RxState, Scene, TxDisplay, TxState};
use crate::units::{dbm_to_dbuv, js_round, num};

// --- группы частот

/// 20 заводских групп: внутри группы частоты совместимы, между группами — нет.
pub fn g3_banks() -> &'static [Vec<f64>] {
    static B: OnceLock<Vec<Vec<f64>>> = OnceLock::new();
    B.get_or_init(|| make_banks(RANGE_B, 20, 32, 25.0, DEFAULT_COMPAT))
}
pub const USER_BANKS: i32 = 6;
pub const USER_CHANNELS: i32 = 32;

pub fn bank_label(b: i32) -> String {
    if b <= 20 {
        b.to_string()
    } else {
        format!("U{}", b - 20)
    }
}
pub fn preset_label(p: Option<Preset>) -> String {
    match p {
        Some(p) => format!("{}.{:02}", bank_label(p.bank), p.ch),
        None => "—".into(),
    }
}
pub fn preset_key(p: Preset) -> String {
    format!("{}.{}", p.bank, p.ch)
}
pub fn channels_in(bank: i32) -> i32 {
    if bank <= 20 {
        g3_banks()
            .get((bank - 1).max(0) as usize)
            .map(|b| b.len() as i32)
            .unwrap_or(0)
    } else {
        USER_CHANNELS
    }
}
/// Частота ячейки; в пользовательских группах — что туда записали (Tune), иначе None.
pub fn preset_freq(p: Preset, user: Option<&BTreeMap<String, f64>>) -> Option<f64> {
    if (1..=20).contains(&p.bank) {
        return g3_banks()
            .get(p.bank as usize - 1)
            .and_then(|b| b.get((p.ch - 1).max(0) as usize).copied().filter(|_| p.ch >= 1));
    }
    user.and_then(|u| u.get(&preset_key(p)).copied())
}

// --- что разрешено (ГКРЧ: решение № 07-20-03-001, приложение 6, ред. от 27.09.2023)

#[derive(Clone, Debug, PartialEq)]
pub struct Legal {
    pub ok: bool,
    pub text: &'static str,
}

pub fn gkrch(f_mhz: f64, power_mw: f64, outdoor: bool) -> Legal {
    let l = |ok, text| Legal { ok, text };
    if (470.0..638.0).contains(&f_mhz) {
        if power_mw <= 5.0 {
            return l(true, "470–638 МГц, до 5 мВт — можно везде");
        }
        if outdoor {
            return l(false, "470–638 МГц на улице — только 5 мВт");
        }
        return if power_mw <= 50.0 {
            l(true, "470–638 МГц, до 50 мВт в помещении")
        } else {
            l(false, "больше 50 мВт нельзя")
        };
    }
    if (638.0..650.0).contains(&f_mhz) {
        return l(false, "638–650 МГц для радиомикрофонов закрыты");
    }
    if (650.0..=758.0).contains(&f_mhz) {
        if outdoor {
            return l(false, "650–758 МГц — только в закрытых помещениях");
        }
        return if power_mw <= 50.0 {
            l(true, "650–758 МГц, до 50 мВт в помещении")
        } else {
            l(false, "больше 50 мВт нельзя")
        };
    }
    l(false, "вне полос, разрешённых радиомикрофонам")
}

// --- заводской сброс, синхронизация, сканирование

/// База «из коробки» (значения — допущение тренажёра).
pub fn rx_factory(rx: &RxState) -> RxState {
    RxState {
        preset: Some(Preset { bank: 1, ch: 1 }),
        freq_mhz: g3_banks()[0][0],
        squelch_dbuv: Some(5.0),
        af_out_db: 0.0,
        attenuator_db: 0.0,
        pilot: false,
        lcd_name: String::new(),
        eq: Eq::Flat,
        auto_lock: false,
        warnings: true,
        busy: None,
        user_freqs: Some(BTreeMap::new()),
        lcd_contrast: Some(8.0),
        ..rx.clone()
    }
}
/// Передатчик «из коробки» (значения — допущение тренажёра).
pub fn tx_factory(tx: &TxState) -> TxState {
    TxState {
        preset: Some(Preset { bank: 1, ch: 1 }),
        freq_mhz: g3_banks()[0][0],
        sensitivity_db: -24.0,
        power_mw: 30.0,
        pilot: false,
        lcd_name: String::new(),
        mute_mode: MuteMode::Af,
        mute_switch: false,
        display: TxDisplay::Freq,
        auto_lock: false,
        user_freqs: Some(BTreeMap::new()),
        lcd_contrast: Some(8.0),
        ..tx.clone()
    }
}

/// Синхронизация по ИК: база передаёт передатчику частоту (и ячейку), имя и pilot.
pub fn sync_tx(rx: &RxState, tx: &TxState) -> TxState {
    let mut user = tx.user_freqs.clone().unwrap_or_default();
    if let Some(p) = rx.preset.filter(|p| p.bank > 20) {
        user.insert(preset_key(p), rx.freq_mhz);
    }
    TxState {
        freq_mhz: rx.freq_mhz,
        preset: rx.preset,
        lcd_name: rx.lcd_name.clone(),
        pilot: rx.pilot,
        user_freqs: Some(user),
        ..tx.clone()
    }
}

#[derive(Clone, Debug)]
pub struct ScanResult {
    /// Занятые ячейки «группа.канал».
    pub busy: Vec<String>,
    /// Свободные каналы по группам 1–20.
    pub free: Vec<Vec<i32>>,
    /// Группа, где свободных больше всего.
    pub best: i32,
    /// Порог, по которому считали, dBµV.
    pub threshold_dbuv: f64,
}

/// Scan New List: база слушает все ячейки заводских групп. Занята ячейка, где в канале что-то есть выше
/// порога squelch (если squelch выключен — выше 5 dBµV).
pub fn scan_banks(scene: &Scene, rx_id: &str, t: f64) -> Option<ScanResult> {
    let rx = scene.receivers.iter().find(|r| r.id == rx_id)?;
    let th = rx.squelch_dbuv.unwrap_or(rx_model(&rx.model).squelch_dbuv.min);
    let mut prep = prepare(scene, t);
    let mut busy = Vec::new();
    let mut free = Vec::new();
    for (b, bank) in g3_banks().iter().enumerate() {
        let mut fr = Vec::new();
        for (c, &f) in bank.iter().enumerate() {
            let (a, bb) = channel_level_dbm(scene, &mut prep, rx, f);
            let dbuv = dbm_to_dbuv(a.max(bb.unwrap_or(f64::NEG_INFINITY)));
            if dbuv >= th {
                busy.push(format!("{}.{}", b + 1, c + 1));
            } else {
                fr.push(c as i32 + 1);
            }
        }
        free.push(fr);
    }
    let mut best = 1;
    for (b, f) in free.iter().enumerate() {
        if f.len() > free[best as usize - 1].len() {
            best = b as i32 + 1;
        }
    }
    Some(ScanResult {
        busy,
        free,
        best,
        threshold_dbuv: th,
    })
}

/// Свободные каналы группы по результату сканирования базы (None — не сканировали).
pub fn free_channels(rx: &RxState, bank: i32) -> Option<Vec<i32>> {
    let busy = rx.busy.as_ref()?;
    if bank > 20 {
        return None;
    }
    let busy: HashSet<&str> = busy.iter().map(|s| s.as_str()).collect();
    Some(
        (1..=channels_in(bank))
            .filter(|c| !busy.contains(format!("{bank}.{c}").as_str()))
            .collect(),
    )
}

/// Четыре деления батареи, как на дисплее G3: 3 — полная … 0 — пора менять (мигает).
pub fn battery_bars(b: f64) -> u8 {
    if b > 0.7 {
        3
    } else if b > 0.3 {
        2
    } else if b > 0.1 {
        1
    } else {
        0
    }
}

// --- меню

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Set,
    Esc,
    Up,
    Down,
    /// Удержание ручки влево (3 с): выключить squelch.
    HoldLeft,
}

/// Значение пункта меню.
#[derive(Clone, Debug, PartialEq)]
pub enum Val {
    Num(f64),
    Bool(bool),
    Text(&'static str),
    Null,
}

impl Val {
    fn num(&self) -> Option<f64> {
        match self {
            Val::Num(v) => Some(*v),
            _ => None,
        }
    }
    fn shown(&self) -> String {
        match self {
            Val::Num(v) => num(*v),
            Val::Bool(b) => b.to_string(),
            Val::Text(t) => t.to_string(),
            Val::Null => "Off".into(),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Opt {
    pub v: Val,
    pub text: String,
}

/// Прибор с меню: база или передатчик.
pub trait Device: Clone {
    fn preset(&self) -> Option<Preset>;
    fn set_preset(&mut self, p: Option<Preset>);
    fn freq(&self) -> f64;
    fn set_freq(&mut self, f: f64);
    fn user_freqs(&self) -> Option<&BTreeMap<String, f64>>;
    fn user_freqs_mut(&mut self) -> &mut BTreeMap<String, f64>;
    fn lcd_name(&self) -> &str;
    fn set_lcd_name(&mut self, s: String);
    fn band(&self) -> Band;
    /// Результат сканирования (только у базы).
    fn rx(&self) -> Option<&RxState> {
        None
    }
}

impl Device for RxState {
    fn preset(&self) -> Option<Preset> {
        self.preset
    }
    fn set_preset(&mut self, p: Option<Preset>) {
        self.preset = p;
    }
    fn freq(&self) -> f64 {
        self.freq_mhz
    }
    fn set_freq(&mut self, f: f64) {
        self.freq_mhz = f;
    }
    fn user_freqs(&self) -> Option<&BTreeMap<String, f64>> {
        self.user_freqs.as_ref()
    }
    fn user_freqs_mut(&mut self) -> &mut BTreeMap<String, f64> {
        self.user_freqs.get_or_insert_with(BTreeMap::new)
    }
    fn lcd_name(&self) -> &str {
        &self.lcd_name
    }
    fn set_lcd_name(&mut self, s: String) {
        self.lcd_name = s;
    }
    fn band(&self) -> Band {
        rx_model(&self.model).band
    }
    fn rx(&self) -> Option<&RxState> {
        Some(self)
    }
}

impl Device for TxState {
    fn preset(&self) -> Option<Preset> {
        self.preset
    }
    fn set_preset(&mut self, p: Option<Preset>) {
        self.preset = p;
    }
    fn freq(&self) -> f64 {
        self.freq_mhz
    }
    fn set_freq(&mut self, f: f64) {
        self.freq_mhz = f;
    }
    fn user_freqs(&self) -> Option<&BTreeMap<String, f64>> {
        self.user_freqs.as_ref()
    }
    fn user_freqs_mut(&mut self) -> &mut BTreeMap<String, f64> {
        self.user_freqs.get_or_insert_with(BTreeMap::new)
    }
    fn lcd_name(&self) -> &str {
        &self.lcd_name
    }
    fn set_lcd_name(&mut self, s: String) {
        self.lcd_name = s;
    }
    fn band(&self) -> Band {
        tx_model(&self.model).band
    }
}

pub enum Kind<D> {
    /// Значение из списка: `live` — действует сразу, пока крутишь (SET — сохранить, ESC — вернуть).
    Value {
        opts: fn(&D) -> Vec<Opt>,
        get: fn(&D) -> Val,
        set: fn(&D, &Val) -> D,
        live: bool,
    },
    Menu(Vec<Item<D>>),
    /// Команда наружу: scan, reset-list, sync.
    Action(&'static str),
    Exit,
    Info(fn(&D) -> String),
    Preset,
    Current,
    Tune,
    Name,
}

pub struct Item<D> {
    pub id: &'static str,
    /// Как на дисплее прибора.
    pub label: &'static str,
    /// Что это, по-русски (подсказка рядом с дисплеем).
    pub hint: &'static str,
    pub kind: Kind<D>,
}

/// Что меняем сейчас.
#[derive(Clone, Debug, PartialEq)]
pub enum Draft {
    Val(Val),
    Preset(Preset),
    Freq(f64),
    Name(Vec<char>),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Edit<D> {
    pub draft: Draft,
    pub stage: usize,
    pub orig: D,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Nav<D> {
    /// [] — стандартный экран; [i] — пункт i главного меню; [i, j] — пункт j подменю i.
    pub path: Vec<usize>,
    pub edit: Option<Edit<D>>,
    /// Какой стандартный экран показан (у базы: параметры, группа и канал, Soundcheck).
    pub view: usize,
    /// Короткое сообщение на дисплее (Stored, Sync…).
    pub flash: Option<String>,
}

impl<D> Default for Nav<D> {
    fn default() -> Self {
        Nav {
            path: Vec::new(),
            edit: None,
            view: 0,
            flash: None,
        }
    }
}

const NAME_CHARS: &str = " ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789-+/*.#";
pub const NAME_LEN: usize = 8;

fn on_off() -> Vec<Opt> {
    vec![
        Opt {
            v: Val::Bool(true),
            text: "On".into(),
        },
        Opt {
            v: Val::Bool(false),
            text: "Off".into(),
        },
    ]
}
fn no_yes() -> Vec<Opt> {
    vec![
        Opt {
            v: Val::Bool(false),
            text: "No".into(),
        },
        Opt {
            v: Val::Bool(true),
            text: "Yes".into(),
        },
    ]
}
fn db_text(v: f64) -> String {
    crate::units::fmt_db(v)
}
fn steps(min: f64, max: f64, step: f64, text: impl Fn(f64) -> String) -> Vec<Opt> {
    let mut o = Vec::new();
    let mut v = min;
    while v <= max {
        o.push(Opt {
            v: Val::Num(v),
            text: text(v),
        });
        v += step;
    }
    o
}
const EQ_OPTS: [(Eq, &str, &str); 4] = [
    (Eq::Flat, "flat", "Flat"),
    (Eq::LowCut, "lowcut", "Low Cut"),
    (Eq::LowCutHighBoost, "lowcut-hb", "Low Cut/High Boost"),
    (Eq::HighBoost, "hb", "High Boost"),
];
pub fn eq_text(e: Eq) -> &'static str {
    EQ_OPTS.iter().find(|o| o.0 == e).map(|o| o.2).unwrap_or("Flat")
}
fn val_bool(v: &Val) -> bool {
    matches!(v, Val::Bool(true))
}
fn contrast_opts<D>(_: &D) -> Vec<Opt> {
    (1..=16)
        .map(|k| Opt {
            v: Val::Num(k as f64),
            text: k.to_string(),
        })
        .collect()
}
fn info_none<D>(_: &D) -> String {
    "нет в симуляторе".into()
}
fn info_sw<D>(_: &D) -> String {
    "SIM 1.0".into()
}

fn rx_menu_items() -> Vec<Item<RxState>> {
    vec![
        Item {
            id: "squelch",
            label: "Squelch",
            hint: "порог шумоподавителя: ниже него база молчит. Выше — тише эфир, но меньше дальность",
            kind: Kind::Value {
                opts: |d| {
                    let m = rx_model(&d.model).squelch_dbuv;
                    steps(m.min, m.max, m.step, |v| format!("{} dB", num(v)))
                },
                get: |d| d.squelch_dbuv.map(Val::Num).unwrap_or(Val::Null),
                set: |d, v| RxState { squelch_dbuv: v.num(), ..d.clone() },
                live: true,
            },
        },
        Item {
            id: "easy",
            label: "Easy Setup",
            hint: "поиск свободных частот и синхронизация с передатчиком",
            kind: Kind::Menu(vec![
                Item {
                    id: "reset-list",
                    label: "Reset List",
                    hint: "забыть результат сканирования: все ячейки снова свободны",
                    kind: Kind::Action("reset-list"),
                },
                Item {
                    id: "scan",
                    label: "Scan New List",
                    hint: "прослушать все ячейки и отметить занятые (порог — squelch). Свои передатчики на время скана выключите",
                    kind: Kind::Action("scan"),
                },
                Item {
                    id: "current",
                    label: "Current List",
                    hint: "выбрать свободную ячейку по результату сканирования",
                    kind: Kind::Current,
                },
                Item {
                    id: "sync",
                    label: "Sync",
                    hint: "передать частоту, имя и pilot на передатчик: поднесите его ИК-окном к базе",
                    kind: Kind::Action("sync"),
                },
                Item { id: "exit", label: "Exit", hint: "назад", kind: Kind::Exit },
            ]),
        },
        Item {
            id: "preset",
            label: "Frequency Preset",
            hint: "группа и канал: внутри одной группы частоты совместимы между собой",
            kind: Kind::Preset,
        },
        Item { id: "name", label: "Name", hint: "имя на дисплее, до 8 знаков", kind: Kind::Name },
        Item {
            id: "afout",
            label: "AF Out",
            hint: "уровень выхода базы под вход пульта: микрофонный вход −24…−6, линейный 0…+18",
            kind: Kind::Value {
                opts: |d| {
                    let m = rx_model(&d.model).af_out_db;
                    steps(m.min, m.max, m.step, db_text)
                },
                get: |d| Val::Num(d.af_out_db),
                set: |d, v| RxState { af_out_db: v.num().unwrap_or(d.af_out_db), ..d.clone() },
                live: true,
            },
        },
        Item {
            id: "eq",
            label: "Equalizer",
            hint: "тембр выхода базы",
            kind: Kind::Value {
                opts: |_| EQ_OPTS.iter().map(|o| Opt { v: Val::Text(o.1), text: o.2.into() }).collect(),
                get: |d| Val::Text(EQ_OPTS.iter().find(|o| o.0 == d.eq).map(|o| o.1).unwrap_or("flat")),
                set: |d, v| {
                    let eq = EQ_OPTS.iter().find(|o| Val::Text(o.1) == *v).map(|o| o.0).unwrap_or(d.eq);
                    RxState { eq, ..d.clone() }
                },
                live: true,
            },
        },
        Item {
            id: "lock",
            label: "Auto Lock",
            hint: "блокировка кнопок (в симуляторе только значок)",
            kind: Kind::Value {
                opts: |_| on_off(),
                get: |d| Val::Bool(d.auto_lock),
                set: |d, v| RxState { auto_lock: val_bool(v), ..d.clone() },
                live: false,
            },
        },
        Item {
            id: "adv",
            label: "Advanced",
            hint: "расширенное меню",
            kind: Kind::Menu(vec![
                Item {
                    id: "tune",
                    label: "Tune",
                    hint: "частота вручную шагом 25 кГц; из заводской группы запишется в U1.01",
                    kind: Kind::Tune,
                },
                Item { id: "tuner", label: "Guitar Tuner", hint: "тюнер для гитары — в симуляторе нет", kind: Kind::Info(info_none) },
                Item {
                    id: "syncset",
                    label: "Sync Settings",
                    hint: "что передаёт Sync",
                    kind: Kind::Info(|_| "частота, имя, pilot".into()),
                },
                Item {
                    id: "pilot",
                    label: "Pilot Tone",
                    hint: "база открывается только для передатчика с pilot-тоном и показывает его батарею. Включать на обоих",
                    kind: Kind::Value {
                        opts: |_| on_off(),
                        get: |d| Val::Bool(d.pilot),
                        set: |d, v| RxState { pilot: val_bool(v), ..d.clone() },
                        live: false,
                    },
                },
                Item {
                    id: "warnings",
                    label: "Warnings",
                    hint: "предупреждения RF Min / RF Max / AF Max на дисплее",
                    kind: Kind::Value {
                        opts: |_| on_off(),
                        get: |d| Val::Bool(d.warnings),
                        set: |d, v| RxState { warnings: val_bool(v), ..d.clone() },
                        live: false,
                    },
                },
                Item {
                    id: "contrast",
                    label: "LCD Contrast",
                    hint: "контраст дисплея",
                    kind: Kind::Value {
                        opts: contrast_opts,
                        get: |d| Val::Num(d.lcd_contrast.unwrap_or(8.0)),
                        set: |d, v| RxState { lcd_contrast: v.num(), ..d.clone() },
                        live: true,
                    },
                },
                Item {
                    id: "reset",
                    label: "Reset",
                    hint: "вернуть заводские настройки",
                    kind: Kind::Value {
                        opts: |_| no_yes(),
                        get: |_| Val::Bool(false),
                        set: |d, v| if val_bool(v) { rx_factory(d) } else { d.clone() },
                        live: false,
                    },
                },
                Item { id: "ip", label: "IP-Address", hint: "сеть для программы WSM — в симуляторе нет", kind: Kind::Info(info_none) },
                Item { id: "sw", label: "Software Revision", hint: "версия", kind: Kind::Info(info_sw) },
                Item { id: "exit", label: "Exit", hint: "назад", kind: Kind::Exit },
            ]),
        },
        Item { id: "exit", label: "Exit", hint: "выйти из меню", kind: Kind::Exit },
    ]
}

fn tx_menu_items() -> Vec<Item<TxState>> {
    vec![
        Item {
            id: "sens",
            label: "Sensitivity",
            hint: "чувствительность входа: по самому громкому звуку пики у самого PEAK, но без него",
            kind: Kind::Value {
                opts: |d| {
                    let mut s = tx_model(&d.model).sensitivity_db.clone();
                    s.sort_by(|a, b| a.total_cmp(b));
                    s.into_iter().map(|v| Opt { v: Val::Num(v), text: db_text(v) }).collect()
                },
                get: |d| Val::Num(d.sensitivity_db),
                set: |d, v| TxState { sensitivity_db: v.num().unwrap_or(d.sensitivity_db), ..d.clone() },
                live: true,
            },
        },
        Item {
            id: "preset",
            label: "Frequency Preset",
            hint: "группа и канал — те же, что на базе (проще через Sync с базы)",
            kind: Kind::Preset,
        },
        Item { id: "name", label: "Name", hint: "имя на дисплее, до 8 знаков", kind: Kind::Name },
        Item {
            id: "display",
            label: "Display",
            hint: "что крупно на дисплее",
            kind: Kind::Value {
                opts: |_| {
                    vec![
                        Opt { v: Val::Text("freq"), text: "Frequency".into() },
                        Opt { v: Val::Text("name"), text: "Name".into() },
                        Opt { v: Val::Text("channel"), text: "Channel".into() },
                    ]
                },
                get: |d| {
                    Val::Text(match d.display {
                        TxDisplay::Freq => "freq",
                        TxDisplay::Name => "name",
                        TxDisplay::Channel => "channel",
                    })
                },
                set: |d, v| {
                    let display = match v {
                        Val::Text("name") => TxDisplay::Name,
                        Val::Text("channel") => TxDisplay::Channel,
                        Val::Text("freq") => TxDisplay::Freq,
                        _ => d.display,
                    };
                    TxState { display, ..d.clone() }
                },
                live: false,
            },
        },
        Item {
            id: "mute",
            label: "Mute Mode",
            hint: "что делает переключатель MUTE: ничего, глушит звук (несущая остаётся) или выключает несущую",
            kind: Kind::Value {
                opts: |_| {
                    vec![
                        Opt { v: Val::Text("off"), text: "Disabled".into() },
                        Opt { v: Val::Text("af"), text: "AF On/Off".into() },
                        Opt { v: Val::Text("rf"), text: "RF On/Off".into() },
                    ]
                },
                get: |d| {
                    Val::Text(match d.mute_mode {
                        MuteMode::Off => "off",
                        MuteMode::Af => "af",
                        MuteMode::Rf => "rf",
                    })
                },
                set: |d, v| {
                    let mute_mode = match v {
                        Val::Text("off") => MuteMode::Off,
                        Val::Text("af") => MuteMode::Af,
                        Val::Text("rf") => MuteMode::Rf,
                        _ => d.mute_mode,
                    };
                    TxState { mute_mode, ..d.clone() }
                },
                live: false,
            },
        },
        Item {
            id: "lock",
            label: "Auto Lock",
            hint: "блокировка кнопок (в симуляторе только значок)",
            kind: Kind::Value {
                opts: |_| on_off(),
                get: |d| Val::Bool(d.auto_lock),
                set: |d, v| TxState { auto_lock: val_bool(v), ..d.clone() },
                live: false,
            },
        },
        Item {
            id: "adv",
            label: "Advanced",
            hint: "расширенное меню",
            kind: Kind::Menu(vec![
                Item {
                    id: "tune",
                    label: "Tune",
                    hint: "частота вручную шагом 25 кГц; из заводской группы запишется в U1.01",
                    kind: Kind::Tune,
                },
                Item {
                    id: "pilot",
                    label: "Pilot Tone",
                    hint: "pilot-тон: включать вместе с базой",
                    kind: Kind::Value {
                        opts: |_| on_off(),
                        get: |d| Val::Bool(d.pilot),
                        set: |d, v| TxState { pilot: val_bool(v), ..d.clone() },
                        live: false,
                    },
                },
                Item {
                    id: "power",
                    label: "RF Power",
                    hint: "мощность: минимально достаточная. Меньше мощность — меньше интермодуляции и дольше батарея",
                    kind: Kind::Value {
                        opts: |d| {
                            tx_model(&d.model)
                                .powers_mw
                                .iter()
                                .map(|&v| Opt {
                                    v: Val::Num(v),
                                    text: if v <= 10.0 { format!("Low {} mW", num(v)) } else { format!("Standard {} mW", num(v)) },
                                })
                                .collect()
                        },
                        get: |d| Val::Num(d.power_mw),
                        set: |d, v| TxState { power_mw: v.num().unwrap_or(d.power_mw), ..d.clone() },
                        live: false,
                    },
                },
                Item {
                    id: "contrast",
                    label: "LCD Contrast",
                    hint: "контраст дисплея",
                    kind: Kind::Value {
                        opts: contrast_opts,
                        get: |d| Val::Num(d.lcd_contrast.unwrap_or(8.0)),
                        set: |d, v| TxState { lcd_contrast: v.num(), ..d.clone() },
                        live: true,
                    },
                },
                Item {
                    id: "reset",
                    label: "Reset",
                    hint: "вернуть заводские настройки",
                    kind: Kind::Value {
                        opts: |_| no_yes(),
                        get: |_| Val::Bool(false),
                        set: |d, v| if val_bool(v) { tx_factory(d) } else { d.clone() },
                        live: false,
                    },
                },
                Item { id: "sw", label: "Software Revision", hint: "версия", kind: Kind::Info(info_sw) },
                Item { id: "exit", label: "Exit", hint: "назад", kind: Kind::Exit },
            ]),
        },
        Item { id: "exit", label: "Exit", hint: "выйти из меню", kind: Kind::Exit },
    ]
}

/// Меню базы EM 500 G3.
pub fn rx_menu() -> &'static [Item<RxState>] {
    static M: OnceLock<Vec<Item<RxState>>> = OnceLock::new();
    M.get_or_init(rx_menu_items)
}
/// Меню передатчика SKM 500 G3.
pub fn tx_menu() -> &'static [Item<TxState>] {
    static M: OnceLock<Vec<Item<TxState>>> = OnceLock::new();
    M.get_or_init(tx_menu_items)
}

/// Пункт, на котором стоит курсор (None — стандартный экран), и список, где он лежит.
pub fn current_item<'a, D>(root: &'a [Item<D>], nav: &Nav<D>) -> Option<(&'a Item<D>, &'a [Item<D>])> {
    let (&last, head) = nav.path.split_last()?;
    let mut list = root;
    for &k in head {
        match list.get(k).map(|i| &i.kind) {
            Some(Kind::Menu(items)) => list = items,
            _ => return None,
        }
    }
    list.get(last).map(|item| (item, list))
}

fn cycle(n: usize, i: usize, d: i32) -> usize {
    if n == 0 {
        0
    } else {
        ((i as i64 + d as i64 + n as i64) % n as i64) as usize
    }
}
fn clamp_freq(f: f64, lo: f64, hi: f64) -> f64 {
    js_round(f.max(lo).min(hi) * 1000.0) / 1000.0
}

/// Выбранная ячейка → частота прибора (для пользовательской группы — из памяти прибора).
fn apply_preset<D: Device>(dev: &D, p: Preset) -> D {
    let mut d = dev.clone();
    let f = preset_freq(p, dev.user_freqs());
    d.set_preset(Some(p));
    if let Some(f) = f {
        d.set_freq(f);
    }
    d
}

pub struct KeyResult<D> {
    pub nav: Nav<D>,
    pub dev: D,
    pub cmd: Option<&'static str>,
}

/// Нажатие кнопки на приборе. Стандартный экран: ▲▼ — листать экраны, SET — меню. В меню: ▲▼ — пункты,
/// SET — войти или изменить, ESC — назад. При изменении: ▲▼ — значение, SET — сохранить (Stored), ESC —
/// отменить.
pub fn menu_key<D: Device>(root: &[Item<D>], nav: &Nav<D>, dev: &D, key: Key, views: usize) -> KeyResult<D> {
    let mut n0 = nav.clone();
    n0.flash = None;
    let same = |n: Nav<D>| KeyResult {
        nav: n,
        dev: dev.clone(),
        cmd: None,
    };
    if nav.path.is_empty() {
        return match key {
            Key::Set => same(Nav { path: vec![0], ..n0 }),
            Key::Up | Key::Down => {
                let view = cycle(views, nav.view, if key == Key::Up { 1 } else { -1 });
                same(Nav { view, ..n0 })
            }
            _ => same(n0),
        };
    }
    let Some((item, list)) = current_item(root, nav) else {
        return same(Nav {
            path: Vec::new(),
            ..n0
        });
    };
    let idx = *nav.path.last().unwrap();
    let up = |p: &[usize]| p[..p.len() - 1].to_vec();
    let dir = if key == Key::Up { 1 } else { -1 };

    // --- изменение значения
    if let Some(e) = &nav.edit {
        let back = |d: D, flash: Option<&str>| KeyResult {
            nav: Nav {
                edit: None,
                flash: flash.map(String::from),
                ..n0.clone()
            },
            dev: d,
            cmd: None,
        };
        let with_edit = |edit: Edit<D>, flash: Option<&str>| Nav {
            edit: Some(edit),
            flash: flash.map(String::from),
            ..n0.clone()
        };
        let is_live = matches!(item.kind, Kind::Value { live: true, .. });
        if key == Key::Esc {
            return back(
                if is_live || matches!(item.kind, Kind::Name) {
                    e.orig.clone()
                } else {
                    dev.clone()
                },
                None,
            );
        }
        match (&item.kind, &e.draft) {
            (Kind::Value { opts, set, live, .. }, Draft::Val(draft)) => {
                let opts = opts(dev);
                if key == Key::HoldLeft && item.id == "squelch" && opts.first().is_some_and(|o| &o.v == draft)
                {
                    let d = set(dev, &Val::Null);
                    return KeyResult {
                        nav: with_edit(
                            Edit {
                                draft: Draft::Val(Val::Null),
                                ..e.clone()
                            },
                            None,
                        ),
                        dev: d,
                        cmd: None,
                    };
                }
                match key {
                    Key::Up | Key::Down => {
                        let mut i = opts
                            .iter()
                            .position(|o| &o.v == draft)
                            .map(|i| i as i64)
                            .unwrap_or(-1);
                        if i < 0 && *draft == Val::Null {
                            // squelch Off: вправо — снова 5 dB
                            if key == Key::Down {
                                return same(n0);
                            }
                            i = -1;
                        }
                        let j = (i + dir as i64).clamp(0, opts.len() as i64 - 1) as usize;
                        let draft = opts[j].v.clone();
                        let d = if *live { set(dev, &draft) } else { dev.clone() };
                        KeyResult {
                            nav: with_edit(
                                Edit {
                                    draft: Draft::Val(draft),
                                    ..e.clone()
                                },
                                None,
                            ),
                            dev: d,
                            cmd: None,
                        }
                    }
                    Key::Set => {
                        let d = set(if *live { &e.orig } else { dev }, draft);
                        if item.id == "reset" && *draft == Val::Bool(true) {
                            KeyResult {
                                nav: Nav {
                                    flash: Some("Reset".into()),
                                    ..Nav::default()
                                },
                                dev: d,
                                cmd: Some("reset"),
                            }
                        } else {
                            back(d, Some("Stored"))
                        }
                    }
                    _ => same(n0),
                }
            }
            (Kind::Preset | Kind::Current, Draft::Preset(p)) => {
                let current = matches!(item.kind, Kind::Current);
                let rx = dev.rx();
                let banks: Vec<i32> = if current {
                    (1..=20)
                        .filter(|&b| {
                            rx.and_then(|r| free_channels(r, b))
                                .is_some_and(|f| !f.is_empty())
                        })
                        .collect()
                } else {
                    (1..=20 + USER_BANKS).collect()
                };
                let chans = |b: i32| -> Vec<i32> {
                    if current {
                        rx.and_then(|r| free_channels(r, b)).unwrap_or_default()
                    } else {
                        (1..=channels_in(b)).collect()
                    }
                };
                match key {
                    Key::Up | Key::Down => {
                        if e.stage == 0 {
                            if banks.is_empty() {
                                return same(n0);
                            }
                            let bi = banks.iter().position(|&b| b == p.bank).unwrap_or(0);
                            let bank = banks[cycle(banks.len(), bi, dir)];
                            let ch = chans(bank).first().copied().unwrap_or(1);
                            return same(with_edit(
                                Edit {
                                    draft: Draft::Preset(Preset { bank, ch }),
                                    ..e.clone()
                                },
                                None,
                            ));
                        }
                        let cs = chans(p.bank);
                        let ci = cs.iter().position(|&c| c == p.ch).unwrap_or(0);
                        let ch = cs.get(cycle(cs.len(), ci, dir)).copied().unwrap_or(1);
                        same(with_edit(
                            Edit {
                                draft: Draft::Preset(Preset { bank: p.bank, ch }),
                                ..e.clone()
                            },
                            None,
                        ))
                    }
                    Key::Set => {
                        if e.stage == 0 {
                            return same(with_edit(
                                Edit {
                                    stage: 1,
                                    ..e.clone()
                                },
                                None,
                            ));
                        }
                        if preset_freq(*p, dev.user_freqs()).is_none() {
                            return same(with_edit(
                                Edit {
                                    stage: 0,
                                    ..e.clone()
                                },
                                Some("Empty"),
                            ));
                        }
                        let d = apply_preset(dev, *p);
                        KeyResult {
                            nav: Nav {
                                edit: None,
                                flash: Some(if current { "Sync?" } else { "Stored" }.into()),
                                ..n0.clone()
                            },
                            dev: d,
                            cmd: None,
                        }
                    }
                    _ => same(n0),
                }
            }
            (Kind::Tune, Draft::Freq(f)) => {
                let band = dev.band();
                match key {
                    Key::Up | Key::Down => {
                        let step = if e.stage == 0 { 1.0 } else { 0.025 };
                        let nf = clamp_freq(f + dir as f64 * step, band.lo, band.hi);
                        same(with_edit(
                            Edit {
                                draft: Draft::Freq(nf),
                                ..e.clone()
                            },
                            None,
                        ))
                    }
                    Key::Set => {
                        if e.stage == 0 {
                            return same(with_edit(
                                Edit {
                                    stage: 1,
                                    ..e.clone()
                                },
                                None,
                            ));
                        }
                        // из заводской группы частота записывается в U1.01, в пользовательской — в текущую ячейку
                        let p = dev
                            .preset()
                            .filter(|p| p.bank > 20)
                            .unwrap_or(Preset { bank: 21, ch: 1 });
                        let mut d = dev.clone();
                        d.set_freq(*f);
                        d.set_preset(Some(p));
                        d.user_freqs_mut().insert(preset_key(p), *f);
                        back(d, Some("Stored"))
                    }
                    _ => same(n0),
                }
            }
            (Kind::Name, Draft::Name(name)) => {
                let mut chars = name.clone();
                while chars.len() < NAME_LEN {
                    chars.push(' ');
                }
                let alphabet: Vec<char> = NAME_CHARS.chars().collect();
                match key {
                    Key::Up | Key::Down => {
                        let st = e.stage.min(chars.len() - 1);
                        let ci = alphabet.iter().position(|&c| c == chars[st]).unwrap_or(0);
                        chars[st] = alphabet[cycle(alphabet.len(), ci, dir)];
                        same(with_edit(
                            Edit {
                                draft: Draft::Name(chars),
                                ..e.clone()
                            },
                            None,
                        ))
                    }
                    Key::Set => {
                        if e.stage < NAME_LEN - 1 {
                            return same(with_edit(
                                Edit {
                                    stage: e.stage + 1,
                                    ..e.clone()
                                },
                                None,
                            ));
                        }
                        let mut d = dev.clone();
                        d.set_lcd_name(chars.iter().collect::<String>().trim_end().to_string());
                        back(d, Some("Stored"))
                    }
                    _ => same(n0),
                }
            }
            _ => back(dev.clone(), None),
        }
    } else {
        // --- список пунктов
        match key {
            Key::Up | Key::Down => {
                let mut path = up(&nav.path);
                path.push(cycle(list.len(), idx, dir));
                same(Nav { path, ..n0 })
            }
            Key::Esc => same(Nav {
                path: up(&nav.path),
                ..n0
            }),
            Key::HoldLeft => same(n0),
            Key::Set => {
                let edit = |draft: Draft, stage: usize| Nav {
                    edit: Some(Edit {
                        draft,
                        stage,
                        orig: dev.clone(),
                    }),
                    ..n0.clone()
                };
                match &item.kind {
                    Kind::Menu(_) => {
                        let mut path = nav.path.clone();
                        path.push(0);
                        same(Nav { path, ..n0 })
                    }
                    Kind::Exit => same(Nav {
                        path: up(&nav.path),
                        ..n0
                    }),
                    Kind::Action(a) => KeyResult {
                        nav: n0,
                        dev: dev.clone(),
                        cmd: Some(a),
                    },
                    Kind::Info(info) => same(Nav {
                        flash: Some(info(dev)),
                        ..n0
                    }),
                    Kind::Value { get, .. } => same(edit(Draft::Val(get(dev)), 0)),
                    Kind::Preset => same(edit(
                        Draft::Preset(dev.preset().unwrap_or(Preset { bank: 1, ch: 1 })),
                        0,
                    )),
                    Kind::Current => {
                        let Some(rx) = dev.rx() else { return same(n0) };
                        if rx.busy.is_none() {
                            return same(Nav {
                                flash: Some("Scan first".into()),
                                ..n0
                            });
                        }
                        let n_free = |b: i32| free_channels(rx, b).map(|f| f.len()).unwrap_or(0);
                        let mut bank = match rx.preset {
                            Some(p) if p.bank <= 20 && n_free(p.bank) > 0 => p.bank,
                            _ => 0,
                        };
                        if bank == 0 {
                            let mut most: i64 = -1;
                            for b in 1..=20 {
                                let n = n_free(b) as i64;
                                if n > most {
                                    most = n;
                                    bank = b;
                                }
                            }
                        }
                        let fc = free_channels(rx, bank).unwrap_or_default();
                        if fc.is_empty() {
                            return same(Nav {
                                flash: Some("No free ch.".into()),
                                ..n0
                            });
                        }
                        let ch = match rx.preset {
                            Some(p) if p.bank == bank && fc.contains(&p.ch) => p.ch,
                            _ => fc[0],
                        };
                        same(edit(Draft::Preset(Preset { bank, ch }), 1))
                    }
                    Kind::Tune => same(edit(Draft::Freq(dev.freq()), 0)),
                    Kind::Name => {
                        let mut chars: Vec<char> = dev.lcd_name().chars().collect();
                        while chars.len() < NAME_LEN {
                            chars.push(' ');
                        }
                        same(edit(Draft::Name(chars), 0))
                    }
                }
            }
        }
    }
}

/// Что показать на дисплее в меню.
#[derive(Clone, Debug, PartialEq)]
pub struct MenuText {
    pub label: &'static str,
    /// Значение (мигает, пока меняем).
    pub value: String,
    /// Строка под ним.
    pub sub: Option<String>,
    pub editing: bool,
    pub hint: &'static str,
    /// В имени — какой знак меняем.
    pub cursor: Option<usize>,
    pub stage: Option<usize>,
}

pub fn menu_text<D: Device>(root: &[Item<D>], nav: &Nav<D>, dev: &D) -> Option<MenuText> {
    let (item, _) = current_item(root, nav)?;
    let e = nav.edit.as_ref();
    let mut sub = None;
    let value = match &item.kind {
        Kind::Value { opts, get, .. } => {
            let v = match e.map(|e| &e.draft) {
                Some(Draft::Val(v)) => v.clone(),
                _ => get(dev),
            };
            if v == Val::Null {
                "Off".into()
            } else {
                opts(dev)
                    .into_iter()
                    .find(|o| o.v == v)
                    .map(|o| o.text)
                    .unwrap_or_else(|| v.shown())
            }
        }
        Kind::Preset | Kind::Current => {
            let p = match e.map(|e| &e.draft) {
                Some(Draft::Preset(p)) => Some(*p),
                _ => dev.preset(),
            };
            let f = p.and_then(|p| preset_freq(p, dev.user_freqs()));
            let mut value = preset_label(p);
            let mut s = format!(
                "{} MHz",
                f.map(|f| format!("{f:.3}")).unwrap_or_else(|| "---.---".into())
            );
            if matches!(item.kind, Kind::Current) && e.is_none() {
                let listed = dev.rx().is_some_and(|r| r.busy.is_some());
                value = if listed { "Free" } else { "No list" }.into();
                s = if listed {
                    "SET — выбрать"
                } else {
                    "сначала Scan"
                }
                .into();
            }
            if let Some(e) = e {
                s += if e.stage == 0 {
                    " · группа"
                } else {
                    " · канал"
                };
            }
            sub = Some(s);
            value
        }
        Kind::Tune => {
            let f = match e.map(|e| &e.draft) {
                Some(Draft::Freq(f)) => *f,
                _ => dev.freq(),
            };
            sub = Some(format!(
                "MHz{}",
                match e {
                    Some(e) if e.stage == 0 => " · шаг 1 МГц",
                    Some(_) => " · шаг 25 кГц",
                    None => "",
                }
            ));
            format!("{f:.3}")
        }
        Kind::Name => match e.map(|e| &e.draft) {
            Some(Draft::Name(n)) => n.iter().collect(),
            _ => {
                if dev.lcd_name().is_empty() {
                    "—".into()
                } else {
                    dev.lcd_name().to_string()
                }
            }
        },
        Kind::Menu(_) => "▶".into(),
        _ => String::new(),
    };
    Some(MenuText {
        label: item.label,
        value,
        sub,
        editing: e.is_some(),
        hint: item.hint,
        cursor: e.filter(|_| matches!(item.kind, Kind::Name)).map(|e| e.stage),
        stage: e.map(|e| e.stage),
    })
}
