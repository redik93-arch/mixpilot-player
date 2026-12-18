//! Оборудование тренажёра. Базы и передатчики — как у Sennheiser ew 500 G3 (диапазон B): ступени и пределы
//! настроек из инструкций EM 500 G3 и SK 500 G3. Антенны, кабели и сплиттеры — обобщённые: потери кабелей на
//! 10 м, деление сплиттера, диаграммы направленности.

use serde::{Deserialize, Serialize};

/// Полоса частот, МГц.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Band {
    pub lo: f64,
    pub hi: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TxKind {
    Handheld,
    Bodypack,
}

#[derive(Clone, Debug)]
pub struct TxModel {
    pub id: &'static str,
    pub name: &'static str,
    pub kind: TxKind,
    pub band: Band,
    /// Ступени мощности, мВт: у G3 — Low 10 мВт и Standard 30 мВт.
    pub powers_mw: &'static [f64],
    /// Ступени чувствительности, дБ: 0 — самая высокая.
    pub sensitivity_db: Vec<f64>,
    /// Сколько сигнала забирает тело артиста, когда антенна у него за спиной (у поясного — перед ним).
    pub body_loss_db: f64,
    /// Усиление антенны передатчика поперёк её оси, dBi.
    pub antenna_gain_dbi: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Diversity {
    True,
    Switch,
    None,
}

#[derive(Clone, Copy, Debug)]
pub struct Steps {
    pub min: f64,
    pub max: f64,
    pub step: f64,
}

#[derive(Clone, Debug)]
pub struct RxModel {
    pub id: &'static str,
    pub name: &'static str,
    pub band: Band,
    pub diversity: Diversity,
    /// Порог squelch, dBµV на входе (плюс положение «выкл»).
    pub squelch_dbuv: Steps,
    /// Уровень выхода (AF Out), дБ.
    pub af_out_db: Steps,
    /// Уровень на XLR при пиковой девиации и AF Out = 0 дБ, dBu.
    pub xlr_at_peak_dbu: f64,
    /// Ступени аттенюатора антенного входа, дБ (0 — выключен).
    pub attenuator_db: &'static [f64],
    pub noise_figure_db: f64,
    /// Точка пересечения 3-го порядка по входу.
    pub iip3_dbm: f64,
    /// Половина полосы канала: передатчик в пределах ±ifHalf — «наш».
    pub if_half_khz: f64,
    pub step_khz: f64,
    /// Полоса канала для расчёта шума.
    pub channel_bw_khz: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AntennaKind {
    Whip,
    Dipole,
    Omni,
    Lpda,
    Helical,
}

#[derive(Clone, Debug)]
pub struct ActiveAmp {
    pub gains_db: &'static [f64],
    pub noise_figure_db: f64,
}

#[derive(Clone, Debug)]
pub struct AntennaModel {
    pub id: &'static str,
    pub name: &'static str,
    pub kind: AntennaKind,
    pub band: Band,
    /// Усиление на главном направлении, dBi.
    pub gain_dbi: f64,
    /// Острота лепестка: усиление = G + 10·n·lg((1 + cos θ) / 2); 0 — круговая по горизонтали.
    pub beam_n: f64,
    /// Ослабление сзади — не глубже этого, дБ.
    pub back_db: f64,
    /// Круговая поляризация: всегда −3 дБ, зато без глубоких провалов от наклона передатчика.
    pub circular: bool,
    /// Только прикрученной к прибору: штырь λ/4 без «земли» на кабеле работает плохо.
    pub needs_chassis: bool,
    /// Активная антенна: встроенный усилитель, питание по кабелю от сплиттера.
    pub active: Option<ActiveAmp>,
}

#[derive(Clone, Debug)]
pub struct CableModel {
    pub id: &'static str,
    pub name: &'static str,
    pub ohms: u32,
    /// Потери на 10 м при 400, 600 и 800 МГц.
    pub loss_per_10m: [f64; 3],
}

#[derive(Clone, Debug)]
pub struct SplitterModel {
    pub id: &'static str,
    pub name: &'static str,
    pub outputs: u32,
    pub active: bool,
    pub gain_db: f64,
    pub noise_figure_db: f64,
    /// Питание активных антенн.
    pub bias: bool,
    pub band: Band,
    /// Выход на следующий сплиттер.
    pub cascade: bool,
}

#[derive(Clone, Debug)]
pub struct BoosterModel {
    pub id: &'static str,
    pub name: &'static str,
    pub gains_db: &'static [f64],
    pub noise_figure_db: f64,
    pub band: Band,
}

/// Диапазон тренажёра — B, как у ew 500 G3 в комплекте: 626–668 МГц (ТВК 40–45).
pub const RANGE_B: Band = Band { lo: 626.0, hi: 668.0 };

/// Ступени от `from` вниз до `to` с шагом `step`: 0, −6, … −48.
fn steps_down(from: f64, to: f64, step: f64) -> Vec<f64> {
    let n = ((from - to) / step).round() as usize + 1;
    (0..n).map(|k| from - k as f64 * step).collect()
}

pub fn tx_models() -> Vec<TxModel> {
    vec![
        TxModel {
            id: "skm500",
            name: "SKM 500 G3",
            kind: TxKind::Handheld,
            band: RANGE_B,
            powers_mw: &[10.0, 30.0],
            sensitivity_db: steps_down(0.0, -48.0, 6.0),
            body_loss_db: 8.0,
            antenna_gain_dbi: -6.0,
        },
        TxModel {
            id: "sk500",
            name: "SK 500 G3",
            kind: TxKind::Bodypack,
            band: RANGE_B,
            powers_mw: &[10.0, 30.0],
            sensitivity_db: steps_down(0.0, -60.0, 3.0),
            body_loss_db: 14.0,
            antenna_gain_dbi: -4.0,
        },
    ]
}

pub fn rx_models() -> Vec<RxModel> {
    vec![RxModel {
        id: "em500",
        name: "EM 500 G3",
        band: RANGE_B,
        diversity: Diversity::True,
        squelch_dbuv: Steps {
            min: 5.0,
            max: 25.0,
            step: 2.0,
        },
        af_out_db: Steps {
            min: -24.0,
            max: 24.0,
            step: 3.0,
        },
        xlr_at_peak_dbu: -6.0,
        attenuator_db: &[0.0],
        noise_figure_db: 8.0,
        iip3_dbm: 3.0,
        if_half_khz: 100.0,
        step_khz: 25.0,
        channel_bw_khz: 200.0,
    }]
}

const WIDE: Band = Band { lo: 450.0, hi: 960.0 };

pub fn antenna_models() -> Vec<AntennaModel> {
    let base = |id, name, kind, band, gain_dbi, beam_n, back_db| AntennaModel {
        id,
        name,
        kind,
        band,
        gain_dbi,
        beam_n,
        back_db,
        circular: false,
        needs_chassis: false,
        active: None,
    };
    vec![
        AntennaModel {
            needs_chassis: true,
            ..base(
                "whip",
                "Штырь λ/4 на базе",
                AntennaKind::Whip,
                WIDE,
                0.0,
                0.0,
                0.0,
            )
        },
        base(
            "dipole",
            "Диполь λ/2 на стойке",
            AntennaKind::Dipole,
            Band { lo: 500.0, hi: 700.0 },
            2.15,
            0.0,
            0.0,
        ),
        base(
            "omni",
            "Всенаправленная плоская",
            AntennaKind::Omni,
            WIDE,
            0.0,
            0.0,
            0.0,
        ),
        // лепесток ~120° по горизонтали (−3 дБ на ±60°), сзади заметно слабее
        base(
            "lpda",
            "Направленная лог-периодическая",
            AntennaKind::Lpda,
            WIDE,
            6.0,
            2.4,
            18.0,
        ),
        AntennaModel {
            active: Some(ActiveAmp {
                gains_db: &[0.0, 3.0, 6.0, 10.0],
                noise_figure_db: 3.0,
            }),
            ..base(
                "lpda-a",
                "Активная направленная",
                AntennaKind::Lpda,
                Band { lo: 470.0, hi: 790.0 },
                6.0,
                2.4,
                18.0,
            )
        },
        // узкий луч ~60°, 9–14 dBi, круговая поляризация
        AntennaModel {
            circular: true,
            ..base(
                "helical",
                "Спиральная",
                AntennaKind::Helical,
                Band { lo: 470.0, hi: 900.0 },
                10.0,
                10.0,
                25.0,
            )
        },
    ]
}

pub fn cable_models() -> Vec<CableModel> {
    vec![
        CableModel {
            id: "rg58",
            name: "RG-58",
            ohms: 50,
            loss_per_10m: [4.1, 5.2, 6.4],
        },
        CableModel {
            id: "rg8x",
            name: "RG-8X",
            ohms: 50,
            loss_per_10m: [2.5, 3.2, 4.0],
        },
        CableModel {
            id: "rg213",
            name: "RG-213",
            ohms: 50,
            loss_per_10m: [1.5, 1.9, 2.3],
        },
        CableModel {
            id: "rg8u",
            name: "RG-8U",
            ohms: 50,
            loss_per_10m: [1.4, 1.7, 2.1],
        },
        // ловушка: выглядит так же, но 75 Ом
        CableModel {
            id: "video75",
            name: "Видеокабель 75 Ом",
            ohms: 75,
            loss_per_10m: [3.9, 4.9, 5.8],
        },
    ]
}

pub fn splitter_models() -> Vec<SplitterModel> {
    let band = Band { lo: 470.0, hi: 790.0 };
    vec![
        SplitterModel {
            id: "p2",
            name: "Пассивный делитель на 2",
            outputs: 2,
            active: false,
            gain_db: -3.5,
            noise_figure_db: 3.5,
            bias: false,
            band: WIDE,
            cascade: false,
        },
        SplitterModel {
            id: "p4",
            name: "Пассивный делитель на 4",
            outputs: 4,
            active: false,
            gain_db: -7.0,
            noise_figure_db: 7.0,
            bias: false,
            band: WIDE,
            cascade: false,
        },
        SplitterModel {
            id: "a4",
            name: "Активный сплиттер на 4",
            outputs: 4,
            active: true,
            gain_db: 0.0,
            noise_figure_db: 5.0,
            bias: true,
            band,
            cascade: true,
        },
        SplitterModel {
            id: "a8",
            name: "Активный сплиттер на 8",
            outputs: 8,
            active: true,
            gain_db: 0.0,
            noise_figure_db: 5.0,
            bias: true,
            band,
            cascade: true,
        },
    ]
}

pub fn booster_models() -> Vec<BoosterModel> {
    vec![BoosterModel {
        id: "boost",
        name: "Антенный бустер",
        gains_db: &[3.0, 6.0, 10.0, 12.0],
        noise_figure_db: 3.0,
        band: Band { lo: 470.0, hi: 790.0 },
    }]
}

/// Каталог моделей, собранный один раз.
pub struct Catalog {
    pub tx: Vec<TxModel>,
    pub rx: Vec<RxModel>,
    pub antennas: Vec<AntennaModel>,
    pub cables: Vec<CableModel>,
    pub splitters: Vec<SplitterModel>,
    pub boosters: Vec<BoosterModel>,
}

pub fn catalog() -> &'static Catalog {
    static C: std::sync::OnceLock<Catalog> = std::sync::OnceLock::new();
    C.get_or_init(|| Catalog {
        tx: tx_models(),
        rx: rx_models(),
        antennas: antenna_models(),
        cables: cable_models(),
        splitters: splitter_models(),
        boosters: booster_models(),
    })
}

/// Модель по id; неизвестная — первая из списка (площадку прислала программа, тренажёр не падает).
fn by_id<'a, T>(list: &'a [T], id: &str, of: impl Fn(&T) -> &str) -> &'a T {
    list.iter().find(|m| of(m) == id).unwrap_or(&list[0])
}
pub fn tx_model(id: &str) -> &'static TxModel {
    by_id(&catalog().tx, id, |m| m.id)
}
pub fn rx_model(id: &str) -> &'static RxModel {
    by_id(&catalog().rx, id, |m| m.id)
}
pub fn antenna_model(id: &str) -> &'static AntennaModel {
    by_id(&catalog().antennas, id, |m| m.id)
}
pub fn cable_model(id: &str) -> &'static CableModel {
    by_id(&catalog().cables, id, |m| m.id)
}
pub fn splitter_model(id: &str) -> &'static SplitterModel {
    by_id(&catalog().splitters, id, |m| m.id)
}
pub fn booster_model(id: &str) -> &'static BoosterModel {
    by_id(&catalog().boosters, id, |m| m.id)
}

