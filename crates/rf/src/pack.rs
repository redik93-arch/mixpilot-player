//! Что тренажёр получает от программы MixPilot: площадки с готовыми комплектами и запись, которую поют певцы.
//!
//! Настоящие залы (стены, зоны, шум, ТВ-каналы города), расстановка комплекта и разметка записи сюда не
//! зашиты: программа MixPilot отдаёт их окну при запуске. Здесь — формат и учебная площадка-пример для тестов.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::edit::cable_length_m;
use crate::g3::{g3_banks, rx_factory, tx_factory};
use crate::model::{
    AntennaState, ChainEl, Eq, Feed, Feeds, Mixer, MuteMode, Performer, Preset, RxState, Scene,
    SplitterState, TxDisplay, TxState,
};
use crate::venue::{Area, AreaKind, Material, NoiseSource, Pt, Pt3, TvStation, Venue, Wall};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Pack {
    /// Готовые комплекты, по одному на площадку; первый — площадка по умолчанию.
    pub ready: Vec<Scene>,
    /// Запись, которую поют певцы; None — поёт синтезатор.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub song: Option<Song>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Song {
    /// Урок MixPilot с дорожками (`GET /api/lesson/<id>`).
    pub lesson: String,
    /// Название для экрана.
    pub title: String,
    /// Кусок, который играет по кругу: от и до, с от начала записи.
    pub from_s: f64,
    pub to_s: f64,
    /// Певец (id исполнителя площадки) → номер канала пульта в уроке.
    pub voices: BTreeMap<String, u32>,
    /// Фон (музыка без певцов): канал урока и панорама −1…1.
    pub music: Vec<MusicTrack>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MusicTrack {
    pub ch: u32,
    pub pan: f64,
}

/// С чего начать: всё настроено как надо или все приборы после сброса.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Start {
    Ready,
    Factory,
}

impl Pack {
    pub fn venues(&self) -> impl Iterator<Item = &Venue> {
        self.ready.iter().map(|s| &s.venue)
    }

    /// Готовый комплект площадки venue_id (нет такой — первой площадки).
    pub fn ready_for(&self, venue_id: &str) -> Option<&Scene> {
        self.ready
            .iter()
            .find(|s| s.venue.id == venue_id)
            .or(self.ready.first())
    }

    /// Новая площадка: готовый комплект или он же «из коробки».
    pub fn fresh(&self, start: Start, venue_id: &str) -> Option<Scene> {
        let ready = self.ready_for(venue_id)?;
        Some(match start {
            Start::Ready => ready.clone(),
            Start::Factory => factory_scene(ready),
        })
    }

    /// Что пришло — годится ли: у каждой базы свой передатчик (пара по порядку), антенны, сплиттеры и
    /// певцы, на которых ссылаются приборы, есть на площадке.
    pub fn check(&self) -> Result<(), String> {
        if self.ready.is_empty() {
            return Err("нет ни одной площадки".into());
        }
        for s in &self.ready {
            check_scene(s).map_err(|e| format!("{}: {e}", s.venue.name))?;
        }
        if let Some(song) = &self.song {
            if !(song.to_s > song.from_s && song.from_s >= 0.0) {
                return Err(format!(
                    "запись «{}»: кусок {}–{} с",
                    song.title, song.from_s, song.to_s
                ));
            }
        }
        Ok(())
    }
}

/// Площадка годится для тренажёра (то же, что [`Pack::check`], для одной площадки и для сохранённой).
pub fn check_scene(s: &Scene) -> Result<(), String> {
    let n = s.receivers.len();
    if n == 0 || n > 8 {
        return Err(format!("баз {n}, нужно от 1 до 8"));
    }
    if s.txs.len() != n {
        return Err(format!("баз {n}, передатчиков {}", s.txs.len()));
    }
    for tx in &s.txs {
        if !s.performers.iter().any(|p| p.id == tx.performer) {
            return Err(format!(
                "у передатчика «{}» нет певца «{}»",
                tx.name, tx.performer
            ));
        }
    }
    for rx in &s.receivers {
        for f in std::iter::once(&rx.feeds.a).chain(rx.feeds.b.as_ref()) {
            if !s.antennas.iter().any(|a| a.id == f.antenna) {
                return Err(format!("у базы «{}» нет антенны «{}»", rx.name, f.antenna));
            }
            for el in &f.chain {
                if let ChainEl::Splitter { id } = el {
                    if !s.splitters.iter().any(|x| &x.id == id) {
                        return Err(format!("у базы «{}» нет сплиттера «{id}»", rx.name));
                    }
                }
            }
        }
    }
    Ok(())
}

