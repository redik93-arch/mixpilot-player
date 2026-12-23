//! Пульт целиком: каналы, посылы, шины эффектов, соло, мастер, метры, RTA.

use mixpilot_console::{
    new_console, Change, Console, ConsoleControl, EffectSpec, SpaceSpec, StripUpdate, CHANNELS, QUANTUM,
};

const SR: u32 = 48_000;
/// Тактов, за которые фейдеры, панорама и посылы доходят до места: десять постоянных по 43 мс.
const SETTLE: usize = 162;

fn ch(n: usize) -> Change {
    Change {
        ch: Some(n),
        ..Default::default()
    }
}

fn bus(k: usize) -> Change {
    Change {
        fx: Some(k),
        ..Default::default()
    }
}

/// Прогнать `quanta` тактов: на канал `n` подаётся `input(n, кадр)`, если канал есть в `active`.
fn run(
    console: &mut Console,
    quanta: usize,
    active: &[usize],
    input: impl Fn(usize, usize) -> f32,
) -> (Vec<f32>, Vec<f32>) {
    let mut l = Vec::with_capacity(quanta * QUANTUM);
    let mut r = Vec::with_capacity(quanta * QUANTUM);
    let mut bufs = vec![[0.0f32; QUANTUM]; CHANNELS];
    for q in 0..quanta {
        for &n in active {
            for (i, v) in bufs[n].iter_mut().enumerate() {
                *v = input(n, q * QUANTUM + i);
            }
        }
        let inputs: Vec<Option<&[f32]>> = (0..CHANNELS)
            .map(|n| active.contains(&n).then_some(&bufs[n][..]))
            .collect();
        let (mut ol, mut or) = ([0.0f32; QUANTUM], [0.0f32; QUANTUM]);
        console.process(&inputs, &mut ol, &mut or);
        l.extend_from_slice(&ol);
        r.extend_from_slice(&or);
    }
    (l, r)
}

fn open(control: &mut ConsoleControl, n: usize) {
    control
        .apply(&Change {
            fader: Some(1.0),
            mute: Some(false),
            ..ch(n)
        })
        .unwrap();
}

fn mute_fx_returns(control: &mut ConsoleControl) {
    for k in 0..4 {
        control
            .apply(&Change {
                mute: Some(true),
                ..bus(k)
            })
            .unwrap();
    }
}

#[test]
fn unity_channel_in_the_middle_reaches_both_sides_as_it_is() {
    let (mut console, mut control) = new_console(SR);
    open(&mut control, 0);
    mute_fx_returns(&mut control);
    let input = |_: usize, i: usize| ((i % 100) as f32 / 100.0) - 0.5;
    let (l, r) = run(&mut console, SETTLE + 20, &[0], input);
    for i in SETTLE * QUANTUM..l.len() {
        assert_eq!(l[i], input(0, i), "кадр {i}");
        assert_eq!(r[i], input(0, i));
    }
    assert!(l[10].abs() < l[4810].abs(), "фейдер поднимался плавно");
}

#[test]
fn pan_takes_away_only_the_far_side() {
    let (mut console, mut control) = new_console(SR);
    open(&mut control, 0);
    mute_fx_returns(&mut control);
    for (pan, far) in [(0.5, 0.5), (1.0, 0.0)] {
        control
            .apply(&Change {
                pan: Some(pan),
                ..ch(0)
            })
            .unwrap();
        let (l, r) = run(&mut console, SETTLE + 1, &[0], |_, _| 0.5);
        let last = SETTLE * QUANTUM;
        assert!((l[last] - 0.5 * far).abs() < 1e-6, "{pan}: слева {}", l[last]);
        assert_eq!(r[last], 0.5, "{pan}: справа как в центре");
    }
}

#[test]
fn muted_and_unconnected_channels_are_silent() {
    let (mut console, mut control) = new_console(SR);
    control
        .apply(&Change {
            fader: Some(1.0),
            mute: Some(true),
            ..ch(0)
        })
        .unwrap();
    let (l, _) = run(&mut console, 50, &[0, 1], |_, _| 0.5);
    assert!(l.iter().all(|&v| v == 0.0));
}

