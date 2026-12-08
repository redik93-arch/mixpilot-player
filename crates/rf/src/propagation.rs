//! Путь сигнала от передатчика до разъёма приёмной антенны. Прямой путь (потери в свободном пространстве,
//! стены, толпа, тело артиста, поляризация, диаграмма антенны) плюс отражения от пола и стен: волны
//! складываются с разной фазой, отсюда провалы через каждые ~λ/2 (на 600 МГц — 25 см). Мелкие отражения —
//! рассеянный фон, он не даёт провалам уйти в бесконечность.

use crate::catalog::{antenna_avg_gain_lin, antenna_gain_db, AntennaModel};
use crate::units::{fspl_db, wavelength_m, wrap_deg};
use crate::venue::{Pt, Pt3, Venue, Wall};

#[derive(Clone, Debug)]
pub struct TxEnd {
    pub pos: Pt3,
    /// Куда смотрит артист, градусы в плане: 0° — вдоль +x, 90° — вдоль +y (от сцены в зал).
    pub facing_deg: f64,
    /// Сколько забирает тело, когда путь идёт сквозь него.
    pub body_loss_db: f64,
    /// Поясной передатчик сзади на поясе: тело перед ним; ручной — у рта, тело за ним.
    pub bodypack: bool,
    /// Наклон антенны передатчика от вертикали.
    pub tilt_deg: f64,
    /// Усиление антенны передатчика поперёк её оси, dBi.
    pub gain_dbi: f64,
    /// Держат за антенну (ручной за низ корпуса), дБ.
    pub hand_on_antenna_db: f64,
}

