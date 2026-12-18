//! Обработка мастера, как у мастера Ui24R: 31-полосный графический EQ (трети октавы, ±15 дБ) с
//! HPF и LPF и компрессор. Стоит между сведением и фейдером мастера.
//!
//! У левой и правой стороны свои ручки: на пульте стороны можно развязать (`m.eq.linked`,
//! `m.dyn.linked`). Связанный компрессор сжимает обе стороны одинаково, по более громкой, чтобы
//! картина не уезжала вбок. Ручки и кнопки идут плавно, как у каналов ([`crate::strip`]): полосы,
//! фильтры и пороги — двумя ступенями сглаживания по 5 мс, кнопки EQ и компрессора — за 20 мс.
//! Мастер без обработки отдаёт звук бит в бит.
//!
//! Полоса — колокол той же формулы, что у полос EQ канала, с постоянной шириной в треть октавы
//! ([`GEQ_Q`]): как Ui24R строит полосы графического EQ, по его интерфейсу не видно. HPF и LPF —
//! второго порядка (12 дБ на октаву), как у канала. Компрессор — как у канала: средний квадрат за
//! 5 мс, кривая с коленом, атака и восстановление на самом сжатии.
//!
//! Шкал ручек Ui24R здесь нет: мастер получает дБ, Гц и мс, а ручки в единицы переводит
//! приложение.

use crate::strip::{
    cascade_steady, coef, comp_curve, db_to_lin, svf_hp, svf_lp, svf_peak, Filter, Shape, Smooth, Svf,
    Switch, COMP_DETECTOR_SECONDS, SINE_PEAK_DB,
};
use crate::QUANTUM;
use serde::{Deserialize, Serialize};
use std::f64::consts::{FRAC_1_SQRT_2, LN_10};

/// Полос графического EQ мастера.
pub const GEQ_BANDS: usize = 31;
/// Середины полос, Гц: трети октавы по ISO, от 20 Гц до 20 кГц.
pub const GEQ_HZ: [f64; GEQ_BANDS] = [
    20.0, 25.0, 31.5, 40.0, 50.0, 63.0, 80.0, 100.0, 125.0, 160.0, 200.0, 250.0, 315.0, 400.0, 500.0, 630.0,
    800.0, 1000.0, 1250.0, 1600.0, 2000.0, 2500.0, 3150.0, 4000.0, 5000.0, 6300.0, 8000.0, 10000.0, 12500.0,
    16000.0, 20000.0,
];
/// Добротность полосы: ширина в треть октавы.
pub const GEQ_Q: f64 = 4.318;
/// Ход полосы, дБ: ±15, как у Ui24R.
pub const GEQ_RANGE_DB: f64 = 15.0;
/// Мягкое колено компрессора, дБ: как у канала.
const SOFT_KNEE_DB: f64 = 12.0;
/// Гнёзд фильтров на сторону: HPF, 31 полоса, LPF.
pub(crate) const SLOTS: usize = GEQ_BANDS + 2;
const HPF_SLOT: usize = 0;
const LPF_SLOT: usize = SLOTS - 1;

/// Ручки компрессора одной стороны мастера, в единицах.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct MasterComp {
    /// Порог, дБFS.
    pub thresh_db: f64,
    /// Отношение: 1 — не сжимает, бесконечность — лимитер (в JSON — большое число).
    pub ratio: f64,
    pub attack_ms: f64,
    pub release_ms: f64,
    /// Выходное усиление, дБ.
    pub out_gain_db: f64,
    #[serde(default)]
    pub soft_knee: bool,
}

impl Default for MasterComp {
    fn default() -> Self {
        MasterComp {
            thresh_db: 0.0,
            ratio: 1.0,
            attack_ms: 20.0,
            release_ms: 200.0,
            out_gain_db: 0.0,
            soft_knee: false,
        }
    }
}

/// Изменение обработки мастера (`masterStrip` в изменении пульта). Чего нет — не меняется.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct MasterUpdate {
    /// EQ работает; `false` — обход (полосы и фильтры звук не меняют).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub eq_on: Option<bool>,
    /// Усиления полос, дБ: левая и правая стороны, по 31 числу от 20 Гц вверх.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub geq: Option<[Vec<f64>; 2]>,
    /// HPF сторон, Гц; 0 — выключен.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hpf_hz: Option<[f64; 2]>,
    /// LPF сторон, Гц; 0 — выключен.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lpf_hz: Option<[f64; 2]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub comp_on: Option<bool>,
    /// Стороны связаны: компрессор сжимает обе одинаково, по более громкой (ручки — левой).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub comp_linked: Option<bool>,
    /// Ручки компрессора сторон.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub comp: Option<[MasterComp; 2]>,
}