#[test]
fn solo_in_place_leaves_only_soloed_channels() {
    let (mut console, mut control) = new_console(SR);
    mute_fx_returns(&mut control);
    open(&mut control, 0);
    open(&mut control, 1);
    control
        .apply(&Change {
            pan: Some(-1.0),
            ..ch(0)
        })
        .unwrap();
    control
        .apply(&Change {
            pan: Some(1.0),
            ..ch(1)
        })
        .unwrap();
    control
        .apply(&Change {
            solo: Some(true),
            ..ch(1)
        })
        .unwrap();
    let last = SETTLE * QUANTUM;
    let (l, r) = run(&mut console, SETTLE + 10, &[0, 1], |_, _| 0.25);
    assert!(
        l[last..].iter().all(|&v| v == 0.0),
        "левый канал заглушён соло правого"
    );
    assert!(r[last..].iter().all(|&v| v == 0.25));
    control
        .apply(&Change {
            solo: Some(false),
            ..ch(1)
        })
        .unwrap();
    let (l, _) = run(&mut console, SETTLE + 10, &[0, 1], |_, _| 0.25);
    assert_eq!(l[last], 0.25);
}

#[test]
fn post_send_feeds_the_echo_and_its_return_reaches_master() {
    let (mut console, mut control) = new_console(SR);
    mute_fx_returns(&mut control);
    control
        .apply(&Change {
            effect: Some(EffectSpec::Echo {
                seconds: 0.1,
                feedback: None,
                lowpass: None,
            }),
            fader: Some(1.0),
            mute: Some(false),
            ..bus(2)
        })
        .unwrap();
    open(&mut control, 3);
    control
        .apply(&Change {
            mute: Some(true),
            ..ch(3)
        })
        .unwrap();
    // посыл до фейдера: канал заглушён, а в эффект звук идёт
    control
        .apply(&Change {
            send: Some(2),
            level: Some(1.0),
            post: Some(false),
            ..ch(3)
        })
        .unwrap();
    let (l, r) = run(&mut console, 100, &[3], |_, i| if i == 6000 { 1.0 } else { 0.0 });
    let echo = 6000 + 4800;
    assert!(l[..echo].iter().all(|&v| v == 0.0));
    assert!(
        l[echo] > 0.0 && l[echo] == r[echo],
        "прежний дилей моно, в центре"
    );
    // посыл после фейдера при заглушённом канале молчит
    let (mut console, mut control) = new_console(SR);
    mute_fx_returns(&mut control);
    control
        .apply(&Change {
            effect: Some(EffectSpec::Echo {
                seconds: 0.1,
                feedback: None,
                lowpass: None,
            }),
            fader: Some(1.0),
            mute: Some(false),
            ..bus(2)
        })
        .unwrap();
    control
        .apply(&Change {
            fader: Some(1.0),
            mute: Some(true),
            ..ch(3)
        })
        .unwrap();
    control
        .apply(&Change {
            send: Some(2),
            level: Some(1.0),
            post: Some(true),
            ..ch(3)
        })
        .unwrap();
    let (l, _) = run(&mut console, 100, &[3], |_, i| if i == 6000 { 1.0 } else { 0.0 });
    assert!(l.iter().all(|&v| v == 0.0));
}

#[test]
fn effect_buses_are_stereo_after_the_pan() {
    // канал уведён влево: повторы дилея тоже слева, а зал звучит с обеих сторон
    let echo = EffectSpec::Echo {
        seconds: 0.1,
        feedback: Some(0.3),
        lowpass: Some(22_050.0),
    };
    for (spec, sides) in [(echo, 1), (EffectSpec::Hall(hall(1.0)), 2)] {
        let (mut console, mut control) = fx_setup(spec, 0.0);
        control
            .apply(&Change {
                pan: Some(-1.0),
                ..ch(3)
            })
            .unwrap();
        run(&mut console, SETTLE, &[3], noise);
        let (l, r) = run(&mut console, 200, &[3], noise);
        assert!(l.iter().any(|v| v.abs() > 0.01), "{spec:?}");
        let right = r.iter().fold(0.0f32, |m, v| m.max(v.abs()));
        if sides == 1 {
            // остаток — хвост того, что вошло, пока панорама шла
            assert!(right < 1e-2, "{spec:?}: справа {right}");
        } else {
            assert!(right > 0.01, "{spec:?}");
        }
    }
}

#[test]
fn switching_the_effect_returns_the_old_one_to_the_control_thread() {
    let (mut console, mut control) = new_console(SR);
    control
        .apply(&Change {
            effect: Some(EffectSpec::CHORUS),
            ..bus(0)
        })
        .unwrap();
    // тот же эффект ещё раз — ничего не строится
    control
        .apply(&Change {
            effect: Some(EffectSpec::CHORUS),
            ..bus(0)
        })
        .unwrap();
    run(&mut console, 1, &[], |_, _| 0.0);
    assert_eq!(control.collect_garbage(), 1);
}

