//! Обработка входного канала: преамп → HPF → 4 полосы EQ → LPF → гейт → компрессор.
//!
//! Перенос `ChannelProcessor` из `mixpilot-dsp.js` (страница ученика, AudioWorklet) один в один:
//! те же формулы, тот же порядок действий в каждой строке. Числа в JavaScript двойной точности,
//! буферы Web Audio — `f32`, поэтому и здесь счёт идёт в `f64`, а на выход канала уходит `f32`.
//! При одинаковом входе выход совпадает с браузерным до последних знаков.
//!
//! Настройки приходят в единицах (дБ, Гц, мс): шкалы ручек Ui24R переводит приложение. Всё, что
//! можно посчитать заранее (коэффициенты фильтров, постоянные огибающих), считается в управляющем
//! потоке ([`StripParams::settings`]); звуковой поток только копирует готовое.

use serde::{Deserialize, Serialize};
use std::f64::consts::{FRAC_1_SQRT_2, PI};

/// Предел преампа: +60 дБ.
fn max_gain_lin() -> f64 {
    10f64.powf(60.0 / 20.0)
}

/// Коэффициенты биквада, нормированные на a0.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Coefs {
    pub b0: f64,
    pub b1: f64,
    pub b2: f64,
    pub a1: f64,
    pub a2: f64,
}

/// Фильтр высоких частот, как `designHP` в интерфейсе Ui24R. `None` — фильтр не нужен.
pub fn biquad_hp(sr: f64, hz: f64, q: f64) -> Option<Coefs> {
    if hz < 20.1 {
        return None;
    }
    let w = 2.0 * PI * hz / sr;
    let c = w.cos();
    let a = w.sin() / (2.0 * q);
    let n = 1.0 / (1.0 + a);
    Some(Coefs {
        b0: 0.5 * (1.0 + c) * n,
        b1: -(1.0 + c) * n,
        b2: 0.5 * (1.0 + c) * n,
        a1: -2.0 * c * n,
        a2: (1.0 - a) * n,
    })
}

/// Фильтр низких частот, как `designLP`.
pub fn biquad_lp(sr: f64, hz: f64, q: f64) -> Option<Coefs> {
    if hz > 22049.9 {
        return None;
    }
    let w = 2.0 * PI * hz / sr;
    let c = w.cos();
    let a = w.sin() / (2.0 * q);
    let n = 1.0 / (1.0 + a);
    Some(Coefs {
        b0: 0.5 * (1.0 - c) * n,
        b1: (1.0 - c) * n,
        b2: 0.5 * (1.0 - c) * n,
        a1: -2.0 * c * n,
        a2: (1.0 - a) * n,
    })
}

/// Пиковая полоса, как `designPeak`: своя формула ширины полосы через q.
pub fn biquad_peak(sr: f64, hz: f64, q: f64, gain_db: f64) -> Option<Coefs> {
    if (-0.001..=0.001).contains(&gain_db) {
        return None;
    }
    let a = 10f64.powf(gain_db / 40.0);
    let w = 2.0 * PI * hz / sr;
    let c = w.cos();
    let bw = w * (2.0 * PI - w) / (q * (4.0 * PI - w));
    let n = 1.0 / (1.0 + bw / a);
    Some(Coefs {
        b0: (1.0 + bw * a) * n,
        b1: -2.0 * c * n,
        b2: (1.0 - bw * a) * n,
        a1: -2.0 * c * n,
        a2: (1.0 - bw / a) * n,
    })
}

/// Биквад в транспонированной второй прямой форме, как `Biquad` в `mixpilot-dsp.js`.
#[derive(Debug, Clone, Copy, Default)]
struct Biquad {
    c: Option<Coefs>,
    z1: f64,
    z2: f64,
}

impl Biquad {
    fn set(&mut self, c: Option<Coefs>) {
        self.c = c;
        if c.is_none() {
            self.z1 = 0.0;
            self.z2 = 0.0;
        }
    }