#[derive(Clone, Debug)]
pub struct RxEnd {
    pub pos: Pt3,
    /// Куда направлена антенна в плане (для направленных).
    pub azimuth_deg: f64,
    pub model: &'static AntennaModel,
    /// Наклон от вертикали: 0 — вертикально, ±45° — пара буквой V.
    pub lean_deg: f64,
    /// Антенна в закрытом рэке или за ним.
    pub enclosed_db: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PathKind {
    Direct,
    Floor,
    Wall,
}

#[derive(Clone, Debug)]
pub struct PathInfo {
    pub kind: PathKind,
    pub via: Option<String>,
    pub length_m: f64,
    /// Амплитуда относительно прямого пути в свободном пространстве, дБ.
    pub level_db: f64,
}

#[derive(Clone, Debug)]
pub struct LinkResult {
    pub distance_m: f64,
    pub fspl_db: f64,
    pub walls_db: f64,
    pub crowd_db: f64,
    pub body_db: f64,
    /// Потери из-за поляризации.
    pub pol_db: f64,
    /// Усиление антенны передатчика в сторону приёмной.
    pub tx_gain_db: f64,
    pub rx_gain_db: f64,
    pub enclosed_db: f64,
    /// Что сделали отражения и рассеяние по сравнению с одним прямым путём, дБ.
    pub fading_db: f64,
    /// Итог: от выхода передатчика до разъёма приёмной антенны, дБ (с усилением обеих антенн).
    pub total_db: f64,
    pub paths: Vec<PathInfo>,
}

const DEG: f64 = std::f64::consts::PI / 180.0;
const HEAD_Z: f64 = 1.8;

pub fn dist3(a: Pt3, b: Pt3) -> f64 {
    ((a.x - b.x).powi(2) + (a.y - b.y).powi(2) + (a.z - b.z).powi(2)).sqrt()
}
fn dot(a: Pt3, b: Pt3) -> f64 {
    a.x * b.x + a.y * b.y + a.z * b.z
}
fn sub(a: Pt3, b: Pt3) -> Pt3 {
    Pt3 {
        x: a.x - b.x,
        y: a.y - b.y,
        z: a.z - b.z,
    }
}
fn scale(a: Pt3, k: f64) -> Pt3 {
    Pt3 {
        x: a.x * k,
        y: a.y * k,
        z: a.z * k,
    }
}
fn norm(a: Pt3) -> f64 {
    dot(a, a).sqrt()
}
fn az_deg(from: Pt, to: Pt) -> f64 {
    (to.y - from.y).atan2(to.x - from.x) / DEG
}
fn lin(db: f64) -> f64 {
    10f64.powf(db / 10.0)
}
fn amp(db: f64) -> f64 {
    10f64.powf(db / 20.0)
}
fn smooth(x: f64) -> f64 {
    let t = x.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Пересечение отрезков pq и ab в плане: доли вдоль pq (u) и ab (v).
pub fn seg_intersect(p: Pt, q: Pt, a: Pt, b: Pt) -> Option<(f64, f64)> {
    let (rx, ry, sx, sy) = (q.x - p.x, q.y - p.y, b.x - a.x, b.y - a.y);
    let den = rx * sy - ry * sx;
    if den.abs() < 1e-12 {
        return None;
    }
    let u = ((a.x - p.x) * sy - (a.y - p.y) * sx) / den;
    let v = ((a.x - p.x) * ry - (a.y - p.y) * rx) / den;
    (u > 1e-9 && u < 1.0 - 1e-9 && (0.0..=1.0).contains(&v)).then_some((u, v))
}

/// Зеркальное отражение точки относительно стены (вертикальной плоскости через отрезок).
fn mirror(p: Pt3, w: &Wall) -> Pt3 {
    let (dx, dy) = (w.b.x - w.a.x, w.b.y - w.a.y);
    let t = ((p.x - w.a.x) * dx + (p.y - w.a.y) * dy) / (dx * dx + dy * dy);
    let (fx, fy) = (w.a.x + t * dx, w.a.y + t * dy);
    Pt3 {
        x: 2.0 * fx - p.x,
        y: 2.0 * fy - p.y,
        z: p.z,
    }
}
fn side(w: &Wall, p: Pt) -> f64 {
    let v = (w.b.x - w.a.x) * (p.y - w.a.y) - (w.b.y - w.a.y) * (p.x - w.a.x);
    if v > 0.0 {
        1.0
    } else if v < 0.0 {
        -1.0
    } else {
        0.0
    }
}

/// Потери в стенах на прямом пути (в плане + высота точки пересечения).
pub fn walls_on_path(v: &Venue, a: Pt3, b: Pt3, skip: Option<&str>) -> (f64, Vec<String>) {
    let mut db = 0.0;
    let mut walls = Vec::new();
    for w in &v.walls {
        if Some(w.id.as_str()) == skip {
            continue;
        }
        let Some((u, _)) = seg_intersect(a.xy(), b.xy(), w.a, w.b) else {
            continue;
        };
        let z = a.z + u * (b.z - a.z);
        let (z0, z1) = v.wall_span(w);
        if z < z0 || z > z1 {
            continue;
        }
        db += w.material.info().pass_db;
        walls.push(w.id.clone());
    }
    (db, walls)
}

/// Толпа: сколько метров прямой проходит сквозь зрителей ниже уровня голов.
pub fn crowd_on_path(v: &Venue, a: Pt3, b: Pt3) -> f64 {
    const N: usize = 32;
    let seg = dist3(a, b) / N as f64;
    let mut m = 0.0;
    for i in 0..N {
        let t = (i as f64 + 0.5) / N as f64;
        let (x, y, z) = (
            a.x + t * (b.x - a.x),
            a.y + t * (b.y - a.y),
            a.z + t * (b.z - a.z),
        );
        if z >= HEAD_Z {
            continue;
        }
        for ar in &v.areas {
            let Some(occ) = ar.occupancy else { continue };
            if ar.kind != crate::venue::AreaKind::Audience || occ == 0.0 {
                continue;
            }
            if x >= ar.x0 && x <= ar.x1 && y >= ar.y0 && y <= ar.y1 {
                m += seg * occ;
            }
        }
    }
    (0.7 * m).min(15.0)
}

/// Тело артиста: угол между тем, куда он смотрит, и направлением ухода волны.
pub fn body_db(tx: &TxEnd, depart_az_deg: f64) -> f64 {
    let a = wrap_deg(depart_az_deg - tx.facing_deg).abs(); // 0 — вперёд, 180 — за спину
    if tx.bodypack {
        tx.body_loss_db * smooth((90.0 - a) / 90.0 + 0.35)
    } else {
        tx.body_loss_db * smooth((a - 90.0) / 90.0)
    }
}

/// Ось антенны передатчика: у ручного — вниз и вперёд под углом tilt от вертикали; у поясного — вертикально.
pub fn tx_axis(tilt_deg: f64, facing_deg: f64, bodypack: bool) -> Pt3 {
    if bodypack {
        return Pt3 {
            x: 0.0,
            y: 0.0,
            z: 1.0,
        };
    }
    let (t, f) = (tilt_deg * DEG, facing_deg * DEG);
    Pt3 {
        x: t.sin() * f.cos(),
        y: t.sin() * f.sin(),
        z: -t.cos(),
    }
}
/// Ось элементов приёмной антенны: вертикаль, наклонённая вбок на lean.
pub fn rx_axis(azimuth_deg: f64, lean_deg: f64) -> Pt3 {
    let (l, r) = (lean_deg * DEG, (azimuth_deg - 90.0) * DEG);
    Pt3 {
        x: l.sin() * r.cos(),
        y: l.sin() * r.sin(),
        z: l.cos(),
    }
}

/// Поляризация: оси обеих антенн проецируем на фронт волны и берём угол между проекциями: 0° — без
/// потерь, 45° — −3 дБ, 90° — до −20 дБ. Круговая — всегда −3 дБ. `tx_axis_db` — вдоль своей оси антенна
/// передатчика почти не излучает (не глубже −6 дБ).
pub fn polarization(u_tx: Pt3, u_rx: Pt3, k: Pt3, circular: bool) -> (f64, f64) {
    let kn = scale(k, 1.0 / norm(k).max(1e-9));
    let e_tx = sub(u_tx, scale(kn, dot(u_tx, kn)));
    let e_rx = sub(u_rx, scale(kn, dot(u_rx, kn)));
    let (nt, nr) = (norm(e_tx), norm(e_rx));
    let tx_axis_db = -20.0 * nt.max(0.5).log10();
    if circular {
        return (3.0, tx_axis_db);
    }
    let cos = if nt < 1e-6 || nr < 1e-6 {
        1.0
    } else {
        dot(e_tx, e_rx).abs() / (nt * nr)
    };
    ((-20.0 * cos.max(0.1).log10()).min(20.0), tx_axis_db)
}

/// Медленное «дыхание» уровня от людей, которые двигаются в зале, ±1,5 дБ; детерминированное.
pub fn drift(t: f64, seed: f64) -> f64 {
    0.9 * (2.0 * std::f64::consts::PI * 0.21 * t + seed).sin()
        + 0.6 * (2.0 * std::f64::consts::PI * 0.047 * t + 2.3 * seed).sin()
}

#[derive(Clone, Copy, Debug, Default)]
pub struct LinkOpts {
    pub t: Option<f64>,
    pub seed: f64,
    /// Сложить пути по мощности (средний уровень на пятачке, без провалов λ/2): для карты приёма.
    pub incoherent: bool,
}

struct RawPath {
    kind: PathKind,
    via: Option<String>,
    len: f64,
    amp_rel: f64,
}

pub fn link(tx: &TxEnd, rx: &RxEnd, f_mhz: f64, v: &Venue, opts: LinkOpts) -> LinkResult {
    let lambda = wavelength_m(f_mhz);
    let d0 = dist3(tx.pos, rx.pos).max(0.1);
    let hand = tx.hand_on_antenna_db;
    let mut paths: Vec<RawPath> = Vec::new();

    // прямой путь
    let az_d = az_deg(tx.pos.xy(), rx.pos.xy());
    let (walls_db, _) = walls_on_path(v, tx.pos, rx.pos, None);
    let crowd = crowd_on_path(v, tx.pos, rx.pos);
    let body = body_db(tx, az_d);
    let u_tx = tx_axis(tx.tilt_deg, tx.facing_deg, tx.bodypack);
    let u_rx = rx_axis(rx.azimuth_deg, rx.lean_deg);
    let (pol_loss, pol_tx_axis) = polarization(u_tx, u_rx, sub(rx.pos, tx.pos), rx.model.circular);
    // антенна передатчика в сторону точки (вдоль своей оси излучает слабее)
    let tx_gain = |to: Pt3| tx.gain_dbi - polarization(u_tx, u_rx, sub(to, tx.pos), false).1;
    let g_tx = tx.gain_dbi - pol_tx_axis;
    let g_direct = antenna_gain_db(
        rx.model,
        wrap_deg(az_deg(rx.pos.xy(), tx.pos.xy()) - rx.azimuth_deg),
    );
    paths.push(RawPath {
        kind: PathKind::Direct,
        via: None,
        len: d0,
        amp_rel: amp(g_tx + g_direct - walls_db - crowd - body - pol_loss - hand),
    });

    // отражение от пола: путь через зеркальный передатчик под полом; в толпе пол закрыт людьми;
    // отражённая волна приходит с перемешанной поляризацией — в среднем −3 дБ
    let img = Pt3 {
        x: tx.pos.x,
        y: tx.pos.y,
        z: -tx.pos.z,
    };
    let lf = dist3(img, rx.pos);
    let kf = tx.pos.z / (tx.pos.z + rx.pos.z).max(1e-6);
    let floor_pt = Pt3 {
        x: tx.pos.x + kf * (rx.pos.x - tx.pos.x),
        y: tx.pos.y + kf * (rx.pos.y - tx.pos.y),
        z: 0.0,
    };
    let crowd_floor = if crowd > 0.0 { crowd.max(6.0) } else { 0.0 };
    paths.push(RawPath {
        kind: PathKind::Floor,
        via: None,
        len: lf,
        amp_rel: v.floor_reflect
            * amp(tx_gain(floor_pt) + g_direct - walls_db - crowd_floor - body - 3.0 - hand),
    });

    // отражения от стен (первого порядка)
    for w in &v.walls {
        let m = w.material.info();
        if m.reflect < 0.1 {
            continue;
        }
        let s = side(w, tx.pos.xy());
        if s != side(w, rx.pos.xy()) || s == 0.0 {
            continue;
        }
        let im = mirror(tx.pos, w);
        let Some((u, _)) = seg_intersect(im.xy(), rx.pos.xy(), w.a, w.b) else {
            continue;
        };
        let zr = im.z + u * (rx.pos.z - im.z);
        let (z0, z1) = v.wall_span(w);
        if zr < z0 || zr > z1 {
            continue;
        }
        let r = Pt3 {
            x: im.x + u * (rx.pos.x - im.x),
            y: im.y + u * (rx.pos.y - im.y),
            z: zr,
        };
        let len = dist3(im, rx.pos);
        let g = antenna_gain_db(rx.model, wrap_deg(az_deg(rx.pos.xy(), r.xy()) - rx.azimuth_deg));
        let b = body_db(tx, az_deg(tx.pos.xy(), r.xy()));
        paths.push(RawPath {
            kind: PathKind::Wall,
            via: Some(w.id.clone()),
            len,
            amp_rel: m.reflect * amp(tx_gain(r) + g - b - 3.0 - hand),
        });
    }

    // когерентная сумма: поле ~ амплитуда / длина пути, фаза 2π·длина/λ; нормируем на прямой путь
    let (mut re, mut im2, mut p_sum) = (0.0, 0.0, 0.0);
    for p in &paths {
        let a = p.amp_rel * d0 / p.len;
        let ph = -2.0 * std::f64::consts::PI * (p.len % lambda) / lambda;
        re += a * ph.cos();
        im2 += a * ph.sin();
        p_sum += a * a;
    }
    let p_coh = if opts.incoherent {
        p_sum
    } else {
        re * re + im2 * im2
    };
    // рассеянный фон: приходит отовсюду, поэтому — среднее усиление антенны и среднее по телу
    let mut body_avg = 0.0;
    let mut a = 0.0;
    while a < 360.0 {
        body_avg += lin(-body_db(tx, tx.facing_deg + a));
        a += 30.0;
    }
    body_avg /= 12.0;
    let p_diff = lin(-v.diffuse_db + tx.gain_dbi)
        * antenna_avg_gain_lin(rx.model)
        * body_avg
        * lin(-hand)
        * lin(-crowd / 2.0);
    let direct_only = paths[0].amp_rel * paths[0].amp_rel;
    let fading = 10.0 * ((p_coh + p_diff) / direct_only.max(1e-12)).log10();
    let fspl = fspl_db(d0, f_mhz);
    let total_db = -fspl + 10.0 * (p_coh + p_diff).log10() - rx.enclosed_db
        + opts.t.map(|t| drift(t, opts.seed)).unwrap_or(0.0);

    LinkResult {
        distance_m: d0,
        fspl_db: fspl,
        walls_db,
        crowd_db: crowd,
        body_db: body,
        pol_db: pol_loss,
        tx_gain_db: g_tx,
        rx_gain_db: g_direct,
        enclosed_db: rx.enclosed_db,
        fading_db: fading.clamp(-40.0, 20.0),
        total_db,
        paths: paths
            .into_iter()
            .map(|p| PathInfo {
                kind: p.kind,
                via: p.via,
                length_m: p.len,
                level_db: 20.0 * (p.amp_rel.abs() * d0 / p.len).max(1e-6).log10(),
            })
            .collect(),
    }
}

/// Шум от источника (LED-экран, блоки питания) на разъёме антенны в полосе канала, dBm.
pub fn noise_at_antenna(pos: Pt3, dbm_at_1m: f64, rx: &RxEnd, v: &Venue) -> f64 {
    let d = dist3(pos, rx.pos).max(1.0);
    let g = antenna_gain_db(rx.model, wrap_deg(az_deg(rx.pos.xy(), pos.xy()) - rx.azimuth_deg));
    dbm_at_1m - 20.0 * d.log10() + g - walls_on_path(v, pos, rx.pos, None).0 - rx.enclosed_db
}
