//! Домашний режим: дорожки песни идут не в выходы звуковой карты, а на каналы виртуального
//! пульта (крейт `mixpilot-console`), и в карту уходит его стерео-мастер.
//!
//! Пульт считает тактами по 128 кадров, а драйвер просит блоки своего размера. Поэтому ядро
//! сводит песню такт за тактом в 24 «выхода» — каналы пульта, — а остаток последнего такта ждёт
//! следующего запроса драйвера. Задержки от этого прибавляется меньше такта (2,7 мс на 48 кГц).

use mixpilot_console::{Console, CHANNELS, QUANTUM};
use mixpilot_engine::Engine;

/// Что звуковой поток отдаёт драйверу.
pub enum Source {
    /// Стенд: каждая дорожка в свой выход карты.
    Direct(Box<Engine>),
    /// Домашний режим: через пульт, в карту стерео.
    Console(Box<Mixdown>),
}

impl Source {
    /// Сколько сэмплов в кадре, который отдаёт `render`.
    pub fn outs(&self) -> usize {
        match self {
            Source::Direct(engine) => engine.outs(),
            Source::Console(_) => 2,
        }
    }

    /// Заполнить блок: кадры подряд, по `outs` сэмплов. `playback_ns` — когда первый кадр
    /// блока дойдёт до выхода.
    pub fn render(&mut self, out: &mut [f32], playback_ns: u64) {
        match self {
            Source::Direct(engine) => engine.render(out, playback_ns),
            Source::Console(mixdown) => mixdown.render(out, playback_ns),
        }
    }
}

pub struct Mixdown {
    engine: Engine,
    console: Console,
    rate: f64,
    /// Такт ядра: 128 кадров по 24 сэмпла.
    multi: Vec<f32>,
    /// Тот же такт по каналам.
    inputs: Vec<[f32; QUANTUM]>,
    routed: [bool; CHANNELS],
    left: [f32; QUANTUM],
    right: [f32; QUANTUM],
    /// Сколько кадров последнего такта ещё не отдано драйверу.
    rest: usize,
}

impl Mixdown {
    /// `engine` должно быть на 24 выхода — по каналу пульта на выход.
    pub fn new(engine: Engine, console: Console) -> Mixdown {
        assert_eq!(engine.outs(), CHANNELS, "у ядра пульта по выходу на канал");
        Mixdown {
            rate: engine.sample_rate() as f64,
            multi: vec![0.0; QUANTUM * CHANNELS],
            inputs: vec![[0.0; QUANTUM]; CHANNELS],
            routed: [false; CHANNELS],
            left: [0.0; QUANTUM],
            right: [0.0; QUANTUM],
            rest: 0,
            engine,
            console,
        }
    }

    /// Заполнить `out`: кадры подряд, по два сэмпла (L, R).
    pub fn render(&mut self, out: &mut [f32], playback_ns: u64) {
        flush_denormals();
        let frames = out.len() / 2;
        let mut done = 0;
        while done < frames {
            if self.rest == 0 {
                // первый кадр нового такта прозвучит после `done` кадров этого блока
                let at = playback_ns + (done as f64 * 1e9 / self.rate) as u64;
                self.quantum(at);
            }
            let from = QUANTUM - self.rest;
            let n = self.rest.min(frames - done);
            let dst = out[done * 2..(done + n) * 2].chunks_exact_mut(2);
            for ((frame, &l), &r) in dst.zip(&self.left[from..]).zip(&self.right[from..]) {
                frame[0] = l;
                frame[1] = r;
            }
            self.rest -= n;
            done += n;
        }
    }

    fn quantum(&mut self, playback_ns: u64) {
        let was = self.engine.audible();
        self.engine.render(&mut self.multi, playback_ns);
        // Канал «подключён», пока песня звучит (вместе с затуханием после стопа) и на нём есть
        // дорожка. Как в браузере: на стопе источники отключены, обработка канала замирает,
        // а хвосты эффектов доигрывают.
        if was || self.engine.audible() {
            self.engine.fill_routes(&mut self.routed);
        } else {
            self.routed = [false; CHANNELS];
        }
        for out in self.engine.tone_outs().into_iter().flatten() {
            if let Some(routed) = self.routed.get_mut(out) {
                *routed = true;
            }
        }
        for (i, frame) in self.multi.chunks_exact(CHANNELS).enumerate() {
            for (input, &v) in self.inputs.iter_mut().zip(frame) {
                input[i] = v;
            }
        }
        let inputs: [Option<&[f32]>; CHANNELS] =
            std::array::from_fn(|n| self.routed[n].then_some(&self.inputs[n][..]));
        self.console.process(&inputs, &mut self.left, &mut self.right);
        self.rest = QUANTUM;
    }
}

