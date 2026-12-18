//! Панорама, как `StereoPannerNode` в Chromium: моно-вход — закон равной мощности (в центре
//! −3 дБ на сторону), стерео-вход — баланс: в центре обе стороны как есть, к краю сторона
//! напротив подмешивается в эту. Множители считаются в `f64`, результат — `f32`.
//!
//! Функции прибавляют результат к `out_l`/`out_r`: выход панорамы сразу складывается в шину.

use std::f64::consts::FRAC_PI_2;

#[inline]
fn mono_gains(pan: f32) -> (f64, f64) {
    let pan = (pan as f64).clamp(-1.0, 1.0);
    let r = (pan * 0.5 + 0.5) * FRAC_PI_2;
    (r.cos(), r.sin())
}

#[inline]
fn stereo_gains(pan: f32) -> (f64, f64, bool) {
    let pan = (pan as f64).clamp(-1.0, 1.0);
    let left = pan <= 0.0;
    let r = (if left { pan + 1.0 } else { pan }) * FRAC_PI_2;
    (r.cos(), r.sin(), left)
}

/// Моно-вход, панорама постоянна весь такт.
pub fn add_mono(input: &[f32], pan: f32, out_l: &mut [f32], out_r: &mut [f32]) {
    let (gl, gr) = mono_gains(pan);
    for ((&x, l), r) in input.iter().zip(out_l.iter_mut()).zip(out_r.iter_mut()) {
        *l += (x as f64 * gl) as f32;
        *r += (x as f64 * gr) as f32;
    }
}

/// Моно-вход, панорама своя у каждого кадра (ручку крутят).
pub fn add_mono_varying(input: &[f32], pans: &[f32], out_l: &mut [f32], out_r: &mut [f32]) {
    for (((&x, &p), l), r) in input.iter().zip(pans).zip(out_l.iter_mut()).zip(out_r.iter_mut()) {
        let (gl, gr) = mono_gains(p);
        *l += (x as f64 * gl) as f32;
        *r += (x as f64 * gr) as f32;
    }
}

#[inline(always)]
fn stereo_frame(il: f32, ir: f32, (gl, gr, left): (f64, f64, bool)) -> (f32, f32) {
    if left {
        ((il as f64 + ir as f64 * gl) as f32, (ir as f64 * gr) as f32)
    } else {
        ((il as f64 * gl) as f32, (ir as f64 + il as f64 * gr) as f32)
    }
}

/// Стерео-вход, панорама постоянна весь такт.
pub fn add_stereo(in_l: &[f32], in_r: &[f32], pan: f32, out_l: &mut [f32], out_r: &mut [f32]) {
    let g = stereo_gains(pan);
    for (((&il, &ir), l), r) in in_l.iter().zip(in_r).zip(out_l.iter_mut()).zip(out_r.iter_mut()) {
        let (a, b) = stereo_frame(il, ir, g);
        *l += a;
        *r += b;
    }
}

/// Стерео-вход, панорама своя у каждого кадра.
pub fn add_stereo_varying(in_l: &[f32], in_r: &[f32], pans: &[f32], out_l: &mut [f32], out_r: &mut [f32]) {
    for ((((&il, &ir), &p), l), r) in in_l
        .iter()
        .zip(in_r)
        .zip(pans)
        .zip(out_l.iter_mut())
        .zip(out_r.iter_mut())
    {
        let (a, b) = stereo_frame(il, ir, stereo_gains(p));
        *l += a;
        *r += b;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mono_center_is_minus_3_db_each_side() {
        let (mut l, mut r) = ([0.0; 2], [0.0; 2]);
        add_mono(&[1.0, -0.5], 0.0, &mut l, &mut r);
        assert_eq!(l, r);
        assert!((l[0] - std::f32::consts::FRAC_1_SQRT_2).abs() < 1e-7);
        let (mut l, mut r) = ([0.0; 1], [0.0; 1]);
        add_mono(&[1.0], -1.0, &mut l, &mut r);
        assert_eq!((l[0], r[0]), (1.0, 0.0));
    }

    #[test]
    fn stereo_center_passes_both_sides_and_edges_fold() {
        let (mut l, mut r) = ([0.0; 1], [0.0; 1]);
        add_stereo(&[0.25], &[0.5], 0.0, &mut l, &mut r);
        assert_eq!((l[0], r[0]), (0.25, 0.5));
        let (mut l, mut r) = ([0.0; 1], [0.0; 1]);
        add_stereo(&[0.25], &[0.5], -1.0, &mut l, &mut r);
        assert_eq!((l[0], r[0]), (0.75, 0.0));
        let (mut l, mut r) = ([0.0; 1], [0.0; 1]);
        add_stereo(&[0.25], &[0.5], 1.0, &mut l, &mut r);
        assert!(l[0].abs() < 1e-7);
        assert_eq!(r[0], 0.75);
    }

    #[test]
    fn varying_matches_constant() {
        let x = [0.3f32, -0.7, 0.1];
        let (mut a, mut b) = ([0.0; 3], [0.0; 3]);
        let (mut c, mut d) = ([0.0; 3], [0.0; 3]);
        add_mono(&x, 0.4, &mut a, &mut b);
        add_mono_varying(&x, &[0.4; 3], &mut c, &mut d);
        assert_eq!((a, b), (c, d));
    }
}
