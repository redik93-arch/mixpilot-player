//! Синтетический импульс реверба, как `makeIR` в `audio.ts`: шум с экспоненциальным спадом, тише в
//! верхах; плата — плотнее и ярче. Генератор шума тот же (линейный конгруэнтный, свои зёрна у
//! левого и правого канала), поэтому импульс получается тот же до бита.

/// Форма импульса.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct IrShape {
    /// Длина спада, секунды.
    pub seconds: f64,
    /// Затухание верхов, 0…1.
    pub damp: f64,
    /// Предзадержка, секунды.
    pub predelay: f64,
    /// Плотный (плата): без мягкого начала.
    pub dense: bool,
}

/// Два канала импульса по `len` сэмплов.
pub fn make_ir(shape: IrShape, sample_rate: f64) -> [Vec<f32>; 2] {
    let IrShape {
        seconds,
        damp,
        predelay,
        dense,
    } = shape;
    let sr = sample_rate;
    let len = (sr * (seconds + predelay)).floor().max(0.0) as usize;
    let pre = (sr * predelay).floor().max(0.0) as usize;
    let mut out = [vec![0.0f32; len], vec![0.0f32; len]];
    for (c, d) in out.iter_mut().enumerate() {
        let mut lp = 0.0f64;
        let mut seed: u32 = 12345 + c as u32 * 777;
        let mut rnd = || {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            seed as f64 / 4_294_967_296.0 * 2.0 - 1.0
        };
        for (i, v) in d.iter_mut().enumerate().skip(pre) {
            let t = (i - pre) as f64 / sr;
            let env = (-6.9 * t / seconds).exp() * if dense { 1.0 } else { (t / 0.02 + 0.2).min(1.0) };
            let a = damp * (t / seconds + 0.3).min(1.0);
            lp += (rnd() - lp) * (1.0 - a);
            *v = (lp * env * 0.35) as f32;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn length_and_predelay_like_the_browser() {
        // 48000 · (2,4 + 0,03) в двоичных дробях чуть меньше 116640
        let ir = make_ir(
            IrShape {
                seconds: 2.4,
                damp: 0.45,
                predelay: 0.03,
                dense: false,
            },
            48_000.0,
        );
        assert_eq!(ir[0].len(), 116_639);
        assert!(ir[0][..1440].iter().all(|&v| v == 0.0));
        assert!(ir[0][1440] != 0.0);
        assert_ne!(ir[0], ir[1]);
    }

    #[test]
    fn first_noise_value_matches_the_generator() {
        let ir = make_ir(
            IrShape {
                seconds: 1.0,
                damp: 0.5,
                predelay: 0.0,
                dense: true,
            },
            48_000.0,
        );
        let seed = 12345u32.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        let r = seed as f64 / 4_294_967_296.0 * 2.0 - 1.0;
        let a = 0.5 * 0.3;
        let want = (r * (1.0 - a) * 0.35) as f32;
        assert_eq!(ir[0][0], want);
    }
}