impl MasterUpdate {
    /// Проверить числа до того, как что-то менять.
    pub fn check(&self) -> Result<(), String> {
        if let Some(geq) = &self.geq {
            if geq.iter().any(|side| side.len() != GEQ_BANDS) {
                return Err(format!("masterStrip.geq: нужно по {GEQ_BANDS} чисел на сторону"));
            }
        }
        Ok(())
    }
}

/// Все настройки мастера в единицах. По умолчанию звук проходит без изменений.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MasterParams {
    pub eq_on: bool,
    pub geq: [[f64; GEQ_BANDS]; 2],
    pub hpf_hz: [f64; 2],
    pub lpf_hz: [f64; 2],
    pub comp_on: bool,
    pub comp_linked: bool,
    pub comp: [MasterComp; 2],
}

impl Default for MasterParams {
    fn default() -> Self {
        MasterParams {
            eq_on: true,
            geq: [[0.0; GEQ_BANDS]; 2],
            hpf_hz: [0.0; 2],
            lpf_hz: [0.0; 2],
            comp_on: false,
            comp_linked: true,
            comp: [MasterComp::default(); 2],
        }
    }
}

/// Заменить в `slot` значение, если оно пришло и это обычное число.
fn take(slot: &mut f64, value: f64) {
    if value.is_finite() {
        *slot = value;
    }
}

impl MasterParams {
    /// Применить изменение (уже проверенное [`MasterUpdate::check`]). Возвращает `false`, если в
    /// нём нечего менять.
    pub fn update(&mut self, u: &MasterUpdate) -> bool {
        let before = *self;
        if let Some(v) = u.eq_on {
            self.eq_on = v;
        }
        if let Some(geq) = &u.geq {
            for (side, gains) in self.geq.iter_mut().zip(geq) {
                for (slot, &db) in side.iter_mut().zip(gains) {
                    take(slot, db.clamp(-GEQ_RANGE_DB, GEQ_RANGE_DB));
                }
            }
        }
        if let Some(hz) = u.hpf_hz {
            for (slot, v) in self.hpf_hz.iter_mut().zip(hz) {
                take(slot, v);
            }
        }
        if let Some(hz) = u.lpf_hz {
            for (slot, v) in self.lpf_hz.iter_mut().zip(hz) {
                take(slot, v);
            }
        }
        if let Some(v) = u.comp_on {
            self.comp_on = v;
        }
        if let Some(v) = u.comp_linked {
            self.comp_linked = v;
        }
        if let Some(comp) = u.comp {
            for (slot, c) in self.comp.iter_mut().zip(comp) {
                take(&mut slot.thresh_db, c.thresh_db);
                // NaN — не число; бесконечное отношение — лимитер
                if !c.ratio.is_nan() {
                    slot.ratio = c.ratio;
                }
                take(&mut slot.attack_ms, c.attack_ms);
                take(&mut slot.release_ms, c.release_ms);
                take(&mut slot.out_gain_db, c.out_gain_db);
                slot.soft_knee = c.soft_knee;
            }
        }
        *self != before
    }

    /// Цели фильтров стороны `side` для частоты `sr`: HPF, 31 полоса, LPF.
    pub(crate) fn filters(&self, side: usize, sr: f64) -> [Option<Svf>; SLOTS] {
        let mut out = [None; SLOTS];
        let hpf = self.hpf_hz[side];
        out[HPF_SLOT] = if hpf > 0.0 {
            svf_hp(sr, hpf.clamp(20.0, 20_000.0), FRAC_1_SQRT_2)
        } else {
            None
        };
        for (k, (&hz, &db)) in GEQ_HZ.iter().zip(&self.geq[side]).enumerate() {
            out[1 + k] = svf_peak(sr, hz, GEQ_Q, db);
        }
        let lpf = self.lpf_hz[side];
        out[LPF_SLOT] = if lpf > 0.0 {
            svf_lp(sr, lpf.clamp(20.0, 22_050.0), FRAC_1_SQRT_2)
        } else {
            None
        };
        out
    }

