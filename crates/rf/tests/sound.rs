//! Звук тренажёра: параметры из модели, движок по кадрам, индикаторы. Площадка — выдуманный учебный зал.

use mixpilot_rf::model::{AudioState, Eq};
use mixpilot_rf::pack::{example, Start};
use mixpilot_rf::sound::{
    lin, noise_buffer, params, peak, synth_voice, virtual_levels, Biquad, Desk, Engine, Levels, Mulberry32,
    Music, Params, Shared, Shown, Song, NOISE_RMS,
};
use mixpilot_rf::{evaluate, Scene};
use std::sync::Arc;

const RATE: u32 = 48_000;

fn ready() -> Scene {
    example().fresh(Start::Ready, "example").expect("учебный зал")
}

/// Голоса-синтезатор длиной `seconds` (вся петля проходит за время проверки).
fn song(scene: &Scene, seconds: f64) -> Song {
    Song {
        rate: RATE,
        order: scene.txs.iter().map(|t| t.performer.clone()).collect(),
        voices: (0..scene.txs.len())
            .map(|i| synth_voice(RATE, i, seconds))
            .collect(),
        music: Vec::new(),
    }
}

/// Прогнать движок `seconds` секунд; пики считаются после `skip` секунд (громкости успевают встать).
fn run(engine: &mut Engine, shared: &Shared, n: usize, seconds: f64, skip: f64) -> (Levels, Vec<f32>) {
    let block = 480;
    let mut buf = vec![0.0f32; block * 2];
    let mut out = Vec::new();
    let mut max = Levels {
        tx: vec![f64::NEG_INFINITY; n],
        rx: vec![f64::NEG_INFINITY; n],
        desk: vec![f64::NEG_INFINITY; n],
        master: f64::NEG_INFINITY,
    };
    let blocks = (seconds * RATE as f64 / block as f64).ceil() as usize;
    let skip_blocks = (skip * RATE as f64 / block as f64).ceil() as usize;
    for b in 0..blocks {
        engine.render(&mut buf, 2);
        let lv = shared.levels(n);
        if b < skip_blocks {
            continue;
        }
        out.extend_from_slice(&buf);
        for i in 0..n {
            max.tx[i] = max.tx[i].max(lv.tx[i]);
            max.rx[i] = max.rx[i].max(lv.rx[i]);
            max.desk[i] = max.desk[i].max(lv.desk[i]);
        }
        max.master = max.master.max(lv.master);
    }
    (max, out)
}

#[test]
fn params_follow_the_model_and_the_desk() {
    let mut scene = ready();
    let sim = evaluate(&scene, 0.0, None);
    let desk = Desk::fresh(&scene);
    let p = params(&scene, &sim, &desk);
    assert_eq!(p.n, 4);
    for r in 0..4 {
        assert_eq!(
            sim.receivers[r].audio,
            AudioState::Clean,
            "база {} в готовом комплекте",
            r + 1
        );
        let rx = &p.rx[r];
        for k in 0..4 {
            assert_eq!(
                rx.mix[k],
                if k == r { 1.0 } else { 0.0 },
                "база {} слышит передатчик {}",
                r + 1,
                k + 1
            );
        }
        assert_eq!(rx.gate, 1.0);
        assert_eq!(rx.fader, 1.0);
        assert_eq!(rx.low_hz, 10.0);
        assert_eq!(rx.high_db, 0.0);
        assert!(rx.noise < 0.01, "шум детектора в чистом звуке: {}", rx.noise);
        // AF Out −6, XLR −6 dBu при пике, гейн 24: −6 − 6 + 24 − 20 = −8 dB
        let want =
            lin(scene.receivers[r].af_out_db - 6.0 + scene.mixer.gain_db[&scene.receivers[r].id] - 20.0)
                as f32;
        assert!(
            (rx.out - want).abs() < 1e-6,
            "выход базы {}: {} вместо {want}",
            r + 1,
            rx.out
        );
        let loud = scene
            .performers
            .iter()
            .find(|p| p.id == scene.txs[r].performer)
            .unwrap()
            .loudness_db;
        assert!((p.tx[r] - lin(loud + scene.txs[r].sensitivity_db) as f32).abs() < 1e-6);
    }
    assert!((p.master - lin(-6.0) as f32).abs() < 1e-6);
    assert_eq!(p.music, 1.0);

    // MUTE первого входа, SOLO второго: остальные и музыка молчат
    let mut d = desk.clone();
    d.mute.insert(scene.receivers[0].id.clone(), true);
    assert_eq!(params(&scene, &sim, &d).rx[0].fader, 0.0);
    d.mute.clear();
    d.solo.insert(scene.receivers[1].id.clone(), true);
    d.fader_db.insert(scene.receivers[1].id.clone(), -10.0);
    let p = params(&scene, &sim, &d);
    assert_eq!(p.rx[0].fader, 0.0);
    assert!((p.rx[1].fader - lin(-10.0) as f32).abs() < 1e-6);
    assert_eq!(p.rx[2].fader, 0.0);
    assert_eq!(p.music, 0.0);

    // эквалайзер базы и выключенный передатчик
    scene.receivers[2].eq = Eq::LowCutHighBoost;
    scene.txs[0].on = false;
    let sim = evaluate(&scene, 0.0, None);
    let p = params(&scene, &sim, &desk);
    assert_eq!(p.rx[2].low_hz, 180.0);
    assert_eq!(p.rx[2].high_db, 6.0);
    assert_eq!(p.tx[0], 0.0);
    assert_eq!(
        sim.receivers[0].audio,
        AudioState::Muted,
        "squelch закрыт без передатчика"
    );
    assert_eq!(p.rx[0].gate, 0.0);
    assert_eq!(p.rx[0].clicks, 0.0);
}