    #[inline(always)]
    fn run(&mut self, x: f64) -> f64 {
        let Some(c) = self.c else { return x };
        let y = c.b0 * x + self.z1;
        self.z1 = c.b1 * x - c.a1 * y + self.z2;
        self.z2 = c.b2 * x - c.a2 * y;
        y
    }

    /// Хвост фильтра ниже 1e-200 — уже ноль. Иначе тишина после звука уводит состояние в
    /// денормализованные числа, а с ними процессор считает в десятки раз медленнее.
    fn flush(&mut self) {
        if self.z1.abs() < 1e-200 {
            self.z1 = 0.0;
        }
        if self.z2.abs() < 1e-200 {
            self.z2 = 0.0;
        }
    }
}

fn db_to_lin(db: f64) -> f64 {
    10f64.powf(db / 20.0)
}

/// Уровень в дБ, как `linToDb`: −200 — тишина.
pub fn lin_to_db(v: f64) -> f64 {
    if v <= 1e-10 {
        -200.0
    } else {
        20.0 * v.log10()
    }
}

/// Коэффициент сглаживания огибающей за `ms` миллисекунд.
fn coef(sr: f64, ms: f64) -> f64 {
    if ms <= 0.0 {
        0.0
    } else {
        (-1.0 / (sr * ms / 1000.0)).exp()
    }
}

/// Полоса EQ в единицах.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Band {
    pub hz: f64,
    pub q: f64,
    pub gain_db: f64,
}

/// Изменение настроек канала: те же ключи, что в сообщении `{set: {...}}` для `mixpilot-dsp.js`.
/// Чего нет — не меняется.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct StripUpdate {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub preamp_db: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub invert: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hpf_hz: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hpf_stages: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lpf_hz: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lpf_stages: Option<u32>,
    /// До четырёх полос; `null` на месте полосы — эта полоса не меняется.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bands: Option<Vec<Option<Band>>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub eq_bypass: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gate_on: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gate_thresh_db: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gate_depth_db: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gate_attack_ms: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gate_release_ms: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gate_hold_ms: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub comp_on: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub comp_thresh_db: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub comp_ratio: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub comp_attack_ms: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub comp_release_ms: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub comp_out_gain_db: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub comp_in_gain_db: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub comp_soft_knee: Option<bool>,
}

/// Все настройки канала в единицах. По умолчанию — как у только что созданного
/// `ChannelProcessor`: всё выключено, звук проходит без изменений.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StripParams {
    pub preamp_db: f64,
    pub invert: bool,
    /// 0 — выключен.
    pub hpf_hz: f64,
    pub hpf_stages: u32,
    /// 0 — выключен.
    pub lpf_hz: f64,
    pub lpf_stages: u32,
    /// `None` — полосу ещё ни разу не задавали (фильтра нет).
    pub bands: [Option<Band>; 4],
    pub eq_bypass: bool,
    pub gate_on: bool,
    pub gate_thresh_db: f64,
    pub gate_depth_db: f64,
    pub gate_attack_ms: f64,
    pub gate_release_ms: f64,
    pub gate_hold_ms: f64,
    pub comp_on: bool,
    pub comp_thresh_db: f64,
    pub comp_ratio: f64,
    pub comp_attack_ms: f64,
    pub comp_release_ms: f64,
    pub comp_out_gain_db: f64,
    pub comp_in_gain_db: f64,
    pub comp_soft_knee: bool,
}

impl Default for StripParams {
    fn default() -> Self {
        StripParams {
            preamp_db: 0.0,
            invert: false,
            hpf_hz: 0.0,
            hpf_stages: 1,
            lpf_hz: 0.0,
            lpf_stages: 1,
            bands: [None; 4],
            eq_bypass: false,
            gate_on: false,
            gate_thresh_db: -90.0,
            gate_depth_db: 0.0,
            gate_attack_ms: 1.0,
            gate_release_ms: 100.0,
            gate_hold_ms: 50.0,
            comp_on: false,
            comp_thresh_db: 0.0,
            comp_ratio: 1.0,
            comp_attack_ms: 20.0,
            comp_release_ms: 200.0,
            comp_out_gain_db: 0.0,
            comp_in_gain_db: 0.0,
            comp_soft_knee: false,
        }
    }
}

