//! Модель на учебном зале (придуманном, см. `pack::example`): исправный комплект звучит чисто, squelch и
//! pilot, чувствительность и выход, поломки площадки, интермодуляция и «тест выключением», сканирование и
//! настройка «из коробки», правки с экрана, карта приёма, проверка настройки и формат набора площадок.

use std::collections::HashMap;

use mixpilot_rf::catalog::rx_model;
use mixpilot_rf::coverage::{coverage, level_zone};
use mixpilot_rf::edit::{cable_length_m, cable_of, patch_antenna, set_cable};
use mixpilot_rf::g3::{g3_banks, preset_freq, preset_label, scan_banks, sync_tx};
use mixpilot_rf::model::{
    chain_budget, evaluate, tx_power_dbm, Ab, AudioState, ChainEl, InterfKind, MuteMode, MuteWhy, Scene,
    SimResult, CNR, RX_WINDOW,
};
use mixpilot_rf::pack::{check_scene, example, example_scene, example_venue, factory_scene, Pack, Start};
use mixpilot_rf::practice::{practice, TaskStatus};
use mixpilot_rf::units::{dbm_to_dbuv, fspl_db};
use mixpilot_rf::venue::{Pt, Pt3};

fn near(a: f64, b: f64, tol: f64) -> bool {
    (a - b).abs() <= tol
}
fn ready() -> Scene {
    example().fresh(Start::Ready, "example").unwrap()
}
fn ev(s: &Scene) -> SimResult {
    evaluate(s, 0.0, None)
}
fn cable(model: &str, length_m: f64) -> ChainEl {
    ChainEl::Cable {
        model: model.into(),
        length_m,
    }
}

#[test]
fn chain_budget_like_the_slide() {
    let mut s = ready();
    s.receivers[0].feeds.a.chain = vec![cable("rg213", 25.0), ChainEl::Splitter { id: "sp".into() }];
    let em = rx_model("em500");
    let b = chain_budget(&s, &s.receivers[0].feeds.a, 600.0, 0.0, em);
    let level = 10.0 - fspl_db(30.0, 600.0) + 6.0 + b.gain_db;
    assert!(
        near(level, -47.0, 1.0),
        "+10 dBm, 30 м, антенна +6, RG-213 25 м, активный сплиттер: {level}"
    );
    let mut p = s.clone();
    p.splitters[0].model = "p4".into();
    p.receivers[0].feeds.a.chain = vec![cable("rg58", 30.0), ChainEl::Splitter { id: "sp".into() }];
    let bp = chain_budget(&p, &p.receivers[0].feeds.a, 600.0, 0.0, em);
    assert!(
        near(bp.gain_db, -22.6, 0.2) && bp.nf_db > b.nf_db + 15.0,
        "делитель на 4 и RG-58: {} / {}",
        bp.gain_db,
        bp.nf_db
    );
    let att = chain_budget(&s, &s.receivers[0].feeds.a, 600.0, 10.0, em);
    assert!(near(att.gain_db, b.gain_db - 10.0, 1e-9));
    let mut a = s.clone();
    a.antennas[0].model = "lpda-a".into();
    a.antennas[0].active_gain_db = Some(6.0);
    let on = chain_budget(&a, &a.receivers[0].feeds.a, 600.0, 0.0, em);
    a.splitters[0].bias_on = false;
    let off = chain_budget(&a, &a.receivers[0].feeds.a, 600.0, 0.0, em);
    assert!(
        on.powered == Some(true) && near(on.gain_db, b.gain_db + 6.0, 1e-9),
        "активная антенна с питанием: +6 дБ"
    );
    assert!(
        off.powered == Some(false) && off.gain_db < b.gain_db - 10.0,
        "без питания почти не работает"
    );
    let tx = &s.txs[0];
    assert_eq!(
        tx_power_dbm(&mixpilot_rf::model::TxState {
            battery: 0.05,
            ..tx.clone()
        }),
        4.0,
        "на севшей батарее −6 дБ"
    );
    assert_eq!(
        tx_power_dbm(&mixpilot_rf::model::TxState {
            on: false,
            ..tx.clone()
        }),
        f64::NEG_INFINITY
    );
}

