//! Пересчёт частоты дискретизации.
//!
//! Запись может быть на одной частоте, а проект или звуковая карта на другой. Значение звука
//! между сэмплами записи считается оконным sinc-фильтром: 32 нуля с каждой стороны, окно Кайзера.
//! При понижении частоты фильтр заодно срезает то, что новая частота передать не может.
//!
//! Пересчёт не помнит прошлого: значение в точке зависит только от записи и от самой точки.
//! Поэтому результат не зависит от того, какими кусками считается звук, а перемотка ничего
//! не стоит.

use std::sync::OnceLock;

/// Нулей sinc с каждой стороны от точки.
const ZEROS: usize = 32;
/// Шагов таблицы между соседними нулями.
const PHASES: usize = 512;
/// Форма окна Кайзера: подавление около 90 дБ.
const BETA: f64 = 9.0;
/// При понижении частоты срез ставится чуть ниже половины новой частоты.
const DOWN_CUT: f64 = 0.95;

fn bessel_i0(x: f64) -> f64 {
    let (mut sum, mut term) = (1.0, 1.0);
    let half = x / 2.0;
    for k in 1..64 {
        term *= (half / k as f64) * (half / k as f64);
        sum += term;
        if term < sum * 1e-17 {
            break;
        }
    }
    sum
}

/// Половина фильтра: значения в точках от 0 до `ZEROS` с шагом `1 / PHASES`.
fn table() -> &'static [f32] {
    static TABLE: OnceLock<Vec<f32>> = OnceLock::new();
    TABLE.get_or_init(|| {
        let norm = bessel_i0(BETA);
        (0..=ZEROS * PHASES + 1)
            .map(|i| {
                let u = i as f64 / PHASES as f64;
                if u >= ZEROS as f64 {
                    return 0.0;
                }
                let sinc = if u == 0.0 {
                    1.0
                } else {
                    (std::f64::consts::PI * u).sin() / (std::f64::consts::PI * u)
                };
                let w = u / ZEROS as f64;
                let window = bessel_i0(BETA * (1.0 - w * w).sqrt()) / norm;
                (sinc * window) as f32
            })
            .collect()
    })
}

/// Фильтр для пары частот.
#[derive(Debug, Clone, Copy)]
pub struct Kernel {
    /// Во сколько раз фильтр сжат по частоте: 1 при повышении, меньше 1 при понижении.
    scale: f64,
}

impl Kernel {
    pub fn new(source_rate: u32, out_rate: u32) -> Kernel {
        let scale = if out_rate >= source_rate {
            1.0
        } else {
            DOWN_CUT * out_rate as f64 / source_rate as f64
        };
        Kernel { scale }
    }

    /// Сколько кадров записи фильтр берёт слева и справа от точки.
    pub fn reach(&self) -> usize {
        (ZEROS as f64 / self.scale).ceil() as usize
    }

    /// Значение записи между кадрами: в месте `whole + frac` (в кадрах от начала `data`,
    /// `frac` от 0 до 1), сразу для левого и правого канала. `data` — кадры подряд по `channels`
    /// сэмплов; у моно оба значения равны. Кадры за пределами `data` считаются тишиной.
    ///
    /// Целая и дробная часть места идут отдельно, чтобы ответ не зависел от того, с какого кадра
    /// начинается `data`: один и тот же кадр записи с одной и той же дробной частью даёт одни и
    /// те же биты.
    #[inline]
    pub fn frame(&self, data: &[f32], channels: usize, whole: i64, frac: f64) -> [f32; 2] {
        let table = table();
        let frames = (data.len() / channels) as i64;
        let half = ZEROS as f64 / self.scale;
        // кадры записи от whole + lo до whole + hi попадают под фильтр
        let lo = (frac - half).ceil() as i64;
        let hi = (frac + half).floor() as i64;
        let first = lo.max(-whole);
        let last = hi.min(frames - 1 - whole);
        let right = if channels > 1 { 1 } else { 0 };
        let step = self.scale * PHASES as f64;
        let (mut l, mut r) = (0.0f32, 0.0f32);
        for m in first..=last {
            let x = (frac - m as f64).abs() * step;
            let i = x as usize;
            // таблица на два значения длиннее фильтра: i + 1 всегда на месте
            let t = (x - i as f64) as f32;
            let g = table[i] + (table[i + 1] - table[i]) * t;
            let at = (whole + m) as usize * channels;
            l += data[at] * g;
            r += data[at + right] * g;
        }
        let gain = self.scale as f32;
        [l * gain, r * gain]
    }