/// Числа у самого нуля (денормализованные: хвосты реверба и фильтров) процессор x86 считает в
/// десятки раз медленнее обычных. Браузер в своём звуковом потоке их выключает, и мы тоже — на
/// всех процессорах, чтобы звук считался одинаково.
#[cfg(target_arch = "x86_64")]
fn flush_denormals() {
    const FTZ_DAZ: u32 = 0x8040;
    let mut csr = 0u32;
    // SAFETY: stmxcsr и ldmxcsr читают и пишут только регистр управления SSE этого потока,
    // указатель ведёт на локальную переменную.
    unsafe {
        std::arch::asm!("stmxcsr dword ptr [{0}]", in(reg) &mut csr as *mut u32, options(nostack, preserves_flags));
        if csr & FTZ_DAZ != FTZ_DAZ {
            csr |= FTZ_DAZ;
            std::arch::asm!("ldmxcsr dword ptr [{0}]", in(reg) &csr as *const u32, options(nostack, readonly, preserves_flags));
        }
    }
}

#[cfg(target_arch = "aarch64")]
fn flush_denormals() {
    // бит FZ регистра FPCR: и на входе, и на выходе операций вместо денормализованных чисел ноль
    const FZ: u64 = 1 << 24;
    let mut fpcr: u64;
    // SAFETY: читаем и пишем только регистр управления плавающей точкой этого потока.
    unsafe {
        std::arch::asm!("mrs {0}, fpcr", out(reg) fpcr, options(nomem, nostack, preserves_flags));
        if fpcr & FZ == 0 {
            fpcr |= FZ;
            std::arch::asm!("msr fpcr, {0}", in(reg) fpcr, options(nomem, nostack, preserves_flags));
        }
    }
}

#[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
fn flush_denormals() {}

#[cfg(test)]
mod tests {
    use super::*;
    use mixpilot_console::{new_console, Change};
    use mixpilot_engine::{new_engine, Command};

    #[test]
    fn odd_blocks_get_whole_quanta_in_order() {
        let (engine, mut controller) = new_engine(48_000, CHANNELS);
        let (console, mut control) = new_console(48_000);
        // тон в канал 1, канал открыт и уведён влево: в левом выходе синус, в правом тишина
        control
            .apply(&Change {
                ch: Some(0),
                fader: Some(1.0),
                mute: Some(false),
                pan: Some(-1.0),
                ..Default::default()
            })
            .unwrap();
        for k in 0..4 {
            control
                .apply(&Change {
                    fx: Some(k),
                    mute: Some(true),
                    ..Default::default()
                })
                .unwrap();
        }
        controller
            .send(Command::Tone {
                out: Some(0),
                freq: 1000.0,
                gain: 0.5,
            })
            .unwrap();
        let mut a = Mixdown::new(engine, console);
        let mut whole = vec![0.0f32; 2 * 48_000];
        // блоками разного размера, как бывает у драйверов
        let mut done = 0;
        for size in [480usize, 441, 1, 127, 128, 129, 1000].iter().cycle() {
            let n = (*size).min(48_000 - done);
            a.render(&mut whole[done * 2..(done + n) * 2], 0);
            done += n;
            if done == 48_000 {
                break;
            }
        }
        // тот же звук одним куском
        let (engine, mut controller) = new_engine(48_000, CHANNELS);
        let (console, mut control2) = new_console(48_000);
        control2
            .apply(&Change {
                ch: Some(0),
                fader: Some(1.0),
                mute: Some(false),
                pan: Some(-1.0),
                ..Default::default()
            })
            .unwrap();
        for k in 0..4 {
            control2
                .apply(&Change {
                    fx: Some(k),
                    mute: Some(true),
                    ..Default::default()
                })
                .unwrap();
        }
        controller
            .send(Command::Tone {
                out: Some(0),
                freq: 1000.0,
                gain: 0.5,
            })
            .unwrap();
        let mut b = Mixdown::new(engine, console);
        let mut one = vec![0.0f32; 2 * 48_000];
        b.render(&mut one, 0);
        assert_eq!(whole, one);
        let peak_l = one
            .iter()
            .step_by(2)
            .skip(24_000)
            .fold(0.0f32, |m, v| m.max(v.abs()));
        let peak_r = one
            .iter()
            .skip(1)
            .step_by(2)
            .skip(24_000)
            .fold(0.0f32, |m, v| m.max(v.abs()));
        assert!((peak_l - 0.5).abs() < 1e-3, "{peak_l}");
        assert!(peak_r < 1e-6, "{peak_r}");
        drop(control);
    }
}