/// Заменить в `slot` значение, если оно пришло и это обычное число.
fn take(slot: &mut f64, value: Option<f64>) {
    if let Some(v) = value.filter(|v| v.is_finite()) {
        *slot = v;
    }
}

impl StripParams {
    /// Применить изменение. Возвращает `false`, если в нём нечего менять.
    pub fn update(&mut self, u: &StripUpdate) -> bool {
        let before = *self;
        take(&mut self.preamp_db, u.preamp_db);
        if let Some(v) = u.invert {
            self.invert = v;
        }
        take(&mut self.hpf_hz, u.hpf_hz);
        if let Some(v) = u.hpf_stages {
            self.hpf_stages = v;
        }
        take(&mut self.lpf_hz, u.lpf_hz);
        if let Some(v) = u.lpf_stages {
            self.lpf_stages = v;
        }
        if let Some(bands) = &u.bands {
            for (slot, band) in self.bands.iter_mut().zip(bands) {
                if let Some(b) = band.filter(|b| b.hz.is_finite() && b.q.is_finite() && b.gain_db.is_finite())
                {
                    *slot = Some(b);
                }
            }
        }
        if let Some(v) = u.eq_bypass {
            self.eq_bypass = v;
        }
        if let Some(v) = u.gate_on {
            self.gate_on = v;
        }
        take(&mut self.gate_thresh_db, u.gate_thresh_db);
        take(&mut self.gate_depth_db, u.gate_depth_db);
        take(&mut self.gate_attack_ms, u.gate_attack_ms);
        take(&mut self.gate_release_ms, u.gate_release_ms);
        take(&mut self.gate_hold_ms, u.gate_hold_ms);
        if let Some(v) = u.comp_on {
            self.comp_on = v;
        }
        take(&mut self.comp_thresh_db, u.comp_thresh_db);
        take(&mut self.comp_ratio, u.comp_ratio);
        take(&mut self.comp_attack_ms, u.comp_attack_ms);
        take(&mut self.comp_release_ms, u.comp_release_ms);
        take(&mut self.comp_out_gain_db, u.comp_out_gain_db);
        take(&mut self.comp_in_gain_db, u.comp_in_gain_db);
        if let Some(v) = u.comp_soft_knee {
            self.comp_soft_knee = v;
        }
        *self != before
    }

    /// Готовые к работе числа для частоты `sr`: всё, что `apply` в `mixpilot-dsp.js` считает при
    /// получении сообщения. Применять их можно сколько угодно раз: результат тот же, что у
    /// браузера, получившего только изменившиеся ключи.
    pub fn settings(&self, sr: f64) -> StripSettings {
        let hp = if self.hpf_hz > 0.0 {
            biquad_hp(sr, self.hpf_hz.clamp(20.0, 1000.0), FRAC_1_SQRT_2)
        } else {
            None
        };
        let lp = if self.lpf_hz > 0.0 {
            biquad_lp(sr, self.lpf_hz.clamp(1000.0, 22050.0), FRAC_1_SQRT_2)
        } else {
            None
        };
        let eq = self
            .bands
            .map(|b| b.and_then(|b| biquad_peak(sr, b.hz.max(20.0), b.q.max(0.05), b.gain_db)));
        StripSettings {
            preamp: max_gain_lin().min(db_to_lin(self.preamp_db)),
            sign: if self.invert { -1.0 } else { 1.0 },
            hp: [hp, if self.hpf_stages > 1 { hp } else { None }],
            eq,
            lp: [lp, if self.lpf_stages > 1 { lp } else { None }],
            eq_on: !self.eq_bypass,
            gate_on: self.gate_on,
            gate_thr: db_to_lin(self.gate_thresh_db),
            gate_depth: db_to_lin(self.gate_depth_db.min(0.0)),
            gate_att: coef(sr, self.gate_attack_ms),
            gate_rel: coef(sr, self.gate_release_ms),
            gate_hold: (sr * self.gate_hold_ms / 1000.0).round().max(0.0) as u64,
            comp_on: self.comp_on,
            comp_thr_db: self.comp_thresh_db,
            comp_ratio: self.comp_ratio,
            comp_att: coef(sr, self.comp_attack_ms),
            comp_rel: coef(sr, self.comp_release_ms),
            comp_out: db_to_lin(self.comp_out_gain_db),
            comp_knee: if self.comp_soft_knee { 12.0 } else { 0.0 },
            comp_in: db_to_lin(self.comp_in_gain_db),
        }
    }
}

