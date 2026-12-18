//! Карта приёма. Для выбранной базы и передатчика — какой уровень получит вход базы, если певец встанет в
//! эту точку зала лицом к залу. Из двух антенн берётся лучшая (true diversity). Цвета — по рабочему окну
//! входа базы (−20…−60 dBm): видно, как расстановка и поворот антенн, стены, экран и толпа меняют зону приёма.

use crate::catalog::{rx_model, Diversity};
use crate::model::{chain_budget, channel_noise_dbm, rx_end, tx_end_at, Scene};
use crate::propagation::{link, LinkOpts};
use crate::units::{js_round, mw_to_dbm};
use crate::venue::Pt;

#[derive(Clone, Debug)]
pub struct CoverageMap {
    pub x0: f64,
    pub y0: f64,
    pub step: f64,
    pub nx: usize,
    pub ny: usize,
    /// Уровень на входе базы в каждой клетке, dBm, построчно (y, затем x).
    pub level: Vec<f32>,
    /// Шум на входе базы, dBm (меньший из двух входов).
    pub noise_dbm: f64,
}

impl CoverageMap {
    pub fn at(&self, i: usize, j: usize) -> f32 {
        self.level[j * self.nx + i]
    }
}

/// Карта уровней для базы rx_id и передатчика tx_id по всему залу с шагом step, м. Отражения складываются
/// по мощности (средний уровень на пятачке, без провалов через каждые λ/2: на карте с шагом полметра они
/// только рябили бы). None — нет такой базы или передатчика.
pub fn coverage(scene: &Scene, rx_id: &str, tx_id: &str, step: f64) -> Option<CoverageMap> {
    let rx = scene.receivers.iter().find(|r| r.id == rx_id)?;
    let tx = scene.txs.iter().find(|t| t.id == tx_id)?;
    let v = &scene.venue;
    let rm = rx_model(&rx.model);
    let nx = js_round(v.width / step).max(1.0) as usize;
    let ny = js_round(v.depth / step).max(1.0) as usize;
    // карта — про расстановку: считаем, будто передатчик включён на своей мощности
    let p = mw_to_dbm(tx.power_mw);
    let feeds =
        std::iter::once(&rx.feeds.a).chain(rx.feeds.b.as_ref().filter(|_| rm.diversity != Diversity::None));
    let branches: Vec<_> = feeds
        .filter_map(|feed| {
            let ant = scene.antennas.iter().find(|a| a.id == feed.antenna)?;
            Some((
                rx_end(ant),
                chain_budget(scene, feed, tx.freq_mhz, rx.attenuator_db, rm).gain_db,
            ))
        })
        .collect();
    let (na, nb) = channel_noise_dbm(scene, rx, tx.freq_mhz);
    let noise_dbm = na.min(nb.unwrap_or(f64::INFINITY));
    let mut level = vec![f32::NEG_INFINITY; nx * ny];
    for j in 0..ny {
        for i in 0..nx {
            let pos = Pt {
                x: (i as f64 + 0.5) * step,
                y: (j as f64 + 0.5) * step,
            };
            let end = tx_end_at(scene, tx, pos, 90.0);
            let mut best = f64::NEG_INFINITY;
            for (b_end, gain) in &branches {
                let l = link(
                    &end,
                    b_end,
                    tx.freq_mhz,
                    v,
                    LinkOpts {
                        incoherent: true,
                        ..Default::default()
                    },
                );
                best = best.max(p + l.total_db + gain);
            }
            level[j * nx + i] = best as f32;
        }
    }
    Some(CoverageMap {
        x0: 0.0,
        y0: 0.0,
        step,
        nx,
        ny,
        level,
        noise_dbm,
    })
}

/// Зона карты по уровню на входе базы.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LevelZone {
    pub min: f64,
    pub text: &'static str,
    pub rgba: [u8; 4],
}

/// Окно −20…−60 dBm, ниже — слабее, выше −20 — перегруз.
pub const LEVEL_ZONES: [LevelZone; 6] = [
    LevelZone {
        min: -20.0,
        text: "перегруз (выше −20 dBm)",
        rgba: [170, 80, 220, 140],
    },
    LevelZone {
        min: -45.0,
        text: "−20…−45 dBm — отлично",
        rgba: [40, 160, 80, 60],
    },
    LevelZone {
        min: -60.0,
        text: "−45…−60 dBm — хорошо",
        rgba: [120, 200, 80, 80],
    },
    LevelZone {
        min: -70.0,
        text: "−60…−70 dBm — слабо, ниже окна",
        rgba: [230, 190, 40, 110],
    },
    LevelZone {
        min: -80.0,
        text: "−70…−80 dBm — на грани",
        rgba: [235, 120, 30, 130],
    },
    LevelZone {
        min: f64::NEG_INFINITY,
        text: "ниже −80 dBm — пропадает",
        rgba: [220, 50, 40, 150],
    },
];

pub fn level_zone(dbm: f64) -> &'static LevelZone {
    LEVEL_ZONES
        .iter()
        .find(|z| dbm > z.min)
        .unwrap_or(&LEVEL_ZONES[LEVEL_ZONES.len() - 1])
}
