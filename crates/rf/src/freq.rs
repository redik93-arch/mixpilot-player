//! Частоты: интермодуляция 3-го порядка, совместимые наборы и группы (банки), ТВ-каналы. Правило
//! координации: в наборе продукты 3-го порядка не ближе 250 кГц к несущим.

use crate::catalog::Band;
use crate::units::{js_round, tv_channel_of};

#[derive(Clone, Debug)]
pub struct Carrier {
    pub id: String,
    pub f_mhz: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImKind {
    /// 2·F1 − F2
    TwoAMinusB,
    /// F1 + F2 − F3
    APlusBMinusC,
}

#[derive(Clone, Debug)]
pub struct ImProduct {
    pub f_mhz: f64,
    pub kind: ImKind,
    pub from: Vec<String>,
}

fn round3(f: f64) -> f64 {
    js_round(f * 1000.0) / 1000.0
}

/// Продукты 3-го порядка: 2·F1 − F2 для каждой пары и (по желанию) F1 + F2 − F3 для троек.
pub fn im3_products(carriers: &[Carrier], three_tone: bool) -> Vec<ImProduct> {
    let mut out = Vec::new();
    let n = carriers.len();
    for i in 0..n {
        for j in 0..n {
            if i == j {
                continue;
            }
            let (a, b) = (&carriers[i], &carriers[j]);
            out.push(ImProduct {
                f_mhz: round3(2.0 * a.f_mhz - b.f_mhz),
                kind: ImKind::TwoAMinusB,
                from: vec![a.id.clone(), a.id.clone(), b.id.clone()],
            });
        }
    }
    if three_tone {
        for i in 0..n {
            for j in i + 1..n {
                for k in 0..n {
                    if k == i || k == j {
                        continue;
                    }
                    let (a, b, c) = (&carriers[i], &carriers[j], &carriers[k]);
                    out.push(ImProduct {
                        f_mhz: round3(a.f_mhz + b.f_mhz - c.f_mhz),
                        kind: ImKind::APlusBMinusC,
                        from: vec![a.id.clone(), b.id.clone(), c.id.clone()],
                    });
                }
            }
        }
    }
    out
}

#[derive(Clone, Copy, Debug)]
pub struct Compat {
    pub min_spacing_khz: f64,
    pub im_guard_khz: f64,
    pub three_tone_guard_khz: f64,
}

pub const DEFAULT_COMPAT: Compat = Compat {
    min_spacing_khz: 400.0,
    im_guard_khz: 250.0,
    three_tone_guard_khz: 100.0,
};

/// Расстояние между частотами в кГц без ошибок округления (сетка 25 кГц и её продукты — целые кГц).
fn khz(a: f64, b: f64) -> f64 {
    js_round((a - b).abs() * 1e6) / 1000.0
}

#[derive(Clone, Debug)]
pub struct Conflict {
    pub f_mhz: f64,
    pub reason: String,
}

/// Конфликты набора: слишком близкие несущие и продукты 3-го порядка рядом с несущими (ровно на
/// границе — можно).
pub fn conflicts(freqs: &[f64], c: Compat) -> Vec<Conflict> {
    let mut out = Vec::new();
    let carriers: Vec<Carrier> = freqs
        .iter()
        .enumerate()
        .map(|(i, &f)| Carrier {
            id: i.to_string(),
            f_mhz: f,
        })
        .collect();
    for i in 0..freqs.len() {
        for j in i + 1..freqs.len() {
            if khz(freqs[i], freqs[j]) < c.min_spacing_khz {
                out.push(Conflict {
                    f_mhz: freqs[j],
                    reason: format!(
                        "несущие {:.3} и {:.3} ближе {} кГц",
                        freqs[i],
                        freqs[j],
                        crate::units::num(c.min_spacing_khz)
                    ),
                });
            }
        }
    }
    for p in im3_products(&carriers, c.three_tone_guard_khz > 0.0) {
        let guard = if p.kind == ImKind::TwoAMinusB {
            c.im_guard_khz
        } else {
            c.three_tone_guard_khz
        };
        for &f in freqs {
            if khz(p.f_mhz, f) < guard {
                out.push(Conflict {
                    f_mhz: f,
                    reason: format!(
                        "продукт {} = {:.3} МГц рядом с несущей",
                        if p.kind == ImKind::TwoAMinusB {
                            "2·F1 − F2"
                        } else {
                            "F1 + F2 − F3"
                        },
                        p.f_mhz
                    ),
                });
            }
        }
    }
    out
}

pub fn compatible(freqs: &[f64], c: Compat) -> bool {
    conflicts(freqs, c).is_empty()
}

/// Есть ли в отсортированном списке значение ближе guard (МГц) к f.
fn near_any(sorted: &[f64], f: f64, guard_mhz: f64) -> bool {
    let lo = sorted.partition_point(|&x| x < f);
    (lo < sorted.len() && khz(sorted[lo], f) < guard_mhz * 1000.0)
        || (lo > 0 && khz(f, sorted[lo - 1]) < guard_mhz * 1000.0)
}
fn insert_sorted(arr: &mut Vec<f64>, v: f64) {
    let i = arr.partition_point(|&x| x <= v);
    arr.insert(i, v);
}

/// Совместимый набор, который растёт по одной частоте: помним продукты уже выбранных несущих и проверяем
/// только то, что добавляет новая.
pub struct CompatibleSet {
    pub freqs: Vec<f64>,
    sorted: Vec<f64>,
    p2: Vec<f64>,
    p3: Vec<f64>,
    c: Compat,
}

impl CompatibleSet {
    pub fn new(c: Compat) -> Self {
        CompatibleSet {
            freqs: Vec::new(),
            sorted: Vec::new(),
            p2: Vec::new(),
            p3: Vec::new(),
            c,
        }
    }