/// Посчитанные настройки канала: только копируются в звуковом потоке.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StripSettings {
    preamp: f64,
    sign: f64,
    hp: [Option<Coefs>; 2],
    eq: [Option<Coefs>; 4],
    lp: [Option<Coefs>; 2],
    eq_on: bool,
    gate_on: bool,
    gate_thr: f64,
    gate_depth: f64,
    gate_att: f64,
    gate_rel: f64,
    gate_hold: u64,
    comp_on: bool,
    comp_thr_db: f64,
    comp_ratio: f64,
    comp_att: f64,
    comp_rel: f64,
    comp_out: f64,
    comp_knee: f64,
    comp_in: f64,
}

/// Показания метров канала за последнее окно (около 50 мс), как сообщение `ChannelProcessor`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StripMeter {
    /// Пик после преампа, дБFS.
    pub pre: f64,
    /// Пик на выходе канала (до фейдера), дБFS.
    pub post: f64,
    /// Пик на входе динамики (после EQ), дБFS.
    pub din: f64,
    /// Пик на выходе динамики, дБFS.
    pub dout: f64,
    /// Наибольшее сжатие компрессора за окно, дБ (≥ 0).
    pub gr: f64,
    /// 1 — гейт закрывался за окно.
    pub gate: f64,
}

impl Default for StripMeter {
    fn default() -> Self {
        StripMeter {
            pre: -200.0,
            post: -200.0,
            din: -200.0,
            dout: -200.0,
            gr: 0.0,
            gate: 0.0,
        }
    }
}

/// Канал пульта в звуковом потоке.
#[derive(Debug, Clone)]
pub struct Strip {
    s: StripSettings,
    hp: [Biquad; 2],
    eq: [Biquad; 4],
    lp: [Biquad; 2],
    gate_env: f64,
    gate_env_att: f64,
    gate_env_rel: f64,
    gate_gain: f64,
    gate_hold_left: u64,
    gate_closed: bool,
    comp_env_db: f64,
    meter_every: i64,
    meter_left: i64,
    pk_pre: f64,
    pk_post: f64,
    pk_din: f64,
    pk_dout: f64,
    gr_max: f64,
    gate_was_closed: bool,
    meter: StripMeter,
}

impl Strip {
    pub fn new(sr: f64) -> Strip {
        let meter_every = ((sr / 20.0).round() as i64).max(128);
        let mut strip = Strip {
            s: StripParams::default().settings(sr),
            hp: Default::default(),
            eq: Default::default(),
            lp: Default::default(),
            gate_env: 0.0,
            gate_env_att: coef(sr, 0.2),
            gate_env_rel: coef(sr, 30.0),
            gate_gain: 1.0,
            gate_hold_left: 0,
            gate_closed: false,
            comp_env_db: -200.0,
            meter_every,
            meter_left: meter_every,
            pk_pre: 0.0,
            pk_post: 0.0,
            pk_din: 0.0,
            pk_dout: 0.0,
            gr_max: 0.0,
            gate_was_closed: false,
            meter: StripMeter::default(),
        };
        strip.configure(&strip.s.clone());
        strip
    }

    /// Поставить новые настройки. Состояние фильтра сбрасывается, только если фильтр убран.
    pub fn configure(&mut self, s: &StripSettings) {
        self.s = *s;
        for (f, c) in self.hp.iter_mut().zip(s.hp) {
            f.set(c);
        }
        for (f, c) in self.eq.iter_mut().zip(s.eq) {
            f.set(c);
        }
        for (f, c) in self.lp.iter_mut().zip(s.lp) {
            f.set(c);
        }
    }

