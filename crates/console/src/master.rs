//! Обработка мастера, как у мастера Ui24R: компрессор, за ним 31-полосный графический EQ (трети
//! октавы, ±15 дБ) с HPF и LPF. Стоит между сведением и фейдером мастера.
//!
//! У левой и правой стороны свои ручки: на пульте стороны можно развязать (`m.eq.linked`,
//! `m.dyn.linked`). Связанный компрессор сжимает обе стороны одинаково, по более громкой, чтобы
//! картина не уезжала вбок. Ручки и кнопки идут плавно, как у каналов ([`crate::strip`]): полосы,
//! фильтры и пороги — двумя ступенями сглаживания по 5 мс, кнопки EQ и компрессора — за 20 мс.
//! Мастер без обработки отдаёт звук бит в бит.
//!
//! Числа — по замеру настоящего Ui24R (22.12.2026). Компрессор тот же, что у канала
//! ([`crate::comp`]), и стоит до эквалайзера: подъём полосы он не слышит. Полоса — колокол той же
//! формулы, что у полос EQ канала, с постоянной добротностью [`GEQ_Q`]. HPF и LPF — по 24 дБ на
//! октаву (две одинаковые ступени второго порядка) и работают при обходе эквалайзера, как у канала.
//!
//! Шкал ручек Ui24R здесь нет: мастер получает дБ, Гц и мс, а ручки в единицы переводит
//! приложение.

use crate::comp::{follow, pace, squeeze_db, Law, BLOCK};
use crate::strip::{db_to_lin, run_filters, svf_hp, svf_lp, svf_peak, Filter, Shape, Smooth, Svf, Switch};
use crate::QUANTUM;
use serde::{Deserialize, Serialize};
use std::f64::consts::FRAC_1_SQRT_2;

/// Полос графического EQ мастера.
pub const GEQ_BANDS: usize = 31;
/// Середины полос, Гц: десять полос на декаду, `20·10^(k/10)` (на ручках — круглые трети октавы).
pub const GEQ_HZ: [f64; GEQ_BANDS] = [
    20.0, 25.18, 31.70, 39.91, 50.24, 63.25, 79.62, 100.24, 126.19, 158.87, 200.0, 251.79, 316.98, 399.05,
    502.38, 632.46, 796.21, 1002.37, 1261.91, 1588.66, 2000.0, 2517.85, 3169.79, 3990.52, 5023.77, 6324.56,
    7962.14, 10023.74, 12619.15, 15886.56, 20000.0,
];
/// Добротность полосы.
pub const GEQ_Q: f64 = 3.15;
/// Ход полосы, дБ: ±15, как у Ui24R.
pub const GEQ_RANGE_DB: f64 = 15.0;
/// Гнёзда срезов: HPF, HPF, LPF, LPF.
const CUTS: usize = 4;
/// Гнёзд фильтров на сторону: срезы и 31 полоса.
pub(crate) const SLOTS: usize = CUTS + GEQ_BANDS;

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
    /// EQ работает; `false` — обход полос (HPF и LPF работают и тогда).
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

    /// Цели фильтров стороны `side` для частоты `sr`: HPF, HPF, LPF, LPF и 31 полоса.
    pub(crate) fn filters(&self, side: usize, sr: f64) -> [Option<Svf>; SLOTS] {
        let mut out = [None; SLOTS];
        let hpf = self.hpf_hz[side];
        if hpf > 0.0 {
            out[..2].fill(svf_hp(sr, hpf.clamp(20.0, 22_050.0), FRAC_1_SQRT_2));
        }
        let lpf = self.lpf_hz[side];
        if lpf > 0.0 {
            out[2..CUTS].fill(svf_lp(sr, lpf.clamp(20.0, 22_050.0), FRAC_1_SQRT_2));
        }
        for ((slot, &hz), &db) in out[CUTS..].iter_mut().zip(&GEQ_HZ).zip(&self.geq[side]) {
            *slot = svf_peak(sr, hz, GEQ_Q, db);
        }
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
                    r: 1.0 / ratio,
                    att: pace(sr, c.attack_ms),
                    rel: pace(sr, c.release_ms),
                    out: db_to_lin(c.out_gain_db),
                    soft: if c.soft_knee { 1.0 } else { 0.0 },
                }
            }),
        }
    }
}