    pub fn fits(&self, f: f64) -> bool {
        let (g2, g3, sp) = (
            self.c.im_guard_khz / 1000.0,
            self.c.three_tone_guard_khz / 1000.0,
            self.c.min_spacing_khz / 1000.0,
        );
        if near_any(&self.sorted, f, sp) {
            return false;
        }
        if near_any(&self.p2, f, g2) || (g3 > 0.0 && near_any(&self.p3, f, g3)) {
            return false;
        }
        // новые продукты с участием f не должны лечь на несущие (свои и новую)
        let hits = |p: f64, g: f64| near_any(&self.sorted, p, g) || khz(p, f) < g * 1000.0;
        for &a in &self.freqs {
            if hits(2.0 * f - a, g2) || hits(2.0 * a - f, g2) {
                return false;
            }
        }
        if g3 > 0.0 {
            let n = self.freqs.len();
            for i in 0..n {
                for j in i + 1..n {
                    let (a, b) = (self.freqs[i], self.freqs[j]);
                    if hits(f + a - b, g3) || hits(f + b - a, g3) || hits(a + b - f, g3) {
                        return false;
                    }
                }
            }
        }
        true
    }

    pub fn add(&mut self, f: f64) {
        let n = self.freqs.len();
        for k in 0..n {
            let a = self.freqs[k];
            insert_sorted(&mut self.p2, round3(2.0 * f - a));
            insert_sorted(&mut self.p2, round3(2.0 * a - f));
        }
        for i in 0..n {
            for j in i + 1..n {
                let (a, b) = (self.freqs[i], self.freqs[j]);
                insert_sorted(&mut self.p3, round3(f + a - b));
                insert_sorted(&mut self.p3, round3(f + b - a));
                insert_sorted(&mut self.p3, round3(a + b - f));
            }
        }
        self.freqs.push(f);
        insert_sorted(&mut self.sorted, f);
    }
}

/// Группы частот (банки, как у ew G3): внутри группы набор совместим, группы между собой не согласованы.
/// Группа k начинается со своего места в диапазоне и идёт вверх по сетке шага настройки (по кругу); от
/// краёв диапазона отступаем на 0,5 МГц.
pub fn make_banks(band: Band, count: usize, per_bank: usize, step_khz: f64, c: Compat) -> Vec<Vec<f64>> {
    let step = step_khz / 1000.0;
    let n = js_round((band.hi - band.lo - 1.0) / step) as i64; // точки сетки от lo + 0,5 до hi − 0,5
    let mut banks = Vec::with_capacity(count);
    for k in 0..count {
        let mut set = CompatibleSet::new(c);
        let offset = js_round((n * k as i64) as f64 / count as f64) as i64;
        let mut i = 0;
        while i <= n && set.freqs.len() < per_bank {
            let f = round3(band.lo + 0.5 + ((offset + i) % (n + 1)) as f64 * step);
            if set.fits(f) {
                set.add(f);
            }
            i += 1;
        }
        let mut b = set.freqs.clone();
        b.sort_by(|a, b| a.total_cmp(b));
        banks.push(b);
    }
    banks
}

/// ТВ-каналы, которые задевает полоса частот.
pub fn tv_channels_in(band: Band) -> Vec<i32> {
    match (tv_channel_of(band.lo), tv_channel_of(band.hi - 0.001)) {
        (Some(a), Some(b)) => (a..=b).collect(),
        _ => Vec::new(),
    }
}