    /// Цели компрессора для частоты `sr`.
    pub(crate) fn comp_targets(&self, sr: f64) -> CompTargets {
        CompTargets {
            on: self.comp_on,
            linked: self.comp_linked,
            sides: self.comp.map(|c| {
                // отношение меньше 1 (или не число) — не сжимает; бесконечность — лимитер
                let ratio = if c.ratio >= 1.0 { c.ratio } else { 1.0 };
                CompSide {
                    thr: c.thresh_db,
                    slope: 1.0 / ratio - 1.0,
                    att: coef(sr, c.attack_ms),
                    rel: coef(sr, c.release_ms),
                    out: db_to_lin(c.out_gain_db),
                    knee: if c.soft_knee { SOFT_KNEE_DB } else { 0.0 },
                }
            }),
        }
    }
}

/// Посчитанные ручки компрессора одной стороны.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct CompSide {
    thr: f64,
    /// `1/ratio − 1`: сколько дБ убавить на каждый дБ выше порога (≤ 0).
    slope: f64,
    att: f64,
    rel: f64,
    out: f64,
    knee: f64,
}

/// Посчитанные настройки компрессора мастера.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct CompTargets {
    on: bool,
    linked: bool,
    sides: [CompSide; 2],
}

/// Сторона компрессора в звуковом потоке.
#[derive(Debug, Clone, Copy)]
struct CompState {
    ms: f64,
    /// Сжатие сейчас, дБ (≤ 0).
    gr: f64,
    out: Smooth,
    thr: Smooth,
    slope: Smooth,
    knee: Smooth,
    att: f64,
    rel: f64,
}

impl CompState {
    fn new(sr: f64) -> CompState {
        CompState {
            ms: 0.0,
            gr: 0.0,
            out: Smooth::new(1.0, sr),
            thr: Smooth::new(0.0, sr),
            slope: Smooth::new(0.0, sr),
            knee: Smooth::new(0.0, sr),
            att: 0.0,
            rel: 0.0,
        }
    }

    fn set(&mut self, s: &CompSide, snap: bool) {
        self.att = s.att;
        self.rel = s.rel;
        if snap {
            self.out.jump(s.out);
            self.thr.jump(s.thr);
            self.slope.jump(s.slope);
            self.knee.jump(s.knee);
        } else {
            self.out.set(s.out);
            self.thr.set(s.thr);
            self.slope.set(s.slope);
            self.knee.set(s.knee);
        }
    }

    /// Сжатие, к которому идти, по среднему квадрату `ms`, дБ (≤ 0).
    #[inline(always)]
    fn want(&self, ms: f64, thr: f64, slope: f64, knee: f64) -> f64 {
        let start = if knee > 0.0 { thr - knee / 2.0 } else { thr };
        let level = if ms > 1e-30 {
            10.0 / LN_10 * ms.ln() + SINE_PEAK_DB
        } else {
            -300.0
        };
        if level <= start {
            0.0
        } else {
            comp_curve(level, thr, slope, knee)
        }
    }

    #[inline(always)]
    fn follow(&mut self, want: f64) {
        let c = if want < self.gr { self.att } else { self.rel };
        self.gr = want + c * (self.gr - want);
    }

    fn settle(&mut self) {
        for p in [&mut self.out, &mut self.thr, &mut self.slope, &mut self.knee] {
            p.settle();
        }
        if self.ms < 1e-30 {
            self.ms = 0.0;
        }
        if self.gr.abs() < 1e-6 {
            self.gr = 0.0;
        }
    }
}

/// Компрессор мастера: две стороны, связанные или нет.
#[derive(Debug, Clone, Copy)]
struct StereoComp {
    on: Switch,
    /// Кнопка компрессора: пока он выключен, сжатие на индикатор не идёт, хотя звук ещё
    /// 20 мс плавно переходит на обход (так и у компрессора канала).
    want_on: bool,
    active: bool,
    linked: bool,
    k_ms: f64,
    side: [CompState; 2],
}

impl StereoComp {
    fn new(sr: f64) -> StereoComp {
        StereoComp {
            on: Switch::new(false, sr),
            want_on: false,
            active: false,
            linked: true,
            k_ms: (-1.0 / (COMP_DETECTOR_SECONDS * sr)).exp(),
            side: [CompState::new(sr); 2],
        }
    }