    /// Последние показания метров.
    pub fn meter(&self) -> StripMeter {
        self.meter
    }

    /// Статическая кривая компрессора: сколько дБ убавить при уровне `x_db`.
    #[inline(always)]
    fn gain_computer(&self, x_db: f64) -> f64 {
        let (t, k, r) = (self.s.comp_thr_db, self.s.comp_knee, self.s.comp_ratio);
        let over = x_db - t;
        if k > 0.0 && over > -k / 2.0 && over < k / 2.0 {
            let d = over + k / 2.0;
            return (1.0 / r - 1.0) * d * d / (2.0 * k);
        }
        if over <= 0.0 {
            return 0.0;
        }
        (1.0 / r - 1.0) * over
    }

    /// Один такт. `input: None` — к каналу ничего не подключено (транспорт стоит или у канала нет
    /// стема): выход — тишина, а фильтры и огибающие замирают, как в браузере. Возвращает,
    /// есть ли на выходе хоть один ненулевой сэмпл.
    pub fn process(&mut self, input: Option<&[f32]>, out: &mut [f32]) -> bool {
        let n = out.len();
        let Some(inp) = input else {
            out.fill(0.0);
            self.meter_tick(n);
            return false;
        };
        let s = self.s;
        let mut pk_pre = self.pk_pre;
        let mut pk_post = self.pk_post;
        let mut pk_din = self.pk_din;
        let mut pk_dout = self.pk_dout;
        let mut gr_max = self.gr_max;
        let mut any = false;
        for (y, &v) in out.iter_mut().zip(inp) {
            let mut x = v as f64 * s.preamp * s.sign;
            let ax = x.abs();
            if ax > pk_pre {
                pk_pre = ax;
            }
            if s.eq_on {
                x = self.hp[0].run(x);
                x = self.hp[1].run(x);
                x = self.eq[0].run(x);
                x = self.eq[1].run(x);
                x = self.eq[2].run(x);
                x = self.eq[3].run(x);
                x = self.lp[0].run(x);
                x = self.lp[1].run(x);
            }
            let ad = x.abs();
            if ad > pk_din {
                pk_din = ad;
            }
            // гейт: детектор огибающей → порог с удержанием → плавное открытие/закрытие
            if s.gate_on {
                let a = x.abs();
                self.gate_env = if a > self.gate_env {
                    a + self.gate_env_att * (self.gate_env - a)
                } else {
                    a + self.gate_env_rel * (self.gate_env - a)
                };
                let target = if self.gate_env >= s.gate_thr {
                    self.gate_hold_left = s.gate_hold;
                    1.0
                } else if self.gate_hold_left > 0 {
                    self.gate_hold_left -= 1;
                    1.0
                } else {
                    s.gate_depth
                };
                let c = if target > self.gate_gain {
                    s.gate_att
                } else {
                    s.gate_rel
                };
                self.gate_gain = target + c * (self.gate_gain - target);
                x *= self.gate_gain;
                self.gate_closed = target < 1.0;
            }
            // компрессор: детектор в дБ с атакой/восстановлением, кривая с коленом, выходное усиление
            if s.comp_on {
                x *= s.comp_in;
                let a = x.abs();
                let x_db = if a <= 1e-9 { -180.0 } else { 20.0 * a.log10() };
                let c = if x_db > self.comp_env_db {
                    s.comp_att
                } else {
                    s.comp_rel
                };
                self.comp_env_db = x_db + c * (self.comp_env_db - x_db);
                let gr = self.gain_computer(self.comp_env_db);
                if -gr > gr_max {
                    gr_max = -gr;
                }
                // 10^0 = 1 в точности: без возведения в степень там, где сжатия нет
                x *= if gr == 0.0 {
                    s.comp_out
                } else {
                    10f64.powf(gr / 20.0) * s.comp_out
                };
            }
            let ay = x.abs();
            if ay > pk_post {
                pk_post = ay;
            }
            if ay > pk_dout {
                pk_dout = ay;
            }
            *y = x as f32;
            any |= *y != 0.0;
        }
        self.pk_pre = pk_pre;
        self.pk_post = pk_post;
        self.pk_din = pk_din;
        self.pk_dout = pk_dout;
        self.gr_max = gr_max;
        if s.gate_on && self.gate_closed {
            self.gate_was_closed = true;
        }
        for f in self.hp.iter_mut().chain(&mut self.eq).chain(&mut self.lp) {
            f.flush();
        }
        if self.gate_env < 1e-200 {
            self.gate_env = 0.0;
        }
        self.meter_tick(n);
        any
    }