#[test]
fn ready_set_sounds_clean() {
    let base = ready();
    let r = ev(&base).receivers;
    for (i, x) in r.iter().enumerate() {
        assert_eq!(
            x.tx.as_deref(),
            Some(base.txs[i].id.as_str()),
            "база слышит свой передатчик"
        );
        assert!(
            x.rf_dbm <= RX_WINDOW.hi && x.rf_dbm >= RX_WINDOW.lo,
            "в окне −20…−60: {}",
            x.rf_dbm
        );
        assert!(
            x.cnr_db >= CNR.clean && x.audio == AudioState::Clean && !x.overload,
            "чисто: C/N {}",
            x.cnr_db
        );
        assert!(
            x.noise_dbm < -80.0 && x.noise_dbm > -95.0,
            "шум площадки {}",
            x.noise_dbm
        );
        let m = x.modulation_db.unwrap();
        assert!((-6.0..=-1.0).contains(&m) && !x.peak, "пики {m}");
        let c = x.console_dbfs.unwrap();
        assert!((-18.0..=-6.0).contains(&c), "на пульте {c}");
        assert_eq!(x.tx_battery, Some(1.0), "pilot: база видит батарею");
    }
    assert_eq!(
        format!("{:?}", ev(&base).receivers),
        format!("{r:?}"),
        "расчёт детерминированный"
    );

    // ходим по сцене: диверсити держит уровень, одна антенна проваливается глубже
    let mut s = base.clone();
    let (mut min_sel, mut min_a) = (0.0f64, 0.0f64);
    let mut x = 2.5;
    while x <= 13.5 {
        for y in [1.0, 3.0, 4.5] {
            s.performers[2].pos = Pt { x, y };
            let q = &ev(&s).receivers[2];
            min_sel = min_sel.min(q.rf_dbm);
            min_a = min_a.min(q.a.wanted_dbm);
        }
        x += 0.5;
    }
    assert!(
        min_sel > -50.0 && min_a < min_sel,
        "диверсити {min_sel}, только A {min_a}"
    );
}

#[test]
fn squelch_and_pilot() {
    let base = ready();
    let sq = base.receivers[0].squelch_dbuv.unwrap();
    let mut s = base.clone();
    s.txs[0].on = false;
    s.receivers[0].pilot = false;
    let r = &ev(&s).receivers[0];
    assert!(
        r.audio == AudioState::Muted && r.mute == Some(MuteWhy::Squelch) && dbm_to_dbuv(r.input_dbm) < sq
    );
    s.receivers[0].squelch_dbuv = Some(9.0);
    assert_eq!(
        ev(&s).receivers[0].audio,
        AudioState::Hiss,
        "squelch ниже шума — шипит без передатчика"
    );
    s.receivers[0].squelch_dbuv = None;
    assert_eq!(
        ev(&s).receivers[0].audio,
        AudioState::Hiss,
        "squelch выключен — тоже"
    );

    let mut p = base.clone();
    p.txs[0].on = false;
    p.receivers[0].squelch_dbuv = None;
    assert_eq!(
        ev(&p).receivers[0].mute,
        Some(MuteWhy::Pilot),
        "pilot на базе: без своего передатчика молчит"
    );
    let mut np = base.clone();
    np.txs[1].pilot = false;
    let rp = &ev(&np).receivers[1];
    assert!(rp.rf_dbm > -60.0 && rp.mute == Some(MuteWhy::Pilot) && rp.audio == AudioState::Muted);

    // гистерезис: открытый squelch закрывается на 2 дБ ниже порога
    let mut h = base.clone();
    h.receivers[0].pilot = false;
    let lvl = dbm_to_dbuv(ev(&h).receivers[0].input_dbm);
    h.receivers[0].squelch_dbuv = Some(lvl + 1.0);
    assert!(!ev(&h).receivers[0].squelch_open);
    let prev = HashMap::from([(h.receivers[0].id.clone(), true)]);
    assert!(evaluate(&h, 0.0, Some(&prev)).receivers[0].squelch_open);

    // высокий squelch — меньше дальность
    let mut far = base.clone();
    far.performers[0].pos = Pt { x: 2.5, y: 1.0 };
    far.performers[0].facing_deg = -90.0;
    let rf = dbm_to_dbuv(ev(&far).receivers[0].input_dbm);
    far.receivers[0].squelch_dbuv = Some(rf.ceil() + 1.0);
    assert_eq!(
        ev(&far).receivers[0].mute,
        Some(MuteWhy::Squelch),
        "в углу {rf} dBµV"
    );

    let mut fq = base.clone();
    fq.txs[2].freq_mhz += 1.0;
    let r = &ev(&fq).receivers[2];
    assert!(
        r.tx.is_none() && r.audio == AudioState::Muted,
        "частота не совпадает — база не слышит"
    );
}