#[test]
fn effect_swaps_wait_while_old_effects_are_not_collected() {
    let (mut console, mut control) = new_console(SR);
    // 40 смен подряд, а мусор управляющий поток не забирает: звуковой поток не растит свой
    // список старых эффектов (это была бы аллокация), лишние смены ждут в очереди
    for i in 0..40 {
        let e = if i % 2 == 0 {
            EffectSpec::CHORUS
        } else {
            EffectSpec::Echo {
                seconds: 0.1,
                feedback: None,
                lowpass: None,
            }
        };
        control
            .apply(&Change {
                effect: Some(e),
                ..bus(0)
            })
            .unwrap();
    }
    run(&mut console, 10, &[], |_, _| 0.0);
    let mut freed = 0;
    for _ in 0..10 {
        freed += control.collect_garbage();
        run(&mut console, 1, &[], |_, _| 0.0);
    }
    freed += control.collect_garbage();
    assert_eq!(freed, 40, "каждая смена вернула прежний эффект");
}

#[test]
fn rebuilt_console_keeps_the_state_and_the_old_one_gets_nothing() {
    let (mut console, mut control) = new_console(SR);
    mute_fx_returns(&mut control);
    open(&mut control, 0);
    let preamp = StripUpdate {
        preamp_db: Some(-6.0),
        ..Default::default()
    };
    control
        .apply(&Change {
            strip: Some(preamp),
            ..ch(0)
        })
        .unwrap();
    control
        .apply(&Change {
            rta: Some("i.0".into()),
            ..Default::default()
        })
        .unwrap();
    run(&mut console, 40, &[0], |_, _| 0.5);
    // карту закрыли: прежнего пульта нет, изменения запоминаются, но в очередь не копятся
    drop(console);
    control
        .apply(&Change {
            pan: Some(1.0),
            ..ch(0)
        })
        .unwrap();
    assert_eq!(control.flush(), 0);
    // открыли заново, частота другая: всё на своих местах, ручки доходят обычным ходом
    let mut console = control.rebuild(44_100);
    let (l, r) = run(&mut console, SETTLE, &[0], |_, _| 0.5);
    let want = (0.5 * 10f64.powf(-6.0 / 20.0)) as f32;
    let last = (SETTLE - 1) * QUANTUM;
    assert!(
        l[last..].iter().all(|v| v.abs() < 1e-6),
        "панорама вправо сохранилась"
    );
    assert!((r[last] - want).abs() < 1e-6, "{} против {want}", r[last]);
    assert!(control.rta_frame().is_some(), "точка RTA сохранилась");
    assert!(control.fresh_meters().is_some());
    assert!(control.fresh_meters().is_none(), "новых метров ещё не было");
}

#[test]
fn meters_in_engine_format() {
    let (mut console, mut control) = new_console(SR);
    mute_fx_returns(&mut control);
    open(&mut control, 5);
    control
        .apply(&Change {
            strip: Some(StripUpdate {
                preamp_db: Some(-6.0),
                ..Default::default()
            }),
            ..ch(5)
        })
        .unwrap();
    run(&mut console, 19 * 10, &[5], |_, _| 0.5);
    let m = control.meters();
    assert_eq!(m.inputs.len(), CHANNELS);
    let c = m.inputs[5];
    assert_eq!(c[0], -12.0);
    assert_eq!(c[1], -12.0);
    assert_eq!(c[2], -12.0, "после фейдера 0 дБ");
    assert_eq!(&c[3..5], &[0.0, 0.0]);
    assert_eq!(
        m.inputs[0],
        [-200.0, -200.0, -200.0, 0.0, 0.0, -200.0, -200.0, 0.0]
    );
    // канал в центре идёт в обе стороны как есть
    assert_eq!(m.master[0], -12.0);
    assert_eq!(m.master[2], -12.0);
    assert_eq!(m.fx[0], [-200.0; 4]);
}

#[test]
fn deesser_works_on_its_channel_and_shows_on_the_meter() {
    let (mut console, mut control) = new_console(SR);
    mute_fx_returns(&mut control);
    open(&mut control, 0);
    open(&mut control, 1);
    let hiss = |_: usize, i: usize| 0.5 * (std::f32::consts::TAU * 6000.0 * i as f32 / SR as f32).sin();
    run(&mut console, SETTLE, &[1], hiss);
    let loud = control.meters().inputs[1];
    assert_eq!((loud[1], loud[7]), (-6.0, 0.0), "выключен — провод");
    control
        .apply(&Change {
            strip: Some(StripUpdate {
                deess_on: Some(true),
                deess_hz: Some(9500.0),
                deess_thresh_db: Some(-26.94),
                deess_ratio: Some(2.5),
                ..Default::default()
            }),
            ..ch(1)
        })
        .unwrap();
    run(&mut console, SETTLE, &[1], hiss);
    let m = control.meters();
    // у настоящего Ui24R такой тон становится тише на 6,3 дБ, а середина полосы — на 6,6
    assert_eq!(m.inputs[1][0], -6.0);
    assert!((m.inputs[1][1] + 12.3).abs() < 0.11, "{:?}", m.inputs[1]);
    assert!((m.inputs[1][7] - 0.33).abs() < 0.011, "{:?}", m.inputs[1]);
    assert_eq!(m.inputs[0][7], 0.0);
    // новая карта — новый звуковой пульт с тем же де-эссером
    let mut console = control.rebuild(SR);
    run(&mut console, SETTLE, &[1], hiss);
    assert!((control.meters().inputs[1][1] + 12.3).abs() < 0.11);
}