/// Тот же зал и антенны, но базы и передатчики из коробки: все на ячейке 1.01, squelch 5, pilot выключен.
pub fn factory_scene(ready: &Scene) -> Scene {
    Scene {
        txs: ready.txs.iter().map(tx_factory).collect(),
        receivers: ready.receivers.iter().map(rx_factory).collect(),
        ..ready.clone()
    }
}

// --- учебная площадка-пример (придуманная): для тестов и проверок без программы MixPilot

/// Учебный зал: 16 × 24 м, сцена у бетонной стены, окна справа, световой блок у сцены, один ТВ-канал
/// внутри диапазона B.
pub fn example_venue() -> Venue {
    let wall = |id: &str, name: &str, a: (f64, f64), b: (f64, f64), material| Wall {
        id: id.into(),
        name: name.into(),
        a: Pt { x: a.0, y: a.1 },
        b: Pt { x: b.0, y: b.1 },
        material,
        z0: None,
        z1: None,
    };
    let area = |id: &str, kind, name: &str, x0, y0, x1, y1| Area {
        id: id.into(),
        kind,
        name: name.into(),
        x0,
        y0,
        x1,
        y1,
        floor_z: None,
        occupancy: None,
    };
    Venue {
        id: "example".into(),
        name: "Учебный зал".into(),
        outdoor: false,
        width: 16.0,
        depth: 24.0,
        height: 6.0,
        walls: vec![
            wall(
                "front",
                "Стена за сценой",
                (0.0, 0.0),
                (16.0, 0.0),
                Material::Concrete,
            ),
            wall("left", "Левая стена", (0.0, 0.0), (0.0, 24.0), Material::Brick),
            wall("right", "Окна", (16.0, 0.0), (16.0, 24.0), Material::Glass),
            wall("back", "Задняя стена", (0.0, 24.0), (16.0, 24.0), Material::Wood),
        ],
        areas: vec![
            Area {
                floor_z: Some(0.5),
                ..area("stage", AreaKind::Stage, "Сцена", 2.0, 0.5, 14.0, 5.0)
            },
            Area {
                occupancy: Some(0.6),
                ..area("aud", AreaKind::Audience, "Зрители", 1.0, 8.0, 15.0, 20.0)
            },
            area("foh", AreaKind::Foh, "Пульт", 6.5, 20.5, 9.5, 22.5),
        ],
        noise: vec![NoiseSource {
            id: "dim".into(),
            name: "Диммеры света".into(),
            kind: "dimmer".into(),
            pos: Pt3 {
                x: 1.0,
                y: 1.0,
                z: 1.0,
            },
            dbm_at_1m: -74.0,
        }],
        floor_reflect: -0.4,
        ambient_dbm: -98.0,
        tv: vec![TvStation { n: 44, dbm: -66.0 }],
        diffuse_db: 14.0,
    }
}

/// Певцы учебного комплекта: id, имя, имя на дисплее, цвет, где стоит, насколько громко поёт.
const EXAMPLE_SINGERS: [(&str, &str, &str, &str, f64, f64); 4] = [
    ("one", "Первый", "ONE", "#7a3cc2", 5.0, 33.0),
    ("two", "Второй", "TWO", "#1f9d74", 7.0, 29.0),
    ("three", "Третий", "THREE", "#e07020", 9.0, 31.0),
    ("four", "Четвёртый", "FOUR", "#3a7bd5", 11.0, 27.0),
];
/// Подходящая чувствительность каждому: пики −6…−1 дБ.
const EXAMPLE_SENS: [f64; 4] = [-36.0, -30.0, -36.0, -30.0];

fn aim(from: Pt3, to: Pt) -> f64 {
    (to.y - from.y).atan2(to.x - from.x).to_degrees()
}