#[test]
fn sensitivity_and_output() {
    let base = ready();
    let b0 = &ev(&base).receivers[0];
    let mut s = base.clone();
    s.txs[0].sensitivity_db = 0.0;
    let r = &ev(&s).receivers[0];
    assert!(
        r.peak && r.modulation_db.unwrap() > 20.0,
        "чувствительность 0 дБ у громкого — PEAK"
    );
    s.txs[0].sensitivity_db = base.txs[0].sensitivity_db;
    s.receivers[0].af_out_db += 6.0;
    let r2 = &ev(&s).receivers[0];
    assert!(near(r2.out_dbu.unwrap() - b0.out_dbu.unwrap(), 6.0, 1e-9));
    assert!(near(
        r2.console_dbfs.unwrap() - b0.console_dbfs.unwrap(),
        6.0,
        1e-9
    ));
    assert!(
        near(24.0 + rx_model("em500").xlr_at_peak_dbu, 18.0, 1e-9),
        "XLR: AF Out +24 — +18 dBu"
    );

    let mut m = base.clone();
    m.txs[0].mute_mode = MuteMode::Af;
    m.txs[0].mute_switch = true;
    let r = &ev(&m).receivers[0];
    assert!(
        r.audio == AudioState::Silent && r.mute == Some(MuteWhy::TxMute) && r.rf_dbm > -60.0,
        "MUTE AF: несущая есть"
    );
    m.txs[0].mute_mode = MuteMode::Rf;
    let r = &ev(&m).receivers[0];
    assert!(
        !r.rf_dbm.is_finite() && r.audio == AudioState::Muted,
        "MUTE RF: несущей нет"
    );
    m.txs[0].mute_mode = MuteMode::Off;
    assert_eq!(
        ev(&m).receivers[0].audio,
        AudioState::Clean,
        "MUTE Disabled ничего не делает"
    );
}

#[test]
fn venue_troubles() {
    let base = ready();
    let b0 = ev(&base).receivers[0].clone();
    // ТВК 44 (654–662 МГц) в учебном городе занят телевидением
    let mut tv = base.clone();
    tv.receivers[0].freq_mhz = 658.0;
    tv.txs[0].freq_mhz = 658.0;
    let rt = &ev(&tv).receivers[0];
    assert!(
        rt.noise_dbm > b0.noise_dbm + 15.0 && rt.cnr_db < b0.cnr_db - 15.0,
        "шум {} C/N {}",
        rt.noise_dbm,
        rt.cnr_db
    );
    tv.txs[0].on = false;
    tv.receivers[0].pilot = false;
    tv.receivers[0].squelch_dbuv = Some(rx_model("em500").squelch_dbuv.max);
    assert_eq!(
        ev(&tv).receivers[0].audio,
        AudioState::Hiss,
        "squelch на максимуме не закрывает телевизор"
    );

    // всенаправленная антенна у диммеров ловит их шум
    let mut dim = base.clone();
    dim.antennas[0].model = "omni".into();
    dim.antennas[0].pos = Pt3 {
        x: 1.6,
        y: 1.5,
        z: 1.2,
    };
    let (na, nb) = (ev(&dim).receivers[0].a.noise_dbm, b0.a.noise_dbm);
    assert!(na > nb + 10.0, "шум у диммеров {na} против {nb}");

    // антенна B закрыта — диверсити берёт A
    let mut enc = base.clone();
    enc.antennas[1].enclosed_db = 30.0;
    assert!(ev(&enc)
        .receivers
        .iter()
        .all(|x| x.selected == Ab::A && x.audio == AudioState::Clean));

    // пассивный делитель и 30 м тонкого кабеля
    let mut pas = base.clone();
    pas.splitters[0].model = "p4".into();
    for r in &mut pas.receivers {
        r.feeds.a.chain[0] = cable("rg58", 30.0);
        r.feeds.b.as_mut().unwrap().chain[0] = cable("rg58", 30.0);
    }
    let (rb, rp) = (ev(&base).receivers, ev(&pas).receivers);
    for (x, b) in rp.iter().zip(&rb) {
        assert!(
            x.rf_dbm < b.rf_dbm - 15.0 && x.rf_dbm < -50.0,
            "уровень упал: {} → {}",
            b.rf_dbm,
            x.rf_dbm
        );
    }

    // стойку опустили, певец подошёл вплотную на 30 мВт — перегруз входа
    let mut ov = base.clone();
    ov.antennas[0].pos.z = 1.5;
    ov.performers[0].pos = Pt { x: 3.1, y: 6.2 };
    ov.txs[0].power_mw = 30.0;
    assert!(
        ev(&ov).receivers.iter().any(|x| x.overload),
        "{}",
        ev(&ov).receivers[0].a.strongest_dbm
    );
}

