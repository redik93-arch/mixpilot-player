//! Пульт целиком: каналы, посылы, шины эффектов, соло, мастер, метры, RTA.

use mixpilot_console::{
    new_console, Change, Console, ConsoleControl, EffectSpec, StripUpdate, CHANNELS, QUANTUM,
};

const SR: u32 = 48_000;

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
fn unity_channel_center_pan_reaches_master_at_minus_3_db() {
    let (mut console, mut control) = new_console(SR);
    open(&mut control, 0);
    mute_fx_returns(&mut control);
    // переход фейдера: 100 мс, потом ровно 1
    let (l, r) = run(&mut console, 60, &[0], |_, i| ((i % 100) as f32 / 100.0) - 0.5);
    let g = std::f64::consts::FRAC_PI_4.cos();
    for i in 4800..60 * QUANTUM {
        let x = ((i % 100) as f32 / 100.0) - 0.5;
        let want = (x as f64 * g) as f32;
        assert_eq!(l[i], want, "кадр {i}");
        assert_eq!(r[i], (x as f64 * std::f64::consts::FRAC_PI_4.sin()) as f32);
    }
    assert!(l[10].abs() < l[4810].abs(), "фейдер поднимался плавно");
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
    let (l, r) = run(&mut console, 80, &[0, 1], |_, _| 0.25);
    assert!(
        l[5000..].iter().all(|v| v.abs() < 1e-7),
        "левый канал заглушён соло правого"
    );
    assert!(r[5000..].iter().all(|&v| v == 0.25));
    control
        .apply(&Change {
            solo: Some(false),
            ..ch(1)
        })
        .unwrap();
    let (l, _) = run(&mut console, 80, &[0, 1], |_, _| 0.25);
    assert_eq!(l[QUANTUM * 79], 0.25);
}

#[test]
fn post_send_feeds_the_echo_and_its_return_reaches_master() {
    let (mut console, mut control) = new_console(SR);
    mute_fx_returns(&mut control);
    control
        .apply(&Change {
            effect: Some(EffectSpec::Echo { seconds: 0.1 }),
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
    assert!(l[echo] > 0.0 && l[echo] == r[echo], "дилей моно, в центре");
    // посыл после фейдера при заглушённом канале молчит
    let (mut console, mut control) = new_console(SR);
    mute_fx_returns(&mut control);
    control
        .apply(&Change {
            effect: Some(EffectSpec::Echo { seconds: 0.1 }),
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
fn switching_the_effect_returns_the_old_one_to_the_control_thread() {
    let (mut console, mut control) = new_console(SR);
    control
        .apply(&Change {
            effect: Some(EffectSpec::Chorus),
            ..bus(0)
        })
        .unwrap();
    // тот же эффект ещё раз — ничего не строится
    control
        .apply(&Change {
            effect: Some(EffectSpec::Chorus),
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
            EffectSpec::Chorus
        } else {
            EffectSpec::Echo { seconds: 0.1 }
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
    let (l, r) = run(&mut console, 80, &[0], |_, _| 0.5);
    let want = (0.5 * 10f64.powf(-6.0 / 20.0)) as f32;
    let last = 79 * QUANTUM;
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
    run(&mut console, 19 * 4, &[5], |_, _| 0.5);
    let m = control.meters();
    assert_eq!(m.inputs.len(), CHANNELS);
    let c = m.inputs[5];
    assert_eq!(c[0], -12.0);
    assert_eq!(c[1], -12.0);
    assert_eq!(c[2], -12.0, "после фейдера 0 дБ");
    assert_eq!(&c[3..5], &[0.0, 0.0]);
    assert_eq!(m.inputs[0], [-200.0, -200.0, -200.0, 0.0, 0.0, -200.0, -200.0]);
    // мастер: центр −3 дБ от −12
    assert_eq!(m.master[0], -15.0);
    assert_eq!(m.master[2], -15.0);
    assert_eq!(m.fx[0], [-200.0; 4]);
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
    assert_eq!(c.effect, Some(EffectSpec::Echo { seconds: 0.375 }));
    assert!(serde_json::from_str::<Change>(r#"{"ch":1,"volume":3}"#).is_err());
}