#[test]
fn interference_brings_the_other_voice_and_a_whistle() {
    let mut scene = ready();
    // второй передатчик на частоте первого
    scene.txs[1].freq_mhz = scene.txs[0].freq_mhz;
    let sim = evaluate(&scene, 0.0, None);
    let p = params(&scene, &sim, &Desk::fresh(&scene));
    let mixed: f32 = (0..4)
        .map(|r| (0..4).filter(|&k| k != r).map(|k| p.rx[r].mix[k]).sum::<f32>())
        .sum();
    assert!(mixed > 0.0, "чужой голос слышен хоть на одной базе");
    assert!((0..4).any(|r| p.rx[r].whistle > 0.0), "свист биений");
}

#[test]
fn desk_levels_match_the_model() {
    let scene = ready();
    let sim = evaluate(&scene, 0.0, None);
    let shared = Shared::new(4);
    shared.set(params(&scene, &sim, &Desk::fresh(&scene)));
    let mut engine = Engine::new(Arc::new(song(&scene, 4.0)), shared.clone());
    let (lv, out) = run(&mut engine, &shared, 4, 4.3, 0.3);
    for r in 0..4 {
        let res = &sim.receivers[r];
        let modulation = res.modulation_db.unwrap();
        assert!(
            (lv.tx[r] - modulation).abs() < 0.3,
            "пики передатчика {}: {:.1} дБ, модель {modulation:.1}",
            r + 1,
            lv.tx[r]
        );
        let console = res.console_dbfs.unwrap();
        assert!(
            (lv.desk[r] - console).abs() < 1.5,
            "вход пульта {}: {:.1} dBFS, модель {console:.1}",
            r + 1,
            lv.desk[r]
        );
        assert!(
            (lv.rx[r] - modulation.min(0.0)).abs() < 1.0,
            "AF базы {}: {:.1}",
            r + 1,
            lv.rx[r]
        );
    }
    assert!(lv.master < 0.0 && lv.master > -30.0, "мастер {:.1}", lv.master);
    assert!(peak(&out) <= 1.0);
    assert!(shared.frames() > 4 * RATE as u64);
}

#[test]
fn closed_squelch_is_silent_and_open_squelch_hisses() {
    let mut scene = ready();
    scene.txs[0].on = false;
    let sim = evaluate(&scene, 0.0, None);
    let shared = Shared::new(4);
    shared.set(params(&scene, &sim, &Desk::fresh(&scene)));
    let mut engine = Engine::new(Arc::new(song(&scene, 2.0)), shared.clone());
    let (lv, _) = run(&mut engine, &shared, 4, 1.0, 0.2);
    assert_eq!(lv.rx[0], f64::NEG_INFINITY, "база молчит: {:.1}", lv.rx[0]);
    assert_eq!(lv.tx[0], f64::NEG_INFINITY);

    // squelch и pilot выключены: без передатчика база шипит во всю силу
    scene.receivers[0].squelch_dbuv = None;
    scene.receivers[0].pilot = false;
    let sim = evaluate(&scene, 0.0, None);
    assert_ne!(sim.receivers[0].audio, AudioState::Muted);
    shared.set(params(&scene, &sim, &Desk::fresh(&scene)));
    let (lv, _) = run(&mut engine, &shared, 4, 1.0, 0.2);
    assert!(
        lv.rx[0] > -12.0 && lv.rx[0] <= 0.5,
        "шипение на выходе базы: {:.1} dBFS",
        lv.rx[0]
    );
}