/// Готовый комплект в зале venue: четыре базы и ручных передатчика, группа 1, каналы 1–4, pilot, 10 мВт,
/// две направленные антенны на стойках по краям сцены, активный сплиттер.
pub fn example_scene(venue: Venue) -> Scene {
    let center = Pt {
        x: venue.width / 2.0,
        y: 3.0,
    };
    let pos_a = Pt3 {
        x: 3.0,
        y: 6.5,
        z: 2.5,
    };
    let pos_b = Pt3 {
        x: venue.width - 3.0,
        y: 6.5,
        z: 2.5,
    };
    let bank = &g3_banks()[0];
    let feed = |ant: &str, pos: Pt3| Feed {
        antenna: ant.into(),
        chain: vec![
            ChainEl::Cable {
                model: "rg8x".into(),
                length_m: cable_length_m(&venue, pos),
            },
            ChainEl::Splitter { id: "sp".into() },
        ],
    };
    let txs: Vec<TxState> = EXAMPLE_SINGERS
        .iter()
        .enumerate()
        .map(|(i, &(id, name, lcd, color, _, _))| TxState {
            id: format!("tx-{id}"),
            name: name.into(),
            color: color.into(),
            model: "skm500".into(),
            performer: id.into(),
            on: true,
            mute_mode: MuteMode::Af,
            mute_switch: false,
            freq_mhz: bank[i],
            preset: Some(Preset {
                bank: 1,
                ch: i as i32 + 1,
            }),
            power_mw: 10.0,
            sensitivity_db: EXAMPLE_SENS[i],
            pilot: true,
            lcd_name: lcd.into(),
            display: TxDisplay::Name,
            auto_lock: false,
            user_freqs: None,
            lcd_contrast: None,
            battery: 1.0,
            tilt_deg: 55.0,
            grip_on_antenna: None,
        })
        .collect();
    let receivers: Vec<RxState> = EXAMPLE_SINGERS
        .iter()
        .enumerate()
        .map(|(i, &(id, name, lcd, _, _, _))| RxState {
            id: format!("rx-{id}"),
            name: name.into(),
            model: "em500".into(),
            freq_mhz: bank[i],
            preset: Some(Preset {
                bank: 1,
                ch: i as i32 + 1,
            }),
            squelch_dbuv: Some(21.0),
            af_out_db: -6.0,
            attenuator_db: 0.0,
            pilot: true,
            lcd_name: lcd.into(),
            eq: Eq::Flat,
            auto_lock: false,
            warnings: true,
            busy: None,
            user_freqs: None,
            lcd_contrast: None,
            feeds: Feeds {
                a: feed("A", pos_a),
                b: Some(feed("B", pos_b)),
            },
        })
        .collect();
    let gain_db = receivers.iter().map(|r| (r.id.clone(), 24.0)).collect();
    Scene {
        performers: EXAMPLE_SINGERS
            .iter()
            .map(|&(id, name, _, _, x, loudness)| Performer {
                id: id.into(),
                name: name.into(),
                pos: Pt { x, y: 3.0 },
                facing_deg: 90.0,
                loudness_db: loudness,
                route: None,
            })
            .collect(),
        txs,
        antennas: vec![
            AntennaState {
                id: "A".into(),
                name: "Антенна A".into(),
                model: "lpda".into(),
                pos: pos_a,
                azimuth_deg: aim(pos_a, center),
                lean_deg: 45.0,
                enclosed_db: 0.0,
                active_gain_db: None,
            },
            AntennaState {
                id: "B".into(),
                name: "Антенна B".into(),
                model: "lpda".into(),
                pos: pos_b,
                azimuth_deg: aim(pos_b, center),
                lean_deg: -45.0,
                enclosed_db: 0.0,
                active_gain_db: None,
            },
        ],
        splitters: vec![SplitterState {
            id: "sp".into(),
            model: "a4".into(),
            bias_on: true,
        }],
        receivers,
        mixer: Mixer { gain_db },
        venue,
    }
}

/// Учебный набор: одна площадка, без записи (поёт синтезатор).
pub fn example() -> Pack {
    Pack {
        ready: vec![example_scene(example_venue())],
        song: None,
    }
}