    /// То же для места, заданного одним дробным числом.
    pub fn frame_at(&self, data: &[f32], channels: usize, pos: f64) -> [f32; 2] {
        let whole = pos.floor();
        self.frame(data, channels, whole as i64, pos - whole)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sine(rate: u32, freq: f64, frames: usize) -> Vec<f32> {
        (0..frames)
            .map(|n| (2.0 * std::f64::consts::PI * freq * n as f64 / rate as f64).sin() as f32)
            .collect()
    }

    /// Пересчитать синус и вернуть наибольшее отклонение от точного синуса на новой частоте.
    fn worst_error(source_rate: u32, out_rate: u32, freq: f64) -> f64 {
        let data = sine(source_rate, freq, source_rate as usize / 4);
        let kernel = Kernel::new(source_rate, out_rate);
        let step = source_rate as f64 / out_rate as f64;
        let reach = kernel.reach() as f64;
        let mut worst: f64 = 0.0;
        let mut k = 0.0;
        loop {
            let pos = reach + k * step;
            if pos > data.len() as f64 - reach - 1.0 {
                break;
            }
            let exact = (2.0 * std::f64::consts::PI * freq * pos / source_rate as f64).sin();
            let got = kernel.frame_at(&data, 1, pos)[0] as f64;
            worst = worst.max((got - exact).abs());
            k += 1.0;
        }
        worst
    }

    #[test]
    fn integer_positions_return_the_samples_themselves() {
        let data = sine(48_000, 1000.0, 4096);
        let kernel = Kernel::new(48_000, 48_000);
        for n in [100usize, 1000, 2048, 3999] {
            let got = kernel.frame_at(&data, 1, n as f64)[0];
            assert!((got - data[n]).abs() < 1e-6, "кадр {n}: {got} вместо {}", data[n]);
        }
    }

    #[test]
    fn tones_survive_conversion_both_ways() {
        // точность лучше −80 дБ в полосе, где слышит человек
        for (from, to, freq) in [
            (44_100, 48_000, 440.0),
            (44_100, 48_000, 10_000.0),
            (44_100, 48_000, 18_000.0),
            (48_000, 44_100, 440.0),
            (48_000, 44_100, 10_000.0),
            (48_000, 44_100, 17_000.0),
            (96_000, 48_000, 15_000.0),
            (22_050, 48_000, 5_000.0),
        ] {
            let error = worst_error(from, to, freq);
            assert!(error < 1e-4, "{from} → {to}, {freq} Гц: ошибка {error:e}");
        }
    }

    #[test]
    fn frequencies_above_the_new_limit_are_removed() {
        // 30 кГц на частоте 96 кГц при переводе в 48 кГц передать нельзя: должна остаться тишина
        let data = sine(96_000, 30_000.0, 24_000);
        let kernel = Kernel::new(96_000, 48_000);
        let reach = kernel.reach();
        let mut peak: f32 = 0.0;
        let mut pos = reach as f64;
        while pos < (data.len() - reach - 1) as f64 {
            peak = peak.max(kernel.frame_at(&data, 1, pos)[0].abs());
            pos += 2.0;
        }
        assert!(peak < 1e-4, "осталось {peak:e}");
    }

    #[test]
    fn stereo_channels_do_not_mix() {
        let mut data = Vec::new();
        for n in 0..2000 {
            data.push(if n % 2 == 0 { 0.5 } else { -0.5 });
            data.push(0.25);
        }
        let kernel = Kernel::new(44_100, 48_000);
        let [_, r] = kernel.frame_at(&data, 2, 1000.37);
        assert!((r - 0.25).abs() < 1e-4, "правый канал {r}");
    }

    #[test]
    fn the_answer_does_not_depend_on_where_the_data_starts() {
        let data = sine(44_100, 3000.0, 4000);
        for (from, to) in [(44_100, 48_000), (96_000, 44_100)] {
            let kernel = Kernel::new(from, to);
            let reach = kernel.reach();
            for (whole, frac) in [(1000usize, 0.0), (1500, 0.123_456_789), (2222, 0.999_999)] {
                let full = kernel.frame(&data, 1, whole as i64, frac);
                // тот же кусок записи, отрезанный ровно по длине фильтра
                let cut = whole - reach;
                let part = &data[cut..whole + reach + 2];
                let short = kernel.frame(part, 1, (whole - cut) as i64, frac);
                assert_eq!(full, short, "{from} → {to}, кадр {whole} + {frac}");
            }
        }
    }

    #[test]
    fn outside_the_data_is_silence() {
        let data = vec![1.0f32; 16];
        let kernel = Kernel::new(48_000, 48_000);
        assert_eq!(kernel.frame_at(&data, 1, -100.0), [0.0, 0.0]);
        assert_eq!(kernel.frame_at(&data, 1, 500.0), [0.0, 0.0]);
        assert!((kernel.frame_at(&data, 1, 3.0)[0] - 1.0).abs() < 1e-6);
    }
}