#[test]
fn intermodulation_and_switch_off_test() {
    let base = ready();
    let target = base.txs[0].freq_mhz;
    let banks = g3_banks();
    let mut pair = None;
    'find: for &a in banks.iter().flatten() {
        for &b in banks[1..].iter().flatten() {
            if a != b && a != target && (2.0 * a - b - target).abs() < 0.05 {
                pair = Some((a, b));
                break 'find;
            }
        }
    }
    let (a, b) = pair.expect("смешали группы: продукт пары падает на частоту первого");
    let mut s = base.clone();
    s.txs[1].freq_mhz = a;
    s.receivers[1].freq_mhz = a;
    s.txs[2].freq_mhz = b;
    s.receivers[2].freq_mhz = b;
    s.performers[1].pos = Pt { x: 8.0, y: 3.0 };
    s.performers[2].pos = Pt { x: 8.4, y: 3.0 };
    s.txs[1].power_mw = 50.0;
    s.txs[2].power_mw = 50.0;
    assert!(
        ev(&s).receivers[0]
            .interferers
            .iter()
            .any(|i| i.kind == InterfKind::ImTx),
        "продукт виден на базе"
    );
    let mut off = s.clone();
    off.txs[0].on = false;
    off.receivers[0].pilot = false;
    let ro = ev(&off).receivers[0].clone();
    assert!(
        ro.input_dbm > ro.noise_dbm + 10.0 && ro.audio == AudioState::Interference,
        "тест выключением"
    );
    let mut apart = off.clone();
    apart.performers[2].pos = Pt { x: 12.0, y: 4.5 };
    apart.txs[1].power_mw = 10.0;
    apart.txs[2].power_mw = 10.0;
    let ra = &ev(&apart).receivers[0];
    assert!(
        ra.interf_dbm < ro.interf_dbm - 20.0,
        "развели и убавили: {} → {}",
        ro.interf_dbm,
        ra.interf_dbm
    );

    let mut quiet = base.clone();
    quiet.txs.iter_mut().for_each(|t| t.on = false);
    quiet.receivers.iter_mut().for_each(|r| r.pilot = false);
    assert!(ev(&quiet)
        .receivers
        .iter()
        .all(|x| x.audio == AudioState::Muted && x.interferers.is_empty()));
}