/// Посчитанные ручки компрессора одной стороны.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct CompSide {
    thr: f64,
    /// Единица, делённая на отношение.
    r: f64,
    att: f64,
    rel: f64,
    out: f64,
    soft: f64,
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
    /// Множитель сжатия в конце прошлого блока: 1 — не сжимает.
    gain: f64,
    out: Smooth,
    thr: Smooth,
    r: Smooth,
    soft: Smooth,
    att: f64,
    rel: f64,
}

impl CompState {
    fn new(sr: f64) -> CompState {
        CompState {
            gain: 1.0,
            out: Smooth::new(1.0, sr),
            thr: Smooth::new(0.0, sr),
            r: Smooth::new(1.0, sr),
            soft: Smooth::new(0.0, sr),
            att: 1.0,
            rel: 1.0,
        }
    }

    fn set(&mut self, s: &CompSide, snap: bool) {
        self.att = s.att;
        self.rel = s.rel;
        for (knob, to) in [
            (&mut self.out, s.out),
            (&mut self.thr, s.thr),
            (&mut self.r, s.r),
            (&mut self.soft, s.soft),
        ] {
            if snap {
                knob.jump(to);
            } else {
                knob.set(to);
            }
        }
    }

    /// Ручки на `n` отсчётов вперёд: выходное усиление на каждом и кривая в конце.
    fn knobs(&mut self, n: usize) -> ([f64; BLOCK], Law) {
        let mut out = [1.0; BLOCK];
        for o in &mut out[..n] {
            *o = self.out.next();
            self.thr.next();
            self.r.next();
            self.soft.next();
        }
        (out, Law::new(self.thr.value(), self.r.value(), self.soft.value()))
    }