#[test]
fn rta_reads_the_chosen_point() {
    let (mut console, mut control) = new_console(SR);
    assert!(control.rta_frame().is_none());
    open(&mut control, 0);
    control
        .apply(&Change {
            rta: Some("i.0".into()),
            ..Default::default()
        })
        .unwrap();
    run(&mut console, 64, &[0], |_, i| {
        (2.0 * std::f64::consts::PI * 1000.0 * i as f64 / 48_000.0).sin() as f32
    });
    let f = control.rta_frame().unwrap();
    assert!(f.iter().any(|&v| v > 150));
    control
        .apply(&Change {
            rta: Some(String::new()),
            ..Default::default()
        })
        .unwrap();
    assert!(control.rta_frame().is_none());
}

#[test]
fn bad_changes_are_refused_whole() {
    let (_console, mut control) = new_console(SR);
    let bad = [
        Change {
            ch: Some(24),
            ..Default::default()
        },
        Change {
            ch: Some(0),
            master: Some(1.0),
            ..Default::default()
        },
        Change {
            level: Some(1.0),
            ..ch(0)
        },
        Change {
            send: Some(4),
            level: Some(1.0),
            ..ch(0)
        },
        Change {
            fader: Some(f64::NAN),
            ..ch(0)
        },
        Change {
            fader: Some(-1.0),
            ..ch(0)
        },
        Change {
            rta: Some("x.1".into()),
            ..Default::default()
        },
        Change {
            effect: Some(EffectSpec::Echo {
                seconds: 0.3,
                feedback: Some(2.0),
                lowpass: Some(9_000.0),
            }),
            ..bus(2)
        },
        Change {
            effect: Some(EffectSpec::Hall(SpaceSpec {
                decay: 50.0,
                ..hall(2.4)
            })),
            ..bus(0)
        },
        Change::default(),
    ];
    for c in bad {
        assert!(control.apply(&c).is_err(), "{c:?}");
    }
}