    fn set(&mut self, t: &CompTargets, snap: bool) {
        self.want_on = t.on;
        let starting = t.on && !self.active;
        if starting {
            for s in &mut self.side {
                s.ms = 0.0;
                s.gr = 0.0;
            }
            self.active = true;
        }
        if self.linked != t.linked {
            // стороны развели или свели: сжатие правой — с левой, дальше каждая идёт своим ходом
            self.side[1].gr = self.side[0].gr;
            self.linked = t.linked;
        }
        for (state, side) in self.side.iter_mut().zip(&t.sides) {
            state.set(side, snap || starting);
        }
        if snap {
            self.on.jump(t.on);
            if !t.on {
                self.active = false;
            }
        } else {
            self.on.set(t.on);
        }
    }

    /// Пропустить такт через компрессор на месте. Возвращает наибольшее сжатие за такт, дБ (≥ 0);
    /// у выключенного компрессора — 0.
    fn run(&mut self, l: &mut [f64], r: &mut [f64]) -> f64 {
        if !self.active {
            return 0.0;
        }
        let mut gr_max = 0.0f64;
        let k_ms = self.k_ms;
        let linked = self.linked;
        for (a, b) in l.iter_mut().zip(r.iter_mut()) {
            let x = [*a, *b];
            let mut g = [1.0; 2];
            let mut knobs = [(0.0, 0.0, 0.0, 0.0); 2];
            for (s, state) in self.side.iter_mut().enumerate() {
                let sq = x[s] * x[s];
                state.ms = sq + k_ms * (state.ms - sq);
                knobs[s] = (
                    state.out.next(),
                    state.thr.next(),
                    state.slope.next(),
                    state.knee.next(),
                );
            }
            if linked {
                let (_, thr, slope, knee) = knobs[0];
                let ms = self.side[0].ms.max(self.side[1].ms);
                let want = self.side[0].want(ms, thr, slope, knee);
                self.side[0].follow(want);
                self.side[1].gr = self.side[0].gr;
            } else {
                for (s, state) in self.side.iter_mut().enumerate() {
                    let (_, thr, slope, knee) = knobs[s];
                    let want = state.want(state.ms, thr, slope, knee);
                    state.follow(want);
                }
            }
            for (s, state) in self.side.iter().enumerate() {
                let gr = state.gr;
                gr_max = gr_max.max(-gr);
                let out = if linked { knobs[0].0 } else { knobs[s].0 };
                g[s] = if gr == 0.0 {
                    out
                } else {
                    out * (gr * (LN_10 / 20.0)).exp()
                };
            }
            let m = self.on.next();
            *a *= 1.0 + m * (g[0] - 1.0);
            *b *= 1.0 + m * (g[1] - 1.0);
        }
        for s in &mut self.side {
            s.settle();
        }
        if self.on.off() {
            self.active = false;
        }
        if self.want_on {
            gr_max
        } else {
            0.0
        }
    }

    /// Звука нет и сжимать нечего.
    fn at_rest(&self) -> bool {
        !self.active || self.side.iter().all(|s| s.ms == 0.0 && s.gr == 0.0)
    }
}

/// Мастер в звуковом потоке.
#[derive(Debug, Clone)]
pub(crate) struct MasterStrip {
    filters: [[Filter; SLOTS]; 2],
    eq_on: Switch,
    eq_target: bool,
    comp: StereoComp,
    comp_targets: Option<CompTargets>,
    /// Звука ещё не было (или не было с прошлой тишины): новые настройки встают сразу.
    fresh: bool,
}

impl MasterStrip {
    pub(crate) fn new(sr: f64) -> MasterStrip {
        let side = || {
            std::array::from_fn(|slot| {
                let shape = match slot {
                    HPF_SLOT => Shape::Hp,
                    LPF_SLOT => Shape::Lp,
                    _ => Shape::Bell,
                };
                Filter::new(shape, sr)
            })
        };
        MasterStrip {
            filters: [side(), side()],
            eq_on: Switch::new(true, sr),
            eq_target: true,
            comp: StereoComp::new(sr),
            comp_targets: None,
            fresh: true,
        }
    }