/// Потери кабеля, дБ: таблица на 10 м при 400/600/800 МГц, между точками — по прямой, за краями — как √f.
pub fn cable_loss_db(model: &CableModel, length_m: f64, f_mhz: f64) -> f64 {
    let [l4, l6, l8] = model.loss_per_10m;
    let per10 = if f_mhz <= 400.0 {
        l4 * (f_mhz / 400.0).sqrt()
    } else if f_mhz <= 600.0 {
        l4 + (l6 - l4) * (f_mhz - 400.0) / 200.0
    } else if f_mhz <= 800.0 {
        l6 + (l8 - l6) * (f_mhz - 600.0) / 200.0
    } else {
        l8 * (f_mhz / 800.0).sqrt()
    };
    // 75 Ом на входе 50 Ом: небольшое рассогласование (КСВ 1,5 ≈ 0,2 дБ)
    per10 * length_m / 10.0 + if model.ohms == 75 { 0.2 } else { 0.0 }
}

/// Усиление антенны, dBi, под углом θ к главному направлению (в плане).
pub fn antenna_gain_db(model: &AntennaModel, off_axis_deg: f64) -> f64 {
    if model.beam_n == 0.0 {
        return model.gain_dbi;
    }
    let c = (1.0 + (off_axis_deg * std::f64::consts::PI / 180.0).cos()) / 2.0;
    let rel = if c <= 0.0 {
        -model.back_db
    } else {
        (10.0 * model.beam_n * c.log10()).max(-model.back_db)
    };
    model.gain_dbi + rel
}

/// Среднее по кругу усиление антенны (линейно) — для сигналов, которые приходят отовсюду.
pub fn antenna_avg_gain_lin(model: &AntennaModel) -> f64 {
    let mut s = 0.0;
    let mut a = 0.0;
    while a < 360.0 {
        s += 10f64.powf(antenna_gain_db(model, a) / 10.0);
        a += 15.0;
    }
    s / 24.0
}

pub fn in_band(b: Band, f_mhz: f64) -> bool {
    f_mhz >= b.lo && f_mhz <= b.hi
}
