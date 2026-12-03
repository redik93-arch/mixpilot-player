//! Быстрое преобразование Фурье.
//!
//! Простое, на месте, по основанию 2: длина — степень двойки. Порядок действий тот же, что в
//! приложении MixPilot, поэтому спектр, по которому ищется звон, у обеих программ один и тот же.

use std::f64::consts::PI;

/// Спектр на месте: `re` и `im` — вход и выход одной длины, степени двойки.
pub fn fft(re: &mut [f64], im: &mut [f64]) {
    let n = re.len();
    debug_assert!(n.is_power_of_two() && im.len() == n);
    // перестановка по перевёрнутым битам номера
    let mut j = 0usize;
    for i in 1..n {
        let mut bit = n >> 1;
        while j & bit != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j ^= bit;
        if i < j {
            re.swap(i, j);
            im.swap(i, j);
        }
    }
    let mut len = 2;
    while len <= n {
        let angle = -2.0 * PI / len as f64;
        let (wr, wi) = (angle.cos(), angle.sin());
        let half = len / 2;
        for start in (0..n).step_by(len) {
            let (mut cr, mut ci) = (1.0, 0.0);
            for k in 0..half {
                let a = start + k;
                let b = a + half;
                let tr = re[b] * cr - im[b] * ci;
                let ti = re[b] * ci + im[b] * cr;
                re[b] = re[a] - tr;
                im[b] = im[a] - ti;
                re[a] += tr;
                im[a] += ti;
                let next = cr * wr - ci * wi;
                ci = cr * wi + ci * wr;
                cr = next;
            }
        }
        len <<= 1;
    }
}

/// Обратное преобразование на месте: из спектра обратно в сигнал, с делением на длину.
pub fn inverse_fft(re: &mut [f64], im: &mut [f64]) {
    // обратное — то же прямое от сопряжённого
    for v in im.iter_mut() {
        *v = -*v;
    }
    fft(re, im);
    let scale = 1.0 / re.len() as f64;
    for (r, i) in re.iter_mut().zip(im.iter_mut()) {
        *r *= scale;
        *i *= -scale;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Спектр по определению, медленно.
    fn slow(re: &[f64], im: &[f64]) -> (Vec<f64>, Vec<f64>) {
        let n = re.len();
        let mut out = (vec![0.0; n], vec![0.0; n]);
        for k in 0..n {
            for t in 0..n {
                let a = -2.0 * PI * (k * t) as f64 / n as f64;
                out.0[k] += re[t] * a.cos() - im[t] * a.sin();
                out.1[k] += re[t] * a.sin() + im[t] * a.cos();
            }
        }
        out
    }

    #[test]
    fn the_spectrum_matches_the_definition() {
        for n in [1, 2, 4, 8, 64] {
            let re: Vec<f64> = (0..n).map(|i| ((i * 7 + 3) % 11) as f64 - 5.0).collect();
            let im: Vec<f64> = (0..n).map(|i| ((i * 5 + 1) % 7) as f64 * 0.5).collect();
            let (want_re, want_im) = slow(&re, &im);
            let (mut got_re, mut got_im) = (re.clone(), im.clone());
            fft(&mut got_re, &mut got_im);
            for k in 0..n {
                assert!((got_re[k] - want_re[k]).abs() < 1e-9, "n {n}, бин {k}");
                assert!((got_im[k] - want_im[k]).abs() < 1e-9, "n {n}, бин {k}");
            }
        }
    }

    #[test]
    fn the_inverse_gives_the_signal_back() {
        let re: Vec<f64> = (0..32).map(|i| (i as f64 * 0.37).sin()).collect();
        let im = vec![0.0; 32];
        let (mut a, mut b) = (re.clone(), im.clone());
        fft(&mut a, &mut b);
        inverse_fft(&mut a, &mut b);
        for i in 0..32 {
            assert!((a[i] - re[i]).abs() < 1e-12 && b[i].abs() < 1e-12, "отсчёт {i}");
        }
    }
}