    /// Новая цель гнезда фильтра: `slot` 0 — HPF, 1…31 — полосы, 32 — LPF.
    pub(crate) fn set_filter(&mut self, side: usize, slot: usize, target: Option<Svf>) {
        if let Some(f) = self.filters.get_mut(side).and_then(|s| s.get_mut(slot)) {
            f.set(target, self.fresh);
        }
    }

    pub(crate) fn set_eq(&mut self, on: bool) {
        self.eq_target = on;
        if self.fresh {
            self.eq_on.jump(on);
        } else {
            self.eq_on.set(on);
        }
    }

    pub(crate) fn set_comp(&mut self, t: CompTargets) {
        self.comp_targets = Some(t);
        self.comp.set(&t, self.fresh);
    }

    /// Звука нет: всё сразу на свои места.
    fn snap(&mut self) {
        for f in self.filters.iter_mut().flatten() {
            f.snap();
        }
        self.eq_on.jump(self.eq_target);
        if let Some(t) = self.comp_targets {
            self.comp.set(&t, true);
        }
        self.fresh = true;
    }

    fn filters_active(&self) -> bool {
        self.filters.iter().flatten().any(|f| f.active)
    }

    /// Один такт на месте: `l` и `r` — сведение до фейдера мастера. Возвращает наибольшее сжатие
    /// компрессора за такт, дБ (≥ 0).
    pub(crate) fn process(&mut self, l: &mut [f32], r: &mut [f32]) -> f64 {
        let n = l.len().min(r.len()).min(QUANTUM);
        let silent = l[..n].iter().chain(&r[..n]).all(|v| *v == 0.0);
        let eq_work = self.filters_active();
        if silent {
            // тишина и в фильтрах, и в компрессоре: всё встаёт на места сразу, считать нечего
            let ringing = self.filters.iter().flatten().any(|f| f.active && !f.at_rest());
            if !ringing && self.comp.at_rest() {
                if !self.fresh {
                    self.snap();
                }
                return 0.0;
            }
        } else {
            self.fresh = false;
        }
        if !eq_work && !self.comp.active {
            // обработки нет: звук проходит бит в бит
            self.eq_on.jump(self.eq_target);
            return 0.0;
        }
        let mut x = [[0.0f64; QUANTUM]; 2];
        for (v, &s) in x[0].iter_mut().zip(&l[..n]) {
            *v = s as f64;
        }
        for (v, &s) in x[1].iter_mut().zip(&r[..n]) {
            *v = s as f64;
        }
        if eq_work {
            // подмес обхода — один на обе стороны
            let bypass_moves = !(self.eq_on.steady() && self.eq_on.value() == 1.0);
            let mut mix = [1.0f64; QUANTUM];
            if bypass_moves {
                for m in mix[..n].iter_mut() {
                    *m = self.eq_on.next();
                }
            }
            for (side, filters) in self.filters.iter_mut().enumerate() {
                let x = &mut x[side][..n];
                let dry: [f64; QUANTUM] = if bypass_moves {
                    let mut d = [0.0; QUANTUM];
                    d[..n].copy_from_slice(x);
                    d
                } else {
                    [0.0; QUANTUM]
                };
                if filters.iter().all(|f| !f.active || f.steady()) {
                    cascade_steady(filters, x);
                } else {
                    for f in filters.iter_mut() {
                        f.run(x);
                    }
                }
                if bypass_moves {
                    for ((v, &d), &m) in x.iter_mut().zip(&dry[..n]).zip(&mix[..n]) {
                        *v = d + m * (*v - d);
                    }
                }
            }
        } else {
            self.eq_on.jump(self.eq_target);
        }
        let [xl, xr] = &mut x;
        let gr = self.comp.run(&mut xl[..n], &mut xr[..n]);
        for (y, &v) in l[..n].iter_mut().zip(&x[0][..n]) {
            *y = v as f32;
        }
        for (y, &v) in r[..n].iter_mut().zip(&x[1][..n]) {
            *y = v as f32;
        }
        gr
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f64::consts::PI;

    const SR: f64 = 48_000.0;

    fn sine(hz: f64, amp: f64, n: usize) -> Vec<f32> {
        (0..n)
            .map(|i| (amp * (2.0 * PI * hz * i as f64 / SR).sin()) as f32)
            .collect()
    }

    /// Мастер с настройками `p`, как их ставит пульт.
    fn with(p: &MasterParams) -> MasterStrip {
        let mut m = MasterStrip::new(SR);
        apply(&mut m, p);
        m
    }

    fn apply(m: &mut MasterStrip, p: &MasterParams) {
        for side in 0..2 {
            for (slot, t) in p.filters(side, SR).into_iter().enumerate() {
                m.set_filter(side, slot, t);
            }
        }
        m.set_eq(p.eq_on);
        m.set_comp(p.comp_targets(SR));
    }

    /// Прогнать стерео по тактам; вернуть выход сторон.
    fn run(m: &mut MasterStrip, l: &[f32], r: &[f32]) -> (Vec<f32>, Vec<f32>, f64) {
        let (mut ol, mut or) = (l.to_vec(), r.to_vec());
        let mut gr = 0.0f64;
        for (a, b) in ol.chunks_mut(QUANTUM).zip(or.chunks_mut(QUANTUM)) {
            gr = gr.max(m.process(a, b));
        }
        (ol, or, gr)
    }

    fn peak(x: &[f32]) -> f64 {
        x.iter().fold(0.0f64, |a, &v| a.max(v.abs() as f64))
    }

    /// Изменение уровня синуса `hz` мастером, дБ (по второй половине, когда фильтры устоялись).
    fn gain_at(p: &MasterParams, hz: f64) -> [f64; 2] {
        let mut m = with(p);
        let x = sine(hz, 0.25, 48_000);
        let (l, r, _) = run(&mut m, &x, &x);
        let half = x.len() / 2;
        let base = peak(&x[half..]);
        [l, r].map(|y| 20.0 * (peak(&y[half..]) / base).log10())
    }

    #[test]
    fn untouched_master_passes_samples_bit_exact() {
        let mut m = MasterStrip::new(SR);
        let x = sine(997.0, 0.5, 4096);
        let y: Vec<f32> = x.iter().map(|v| -v * 0.3).collect();
        let (l, r, gr) = run(&mut m, &x, &y);
        assert_eq!(l, x);
        assert_eq!(r, y);
        assert_eq!(gr, 0.0);
        // и с выключенными EQ и компрессором — тоже
        let p = MasterParams {
            eq_on: false,
            ..MasterParams::default()
        };
        let mut m = with(&p);
        let (l, _, _) = run(&mut m, &x, &y);
        assert_eq!(l, x);
    }

    #[test]
    fn a_band_boosts_its_third_and_leaves_the_others() {
        // полоса 1 кГц (номер 17 с нуля) на +12 дБ у обеих сторон
        let mut p = MasterParams::default();
        p.geq[0][17] = 12.0;
        p.geq[1][17] = 12.0;
        let [l, r] = gain_at(&p, 1000.0);
        assert!((l - 12.0).abs() < 0.3 && (r - 12.0).abs() < 0.3, "{l} {r}");
        // на две трети октавы в стороны — заметно меньше, через октаву — почти ничего
        let [near, _] = gain_at(&p, 1587.0);
        assert!(near < 6.0 && near > 0.5, "{near}");
        for hz in [500.0, 2000.0] {
            let [far, _] = gain_at(&p, hz);
            assert!(far.abs() < 1.5, "{hz}: {far}");
        }
        // срез −15 дБ на 100 Гц
        let mut p = MasterParams::default();
        p.geq[0][7] = -15.0;
        p.geq[1][7] = -15.0;
        let [l, _] = gain_at(&p, 100.0);
        assert!((l + 15.0).abs() < 0.5, "{l}");
    }

    #[test]
    fn sides_have_their_own_bands() {
        let mut p = MasterParams::default();
        p.geq[0][17] = -10.0;
        let [l, r] = gain_at(&p, 1000.0);
        assert!((l + 10.0).abs() < 0.3, "{l}");
        assert!(r.abs() < 1e-6, "правая не тронута: {r}");
    }

    #[test]
    fn bypass_lets_the_sound_by() {
        let mut p = MasterParams::default();
        p.geq[0][17] = 12.0;
        p.geq[1][17] = 12.0;
        p.eq_on = false;
        let [l, r] = gain_at(&p, 1000.0);
        assert!(l.abs() < 1e-6 && r.abs() < 1e-6, "{l} {r}");
    }

    #[test]
    fn high_and_low_pass_cut_the_edges() {
        let p = MasterParams {
            hpf_hz: [200.0; 2],
            lpf_hz: [5000.0; 2],
            ..MasterParams::default()
        };
        let [low, _] = gain_at(&p, 50.0);
        let [mid, _] = gain_at(&p, 1000.0);
        let [high, _] = gain_at(&p, 16_000.0);
        assert!(low < -20.0, "{low}");
        assert!(mid.abs() < 0.5, "{mid}");
        assert!(high < -15.0, "{high}");
    }

    /// Сжатие компрессора на ровном синусе, дБ, по второй половине.
    fn squeeze(p: &MasterParams, l_amp: f64, r_amp: f64) -> [f64; 2] {
        let mut m = with(p);
        let (xl, xr) = (sine(440.0, l_amp, 48_000), sine(440.0, r_amp, 48_000));
        let (l, r, _) = run(&mut m, &xl, &xr);
        let half = xl.len() / 2;
        [
            20.0 * (peak(&l[half..]) / peak(&xl[half..])).log10(),
            20.0 * (peak(&r[half..]) / peak(&xr[half..])).log10(),
        ]
    }

    fn comp(thresh_db: f64, ratio: f64) -> MasterComp {
        MasterComp {
            thresh_db,
            ratio,
            attack_ms: 5.0,
            release_ms: 100.0,
            out_gain_db: 0.0,
            soft_knee: false,
        }
    }

    #[test]
    fn linked_compressor_squeezes_both_sides_by_the_louder() {
        let mut p = MasterParams {
            comp_on: true,
            comp: [comp(-20.0, 4.0); 2],
            ..MasterParams::default()
        };
        // левая на −6 дБFS (на 14 дБ выше порога), правая тихая
        let [l, r] = squeeze(&p, 0.5, 0.05);
        let want = -14.0 * (1.0 - 1.0 / 4.0);
        assert!((l - want).abs() < 0.5, "{l}");
        assert!((r - l).abs() < 0.05, "правая сжата так же: {r}");
        // развели — тихая правая не сжимается
        p.comp_linked = false;
        let [l, r] = squeeze(&p, 0.5, 0.05);
        assert!((l - want).abs() < 0.5, "{l}");
        assert!(r.abs() < 0.05, "{r}");
    }

    #[test]
    fn compressor_out_gain_and_reduction_meter() {
        let p = MasterParams {
            comp_on: true,
            comp: [MasterComp {
                out_gain_db: 6.0,
                ..comp(-10.0, 2.0)
            }; 2],
            ..MasterParams::default()
        };
        let mut m = with(&p);
        let x = sine(440.0, 0.5, 48_000);
        let (l, _, gr) = run(&mut m, &x, &x);
        let half = x.len() / 2;
        let got = 20.0 * (peak(&l[half..]) / peak(&x[half..])).log10();
        // −6 дБFS на 4 дБ выше порога: сжатие 2 дБ, выход +6
        assert!((got - 4.0).abs() < 0.5, "{got}");
        assert!((gr - 2.0).abs() < 0.5, "{gr}");
    }

    #[test]
    fn switched_off_compressor_shows_no_reduction() {
        let on = MasterParams {
            comp_on: true,
            comp: [comp(-20.0, 4.0); 2],
            ..MasterParams::default()
        };
        let mut m = with(&on);
        let x = sine(440.0, 0.5, 9600);
        let (_, _, gr) = run(&mut m, &x, &x);
        assert!(gr > 6.0, "{gr}");
        // выключили: индикатор сразу в ноль, хотя звук ещё 20 мс уходит на обход
        apply(&mut m, &MasterParams { comp_on: false, ..on });
        let (mut a, mut b) = (x[..QUANTUM].to_vec(), x[..QUANTUM].to_vec());
        assert_eq!(m.process(&mut a, &mut b), 0.0);
    }

    /// Самый резкий скачок: пик четвёртой разности, как в тестах канала (тон 60–100 Гц она почти
    /// убирает, а любой излом сигнала выдаёт).
    fn jolt(y: &[f32]) -> f64 {
        y.windows(5)
            .map(|w| {
                let w: Vec<f64> = w.iter().map(|&v| v as f64).collect();
                (w[4] - 4.0 * w[3] + 6.0 * w[2] - 4.0 * w[1] + w[0]).abs()
            })
            .fold(0.0, f64::max)
    }

    /// Тон 0,25 на обе стороны, на ходу смена настроек `first` → `then`: самый резкий скачок после
    /// смены, дБ к тону.
    fn click(tone_hz: f64, first: &MasterParams, then: &MasterParams) -> f64 {
        let mut m = with(first);
        let x = sine(tone_hz, 0.25, 48_000);
        let (mut l, mut r) = (x.clone(), x.clone());
        for (q, (a, b)) in l.chunks_mut(QUANTUM).zip(r.chunks_mut(QUANTUM)).enumerate() {
            if q == 150 {
                apply(&mut m, then);
            }
            m.process(a, b);
        }
        20.0 * (jolt(&l[150 * QUANTUM - 4..]) / 0.25).log10()
    }

    #[test]
    fn bands_buttons_and_compressor_move_without_clicks() {
        let mut bass = MasterParams::default();
        bass.geq[0][5] = 12.0;
        bass.geq[1][5] = 12.0;
        // обход EQ при +12 дБ на 63 Гц на тоне 60 Гц
        let mut off = bass;
        off.eq_on = false;
        let bypass = click(60.0, &bass, &off);
        assert!(bypass < -80.0, "обход EQ: {bypass} дБ");
        // полоса 63 Гц с нуля на +15 дБ
        let mut up = MasterParams::default();
        up.geq[0][5] = 15.0;
        up.geq[1][5] = 15.0;
        let band = click(60.0, &MasterParams::default(), &up);
        assert!(band < -80.0, "полоса: {band} дБ");
        // HPF 120 Гц на тоне 60 Гц
        let hpf = MasterParams {
            hpf_hz: [120.0; 2],
            ..MasterParams::default()
        };
        let cut = click(60.0, &MasterParams::default(), &hpf);
        assert!(cut < -80.0, "HPF: {cut} дБ");
        // компрессор включили сразу с выходом +6 дБ
        let ready = MasterParams {
            comp: [MasterComp {
                out_gain_db: 6.0,
                ..comp(-30.0, 4.0)
            }; 2],
            ..MasterParams::default()
        };
        let on = MasterParams {
            comp_on: true,
            ..ready
        };
        let squeeze = click(100.0, &ready, &on);
        assert!(squeeze < -80.0, "компрессор: {squeeze} дБ");
    }

    #[test]
    fn without_sound_settings_apply_at_once() {
        let mut p = MasterParams::default();
        p.geq[0][17] = 12.0;
        p.geq[1][17] = 12.0;
        let mut m = MasterStrip::new(SR);
        // звук был, потом тишина: фильтры остыли, мастер снова «свежий»
        let x = sine(1000.0, 0.25, 4800);
        run(&mut m, &x, &x);
        let quiet = vec![0.0f32; 4800];
        run(&mut m, &quiet, &quiet);
        apply(&mut m, &p);
        let (l, _, _) = run(&mut m, &x[..QUANTUM * 8], &x[..QUANTUM * 8]);
        // первые же такты — уже с полосой (нет плавного хода из нуля)
        let early = peak(&l[QUANTUM * 4..QUANTUM * 8]) / peak(&x[QUANTUM * 4..QUANTUM * 8]);
        assert!(20.0 * early.log10() > 8.0, "{}", 20.0 * early.log10());
    }

    #[test]
    fn update_takes_only_good_numbers() {
        let mut p = MasterParams::default();
        let mut geq = vec![0.0; GEQ_BANDS];
        geq[3] = 40.0;
        geq[4] = f64::NAN;
        let u = MasterUpdate {
            geq: Some([geq.clone(), geq]),
            hpf_hz: Some([f64::NAN, 120.0]),
            comp: Some(
                [MasterComp {
                    ratio: f64::INFINITY,
                    ..MasterComp::default()
                }; 2],
            ),
            ..MasterUpdate::default()
        };
        assert!(u.check().is_ok());
        assert!(p.update(&u));
        assert_eq!(p.geq[0][3], GEQ_RANGE_DB, "за краем хода — край");
        assert_eq!(p.geq[0][4], 0.0, "не число — без изменений");
        assert_eq!(p.hpf_hz, [0.0, 120.0]);
        assert_eq!(p.comp[0].ratio, f64::INFINITY);
        assert!(!p.update(&u), "второй раз менять нечего");
        let short = MasterUpdate {
            geq: Some([vec![0.0; 3], vec![0.0; GEQ_BANDS]]),
            ..MasterUpdate::default()
        };
        assert!(short.check().is_err());
    }
}