/// Параметры одной базы, которая слышит только свой передатчик, всё на 0 дБ.
fn bare(drops: f32, clicks: f32) -> Params {
    let mut p = Params::silent(1);
    p.tx[0] = 0.5;
    p.rx[0].mix[0] = 1.0;
    p.rx[0].gate = 1.0;
    p.rx[0].out = 1.0;
    p.rx[0].fader = 1.0;
    p.rx[0].drops = drops;
    p.rx[0].clicks = clicks;
    p.master = 1.0;
    p
}

#[test]
fn drops_and_clicks_at_the_threshold() {
    // ровный «голос» — меандр 1 кГц на 0,5: провалы видно по выходу
    let square: Vec<f32> = (0..RATE as usize)
        .map(|i| if (i / 24) % 2 == 0 { 1.0 } else { -1.0 })
        .collect();
    let song = Arc::new(Song {
        rate: RATE,
        order: vec!["one".into()],
        voices: vec![square],
        music: Vec::new(),
    });
    let count_dips = |p: Params| {
        let shared = Shared::new(1);
        shared.set(p);
        let mut engine = Engine::new(song.clone(), shared.clone());
        let (_, out) = run(&mut engine, &shared, 1, 3.0, 0.2);
        // провал — подряд идущие куски по 5 мс, где голос тише половины
        let mut dips = 0;
        let mut inside = false;
        for part in out.chunks(2 * RATE as usize / 200) {
            let rms = (part.iter().step_by(2).map(|v| v * v).sum::<f32>() / (part.len() / 2) as f32).sqrt();
            let low = rms < 0.3;
            if low && !inside {
                dips += 1;
            }
            inside = low;
        }
        dips
    };
    assert_eq!(count_dips(bare(0.0, 0.0)), 0);
    let dips = count_dips(bare(6.0, 0.0));
    assert!(
        (5..=40).contains(&dips),
        "срывов за 2,8 с при 6 в секунду: {dips}"
    );

    // щелчки: короткие всплески шума поверх тишины
    let mut p = bare(0.0, 30.0);
    p.tx[0] = 0.0;
    let shared = Shared::new(1);
    shared.set(p);
    let mut engine = Engine::new(song.clone(), shared.clone());
    let (lv, out) = run(&mut engine, &shared, 1, 2.0, 0.2);
    assert!(lv.rx[0] > -20.0, "щелчки слышны: {:.1}", lv.rx[0]);
    let loud = out.chunks(2).filter(|f| f[0].abs() > 0.02).count();
    assert!(loud < RATE as usize / 5, "щелчки короткие: {loud} громких кадров");
}

#[test]
fn music_sits_on_its_side_and_cards_of_any_width() {
    let song = Arc::new(Song {
        rate: RATE,
        order: Vec::new(),
        voices: Vec::new(),
        music: vec![Music {
            data: vec![0.1; RATE as usize],
            pan: -1.0,
        }],
    });
    let shared = Shared::new(0);
    let mut p = Params::silent(0);
    p.music = 1.0;
    p.master = 1.0;
    shared.set(p);
    let mut engine = Engine::new(song, shared.clone());
    let mut buf = vec![0.0f32; 4 * 4800];
    for _ in 0..5 {
        engine.render(&mut buf, 4);
    }
    let left = 20.0 * buf[buf.len() - 4].abs().log10();
    // пик фона −16 dBFS и подъём ограничителя, как у браузера, +1,7 дБ
    assert!((left - (-16.0 + 1.71)).abs() < 0.3, "фон слева: {left:.2} dBFS");
    assert!(buf[buf.len() - 3].abs() < 1e-6, "справа тихо");
    assert_eq!(buf[buf.len() - 2], 0.0);
    assert_eq!(buf[buf.len() - 1], 0.0);
    let mut mono = vec![0.0f32; 480];
    engine.render(&mut mono, 1);
    assert!(
        (mono[479] - buf[buf.len() - 4] / 2.0).abs() < 1e-3,
        "в моно — полусумма"
    );
}

