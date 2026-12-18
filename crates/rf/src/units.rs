//! Единицы и формулы: λ = 300 / f, потери в свободном пространстве, dBm ↔ мкВ на 50 Ом, ТВ-каналы по
//! 8 МГц. Плюс округление и подписи чисел так же, как на странице тренажёра (там это JavaScript).

/// Округление, как `Math.round` в JavaScript: половина — вверх (−2,5 → −2), а не от нуля.
pub fn js_round(x: f64) -> f64 {
    if !x.is_finite() {
        return x;
    }
    (x + 0.5).floor()
}

/// Длина волны, м: λ = 300 / f (МГц).
pub fn wavelength_m(f_mhz: f64) -> f64 {
    299.792458 / f_mhz
}

pub fn mw_to_dbm(mw: f64) -> f64 {
    if mw <= 0.0 {
        f64::NEG_INFINITY
    } else {
        10.0 * mw.log10()
    }
}
pub fn dbm_to_mw(dbm: f64) -> f64 {
    10f64.powf(dbm / 10.0)
}
pub fn db_to_lin(db: f64) -> f64 {
    10f64.powf(db / 10.0)
}
pub fn lin_to_db(lin: f64) -> f64 {
    if lin <= 0.0 {
        f64::NEG_INFINITY
    } else {
        10.0 * lin.log10()
    }
}

/// dBm → dBµV на 50 Ом: 0 dBm = 107 dBµV = 223 607 мкВ.
pub fn dbm_to_dbuv(dbm: f64) -> f64 {
    dbm + 106.99
}
pub fn dbuv_to_dbm(dbuv: f64) -> f64 {
    dbuv - 106.99
}
pub fn dbm_to_microvolts(dbm: f64) -> f64 {
    10f64.powf(dbm_to_dbuv(dbm) / 20.0)
}

/// Сумма мощностей, dBm (−∞ пропускается).
pub fn sum_dbm(levels: &[f64]) -> f64 {
    let mut mw = 0.0;
    for &l in levels {
        if l.is_finite() {
            mw += dbm_to_mw(l);
        }
    }
    if mw > 0.0 {
        10.0 * mw.log10()
    } else {
        f64::NEG_INFINITY
    }
}

/// Потери в свободном пространстве, дБ: L = 20·lg d + 20·lg f − 27,6 (d в метрах, f в МГц); ближе 10 см
/// не считаем.
pub fn fspl_db(d_m: f64, f_mhz: f64) -> f64 {
    20.0 * d_m.max(0.1).log10() + 20.0 * f_mhz.log10() - 27.55
}

/// Собственный шум приёмного тракта в полосе канала: −174 dBm/Гц + 10·lg(полоса) + коэффициент шума.
pub fn thermal_noise_dbm(bw_khz: f64, nf_db: f64) -> f64 {
    -174.0 + 10.0 * (bw_khz * 1000.0).log10() + nf_db
}

/// ТВ-канал (21–69, по 8 МГц), в который попадает частота; начало канала N = 470 + 8·(N − 21).
pub fn tv_channel_of(f_mhz: f64) -> Option<i32> {
    if !(470.0..862.0).contains(&f_mhz) {
        None
    } else {
        Some(((f_mhz - 470.0) / 8.0).floor() as i32 + 21)
    }
}
pub fn tv_channel_start(n: i32) -> f64 {
    470.0 + 8.0 * (n - 21) as f64
}

/// Угол в диапазон −180…180°.
pub fn wrap_deg(a: f64) -> f64 {
    let r = ((a % 360.0) + 540.0) % 360.0 - 180.0;
    if r == -180.0 {
        180.0
    } else {
        r
    }
}

/// Знак для подписей: настоящий минус.
fn sign(v: f64) -> &'static str {
    if v > 0.0 {
        "+"
    } else if v < 0.0 {
        "−"
    } else {
        ""
    }
}

/// Частота для показа: 606,500 МГц.
pub fn fmt_mhz(f: f64) -> String {
    format!("{f:.3}").replace('.', ",")
}
/// Частота с единицей: 632,150 МГц.
pub fn fmt_mhz_unit(f: f64) -> String {
    format!("{} МГц", fmt_mhz(f))
}
/// Уровень для показа: −51 dBm (— если сигнала нет).
pub fn fmt_dbm(dbm: f64) -> String {
    if !dbm.is_finite() {
        return "—".into();
    }
    let r = js_round(dbm);
    format!("{}{} dBm", sign(r), r.abs())
}
/// +6 dB, −24 dB.
pub fn fmt_db(v: f64) -> String {
    format!("{}{} dB", sign(v), num(v.abs()))
}
/// Число со знаком: −12, +3, −8,6 (— если не число).
pub fn sgn(v: f64, digits: usize) -> String {
    if !v.is_finite() {
        return "—".into();
    }
    let shown: f64 = format!("{v:.digits$}").parse().unwrap_or(v);
    format!(
        "{}{}",
        sign(shown),
        format!("{:.digits$}", v.abs()).replace('.', ",")
    )
}
/// Целое без «.0», дробное — как есть: 24, 2.5.
pub fn num(v: f64) -> String {
    if v.fract() == 0.0 && v.abs() < 1e15 {
        format!("{}", v as i64)
    } else {
        format!("{v}")
    }
}
/// Целое со знаком, как `${v > 0 ? '+' : …}${Math.abs(Math.round(v))}` на странице: +3, −12.
pub fn sdb(v: f64) -> String {
    format!("{}{}", sign(v), num(js_round(v).abs()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rounds_like_javascript() {
        assert_eq!(js_round(-2.5), -2.0);
        assert_eq!(js_round(2.5), 3.0);
        assert_eq!(js_round(-2.6), -3.0);
    }

    #[test]
    fn signs_and_numbers() {
        assert_eq!(fmt_db(-24.0), "−24 dB");
        assert_eq!(fmt_db(6.0), "+6 dB");
        assert_eq!(fmt_db(0.0), "0 dB");
        assert_eq!(sgn(-8.6, 1), "−8,6");
        assert_eq!(sgn(0.04, 1), "0,0");
        assert_eq!(sgn(f64::NEG_INFINITY, 0), "—");
        assert_eq!(fmt_dbm(-50.6), "−51 dBm");
        assert_eq!(sdb(-5.5), "−5");
        assert_eq!(fmt_mhz(632.15), "632,150");
    }
}