#[test]
fn scanning_and_setup_from_the_box() {
    let base = ready();
    let mut s = base.clone();
    s.txs.iter_mut().for_each(|t| t.on = false);
    let sc = scan_banks(&s, "rx-one", 0.0).unwrap();
    let busy_f: Vec<f64> = sc
        .busy
        .iter()
        .map(|k| {
            let (b, c) = k.split_once('.').unwrap();
            preset_freq(
                mixpilot_rf::model::Preset {
                    bank: b.parse().unwrap(),
                    ch: c.parse().unwrap(),
                },
                None,
            )
            .unwrap()
        })
        .collect();
    let in_tv = |f: f64| (654.0..662.0).contains(&f);
    assert!(
        !busy_f.is_empty() && busy_f.iter().all(|&f| in_tv(f)),
        "заняты только ячейки в ТВК 44: {busy_f:?}"
    );
    let all: Vec<f64> = g3_banks().iter().flatten().copied().collect();
    assert_eq!(
        all.iter().filter(|&&f| !in_tv(f)).count(),
        all.len() - busy_f.len(),
        "вне ТВ-канала всё свободно"
    );
    s.receivers[0].squelch_dbuv = Some(5.0);
    assert!(
        scan_banks(&s, "rx-one", 0.0)
            .unwrap()
            .free
            .iter()
            .all(|f| f.is_empty()),
        "squelch ниже шума — свободных нет"
    );
    let sc2 = scan_banks(&base, "rx-one", 0.0).unwrap();
    assert!(
        ["1.1", "1.2", "1.3", "1.4"]
            .iter()
            .all(|k| sc2.busy.iter().any(|b| b == k)),
        "свои передатчики заняты"
    );

    // из коробки: все на 1.01 — каждая база слышит смесь
    let mut f = factory_scene(&base);
    let rf0 = ev(&f).receivers;
    assert!(rf0
        .iter()
        .all(|x| x.interferers.iter().any(|i| i.kind == InterfKind::Cochannel)));
    assert!(rf0.iter().any(|x| x.audio == AudioState::Interference));
    // по инструкции: squelch выше шума, передатчики выключить, Scan, Current List по порядку, Sync, включить
    for r in &mut f.receivers {
        r.squelch_dbuv = Some(21.0);
        r.pilot = true;
    }
    f.txs.iter_mut().for_each(|t| t.on = false);
    let id0 = f.receivers[0].id.clone();
    let list = scan_banks(&f, &id0, 0.0).unwrap();
    let bank = list.best;
    let best = &list.free[bank as usize - 1];
    assert!(
        list.free.iter().all(|x| x.len() <= best.len()),
        "Scan выбирает группу, где свободных больше всего"
    );
    for ((r, t), &ch) in f.receivers.iter_mut().zip(f.txs.iter_mut()).zip(best) {
        r.preset = Some(mixpilot_rf::model::Preset { bank, ch });
        r.freq_mhz = preset_freq(r.preset.unwrap(), None).unwrap();
        r.busy = Some(list.busy.clone());
        *t = mixpilot_rf::model::TxState {
            on: true,
            ..sync_tx(r, t)
        };
    }
    for (t, r) in f.txs.iter().zip(&f.receivers) {
        assert!(
            t.freq_mhz == r.freq_mhz && preset_label(t.preset) == preset_label(r.preset) && t.pilot,
            "Sync переносит"
        );
    }
    let rf1 = ev(&f).receivers;
    for (i, x) in rf1.iter().enumerate() {
        assert!(
            x.tx.as_deref() == Some(f.txs[i].id.as_str()) && x.sir_db > 30.0,
            "после настройки без помех"
        );
    }
    assert!(
        rf1.iter().any(|x| x.peak),
        "чувствительность −24 у громких певцов — PEAK"
    );
}