#[test]
fn meters_fall_hold_and_peak_like_the_page() {
    let mut shown = Shown::new();
    let lv = |tx: f64, desk: f64| Levels {
        tx: vec![tx],
        rx: vec![tx],
        desk: vec![desk],
        master: desk,
    };
    shown.update(&lv(-0.2, -10.0), 0.0);
    assert!(shown.peak(0, 100.0));
    assert_eq!(shown.desk_hold[0], -10.0);
    let mut t = 0.0;
    while t < 1000.0 {
        t += 100.0;
        shown.update(&lv(f64::NEG_INFINITY, f64::NEG_INFINITY), t);
    }
    assert!(
        (shown.desk[0] - -30.0).abs() < 1e-9,
        "спад 20 дБ/с: {}",
        shown.desk[0]
    );
    assert_eq!(shown.desk_hold[0], -10.0, "пик держится");
    assert!(!shown.peak(0, t), "PEAK погас");
    while t < 1600.0 {
        t += 100.0;
        shown.update(&lv(f64::NEG_INFINITY, f64::NEG_INFINITY), t);
    }
    assert_eq!(shown.desk_hold[0], f64::NEG_INFINITY, "через 1,5 с пик отпущен");
    // кадр после долгой паузы не роняет уровень больше чем на 4 дБ
    shown.update(&lv(-5.0, -5.0), t + 100.0);
    shown.update(&lv(f64::NEG_INFINITY, f64::NEG_INFINITY), t + 5000.0);
    assert!((shown.desk[0] - -9.0).abs() < 1e-9);
}

#[test]
fn levels_live_without_sound() {
    let scene = ready();
    let sim = evaluate(&scene, 0.0, None);
    let mut rng = Mulberry32::new(1);
    let lv = virtual_levels(&scene, Some(&sim), 1.0, &mut rng);
    assert_eq!(lv.tx.len(), 4);
    for r in 0..4 {
        let modulation = sim.receivers[r].modulation_db.unwrap();
        assert!(lv.tx[r] <= modulation && lv.tx[r] >= modulation - 26.0);
        assert!(lv.desk[r] < 0.0 && lv.desk[r] > -60.0);
    }
    let mut off = scene.clone();
    off.txs[2].on = false;
    let sim = evaluate(&off, 0.0, None);
    let lv = virtual_levels(&off, Some(&sim), 1.0, &mut rng);
    assert_eq!(lv.tx[2], f64::NEG_INFINITY);
    assert_eq!(lv.rx[2], f64::NEG_INFINITY);
}

#[test]
fn synth_voices_and_detector_noise() {
    let a = synth_voice(RATE, 0, 5.0);
    assert_eq!(a.len(), 5 * RATE as usize);
    assert_eq!(a[0], 0.0, "края — фейд");
    assert!(peak(&a) > 0.01);
    assert_eq!(a, synth_voice(RATE, 0, 5.0), "один и тот же голос");
    assert_ne!(a, synth_voice(RATE, 1, 5.0));
    let n = noise_buffer(RATE, 101);
    assert_eq!(n.len(), 3 * RATE as usize);
    let rms = (n.iter().map(|&v| v as f64 * v as f64).sum::<f64>() / n.len() as f64).sqrt();
    assert!((rms - NOISE_RMS).abs() < 1e-3);
    assert_ne!(n[..100], noise_buffer(RATE, 102)[..100]);
    assert_eq!(Mulberry32::new(7).uniform(), Mulberry32::new(7).uniform());
}

#[test]
fn filters_like_the_browser() {
    let fs = RATE as f64;
    let shelf = Biquad::highshelf(8000.0, 6.0, fs);
    assert!((shelf.response_db(20_000.0, fs) - 6.0).abs() < 0.6);
    assert!(shelf.response_db(500.0, fs).abs() < 0.2);
    let low = Biquad::highpass(180.0, 0.7, fs);
    assert!(low.response_db(2000.0, fs).abs() < 0.3);
    assert!(low.response_db(50.0, fs) < -18.0);
    let lp = Biquad::lowpass(9000.0, 1.0, fs);
    assert!(lp.response_db(1000.0, fs).abs() < 0.2);
    assert!(lp.response_db(20_000.0, fs) < -12.0);
    let band = Biquad::bandpass(730.0, 5.0, fs);
    assert!(band.response_db(730.0, fs).abs() < 0.1);
    assert!(band.response_db(200.0, fs) < -15.0);
}