    fn settle(&mut self) {
        for knob in [&mut self.out, &mut self.thr, &mut self.r, &mut self.soft] {
            knob.settle();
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
    side: [CompState; 2],
}

impl StereoComp {
    fn new(sr: f64) -> StereoComp {
        StereoComp {
            on: Switch::new(false, sr),
            want_on: false,
            active: false,
            linked: true,
            side: [CompState::new(sr); 2],
        }
    }

    fn set(&mut self, t: &CompTargets, snap: bool) {
        self.want_on = t.on;
        let starting = t.on && !self.active;
        if starting {
            for s in &mut self.side {
                s.gain = 1.0;
            }
            self.active = true;
        }
        self.linked = t.linked;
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
        let mut least = 1.0f64;
        for (l, r) in l.chunks_mut(BLOCK).zip(r.chunks_mut(BLOCK)) {
            let mut mix = [1.0; BLOCK];
            for m in &mut mix[..l.len()] {
                *m = self.on.next();
            }
            let peak = |x: &[f64]| x.iter().fold(0.0f64, |p, v| p.max(v.abs()));
            let mut peaks = [peak(l), peak(r)];
            if self.linked {
                // связанные стороны слышат более громкую и живут по ручкам левой
                peaks = [peaks[0].max(peaks[1]); 2];
            }
            let mut left = None;
            for ((state, x), peak) in self.side.iter_mut().zip([l, r]).zip(peaks) {
                let (out, law) = state.knobs(x.len());
                let mut g = state.gain;
                let own = (out, follow(g, law.gain(peak), state.att, state.rel));
                let (out, to) = if self.linked {
                    *left.get_or_insert(own)
                } else {
                    own
                };
                state.gain = to;
                least = least.min(to);
                let step = (to - g) / BLOCK as f64;
                for ((v, o), m) in x.iter_mut().zip(out).zip(mix) {
                    g += step;
                    *v *= 1.0 + m * (o * g - 1.0);
                }
            }
        }
        for s in &mut self.side {
            s.settle();
        }
        if self.on.off() {
            self.active = false;
        }
        if self.want_on {
            squeeze_db(least)
        } else {
            0.0
        }
    }

    /// Звука нет и сжимать нечего.
    fn at_rest(&self) -> bool {
        !self.active || self.side.iter().all(|s| s.gain == 1.0)
    }
}

/// Мастер в звуковом потоке.
#[derive(Debug, Clone)]
pub(crate) struct MasterStrip {
    /// Срезы сторон: HPF, HPF, LPF, LPF. Работают и при обходе EQ.
    cuts: [[Filter; CUTS]; 2],
    bands: [[Filter; GEQ_BANDS]; 2],
    eq_on: Switch,
    eq_target: bool,
    comp: StereoComp,
    comp_targets: Option<CompTargets>,
    /// Звука ещё не было (или не было с прошлой тишины): новые настройки встают сразу.
    fresh: bool,
}

impl MasterStrip {
    pub(crate) fn new(sr: f64) -> MasterStrip {
        MasterStrip {
            cuts: [[Shape::Hp, Shape::Hp, Shape::Lp, Shape::Lp].map(|shape| Filter::new(shape, sr)); 2],
            bands: [[Filter::new(Shape::Bell, sr); GEQ_BANDS]; 2],
            eq_on: Switch::new(true, sr),
            eq_target: true,
            comp: StereoComp::new(sr),
            comp_targets: None,
            fresh: true,
        }
    }

    /// Новая цель гнезда фильтра, гнёзда — как у [`MasterParams::filters`].
    pub(crate) fn set_filter(&mut self, side: usize, slot: usize, target: Option<Svf>) {
        let (Some(cuts), Some(bands)) = (self.cuts.get_mut(side), self.bands.get_mut(side)) else {
            return;
        };
        if let Some(f) = cuts.iter_mut().chain(bands).nth(slot) {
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
        for f in self
            .cuts
            .iter_mut()
            .flatten()
            .chain(self.bands.iter_mut().flatten())
        {
            f.snap();
        }
        self.eq_on.jump(self.eq_target);
        if let Some(t) = self.comp_targets {
            self.comp.set(&t, true);
        }
        self.fresh = true;
    }

    /// Работающие фильтры обеих сторон.
    fn working(&self) -> impl Iterator<Item = &Filter> {
        let all = self.cuts.iter().flatten().chain(self.bands.iter().flatten());
        all.filter(|f| f.active)
    }

    /// Один такт на месте: `l` и `r` — сведение до фейдера мастера. Возвращает наибольшее сжатие
    /// компрессора за такт, дБ (≥ 0).
    pub(crate) fn process(&mut self, l: &mut [f32], r: &mut [f32]) -> f64 {
        let n = l.len().min(r.len()).min(QUANTUM);
        let silent = l[..n].iter().chain(&r[..n]).all(|v| *v == 0.0);
        let filters_work = self.working().next().is_some();
        if silent {
            // тишина и в фильтрах, и в компрессоре: всё встаёт на места сразу, считать нечего
            if self.working().all(|f| f.at_rest()) && self.comp.at_rest() {
                if !self.fresh {
                    self.snap();
                }
                return 0.0;
            }
        } else {
            self.fresh = false;
        }
        if !filters_work && !self.comp.active {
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
        let [xl, xr] = &mut x;
        let gr = self.comp.run(&mut xl[..n], &mut xr[..n]);
        for (cuts, x) in self.cuts.iter_mut().zip(&mut x) {
            run_filters(cuts, &mut x[..n]);
        }
        if self.bands.iter().flatten().any(|f| f.active) {
            // подмес обхода — один на обе стороны
            let bypass_moves = !(self.eq_on.steady() && self.eq_on.value() == 1.0);
            let mut mix = [1.0f64; QUANTUM];
            if bypass_moves {
                for m in mix[..n].iter_mut() {
                    *m = self.eq_on.next();
                }
            }
            for (bands, x) in self.bands.iter_mut().zip(&mut x) {
                let dry = *x;
                run_filters(bands, &mut x[..n]);
                if bypass_moves {
                    for ((v, &d), &m) in x[..n].iter_mut().zip(&dry).zip(&mix) {
                        *v = d + m * (*v - d);
                    }
                }
            }
        } else {
            self.eq_on.jump(self.eq_target);
        }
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
    fn bypass_lets_the_sound_by_the_bands_only() {
        let mut p = MasterParams::default();
        p.geq[0][17] = 12.0;
        p.geq[1][17] = 12.0;
        p.eq_on = false;
        let [l, r] = gain_at(&p, 1000.0);
        assert!(l.abs() < 1e-6 && r.abs() < 1e-6, "{l} {r}");
        // HPF работает и при обходе EQ
        p.hpf_hz = [200.0; 2];
        let [low, _] = gain_at(&p, 50.0);
        assert!(low < -45.0, "{low}");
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
        // 24 дБ на октаву: 50 Гц — две октавы ниже среза
        assert!((low + 48.0).abs() < 1.0, "{low}");
        assert!(mid.abs() < 0.1, "{mid}");
        assert!(high < -40.0, "{high}");
    }

    /// Меандр: модуль звука всё время один.
    fn square(amp: f64, n: usize) -> Vec<f32> {
        (0..n)
            .map(|i| if i / 60 % 2 == 0 { amp } else { -amp } as f32)
            .collect()
    }

    /// Сжатие компрессора на ровном уровне, дБ, по второй половине.
    fn squeeze(p: &MasterParams, l_amp: f64, r_amp: f64) -> [f64; 2] {
        let mut m = with(p);
        let (xl, xr) = (square(l_amp, 48_000), square(r_amp, 48_000));
        let (l, r, _) = run(&mut m, &xl, &xr);
        let half = xl.len() / 2;
        [
            20.0 * (peak(&l[half..]) / l_amp).log10(),
            20.0 * (peak(&r[half..]) / r_amp).log10(),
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
        // левая в 5 раз выше порога, правая тихая: множитель 1/4 + 3/4 : 5
        let [l, r] = squeeze(&p, 0.5, 0.05);
        let want = 20.0 * (0.25 + 0.75 / 5.0f64).log10();
        assert!((l - want).abs() < 0.01, "{l}");
        assert!((r - l).abs() < 0.01, "правая сжата так же: {r}");
        // развели — тихая правая не сжимается
        p.comp_linked = false;
        let [l, r] = squeeze(&p, 0.5, 0.05);
        assert!((l - want).abs() < 0.01, "{l}");
        assert!(r.abs() < 0.01, "{r}");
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
        let x = square(0.5, 48_000);
        let (l, _, gr) = run(&mut m, &x, &x);
        let half = x.len() / 2;
        let got = 20.0 * (peak(&l[half..]) / peak(&x[half..])).log10();
        // −6 дБFS на 4 дБ выше порога: сжатие 1,76 дБ, выход +6
        assert!((got - 4.24).abs() < 0.01, "{got}");
        assert!((gr - 1.76).abs() < 0.01, "{gr}");
    }

    #[test]
    fn compressor_does_not_hear_the_bands() {
        // полоса поднимает тон выше порога, но стоит после компрессора
        let mut p = MasterParams {
            comp_on: true,
            comp: [comp(-20.0, 4.0); 2],
            ..MasterParams::default()
        };
        p.geq[0][17] = 12.0;
        p.geq[1][17] = 12.0;
        let mut m = with(&p);
        let x = sine(1000.0, 0.09, 48_000);
        let (l, _, gr) = run(&mut m, &x, &x);
        assert_eq!(gr, 0.0);
        assert!((20.0 * (peak(&l[24_000..]) / 0.09).log10() - 12.0).abs() < 0.3);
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
        // усиление компрессора — ломаная по блокам, её изломы чуть слышнее хода кнопки
        assert!(squeeze < -75.0, "компрессор: {squeeze} дБ");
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