#[test]
fn changes_come_as_json() {
    let c: Change =
        serde_json::from_str(r#"{"ch":3,"strip":{"hpfHz":80,"bands":[{"hz":1000,"q":2,"gainDb":3},null]}}"#)
            .unwrap();
    assert_eq!(c.ch, Some(3));
    assert_eq!(c.strip.unwrap().hpf_hz, Some(80.0));
    // де-эссер канала (0.1.0-beta.9)
    let c: Change = serde_json::from_str(
        r#"{"ch":3,"strip":{"deessOn":true,"deessHz":6300,"deessThreshDb":-26.9,"deessRatio":2.5}}"#,
    )
    .unwrap();
    assert_eq!(
        c.strip,
        Some(StripUpdate {
            deess_on: Some(true),
            deess_hz: Some(6300.0),
            deess_thresh_db: Some(-26.9),
            deess_ratio: Some(2.5),
            ..Default::default()
        })
    );
    let c: Change = serde_json::from_str(
        r#"{"fx":1,"effect":{"kind":"reverb","seconds":1.6,"damp":0.6,"predelay":0.008,"dense":true}}"#,
    )
    .unwrap();
    assert_eq!(
        c.effect,
        Some(EffectSpec::Reverb {
            seconds: 1.6,
            damp: 0.6,
            predelay: 0.008,
            dense: true
        })
    );
    let c: Change = serde_json::from_str(r#"{"fx":0,"effect":{"kind":"echo","seconds":0.375}}"#).unwrap();
    assert_eq!(
        c.effect,
        Some(EffectSpec::Echo {
            seconds: 0.375,
            feedback: None,
            lowpass: None
        })
    );
    assert!(serde_json::from_str::<Change>(r#"{"ch":1,"volume":3}"#).is_err());
    // эффекты с ручками (0.1.0-beta.6)
    let c: Change = serde_json::from_str(
        r#"{"fx":0,"effect":{"kind":"hall","decay":2.4,"lowDecay":3,"highDecay":1.2,"lowpass":12000,"highpass":80,"predelay":0.02}}"#,
    )
    .unwrap();
    assert_eq!(
        c.effect,
        Some(EffectSpec::Hall(SpaceSpec {
            decay: 2.4,
            low_decay: Some(3.0),
            high_decay: 1.2,
            lowpass: 12_000.0,
            highpass: 80.0,
            predelay: 0.02,
            bass: None,
        }))
    );
    // вместо времени на низах — их подъём (0.1.0-beta.8)
    let c: Change = serde_json::from_str(
        r#"{"fx":0,"effect":{"kind":"room","decay":0.8,"highDecay":0.4,"lowpass":96000,"highpass":0,"predelay":0,"bass":-1.5}}"#,
    )
    .unwrap();
    let Some(EffectSpec::Room(room)) = c.effect else {
        panic!("{c:?}")
    };
    assert_eq!((room.bass, room.low_decay), (Some(-1.5), None));
    let c: Change = serde_json::from_str(
        r#"{"fx":2,"effect":{"kind":"echo","seconds":0.5,"feedback":1,"lowpass":15000}}"#,
    )
    .unwrap();
    assert_eq!(
        c.effect,
        Some(EffectSpec::Echo {
            seconds: 0.5,
            feedback: Some(1.0),
            lowpass: Some(15_000.0)
        })
    );
    let c: Change = serde_json::from_str(
        r#"{"fx":2,"effect":{"kind":"chorus","detune":-20,"density":0.5,"lowpass":22050}}"#,
    )
    .unwrap();
    assert_eq!(
        c.effect,
        Some(EffectSpec::Chorus {
            detune: Some(-20.0),
            density: Some(0.5),
            lowpass: Some(22_050.0)
        })
    );
    // у реверба с ручками времена, срезы и предзадержка обязательны, лишних чисел нет
    assert!(serde_json::from_str::<Change>(r#"{"fx":0,"effect":{"kind":"room","decay":1}}"#).is_err());
    assert!(serde_json::from_str::<Change>(
        r#"{"fx":0,"effect":{"kind":"room","decay":1,"lowDecay":1,"highDecay":1,"lowpass":9000,"highpass":20,"predelay":0,"size":2}}"#
    )
    .is_err());
    // прежний дилей и хорус уходят в JSON без новых полей: старое приложение их прочтёт
    let old = serde_json::to_string(&EffectSpec::Echo {
        seconds: 0.375,
        feedback: None,
        lowpass: None,
    })
    .unwrap();
    assert_eq!(old, r#"{"kind":"echo","seconds":0.375}"#);
    assert_eq!(
        serde_json::to_string(&EffectSpec::CHORUS).unwrap(),
        r#"{"kind":"chorus"}"#
    );
}

const HALL: EffectSpec = EffectSpec::Reverb {
    seconds: 2.4,
    damp: 0.45,
    predelay: 0.03,
    dense: false,
};
const PLATE: EffectSpec = EffectSpec::Reverb {
    seconds: 1.6,
    damp: 0.6,
    predelay: 0.008,
    dense: true,
};
const ROOM: EffectSpec = EffectSpec::Reverb {
    seconds: 0.7,
    damp: 0.9,
    predelay: 0.012,
    dense: false,
};

/// Канал 3 заглушён и шлёт до фейдера в шину 0 с эффектом `spec`; слышна только шина 0.
fn fx_setup(spec: EffectSpec, bus_pan: f64) -> (Console, ConsoleControl) {
    let (console, mut control) = new_console(SR);
    mute_fx_returns(&mut control);
    control
        .apply(&Change {
            effect: Some(spec),
            fader: Some(1.0),
            mute: Some(false),
            pan: Some(bus_pan),
            ..bus(0)
        })
        .unwrap();
    control
        .apply(&Change {
            fader: Some(1.0),
            mute: Some(true),
            ..ch(3)
        })
        .unwrap();
    control
        .apply(&Change {
            send: Some(0),
            level: Some(1.0),
            post: Some(false),
            ..ch(3)
        })
        .unwrap();
    (console, control)
}

fn noise(_: usize, i: usize) -> f32 {
    (((i * 7919 + 13) % 1000) as f32 / 1000.0 - 0.5) * 0.5
}

fn hush(_: usize, _: usize) -> f32 {
    0.0
}

fn change(control: &mut ConsoleControl, spec: EffectSpec) {
    control
        .apply(&Change {
            effect: Some(spec),
            ..bus(0)
        })
        .unwrap();
}

#[test]
fn effect_change_lets_the_old_tail_ring_out() {
    // хвост прежнего эффекта звучит так же, как звучал бы без смены: и такого же вида (реверб →
    // реверб), и другого (реверб → дилей, дилей → хорус)
    for (from, to) in [
        (HALL, PLATE),
        (
            HALL,
            EffectSpec::Echo {
                seconds: 0.1,
                feedback: None,
                lowpass: None,
            },
        ),
        (
            EffectSpec::Echo {
                seconds: 0.25,
                feedback: None,
                lowpass: None,
            },
            EffectSpec::CHORUS,
        ),
    ] {
        let (mut a, _ca) = fx_setup(from, 0.5);
        let (mut b, mut cb) = fx_setup(from, 0.5);
        run(&mut a, 120, &[3], noise);
        run(&mut b, 120, &[3], noise);
        run(&mut a, 4, &[3], hush);
        run(&mut b, 4, &[3], hush);
        change(&mut cb, to);
        let (al, ar) = run(&mut a, 1000, &[3], hush);
        let (bl, br) = run(&mut b, 1000, &[3], hush);
        let peak = al.iter().fold(0.0f32, |m, v| m.max(v.abs()));
        assert!(peak > 0.01, "{from:?}: хвост есть ({peak})");
        // кадр в кадр, пока хвост не стал тише −120 дБFS; дальше прежний эффект уже не считается
        if let Some(i) = (0..al.len()).find(|&i| al[i] != bl[i] || ar[i] != br[i]) {
            let tiny = |y: &[f32]| y[i..].iter().all(|v| v.abs() <= 1e-6);
            assert!(
                tiny(&al) && tiny(&ar) && tiny(&bl) && tiny(&br),
                "{from:?} → {to:?}: кадр {i}: {} {} против {} {}",
                al[i],
                ar[i],
                bl[i],
                br[i]
            );
        }
        // хвост кончился: прежний эффект вернулся управляющему потоку (и эффект по умолчанию, если
        // его заменили; зал — он и есть)
        run(&mut b, 800, &[3], hush);
        let default = (from != EffectSpec::DEFAULT) as usize;
        assert_eq!(cb.collect_garbage(), 1 + default, "{from:?}");
    }
}

#[test]
fn third_change_fades_the_oldest_tail_in_20_ms() {
    // A: зал → пластина посреди звука; B: то же и потом комната; G: зал без звука → пластина.
    // Тогда хвост зала — A − G, и в B он уходит за 20 мс по плавной ступеньке, а хвост пластины
    // звучит дальше как был.
    let (mut a, mut ca) = fx_setup(HALL, 0.0);
    let (mut b, mut cb) = fx_setup(HALL, 0.0);
    let (mut g, mut cg) = fx_setup(HALL, 0.0);
    run(&mut a, 56, &[3], noise);
    run(&mut b, 56, &[3], noise);
    run(&mut g, 56, &[3], hush);
    for c in [&mut ca, &mut cb, &mut cg] {
        change(c, PLATE);
    }
    for phase in [(56, noise as fn(usize, usize) -> f32), (20, hush)] {
        let (al, _) = run(&mut a, phase.0, &[3], phase.1);
        let (bl, _) = run(&mut b, phase.0, &[3], phase.1);
        run(&mut g, phase.0, &[3], phase.1);
        assert_eq!(al, bl);
    }
    change(&mut cb, ROOM);
    let (al, ar) = run(&mut a, 40, &[3], hush);
    let (bl, br) = run(&mut b, 40, &[3], hush);
    let (gl, gr) = run(&mut g, 40, &[3], hush);
    let fade = (0.02 * SR as f64) as usize;
    let mut hall_gone = 0.0f32;
    for n in 0..al.len() {
        let p = (n as f64 / fade as f64).min(1.0);
        let keep = (1.0 - p * p * (3.0 - 2.0 * p)) as f32;
        for (x, y, z) in [(al[n], bl[n], gl[n]), (ar[n], br[n], gr[n])] {
            let want = z + (x - z) * keep;
            assert!((y - want).abs() < 1e-5, "кадр {n}: {y} против {want}");
            if n >= fade {
                hall_gone = hall_gone.max((x - z).abs());
            }
        }
    }
    assert!(hall_gone > 1e-3, "хвост зала ещё звучал бы ({hall_gone})");
    // зал (он же эффект по умолчанию) ушёл и вернулся управляющему потоку; у A он ещё звучит, у G
    // молчал и вернулся сразу
    assert_eq!(HALL, EffectSpec::DEFAULT);
    assert_eq!(cb.collect_garbage(), 1);
    assert_eq!(ca.collect_garbage(), 0);
    assert_eq!(cg.collect_garbage(), 1);
}

#[test]
fn quick_changes_with_sound_wait_for_room_and_all_come_back() {
    let (mut console, mut control) = fx_setup(HALL, 0.0);
    run(&mut console, 4, &[3], noise);
    let cycle = [
        EffectSpec::CHORUS,
        EffectSpec::Echo {
            seconds: 0.1,
            feedback: None,
            lowpass: None,
        },
        PLATE,
    ];
    let mut freed = 0;
    let mut loudest = 0.0f32;
    for i in 0..12 {
        change(&mut control, cycle[i % 3]);
        let (l, r) = run(&mut console, 2, &[3], noise);
        loudest = l.iter().chain(&r).fold(loudest, |m, v| m.max(v.abs()));
        freed += control.collect_garbage();
    }
    for _ in 0..150 {
        let (l, r) = run(&mut console, 10, &[3], hush);
        loudest = l.iter().chain(&r).fold(loudest, |m, v| m.max(v.abs()));
        freed += control.collect_garbage();
    }
    assert!(loudest.is_finite() && loudest < 4.0, "{loudest}");
    assert_eq!(freed, 12, "каждая смена вернула прежний эффект");
}

fn hall(decay: f64) -> SpaceSpec {
    SpaceSpec {
        decay,
        high_decay: decay,
        lowpass: 22_050.0,
        highpass: 20.0,
        predelay: 0.02,
        bass: Some(0.0),
        low_decay: None,
    }
}

#[test]
fn knobs_of_the_same_effect_turn_it_without_a_new_one() {
    // зал 2,4 с; ручки времени, верхов, низов, LPF и предзадержки крутятся на ходу: новый эффект не
    // строится, прежний не уходит в мусор, а звук меняется
    let (mut a, mut ca) = fx_setup(EffectSpec::Hall(hall(2.4)), 0.0);
    let (mut b, mut cb) = fx_setup(EffectSpec::Hall(hall(2.4)), 0.0);
    run(&mut a, 60, &[3], noise);
    run(&mut b, 60, &[3], noise);
    assert_eq!(ca.collect_garbage(), 1, "эффект по умолчанию ушёл");
    assert_eq!(cb.collect_garbage(), 1);
    change(
        &mut cb,
        EffectSpec::Hall(SpaceSpec {
            decay: 0.4,
            high_decay: 0.3,
            lowpass: 6_000.0,
            predelay: 0.05,
            bass: Some(3.0),
            ..hall(0.4)
        }),
    );
    let (al, _) = run(&mut a, 200, &[3], noise);
    let (bl, _) = run(&mut b, 200, &[3], noise);
    assert_eq!(cb.collect_garbage(), 0, "ручки не строят новый эффект");
    assert!(al != bl, "ручки слышны");
    // а комната — это уже другой эффект: прежний зал доигрывает и уходит
    change(&mut cb, EffectSpec::Room(hall(0.4)));
    for _ in 0..20 {
        run(&mut b, 100, &[3], hush);
    }
    assert_eq!(cb.collect_garbage(), 1, "прежний зал вернулся после хвоста");
}

#[test]
fn held_echo_leaves_at_once_when_the_effect_changes() {
    // дилей держит повторы (обратная связь 1); смена эффекта: удержанный звук уходит за 20 мс, а
    // не звучит вечно рядом с новым
    let held = EffectSpec::Echo {
        seconds: 0.1,
        feedback: Some(1.0),
        lowpass: Some(20_000.0),
    };
    let open = EffectSpec::Echo {
        seconds: 0.1,
        feedback: Some(0.5),
        lowpass: Some(20_000.0),
    };
    let (mut console, mut control) = fx_setup(open, 0.0);
    run(&mut console, 20, &[3], noise);
    change(&mut control, held);
    let (l, _) = run(&mut console, 400, &[3], hush);
    let tail = &l[l.len() - 4800..];
    assert!(tail.iter().any(|v| v.abs() > 1e-3), "повторы держатся");
    change(&mut control, EffectSpec::CHORUS);
    run(&mut console, 10, &[3], hush);
    let (l, r) = run(&mut console, 10, &[3], hush);
    assert!(
        l.iter().chain(&r).all(|&v| v == 0.0),
        "через 20 мс удержанного звука нет"
    );
    // дефолтный зал, когда его заменил дилей, и сам дилей вернулись управляющему потоку
    assert_eq!(control.collect_garbage(), 2);
}

/// Синус `hz` амплитуды `amp` на канал 0, полный такт `quanta` раз; уровень правой стороны мастера
/// по второй половине, дБ к тому, что дал бы мастер без обработки.
fn master_level(control: &mut ConsoleControl, console: &mut Console, hz: f64, amp: f64) -> f64 {
    // по 4 окна метров за раз: очередь метров на 8 кадров, лишние звуковой поток не кладёт
    let mut r = Vec::new();
    for part in 0..5 {
        let offset = part * 76 * QUANTUM;
        let (_, piece) = run(console, 76, &[0], |_, i| {
            (amp * (2.0 * std::f64::consts::PI * hz * (i + offset) as f64 / 48_000.0).sin()) as f32
        });
        r.extend(piece);
        control.meter_frame();
    }
    let half = r.len() / 2;
    let peak = r[half..].iter().fold(0.0f64, |a, &v| a.max(v.abs() as f64));
    20.0 * (peak / amp).log10()
}

#[test]
fn master_strip_eq_and_compressor_from_json() {
    let (mut console, mut control) = new_console(SR);
    mute_fx_returns(&mut control);
    open(&mut control, 0);
    let mut geq = vec![0.0; mixpilot_console::GEQ_BANDS];
    geq[17] = -9.0; // 1 кГц
    let change: Change = serde_json::from_value(serde_json::json!({
        "masterStrip": {
            "eqOn": true,
            "geq": [geq, geq],
            "hpfHz": [0, 0],
            "lpfHz": [0, 0],
            "compOn": false,
            "compLinked": true,
            "comp": [
                { "threshDb": -20, "ratio": 4, "attackMs": 5, "releaseMs": 100, "outGainDb": 0, "softKnee": false },
                { "threshDb": -20, "ratio": 4, "attackMs": 5, "releaseMs": 100, "outGainDb": 0, "softKnee": false }
            ]
        }
    }))
    .unwrap();
    control.apply(&change).unwrap();
    let cut = master_level(&mut control, &mut console, 1000.0, 0.25);
    assert!((cut + 9.0).abs() < 0.3, "полоса 1 кГц −9 дБ: {cut}");
    let other = master_level(&mut control, &mut console, 250.0, 0.25);
    assert!(other.abs() < 0.3, "250 Гц не тронут: {other}");
    // компрессор: синус −6 дБFS впятеро выше порога −20, множитель сжатия 1/4 + 3/4 : 5 — это
    // −8 дБ; между пиками синуса компрессор чуть отпускает
    control
        .apply(&serde_json::from_value(serde_json::json!({ "masterStrip": { "compOn": true } })).unwrap())
        .unwrap();
    let squeezed = master_level(&mut control, &mut console, 250.0, 0.5);
    assert!((squeezed + 7.8).abs() < 0.3, "{squeezed}");
    let m = control.meters();
    assert!(
        (m.master[4] - 7.9 / 20.0).abs() < 0.02,
        "сжатие мастера в метрах: {:?}",
        m.master
    );
    // выключили EQ и компрессор: мастер снова как без обработки
    control
        .apply(
            &serde_json::from_value(serde_json::json!({ "masterStrip": { "eqOn": false, "compOn": false } }))
                .unwrap(),
        )
        .unwrap();
    let plain = master_level(&mut control, &mut console, 1000.0, 0.25);
    assert!(plain.abs() < 0.05, "{plain}");
}

#[test]
fn master_strip_survives_a_new_card_and_bad_changes_are_refused() {
    let (_console, mut control) = new_console(SR);
    let mut geq = vec![0.0; mixpilot_console::GEQ_BANDS];
    geq[17] = 12.0;
    control
        .apply(&serde_json::from_value(serde_json::json!({ "masterStrip": { "geq": [geq, geq] } })).unwrap())
        .unwrap();
    // новая карта (другая частота): мастер звучит так же
    let mut console = control.rebuild(44_100);
    open(&mut control, 0);
    mute_fx_returns(&mut control);
    let quanta = 345;
    let (_, r) = run(&mut console, quanta, &[0], |_, i| {
        (0.25 * (2.0 * std::f64::consts::PI * 1000.0 * i as f64 / 44_100.0).sin()) as f32
    });
    let half = r.len() / 2;
    let peak = r[half..].iter().fold(0.0f64, |a, &v| a.max(v.abs() as f64));
    let gain = 20.0 * (peak / 0.25).log10();
    assert!((gain - 12.0).abs() < 0.3, "{gain}");
    // плохие: не 31 полоса, мастер вместе с каналом, неизвестное поле
    assert!(control
        .apply(
            &serde_json::from_value(serde_json::json!({ "masterStrip": { "geq": [[1, 2], [3]] } })).unwrap()
        )
        .is_err());
    assert!(control
        .apply(
            &serde_json::from_value(serde_json::json!({ "ch": 0, "masterStrip": { "eqOn": true } })).unwrap()
        )
        .is_err());
    assert!(
        serde_json::from_value::<Change>(serde_json::json!({ "masterStrip": { "geqOn": true } })).is_err()
    );
}