#[test]
fn edits_coverage_and_practice() {
    let h = ready();
    assert_eq!(
        cable_of(&h, "A").map(|c| c.1),
        Some(15.0),
        "кабель от рэка до левой антенны"
    );
    assert_eq!(cable_of(&h, "B").map(|c| c.1), Some(5.0));
    let mut far = h.clone();
    patch_antenna(&mut far, "A", |a| {
        a.pos = Pt3 {
            x: 3.0,
            y: 21.0,
            z: 2.5,
        }
    });
    let len = cable_of(&far, "A").unwrap().1;
    assert!(
        len == cable_length_m(&far.venue, far.antennas[0].pos) && len > 20.0,
        "антенну унесли — кабель {len} м"
    );
    assert!(
        ev(&far).receivers[0].a.wanted_dbm < ev(&h).receivers[0].a.wanted_dbm - 6.0,
        "и сигнал от сцены слабее"
    );
    let mut thin = h.clone();
    set_cable(&mut thin, "A", "rg58");
    assert!(thin
        .receivers
        .iter()
        .all(|r| matches!(&r.feeds.a.chain[0], ChainEl::Cable { model, .. } if model == "rg58")));

    let t0 = std::time::Instant::now();
    let cov = coverage(&h, "rx-one", "tx-one", 0.5).unwrap();
    let at = |x: f64, y: f64| cov.at((x / cov.step) as usize, (y / cov.step) as usize) as f64;
    assert!(
        t0.elapsed().as_millis() < 1500,
        "карта считается быстро: {:?}",
        t0.elapsed()
    );
    assert_eq!((cov.nx, cov.ny), (32, 48));
    assert!(
        (-60.0..=-20.0).contains(&at(8.0, 3.0)) && at(8.0, 22.0) < at(8.0, 3.0) - 8.0,
        "{} / {}",
        at(8.0, 3.0),
        at(8.0, 22.0)
    );
    assert!(level_zone(-35.0).text.contains("отлично"));
    assert!(level_zone(-65.0).text.contains("слабо"));
    assert!(level_zone(-15.0).text.contains("перегруз"));
    let mut turned = h.clone();
    for id in ["A", "B"] {
        patch_antenna(&mut turned, id, |a| a.azimuth_deg += 180.0);
    }
    let ct = coverage(&turned, "rx-one", "tx-one", 0.5).unwrap();
    let stage = ct.at(16, 6) as f64;
    assert!(
        stage < at(8.0, 3.0) - 10.0,
        "антенны развернули от сцены: {stage}"
    );

    let ok = practice(&h, &ev(&h));
    assert!(
        ok.iter().all(|t| t.status == TaskStatus::Ok),
        "готовый комплект: {:?}",
        ok.iter()
            .filter(|t| t.status != TaskStatus::Ok)
            .collect::<Vec<_>>()
    );
    let fs = factory_scene(&h);
    let fp = practice(&fs, &ev(&fs));
    let st = |id: &str| fp.iter().find(|t| t.id == id).unwrap();
    for id in ["freq", "squelch", "pilot", "sens", "power", "level", "clean"] {
        assert_eq!(st(id).status, TaskStatus::Todo, "из коробки не сделано: {id}");
    }
    assert!(
        st("squelch").issues[0].contains("не меньше 19"),
        "{}",
        st("squelch").issues[0]
    );
    let mut loud = h.clone();
    loud.txs[3].sensitivity_db = -24.0;
    let lp = practice(&loud, &ev(&loud));
    assert!(lp
        .iter()
        .find(|t| t.id == "sens")
        .unwrap()
        .issues
        .iter()
        .any(|x| x.starts_with("Четвёртый") && x.contains("PEAK")));
    let mut off = h.clone();
    off.txs[2].on = false;
    let po = practice(&off, &ev(&off));
    assert_eq!(
        po.iter().find(|t| t.id == "power-on").unwrap().status,
        TaskStatus::Todo
    );
    assert_eq!(
        po.iter().find(|t| t.id == "sync").unwrap().status,
        TaskStatus::Ok,
        "выключенный — про питание, не про Sync"
    );
    let mut yard = example_venue();
    yard.outdoor = true;
    let ys = example_scene(yard);
    assert_eq!(
        practice(&ys, &ev(&ys))
            .iter()
            .find(|t| t.id == "power")
            .unwrap()
            .status,
        TaskStatus::Warn,
        "на улице G3 на 10 мВт"
    );
}

#[test]
fn pack_format() {
    let p = example();
    p.check().unwrap();
    let json = serde_json::to_string(&p).unwrap();
    let back: Pack = serde_json::from_str(&json).unwrap();
    assert_eq!(back, p, "туда-обратно через JSON");
    // имена полей — как у модели на странице: программа MixPilot отдаёт площадки в этом виде
    let v: serde_json::Value = serde_json::from_str(&json).unwrap();
    let s = &v["ready"][0];
    for key in [
        "venue",
        "performers",
        "txs",
        "antennas",
        "splitters",
        "receivers",
        "mixer",
    ] {
        assert!(s.get(key).is_some(), "{key}");
    }
    assert!(s["receivers"][0]["freqMHz"].is_number() && s["receivers"][0]["squelchDbuv"].is_number());
    assert_eq!(s["receivers"][0]["feeds"]["A"]["chain"][0]["kind"], "cable");
    assert!(s["receivers"][0]["feeds"]["A"]["chain"][0]["lengthM"].is_number());
    assert!(s["mixer"]["gainDb"]["rx-one"].is_number() && s["venue"]["areas"][0]["floorZ"].is_number());
    assert_eq!(s["txs"][0]["muteMode"], "af");

    let f = p.fresh(Start::Factory, "нет такой").unwrap();
    assert_eq!(f.venue.id, "example", "нет площадки — берём первую");
    assert!(f
        .receivers
        .iter()
        .all(|r| r.preset.map(|x| (x.bank, x.ch)) == Some((1, 1)) && !r.pilot));
    let mut bad = ready();
    bad.txs.pop();
    assert!(check_scene(&bad).is_err());
    let mut bad = ready();
    bad.receivers[1].feeds.a.antenna = "Z".into();
    assert!(check_scene(&bad).is_err());
    assert!(Pack {
        ready: vec![],
        song: None
    }
    .check()
    .is_err());
}
