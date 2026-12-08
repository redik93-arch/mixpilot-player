//! Состояние площадки (комплект, расстановка, настройки) и расчёт того, что видит и слышит каждая база.
//! Тракт: передатчик → эфир и зал → антенна → (бустер, кабель, сплиттер) → аттенюатор → вход базы →
//! диверсити → squelch и pilot → ЧМ-детектор (шум зависит от запаса сигнала над шумом) → выход AF → вход
//! пульта. Порядок согласования уровней: питание → чувствительность передатчика → мощность → антенный
//! тракт около 0 дБ → вход базы −20…−60 dBm → squelch → выход под вход пульта.

use std::collections::{BTreeMap, HashMap};

use serde::{Deserialize, Serialize};

use crate::catalog::{
    antenna_avg_gain_lin, antenna_model, booster_model, cable_loss_db, cable_model, rx_model, splitter_model,
    tx_model, Diversity, RxModel, TxKind,
};
use crate::propagation::{dist3, link, noise_at_antenna, LinkOpts, LinkResult, RxEnd, TxEnd};
use crate::units::{
    dbm_to_dbuv, dbuv_to_dbm, fspl_db, mw_to_dbm, num, sum_dbm, thermal_noise_dbm, tv_channel_of,
};
use crate::venue::{Pt, Pt3, Venue};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Route {
    pub pts: Vec<Pt>,
    pub speed: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Performer {
    pub id: String,
    pub name: String,
    pub pos: Pt,
    /// Куда смотрит, градусы в плане: 90° — в зал.
    pub facing_deg: f64,
    /// Насколько пики голоса при чувствительности 0 дБ превышают 100 % девиации.
    pub loudness_db: f64,
    /// Маршрут по сцене: точки и скорость, м/с (ходит туда-обратно).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub route: Option<Route>,
}

/// Ячейка частоты: группа 1–20 (заводские) или 21–26 (пользовательские U1–U6) и канал.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Preset {
    pub bank: i32,
    pub ch: i32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MuteMode {
    /// Переключатель MUTE ничего не делает.
    Off,
    /// Глушит звук, несущая остаётся.
    Af,
    /// Выключает несущую.
    Rf,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TxDisplay {
    Freq,
    Name,
    Channel,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TxState {
    pub id: String,
    /// Как зовём в тренажёре (цвет дорожки).
    pub name: String,
    pub color: String,
    pub model: String,
    pub performer: String,
    /// Кнопка ON/OFF.
    pub on: bool,
    pub mute_mode: MuteMode,
    /// Положение переключателя MUTE.
    pub mute_switch: bool,
    #[serde(rename = "freqMHz")]
    pub freq_mhz: f64,
    /// Ячейка, с которой взята частота; None — настроена вручную (Tune).
    pub preset: Option<Preset>,
    pub power_mw: f64,
    pub sensitivity_db: f64,
    pub pilot: bool,
    /// Имя на дисплее прибора (до 8 знаков).
    pub lcd_name: String,
    pub display: TxDisplay,
    pub auto_lock: bool,
    /// Память пользовательских групп U1–U6: «группа.канал» → МГц.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user_freqs: Option<BTreeMap<String, f64>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lcd_contrast: Option<f64>,
    /// Заряд 0…1.
    pub battery: f64,
    /// Как держат: наклон от вертикали.
    pub tilt_deg: f64,
    /// Держат за антенну (низ корпуса ручного).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grip_on_antenna: Option<bool>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AntennaState {
    pub id: String,
    pub name: String,
    pub model: String,
    pub pos: Pt3,
    pub azimuth_deg: f64,
    pub lean_deg: f64,
    /// В закрытом рэке или за ним.
    pub enclosed_db: f64,
    /// Усиление встроенного усилителя активной антенны.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_gain_db: Option<f64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase", rename_all_fields = "camelCase")]
pub enum ChainEl {
    Cable { model: String, length_m: f64 },
    Booster { model: String, gain_db: f64 },
    Splitter { id: String },
}

/// Путь от антенны до входа базы, по порядку.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Feed {
    pub antenna: String,
    pub chain: Vec<ChainEl>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Eq {
    #[serde(rename = "flat")]
    Flat,
    #[serde(rename = "lowcut")]
    LowCut,
    #[serde(rename = "lowcut-hb")]
    LowCutHighBoost,
    #[serde(rename = "hb")]
    HighBoost,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Feeds {
    #[serde(rename = "A")]
    pub a: Feed,
    #[serde(rename = "B", default, skip_serializing_if = "Option::is_none")]
    pub b: Option<Feed>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RxState {
    pub id: String,
    pub name: String,
    pub model: String,
    #[serde(rename = "freqMHz")]
    pub freq_mhz: f64,
    pub preset: Option<Preset>,
    /// Порог squelch, dBµV; None — выключен.
    pub squelch_dbuv: Option<f64>,
    pub af_out_db: f64,
    pub attenuator_db: f64,
    pub pilot: bool,
    pub lcd_name: String,
    pub eq: Eq,
    pub auto_lock: bool,
    /// Показывать на дисплее предупреждения RF Min / RF Max / AF Max.
    pub warnings: bool,
    /// Результат сканирования: занятые ячейки «группа.канал»; None — не сканировали или список сброшен.
    pub busy: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user_freqs: Option<BTreeMap<String, f64>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lcd_contrast: Option<f64>,
    pub feeds: Feeds,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SplitterState {
    pub id: String,
    pub model: String,
    pub bias_on: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Mixer {
    /// Гейн входов пульта, куда приходят базы (по id базы).
    pub gain_db: BTreeMap<String, f64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Scene {
    pub venue: Venue,
    pub performers: Vec<Performer>,
    pub txs: Vec<TxState>,
    pub antennas: Vec<AntennaState>,
    pub splitters: Vec<SplitterState>,
    pub receivers: Vec<RxState>,
    pub mixer: Mixer,
}

#[derive(Clone, Debug)]
pub struct BudgetItem {
    pub label: String,
    pub gain_db: f64,
}

#[derive(Clone, Debug)]
pub struct ChainBudget {
    /// От разъёма антенны до детектора базы (с активной антенной и аттенюатором), дБ.
    pub gain_db: f64,
    /// Коэффициент шума всего тракта, приведённый к антенне, дБ.
    pub nf_db: f64,
    /// Активная антенна получает питание (None — антенна пассивная).
    pub powered: Option<bool>,
    pub items: Vec<BudgetItem>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InterfKind {
    Cochannel,
    Adjacent,
    ImTx,
    ImRx,
}

#[derive(Clone, Debug)]
pub struct Interferer {
    pub kind: InterfKind,
    pub label: String,
    pub dbm: f64,
    pub from: Vec<String>,
}

#[derive(Clone, Debug)]
pub struct Branch {
    pub antenna: String,
    pub budget: ChainBudget,
    /// Наш сигнал на входе базы, dBm (−∞ — не слышно).
    pub wanted_dbm: f64,
    pub link: Option<LinkResult>,
    pub noise_dbm: f64,
    pub interf_dbm: f64,
    pub total_dbm: f64,
    /// Самый сильный сигнал на входе (риск перегруза).
    pub strongest_dbm: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AudioState {
    Clean,
    Noisy,
    Breaking,
    Hiss,
    Interference,
    Silent,
    Muted,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MuteWhy {
    Squelch,
    Pilot,
    TxMute,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ab {
    A,
    B,
}

#[derive(Clone, Debug)]
pub struct RxResult {
    pub rx: String,
    /// Чей передатчик слышит база.
    pub tx: Option<String>,
    pub a: Branch,
    pub b: Option<Branch>,
    pub selected: Ab,
    /// Наш сигнал на выбранном входе.
    pub rf_dbm: f64,
    /// Всё, что пришло в канал: сигнал + шум + помехи (по этому уровню открывается squelch).
    pub input_dbm: f64,
    pub noise_dbm: f64,
    pub interf_dbm: f64,
    pub cnr_db: f64,
    pub sir_db: f64,
    pub squelch_open: bool,
    /// Pilot: None — на базе выключен.
    pub pilot_ok: Option<bool>,
    pub overload: bool,
    /// Почему база молчит.
    pub mute: Option<MuteWhy>,
    pub audio: AudioState,
    /// Шум на выходе относительно 100 % девиации, дБ (0 — шипение во всю силу).
    pub noise_out_db: f64,
    /// Щелчков в секунду у порога ЧМ.
    pub clicks_per_sec: f64,
    /// Чужой звук и свист на выходе относительно 100 % девиации, дБ (−90 — не слышно).
    pub interf_out_db: f64,
    pub interferers: Vec<Interferer>,
    /// Пики модуляции относительно 100 % девиации, дБ (больше 0 — перегруз, горит пик).
    pub modulation_db: Option<f64>,
    pub peak: bool,
    pub out_dbu: Option<f64>,
    pub console_dbfs: Option<f64>,
    /// Заряд батареи передатчика, который база получила с pilot-тоном (None — не знает).
    pub tx_battery: Option<f64>,
}

impl RxResult {
    pub fn branch(&self, which: Ab) -> Option<&Branch> {
        match which {
            Ab::A => Some(&self.a),
            Ab::B => self.b.as_ref(),
        }
    }
}

#[derive(Clone, Debug)]
pub struct SimResult {
    pub t: f64,
    pub receivers: Vec<RxResult>,
}

/// Высота передатчика: ручной у рта, поясной на поясе — над полом сцены.
pub fn tx_height(kind: TxKind) -> f64 {
    match kind {
        TxKind::Handheld => 1.45,
        TxKind::Bodypack => 1.05,
    }
}

/// Пороги поведения ЧМ-приёмника по запасу сигнала над шумом (C/N), дБ.
pub struct CnrLimits {
    pub clean: f64,
    pub noisy: f64,
    pub breaking: f64,
}
pub const CNR: CnrLimits = CnrLimits {
    clean: 20.0,
    noisy: 12.0,
    breaking: 6.0,
};
/// Помеха слышна, когда наш сигнал сильнее неё меньше чем на столько, дБ; дальше ЧМ её «захватывает».
pub const SIR_AUDIBLE: f64 = 15.0;
/// Рабочее окно на входе базы и перегруз.
pub struct RxWindow {
    pub hi: f64,
    pub lo: f64,
    pub overload: f64,
}
pub const RX_WINDOW: RxWindow = RxWindow {
    hi: -20.0,
    lo: -60.0,
    overload: -20.0,
};
/// Потери преобразования в выходном каскаде передатчика при 10 мВт.
pub const TX_IM_LOSS_DB: f64 = 10.0;
/// Вход пульта: 0 dBFS при гейне 0 дБ — это +20 dBu.
pub const CONSOLE_DBU_AT_0DBFS: f64 = 20.0;

/// Где артист сейчас: ходит по маршруту туда-обратно с постоянной скоростью.
pub fn performer_at(p: &Performer, t: f64) -> Pt {
    let Some(r) = &p.route else { return p.pos };
    if r.pts.len() < 2 || r.speed <= 0.0 {
        return p.pos;
    }
    let mut seg = Vec::with_capacity(r.pts.len() - 1);
    let mut total = 0.0;
    for i in 1..r.pts.len() {
        let d = (r.pts[i].x - r.pts[i - 1].x).hypot(r.pts[i].y - r.pts[i - 1].y);
        seg.push(d);
        total += d;
    }
    if total <= 0.0 {
        return p.pos;
    }
    let mut s = (t * r.speed) % (2.0 * total);
    if s > total {
        s = 2.0 * total - s;
    }
    for i in 0..seg.len() {
        if s <= seg[i] || i == seg.len() - 1 {
            let k = if seg[i] > 0.0 { (s / seg[i]).min(1.0) } else { 0.0 };
            return Pt {
                x: r.pts[i].x + k * (r.pts[i + 1].x - r.pts[i].x),
                y: r.pts[i].y + k * (r.pts[i + 1].y - r.pts[i].y),
            };
        }
        s -= seg[i];
    }
    p.pos
}

/// Мощность передатчика с учётом батареи: на севшей (меньше 10 %) падает на 6 дБ, на пустой передатчик
/// молчит.
pub fn tx_power_dbm(tx: &TxState) -> f64 {
    if !tx.on || tx.battery <= 0.0 || (tx.mute_mode == MuteMode::Rf && tx.mute_switch) {
        return f64::NEG_INFINITY;
    }
    mw_to_dbm(tx.power_mw) - if tx.battery < 0.1 { 6.0 } else { 0.0 }
}

/// Бюджет тракта от антенны до детектора: сумма усилений и потерь и шум по Фриису.
pub fn chain_budget(scene: &Scene, feed: &Feed, f_mhz: f64, attenuator_db: f64, rx: &RxModel) -> ChainBudget {
    let mut items = Vec::new();
    let mut stages: Vec<(f64, f64)> = Vec::new(); // (g, nf)
    let ant = scene.antennas.iter().find(|a| a.id == feed.antenna);
    let am = ant.map(|a| antenna_model(&a.model));
    let biased = feed.chain.iter().any(|el| match el {
        ChainEl::Splitter { id } => scene
            .splitters
            .iter()
            .find(|s| &s.id == id)
            .is_some_and(|s| s.bias_on && splitter_model(&s.model).bias),
        _ => false,
    });
    let mut powered = None;
    if let Some(active) = am.and_then(|m| m.active.as_ref()) {
        powered = Some(biased);
        let g = if biased {
            ant.and_then(|a| a.active_gain_db).unwrap_or(active.gains_db[0])
        } else {
            -15.0
        };
        items.push(BudgetItem {
            label: if biased {
                "усилитель активной антенны"
            } else {
                "активная антенна без питания"
            }
            .into(),
            gain_db: g,
        });
        stages.push((g, if biased { active.noise_figure_db } else { 15.0 }));
    }
    for el in &feed.chain {
        match el {
            ChainEl::Cable { model, length_m } => {
                let m = cable_model(model);
                let l = cable_loss_db(m, *length_m, f_mhz);
                items.push(BudgetItem {
                    label: format!("кабель {}, {} м", m.name, num(*length_m)),
                    gain_db: -l,
                });
                stages.push((-l, l));
            }
            ChainEl::Booster { model, gain_db } => {
                let m = booster_model(model);
                items.push(BudgetItem {
                    label: format!("{} +{} дБ", m.name, num(*gain_db)),
                    gain_db: *gain_db,
                });
                stages.push((*gain_db, m.noise_figure_db));
            }
            ChainEl::Splitter { id } => {
                let s = scene.splitters.iter().find(|x| &x.id == id);
                let m = splitter_model(s.map(|s| s.model.as_str()).unwrap_or("p2"));
                items.push(BudgetItem {
                    label: m.name.into(),
                    gain_db: m.gain_db,
                });
                stages.push((m.gain_db, m.noise_figure_db));
            }
        }
    }
    if attenuator_db > 0.0 {
        items.push(BudgetItem {
            label: format!("аттенюатор базы −{} дБ", num(attenuator_db)),
            gain_db: -attenuator_db,
        });
        stages.push((-attenuator_db, attenuator_db));
    }
    stages.push((0.0, rx.noise_figure_db));
    // Фриис: F = F1 + (F2 − 1)/G1 + (F3 − 1)/(G1·G2) + …
    let (mut f, mut g_lin) = (1.0, 1.0);
    for &(g, nf) in &stages {
        f += (10f64.powf(nf / 10.0) - 1.0) / g_lin;
        g_lin *= 10f64.powf(g / 10.0);
    }
    let gain_db = stages[..stages.len() - 1].iter().map(|s| s.0).sum();
    ChainBudget {
        gain_db,
        nf_db: 10.0 * f.log10(),
        powered,
        items,
    }
}

/// Подавление соседнего канала: внутри полосы — 0, дальше растёт; дальше ~430 кГц не мешает совсем.
pub fn adjacent_rejection_db(df_khz: f64, if_half_khz: f64) -> f64 {
    if df_khz <= if_half_khz {
        0.0
    } else {
        (30.0 + (df_khz - if_half_khz) * 0.15).min(80.0)
    }
}

/// Передатчик в точке плана pos (у ручного — у рта, у поясного — на поясе).
pub fn tx_end_at(scene: &Scene, tx: &TxState, pos: Pt, facing_deg: f64) -> TxEnd {
    let m = tx_model(&tx.model);
    TxEnd {
        pos: Pt3 {
            x: pos.x,
            y: pos.y,
            z: scene.venue.floor_z(pos) + tx_height(m.kind),
        },
        facing_deg,
        body_loss_db: m.body_loss_db,
        bodypack: m.kind == TxKind::Bodypack,
        tilt_deg: tx.tilt_deg,
        gain_dbi: m.antenna_gain_dbi,
        hand_on_antenna_db: if tx.grip_on_antenna == Some(true) {
            12.0
        } else {
            0.0
        },
    }
}

fn tx_end(scene: &Scene, tx: &TxState, t: f64) -> TxEnd {
    match scene.performers.iter().find(|p| p.id == tx.performer) {
        Some(p) => tx_end_at(scene, tx, performer_at(p, t), p.facing_deg),
        None => tx_end_at(
            scene,
            tx,
            Pt {
                x: scene.venue.width / 2.0,
                y: 3.0,
            },
            90.0,
        ),
    }
}

pub fn rx_end(a: &AntennaState) -> RxEnd {
    RxEnd {
        pos: a.pos,
        azimuth_deg: a.azimuth_deg,
        model: antenna_model(&a.model),
        lean_deg: a.lean_deg,
        enclosed_db: a.enclosed_db,
    }
}

/// Число для «дыхания» уровня: своё у каждого пути (передатчик + антенна).
fn seed_of(s: &str) -> f64 {
    let mut h: i64 = 7;
    for c in s.encode_utf16() {
        h = (h * 31 + c as i64) % 10007;
    }
    h as f64 / 1000.0
}

pub struct ImTx {
    pub f_mhz: f64,
    pub dbm: f64,
    pub src: TxEnd,
    pub from: Vec<String>,
}

/// Что нужно один раз на момент t: где передатчики, кто в эфире, продукты интермодуляции передатчиков,
/// кэш путей.
pub struct Prep {
    pub t: f64,
    pub ends: HashMap<String, TxEnd>,
    /// Индексы передатчиков площадки, которые в эфире.
    pub live: Vec<usize>,
    pub im_tx: Vec<ImTx>,
    pub links: HashMap<String, LinkResult>,
}

/// Передатчик излучает несущую: включён, батарея не пустая, MUTE в режиме RF не нажат.
pub fn tx_on_air(tx: &TxState) -> bool {
    tx_power_dbm(tx).is_finite()
}
/// Звук передатчика заглушён переключателем MUTE в режиме AF.
pub fn tx_audio_muted(tx: &TxState) -> bool {
    tx.mute_mode == MuteMode::Af && tx.mute_switch
}

pub fn prepare(scene: &Scene, t: f64) -> Prep {
    let ends: HashMap<String, TxEnd> = scene
        .txs
        .iter()
        .map(|tx| (tx.id.clone(), tx_end(scene, tx, t)))
        .collect();
    let live: Vec<usize> = (0..scene.txs.len())
        .filter(|&i| tx_on_air(&scene.txs[i]))
        .collect();
    // интермодуляция в передатчиках: несущая соседнего передатчика через обе антенны попадает в выходной
    // каскад, смешивается с собственной (2·Fa − Fb) и излучается его антенной. Продукт слабеет с квадратом
    // расстояния и растёт с квадратом мощности
    let mut im_tx = Vec::new();
    for &ai in &live {
        for &bi in &live {
            if ai == bi {
                continue;
            }
            let (a, b) = (&scene.txs[ai], &scene.txs[bi]);
            let (ea, eb) = (&ends[&a.id], &ends[&b.id]);
            let d = dist3(ea.pos, eb.pos).max(0.2);
            let injected = tx_power_dbm(b) + eb.gain_dbi + ea.gain_dbi - fspl_db(d, b.freq_mhz);
            im_tx.push(ImTx {
                f_mhz: 2.0 * a.freq_mhz - b.freq_mhz,
                dbm: injected + (tx_power_dbm(a) - 10.0) - TX_IM_LOSS_DB,
                src: ea.clone(),
                from: vec![a.id.clone(), b.id.clone()],
            });
        }
    }
    Prep {
        t,
        ends,
        live,
        im_tx,
        links: HashMap::new(),
    }
}

fn empty_prep() -> Prep {
    Prep {
        t: 0.0,
        ends: HashMap::new(),
        live: Vec::new(),
        im_tx: Vec::new(),
        links: HashMap::new(),
    }
}

/// Имена передатчиков без повторов: «Первый + Второй».
fn names(scene: &Scene, ids: &[String]) -> String {
    let mut seen: Vec<&str> = Vec::new();
    for id in ids {
        if !seen.contains(&id.as_str()) {
            seen.push(id);
        }
    }
    seen.iter()
        .map(|id| {
            scene
                .txs
                .iter()
                .find(|x| x.id == *id)
                .map(|x| x.name.clone())
                .unwrap_or_else(|| id.to_string())
        })
        .collect::<Vec<_>>()
        .join(" + ")
}

struct BranchX {
    branch: Branch,
    wanted: Option<String>,
    interferers: Vec<Interferer>,
}

/// Один вход базы (антенна A или B со своим трактом), если база настроена на f_mhz.
fn branch_at(
    scene: &Scene,
    prep: &mut Prep,
    rm: &RxModel,
    attenuator_db: f64,
    feed: &Feed,
    f_mhz: f64,
) -> BranchX {
    let v = &scene.venue;
    let half = rm.if_half_khz;
    let budget = chain_budget(scene, feed, f_mhz, attenuator_db, rm);
    let g = budget.gain_db;
    let Some(ant) = scene.antennas.iter().find(|a| a.id == feed.antenna) else {
        // антенны нет (площадка сломана): вход слышит только собственный шум тракта
        let noise = thermal_noise_dbm(rm.channel_bw_khz, budget.nf_db) + g;
        return BranchX {
            branch: Branch {
                antenna: feed.antenna.clone(),
                budget,
                wanted_dbm: f64::NEG_INFINITY,
                link: None,
                noise_dbm: noise,
                interf_dbm: f64::NEG_INFINITY,
                total_dbm: noise,
                strongest_dbm: f64::NEG_INFINITY,
            },
            wanted: None,
            interferers: Vec::new(),
        };
    };
    let end = rx_end(ant);
    let t = prep.t;
    let link_of = |prep: &mut Prep, key: String, src: &TxEnd, f: f64| -> LinkResult {
        if let Some(l) = prep.links.get(&key) {
            return l.clone();
        }
        let l = link(
            src,
            &end,
            f,
            v,
            LinkOpts {
                t: Some(t),
                seed: seed_of(&key),
                incoherent: false,
            },
        );
        prep.links.insert(key, l.clone());
        l
    };
    // все передатчики на входе: и наш, и чужие (для перегруза, соседних каналов и интермодуляции во входе)
    struct Level {
        tx: usize,
        link: LinkResult,
        dbm: f64,
        df: f64,
    }
    let live = prep.live.clone();
    let mut levels: Vec<Level> = Vec::with_capacity(live.len());
    for &i in &live {
        let tx = &scene.txs[i];
        let src = prep.ends[&tx.id].clone();
        let l = link_of(prep, format!("{}{}", tx.id, ant.id), &src, tx.freq_mhz);
        let dbm = tx_power_dbm(tx) + l.total_db + g;
        levels.push(Level {
            tx: i,
            link: l,
            dbm,
            df: (tx.freq_mhz - f_mhz).abs() * 1000.0,
        });
    }
    let mut in_channel: Vec<&Level> = levels.iter().filter(|x| x.df <= half).collect();
    in_channel.sort_by(|a, b| b.dbm.partial_cmp(&a.dbm).unwrap_or(std::cmp::Ordering::Equal));
    let wanted = in_channel.first().copied();
    let mut interferers: Vec<Interferer> = Vec::new();
    for x in in_channel.iter().skip(1) {
        let tx = &scene.txs[x.tx];
        interferers.push(Interferer {
            kind: InterfKind::Cochannel,
            label: format!("{} на той же частоте", tx.name),
            dbm: x.dbm,
            from: vec![tx.id.clone()],
        });
    }
    for x in &levels {
        if x.df <= half || x.df > 500.0 {
            continue;
        }
        let tx = &scene.txs[x.tx];
        interferers.push(Interferer {
            kind: InterfKind::Adjacent,
            label: format!("{} на соседней частоте", tx.name),
            dbm: x.dbm - adjacent_rejection_db(x.df, half),
            from: vec![tx.id.clone()],
        });
    }
    let im: Vec<(f64, f64, TxEnd, Vec<String>)> = prep
        .im_tx
        .iter()
        .filter(|p| (p.f_mhz - f_mhz).abs() * 1000.0 <= half)
        .map(|p| (p.f_mhz, p.dbm, p.src.clone(), p.from.clone()))
        .collect();
    for (pf, pdbm, src, from) in im {
        let l = link_of(prep, format!("{}{}", from.join(""), ant.id), &src, pf);
        interferers.push(Interferer {
            kind: InterfKind::ImTx,
            label: format!("интермодуляция {}", names(scene, &from)),
            dbm: pdbm + l.total_db + g,
            from,
        });
    }
    // интермодуляция во входе базы: два сильных сигнала на входе, 2·P1 + P2 − 2·IIP3
    for a in &levels {
        for b in &levels {
            if std::ptr::eq(a, b) {
                continue;
            }
            let (ta, tb) = (&scene.txs[a.tx], &scene.txs[b.tx]);
            let f = 2.0 * ta.freq_mhz - tb.freq_mhz;
            if (f - f_mhz).abs() * 1000.0 > half {
                continue;
            }
            let lvl = 2.0 * a.dbm + b.dbm - 2.0 * rm.iip3_dbm;
            if lvl > -140.0 {
                let from = vec![ta.id.clone(), tb.id.clone()];
                interferers.push(Interferer {
                    kind: InterfKind::ImRx,
                    label: format!("перегруз входа: {}", names(scene, &from)),
                    dbm: lvl,
                    from,
                });
            }
        }
    }
    // шум: эфир площадки, источники рядом с антенной, ТВ-мультиплекс в канале — плюс собственный шум тракта
    let avg = 10.0 * antenna_avg_gain_lin(end.model).log10();
    let mut ext = vec![v.ambient_dbm + avg - end.enclosed_db];
    for s in &v.noise {
        ext.push(noise_at_antenna(s.pos, s.dbm_at_1m, &end, v));
    }
    if let Some(n) = tv_channel_of(f_mhz) {
        if let Some(tv) = v.tv.iter().find(|s| s.n == n) {
            ext.push(tv.dbm + avg - end.enclosed_db);
        }
    }
    let noise = sum_dbm(&[
        sum_dbm(&ext) + g,
        thermal_noise_dbm(rm.channel_bw_khz, budget.nf_db) + g,
    ]);
    let interf = sum_dbm(&interferers.iter().map(|i| i.dbm).collect::<Vec<_>>());
    let wanted_dbm = wanted.map(|w| w.dbm).unwrap_or(f64::NEG_INFINITY);
    let strongest = levels.iter().fold(f64::NEG_INFINITY, |m, x| m.max(x.dbm));
    BranchX {
        branch: Branch {
            antenna: ant.id.clone(),
            budget,
            wanted_dbm,
            link: wanted.map(|w| w.link.clone()),
            noise_dbm: noise,
            interf_dbm: interf,
            total_dbm: sum_dbm(&[wanted_dbm, noise, interf]),
            strongest_dbm: strongest,
        },
        wanted: wanted.map(|w| scene.txs[w.tx].id.clone()),
        interferers,
    }
}

/// Всё, что пришло в канал f_mhz на входы базы (A и B): так база видит канал при сканировании.
pub fn channel_level_dbm(scene: &Scene, prep: &mut Prep, rx: &RxState, f_mhz: f64) -> (f64, Option<f64>) {
    let rm = rx_model(&rx.model);
    let a = branch_at(scene, prep, rm, rx.attenuator_db, &rx.feeds.a, f_mhz)
        .branch
        .total_dbm;
    let b = match &rx.feeds.b {
        Some(fb) if rm.diversity != Diversity::None => Some(
            branch_at(scene, prep, rm, rx.attenuator_db, fb, f_mhz)
                .branch
                .total_dbm,
        ),
        _ => None,
    };
    (a, b)
}

/// Шум в канале f_mhz на входах базы, когда передатчиков нет: эфир площадки, экран, ТВ и собственный шум.
pub fn channel_noise_dbm(scene: &Scene, rx: &RxState, f_mhz: f64) -> (f64, Option<f64>) {
    channel_level_dbm(scene, &mut empty_prep(), rx, f_mhz)
}

/// Расчёт на момент t: для каждой базы — уровни на входах A и B, шум, помехи, диверсити, squelch, pilot,
/// что слышно. `prev_open` — состояние squelch на прошлом шаге (гистерезис 2 дБ).
pub fn evaluate(scene: &Scene, t: f64, prev_open: Option<&HashMap<String, bool>>) -> SimResult {
    let mut prep = prepare(scene, t);
    let receivers = scene
        .receivers
        .iter()
        .map(|rx| {
            let rm = rx_model(&rx.model);
            let a = branch_at(scene, &mut prep, rm, rx.attenuator_db, &rx.feeds.a, rx.freq_mhz);
            let b = match &rx.feeds.b {
                Some(fb) if rm.diversity != Diversity::None => {
                    Some(branch_at(scene, &mut prep, rm, rx.attenuator_db, fb, rx.freq_mhz))
                }
                _ => None,
            };
            // true diversity: компаратор всё время видит обе антенны и берёт ту, где наш сигнал сильнее
            let pick_b = b.as_ref().is_some_and(|b| {
                if b.branch.wanted_dbm.is_finite() || a.branch.wanted_dbm.is_finite() {
                    b.branch.wanted_dbm > a.branch.wanted_dbm
                } else {
                    b.branch.total_dbm > a.branch.total_dbm
                }
            });
            let sel = if pick_b { b.as_ref().unwrap() } else { &a };
            let tx = sel
                .wanted
                .as_ref()
                .and_then(|id| scene.txs.iter().find(|x| &x.id == id));
            let cnr = sel.branch.wanted_dbm - sel.branch.noise_dbm;
            let sir = sel.branch.wanted_dbm - sel.branch.interf_dbm;

            // squelch по уровню в канале (несущая + шум + помехи), с гистерезисом 2 дБ
            let mut squelch_open = true;
            if let Some(sq) = rx.squelch_dbuv {
                let th = dbuv_to_dbm(sq);
                let was = prev_open.and_then(|m| m.get(&rx.id).copied()).unwrap_or(false);
                squelch_open = sel.branch.total_dbm >= if was { th - 2.0 } else { th };
            }
            // pilot: база открывается только для своего передатчика с pilot-тоном; тону нужен запас 6 дБ
            let pilot_ok = rx.pilot.then(|| tx.is_some_and(|t| t.pilot) && cnr >= 6.0);
            let open = squelch_open && pilot_ok != Some(false);
            let af_muted = tx.is_some_and(tx_audio_muted);
            let mute = if !squelch_open {
                Some(MuteWhy::Squelch)
            } else if pilot_ok == Some(false) {
                Some(MuteWhy::Pilot)
            } else if af_muted {
                Some(MuteWhy::TxMute)
            } else {
                None
            };

            let (audio, noise_out, clicks, interf_out);
            if !open {
                audio = AudioState::Muted;
                noise_out = -90.0;
                clicks = 0.0;
                interf_out = -90.0;
            } else if tx.is_some() {
                let interf = sel.branch.interf_dbm;
                interf_out = if interf.is_finite() && sir < SIR_AUDIBLE + 15.0 {
                    (-(sir + 10.0)).min(0.0)
                } else {
                    -90.0
                };
                audio = if af_muted {
                    AudioState::Silent
                } else if sir < SIR_AUDIBLE && interf.is_finite() {
                    AudioState::Interference
                } else if cnr >= CNR.clean {
                    AudioState::Clean
                } else if cnr >= CNR.noisy {
                    AudioState::Noisy
                } else if cnr >= CNR.breaking {
                    AudioState::Breaking
                } else {
                    AudioState::Hiss
                };
                noise_out = (-(cnr + 27.0)).min(0.0);
                clicks = if cnr >= CNR.noisy {
                    0.0
                } else {
                    (0.2 * 10f64.powf((CNR.noisy - cnr) / 4.5)).min(30.0)
                };
            } else {
                // несущей нет: ЧМ-детектор отдаёт шум во всю силу, а помеха выше шума — чужой звук и свист
                let loud = sel.branch.interf_dbm > sel.branch.noise_dbm + 3.0;
                audio = if loud {
                    AudioState::Interference
                } else {
                    AudioState::Hiss
                };
                noise_out = if loud {
                    -(sel.branch.interf_dbm - sel.branch.noise_dbm)
                } else {
                    0.0
                };
                interf_out = if loud { 0.0 } else { -90.0 };
                clicks = if loud { 0.0 } else { 30.0 };
            }

            // звук: чувствительность передатчика задаёт модуляцию; от 100 % — ограничитель, хрип и PEAK
            let perf = tx.and_then(|t| scene.performers.iter().find(|p| p.id == t.performer));
            let modulation_db = match (tx, perf) {
                (Some(t), Some(p)) if !af_muted => Some(p.loudness_db + t.sensitivity_db),
                _ => None,
            };
            let peak = modulation_db.is_some_and(|m| m >= 0.0);
            // XLR: при пиковой девиации и AF Out 0 дБ — xlrAtPeakDbu; пульт: 0 dBFS = +20 dBu при гейне 0
            let out_dbu = modulation_db.map(|m| m.min(0.0) + rx.af_out_db + rm.xlr_at_peak_dbu);
            let console_dbfs = out_dbu
                .map(|o| o + scene.mixer.gain_db.get(&rx.id).copied().unwrap_or(0.0) - CONSOLE_DBU_AT_0DBFS);
            // батарею передатчика база узнаёт по pilot-тону
            let tx_battery = match (tx, pilot_ok) {
                (Some(t), Some(true)) => Some(t.battery),
                _ => None,
            };

            let noise_floor = sel.branch.noise_dbm - 10.0;
            let mut interferers: Vec<Interferer> = sel
                .interferers
                .iter()
                .filter(|i| i.dbm > noise_floor)
                .cloned()
                .collect();
            interferers.sort_by(|x, y| y.dbm.partial_cmp(&x.dbm).unwrap_or(std::cmp::Ordering::Equal));
            let strongest = a.branch.strongest_dbm.max(
                b.as_ref()
                    .map(|b| b.branch.strongest_dbm)
                    .unwrap_or(f64::NEG_INFINITY),
            );

            RxResult {
                rx: rx.id.clone(),
                tx: sel.wanted.clone(),
                selected: if pick_b { Ab::B } else { Ab::A },
                rf_dbm: sel.branch.wanted_dbm,
                input_dbm: sel.branch.total_dbm,
                noise_dbm: sel.branch.noise_dbm,
                interf_dbm: sel.branch.interf_dbm,
                cnr_db: cnr,
                sir_db: sir,
                squelch_open,
                pilot_ok,
                overload: strongest > RX_WINDOW.overload,
                mute,
                audio,
                noise_out_db: noise_out,
                clicks_per_sec: clicks,
                interf_out_db: interf_out,
                interferers,
                modulation_db,
                peak,
                out_dbu,
                console_dbfs,
                tx_battery,
                a: a.branch.clone(),
                b: b.as_ref().map(|b| b.branch.clone()),
            }
        })
        .collect();
    SimResult { t, receivers }
}

/// Уровень для индикатора базы: dBµV на входе.
pub fn meter_dbuv(dbm: f64) -> f64 {
    if dbm.is_finite() {
        dbm_to_dbuv(dbm)
    } else {
        f64::NEG_INFINITY
    }
}