    fn meter_tick(&mut self, n: usize) {
        self.meter_left -= n as i64;
        if self.meter_left > 0 {
            return;
        }
        self.meter_left = self.meter_every;
        self.meter = StripMeter {
            pre: lin_to_db(self.pk_pre),
            post: lin_to_db(self.pk_post),
            din: lin_to_db(self.pk_din),
            dout: lin_to_db(self.pk_dout),
            gr: self.gr_max,
            gate: if self.s.gate_on && self.gate_was_closed {
                1.0
            } else {
                0.0
            },
        };
        self.pk_pre = 0.0;
        self.pk_post = 0.0;
        self.pk_din = 0.0;
        self.pk_dout = 0.0;
        self.gr_max = 0.0;
        self.gate_was_closed = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SR: f64 = 48_000.0;

    fn sine(hz: f64, amp: f64, n: usize) -> Vec<f32> {
        (0..n)
            .map(|i| (amp * (2.0 * PI * hz * i as f64 / SR).sin()) as f32)
            .collect()
    }

    fn run(strip: &mut Strip, input: &[f32]) -> Vec<f32> {
        let mut out = vec![0.0; input.len()];
        for (i, o) in input.chunks(128).zip(out.chunks_mut(128)) {
            strip.process(Some(i), o);
        }
        out
    }

    fn peak(x: &[f32]) -> f64 {
        x.iter().fold(0.0f64, |m, v| m.max(v.abs() as f64))
    }

    #[test]
    fn untouched_channel_passes_samples_bit_exact() {
        let input = sine(997.0, 0.7, 4800);
        let mut strip = Strip::new(SR);
        assert_eq!(run(&mut strip, &input), input);
    }

    #[test]
    fn preamp_invert_and_limit() {
        let mut p = StripParams::default();
        p.update(&StripUpdate {
            preamp_db: Some(-6.0),
            invert: Some(true),
            ..Default::default()
        });
        let mut strip = Strip::new(SR);
        strip.configure(&p.settings(SR));
        let out = run(&mut strip, &[0.5; 128]);
        let want = -(0.5 * 10f64.powf(-6.0 / 20.0)) as f32;
        assert!(out.iter().all(|&v| v == want));
        p.preamp_db = 90.0;
        assert_eq!(p.settings(SR).preamp, 1000.0);
    }

    #[test]
    fn high_pass_cuts_lows_and_keeps_highs() {
        let mut p = StripParams::default();
        p.update(&StripUpdate {
            hpf_hz: Some(200.0),
            hpf_stages: Some(2),
            ..Default::default()
        });
        let mut strip = Strip::new(SR);
        strip.configure(&p.settings(SR));
        let low = run(&mut strip, &sine(40.0, 1.0, 48_000));
        let mut strip = Strip::new(SR);
        strip.configure(&p.settings(SR));
        let high = run(&mut strip, &sine(4000.0, 1.0, 48_000));
        assert!(peak(&low[24_000..]) < 0.01, "40 Гц через HPF 200 Гц 24 дБ/окт");
        assert!((peak(&high[24_000..]) - 1.0).abs() < 0.01);
    }

    #[test]
    fn peak_band_boosts_its_frequency() {
        let mut p = StripParams::default();
        p.update(&StripUpdate {
            bands: Some(vec![
                Some(Band {
                    hz: 1000.0,
                    q: 2.0,
                    gain_db: 6.0,
                }),
                None,
                None,
                None,
            ]),
            ..Default::default()
        });
        let mut strip = Strip::new(SR);
        strip.configure(&p.settings(SR));
        let out = run(&mut strip, &sine(1000.0, 0.25, 48_000));
        let db = 20.0 * (peak(&out[24_000..]) / 0.25).log10();
        assert!((db - 6.0).abs() < 0.1, "{db}");
        // полоса с усилением 0 дБ — фильтра нет, звук не меняется
        p.update(&StripUpdate {
            bands: Some(vec![Some(Band {
                hz: 1000.0,
                q: 2.0,
                gain_db: 0.0,
            })]),
            ..Default::default()
        });
        assert_eq!(p.settings(SR).eq[0], None);
    }

    #[test]
    fn gate_closes_to_depth_on_quiet_signal() {
        let mut p = StripParams::default();
        p.update(&StripUpdate {
            gate_on: Some(true),
            gate_thresh_db: Some(-30.0),
            gate_depth_db: Some(-40.0),
            gate_hold_ms: Some(10.0),
            gate_release_ms: Some(20.0),
            ..Default::default()
        });
        let mut strip = Strip::new(SR);
        strip.configure(&p.settings(SR));
        let quiet = sine(1000.0, 0.01, 48_000); // −40 дБ: ниже порога
        let out = run(&mut strip, &quiet);
        let db = 20.0 * (peak(&out[24_000..]) / 0.01).log10();
        assert!((db + 40.0).abs() < 0.5, "{db}");
        // за окно метра гейт закрывался
        assert_eq!(strip.meter().gate, 1.0);
        let loud = sine(1000.0, 0.5, 48_000);
        let out = run(&mut strip, &loud);
        assert!((peak(&out[24_000..]) - 0.5).abs() < 0.01);
    }

    #[test]
    fn compressor_reduces_by_ratio_over_threshold() {
        let mut p = StripParams::default();
        p.update(&StripUpdate {
            comp_on: Some(true),
            comp_thresh_db: Some(-20.0),
            comp_ratio: Some(4.0),
            comp_attack_ms: Some(1.0),
            comp_release_ms: Some(50.0),
            ..Default::default()
        });
        let mut strip = Strip::new(SR);
        strip.configure(&p.settings(SR));
        // постоянный уровень −4 дБ: на 16 дБ выше порога, сжатие 16·(1 − 1/4) = 12 дБ
        let level = 10f64.powf(-4.0 / 20.0);
        let out = run(&mut strip, &vec![level as f32; 48_000]);
        let db = 20.0 * (out[47_999] as f64).log10();
        assert!((db - (-16.0)).abs() < 0.01, "{db}");
        assert!((strip.meter().gr - 12.0).abs() < 0.01);
    }

    #[test]
    fn meters_tick_every_19_quanta_and_report_peaks() {
        let mut strip = Strip::new(SR);
        let mut out = [0.0; 128];
        let input = [0.5f32; 128];
        for _ in 0..18 {
            strip.process(Some(&input), &mut out);
        }
        assert_eq!(strip.meter(), StripMeter::default(), "окно ещё не кончилось");
        strip.process(Some(&input), &mut out);
        let m = strip.meter();
        assert!((m.pre - 20.0 * 0.5f64.log10()).abs() < 1e-12);
        assert_eq!(m.pre, m.post);
        // без входа канал молчит, а метр всё равно идёт и показывает тишину
        for _ in 0..19 {
            assert!(!strip.process(None, &mut out));
        }
        assert_eq!(strip.meter().pre, -200.0);
    }

    #[test]
    fn removing_a_filter_clears_its_state_but_changing_it_does_not() {
        let mut p = StripParams {
            hpf_hz: 100.0,
            ..Default::default()
        };
        let mut strip = Strip::new(SR);
        strip.configure(&p.settings(SR));
        run(&mut strip, &sine(50.0, 1.0, 1000));
        assert!(strip.hp[0].z1 != 0.0);
        p.hpf_hz = 120.0;
        strip.configure(&p.settings(SR));
        assert!(strip.hp[0].z1 != 0.0);
        p.hpf_hz = 0.0;
        strip.configure(&p.settings(SR));
        assert_eq!((strip.hp[0].z1, strip.hp[0].z2), (0.0, 0.0));
    }
}
