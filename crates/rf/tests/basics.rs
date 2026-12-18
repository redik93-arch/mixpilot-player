//! Формулы и цифры презентации «Радиочастотный менеджмент», каталог приборов, поляризация, группы частот и
//! ГКРЧ, меню базы EM 500 G3 и передатчика SKM 500 G3 по инструкции.

use std::collections::BTreeMap;

use mixpilot_rf::catalog::{antenna_gain_db, antenna_model, cable_loss_db, cable_model, splitter_model};
use mixpilot_rf::freq::{conflicts, im3_products, Carrier, DEFAULT_COMPAT};
use mixpilot_rf::g3::{
    g3_banks, gkrch, menu_key, menu_text, preset_freq, preset_label, rx_menu, tx_menu, Device, Item, Key, Nav,
};
use mixpilot_rf::model::{MuteMode, Preset, RxState, TxState};
use mixpilot_rf::pack::{example, Start};
use mixpilot_rf::propagation::{polarization, rx_axis, tx_axis};
use mixpilot_rf::units::{
    dbm_to_dbuv, dbm_to_microvolts, dbuv_to_dbm, fspl_db, sum_dbm, tv_channel_of, tv_channel_start,
};
use mixpilot_rf::venue::Pt3;

fn near(a: f64, b: f64, tol: f64) -> bool {
    (a - b).abs() <= tol
}

#[test]
fn units_match_the_slides() {
    for (dbm, uv) in [
        (0.0, 223607.0),
        (-20.0, 22361.0),
        (-60.0, 224.0),
        (-85.0, 12.6),
        (-100.0, 2.2),
    ] {
        assert!(
            near(dbm_to_microvolts(dbm), uv, (uv * 0.01f64).max(0.05)),
            "{dbm} dBm: {}",
            dbm_to_microvolts(dbm)
        );
    }
    assert!(
        near(dbm_to_dbuv(-60.0), 47.0, 0.02) && near(dbuv_to_dbm(25.0), -82.0, 0.02),
        "dBµV = dBm + 107"
    );
    assert!(
        near(sum_dbm(&[-60.0, -60.0]), -57.0, 0.02),
        "два одинаковых — +3 дБ"
    );
    assert_eq!(
        sum_dbm(&[f64::NEG_INFINITY, f64::NEG_INFINITY]),
        f64::NEG_INFINITY
    );
    assert!(near(fspl_db(30.0, 600.0), 58.0, 0.6) && near(fspl_db(100.0, 600.0), 68.0, 0.6));
    assert!(
        near(7.0 - fspl_db(30.0, 600.0), -51.0, 0.6) && near(7.0 - fspl_db(100.0, 600.0), -61.0, 0.6),
        "5 мВт на 30 и 100 м"
    );
    assert!(
        near(fspl_db(16.0, 600.0) - fspl_db(8.0, 600.0), 6.02, 0.01),
        "удвоили расстояние — −6 дБ"
    );
    assert_eq!(tv_channel_of(566.5), Some(33));
    assert_eq!(tv_channel_start(34), 574.0);
    assert_eq!(tv_channel_of(400.0), None);
}

#[test]
fn cables_splitters_antennas() {
    assert!(near(cable_loss_db(cable_model("rg58"), 10.0, 600.0), 5.2, 0.01));
    assert!(near(cable_loss_db(cable_model("rg213"), 10.0, 600.0), 1.9, 0.01));
    let rg8x = cable_model("rg8x");
    assert!(cable_loss_db(rg8x, 15.0, 700.0) > cable_loss_db(rg8x, 15.0, 600.0));
    assert!(near(
        cable_loss_db(rg8x, 30.0, 600.0),
        2.0 * cable_loss_db(rg8x, 15.0, 600.0),
        0.01
    ));
    assert!(
        cable_loss_db(cable_model("video75"), 10.0, 600.0) > 4.9,
        "75 Ом: потери на рассогласовании"
    );
    assert_eq!(splitter_model("p2").gain_db, -3.5);
    assert_eq!(splitter_model("p4").gain_db, -7.0);
    assert_eq!(splitter_model("a4").gain_db, 0.0);
    let lp = antenna_model("lpda");
    assert_eq!(antenna_gain_db(lp, 0.0), 6.0);
    assert!(
        near(antenna_gain_db(lp, 60.0), 3.0, 0.3),
        "60°: {}",
        antenna_gain_db(lp, 60.0)
    );
    assert!(antenna_gain_db(lp, 180.0) <= 6.0 - 18.0);
    assert_eq!(antenna_gain_db(antenna_model("whip"), 120.0), 0.0);
    assert_eq!(antenna_gain_db(antenna_model("dipole"), 77.0), 2.15);
}

#[test]
fn polarization_losses() {
    let k = Pt3 {
        x: 0.0,
        y: 1.0,
        z: 0.0,
    };
    let vertical = Pt3 {
        x: 0.0,
        y: 0.0,
        z: 1.0,
    };
    let at = |deg: f64| Pt3 {
        x: deg.to_radians().sin(),
        y: 0.0,
        z: deg.to_radians().cos(),
    };
    let l: Vec<f64> = [0.0, 45.0, 90.0]
        .iter()
        .map(|&d| polarization(vertical, at(d), k, false).0)
        .collect();
    assert!(
        near(l[0], 0.0, 0.01) && near(l[1], 3.0, 0.02) && near(l[2], 20.0, 0.01),
        "{l:?}"
    );
    assert_eq!(
        polarization(vertical, at(90.0), k, true).0,
        3.0,
        "круговая — всегда −3 дБ"
    );
    assert_eq!(polarization(vertical, at(0.0), k, true).0, 3.0);
    assert!(
        near(polarization(vertical, vertical, vertical, false).1, 6.02, 0.01),
        "вдоль своей оси — слабее"
    );
    assert_eq!(polarization(vertical, vertical, k, false).1, 0.0);
    let u = tx_axis(55.0, 90.0, false);
    assert!(
        u.z < 0.0 && u.y > 0.8 && near(u.x, 0.0, 1e-9),
        "ручной лицом в зал: вниз и вперёд"
    );
    let (l, r) = (rx_axis(90.0, 45.0), rx_axis(90.0, -45.0));
    assert!(
        near(l.x * r.x + l.y * r.y + l.z * r.z, 0.0, 1e-9),
        "пара антенн буквой V"
    );
}

#[test]
fn banks_and_rules() {
    let banks = g3_banks();
    assert_eq!(banks.len(), 20);
    for b in banks {
        assert!(b.len() >= 12);
        assert!(b
            .iter()
            .all(|&f| (626.0..=668.0).contains(&f) && (f * 40.0 - (f * 40.0).round()).abs() < 1e-6));
        assert!(
            conflicts(b, DEFAULT_COMPAT).is_empty(),
            "внутри группы нет продуктов рядом с несущими"
        );
    }
    let c = |id: &str, f| Carrier {
        id: id.into(),
        f_mhz: f,
    };
    let mut p: Vec<f64> = im3_products(&[c("a", 600.0), c("b", 601.0)], false)
        .iter()
        .map(|p| p.f_mhz)
        .collect();
    p.sort_by(f64::total_cmp);
    assert_eq!(p, [599.0, 602.0]);
    assert!(
        conflicts(&[626.5, 626.9], DEFAULT_COMPAT).is_empty(),
        "разнос ровно 400 кГц — можно"
    );
    assert!(!conflicts(&[630.0, 630.4, 631.05], DEFAULT_COMPAT)
        .iter()
        .any(|c| c.reason.contains("продукт")));
    let all: Vec<f64> = banks.iter().flatten().copied().collect();
    let cross = all.iter().any(|&a| {
        all.iter().any(|&b| {
            a != b
                && conflicts(&[banks[0][0], a, b], DEFAULT_COMPAT)
                    .iter()
                    .any(|c| c.reason.contains("продукт"))
        })
    });
    assert!(cross, "частоты из разных групп могут давать интермодуляцию");
    assert_eq!(preset_freq(Preset { bank: 1, ch: 1 }, None), Some(banks[0][0]));
    assert_eq!(preset_freq(Preset { bank: 21, ch: 1 }, None), None);
    let user = BTreeMap::from([("21.1".to_string(), 650.0)]);
    assert_eq!(preset_freq(Preset { bank: 21, ch: 1 }, Some(&user)), Some(650.0));
    assert_eq!(preset_label(Some(Preset { bank: 22, ch: 3 })), "U2.03");
    // ГКРЧ: 470–638 — 5 мВт везде, до 50 мВт в помещении; 638–650 закрыто; 650–758 — только в помещении
    assert!(gkrch(630.0, 10.0, false).ok && !gkrch(642.0, 10.0, false).ok);
    assert!(gkrch(655.0, 30.0, false).ok && !gkrch(655.0, 10.0, true).ok);
    assert!(
        !gkrch(630.0, 10.0, true).ok && gkrch(630.0, 5.0, true).ok,
        "на улице только 5 мВт"
    );
}

// --- меню

use Key::{Down, Esc, HoldLeft, Set, Up};

struct St<D> {
    nav: Nav<D>,
    dev: D,
    cmd: Option<&'static str>,
}

fn press<D: Device>(root: &[Item<D>], nav: &Nav<D>, dev: &D, keys: &[Key]) -> St<D> {
    let mut st = St {
        nav: nav.clone(),
        dev: dev.clone(),
        cmd: None,
    };
    for &k in keys {
        let r = menu_key(root, &st.nav, &st.dev, k, 3);
        st = St {
            nav: r.nav,
            dev: r.dev,
            cmd: r.cmd.or(st.cmd),
        };
    }
    st
}

fn rx0() -> RxState {
    example().fresh(Start::Ready, "").unwrap().receivers[0].clone()
}
fn tx0() -> TxState {
    example().fresh(Start::Ready, "").unwrap().txs[0].clone()
}

#[test]
fn receiver_menu() {
    let menu = rx_menu();
    let (n0, d0) = (Nav::default(), rx0());
    let sq0 = d0.squelch_dbuv.unwrap();
    let sq = press(menu, &n0, &d0, &[Set, Set, Up]);
    assert_eq!(
        sq.dev.squelch_dbuv,
        Some(sq0 + 2.0),
        "▲ — +2 дБ и сразу действует"
    );
    assert!(sq.nav.edit.is_some());
    assert_eq!(
        menu_text(menu, &sq.nav, &sq.dev).unwrap().value,
        format!("{} dB", sq0 + 2.0)
    );
    let stored = press(menu, &sq.nav, &sq.dev, &[Set]);
    assert_eq!(stored.dev.squelch_dbuv, Some(sq0 + 2.0));
    assert_eq!(stored.nav.flash.as_deref(), Some("Stored"));
    assert_eq!(
        press(menu, &sq.nav, &sq.dev, &[Esc]).dev.squelch_dbuv,
        Some(sq0),
        "ESC в правке — как было"
    );
    assert!(
        press(menu, &stored.nav, &stored.dev, &[Esc]).nav.path.is_empty(),
        "ESC — на стандартный экран"
    );
    assert_eq!(
        press(menu, &n0, &d0, &[Up]).nav.view,
        1,
        "▲▼ на стандартном экране листают экраны"
    );

    let low = press(
        menu,
        &n0,
        &d0,
        &[
            Set, Set, Down, Down, Down, Down, Down, Down, Down, Down, Down, Down, Down, Down,
        ],
    );
    assert_eq!(low.dev.squelch_dbuv, Some(5.0), "не ниже 5 дБ");
    assert_eq!(
        press(menu, &low.nav, &low.dev, &[HoldLeft]).dev.squelch_dbuv,
        None,
        "удержание влево — выключен"
    );
    assert_eq!(
        press(menu, &low.nav, &low.dev, &[HoldLeft, Up]).dev.squelch_dbuv,
        Some(5.0)
    );
    assert_eq!(
        press(menu, &low.nav, &low.dev, &[HoldLeft, Down])
            .dev
            .squelch_dbuv,
        None
    );

    let mut keys = vec![Set, Up, Up, Up, Up, Set];
    keys.extend([Up; 20]);
    keys.push(Set);
    assert_eq!(
        press(menu, &n0, &d0, &keys).dev.af_out_db,
        24.0,
        "AF Out шагом 3 дБ до +24"
    );

    assert_eq!(
        press(menu, &n0, &d0, &[Set, Up, Set, Up, Set]).cmd,
        Some("scan"),
        "Easy Setup → Scan New List"
    );
    let current = press(menu, &n0, &d0, &[Set, Up, Set, Up, Up, Set]);
    assert_eq!(
        current.nav.flash.as_deref(),
        Some("Scan first"),
        "Current List без сканирования"
    );

    let pr = press(menu, &n0, &d0, &[Set, Up, Up, Set, Up, Set, Up, Set]);
    assert_eq!(pr.dev.preset, Some(Preset { bank: 2, ch: 2 }));
    assert_eq!(pr.dev.freq_mhz, g3_banks()[1][1]);

    let blank = RxState {
        lcd_name: String::new(),
        ..d0.clone()
    };
    let mut keys = vec![Set, Up, Up, Up, Set, Up, Set, Up, Up, Set];
    keys.extend([Set; 6]);
    let nm = press(menu, &n0, &blank, &keys);
    assert_eq!(
        nm.dev.lcd_name, "AB",
        "буквы ▲▼, SET — следующая, после восьмой сохраняет"
    );
    assert_eq!(nm.nav.flash.as_deref(), Some("Stored"));

    let adv = press(menu, &n0, &d0, &[Set, Down, Down, Set]);
    let tune = press(menu, &adv.nav, &adv.dev, &[Set, Up, Set, Up, Up, Set]);
    assert!(
        near(tune.dev.freq_mhz, d0.freq_mhz + 1.05, 1e-9),
        "Tune: +1 МГц, +50 кГц"
    );
    assert_eq!(preset_label(tune.dev.preset), "U1.01");
    assert_eq!(
        tune.dev.user_freqs.as_ref().and_then(|u| u.get("21.1")),
        Some(&tune.dev.freq_mhz)
    );
    assert!(
        !press(menu, &adv.nav, &adv.dev, &[Up, Up, Up, Set, Up, Set])
            .dev
            .pilot,
        "Pilot Tone выключается"
    );
    let reset = press(menu, &adv.nav, &adv.dev, &[Up, Up, Up, Up, Up, Up, Set, Up, Set]);
    assert_eq!(reset.cmd, Some("reset"));
    assert_eq!(reset.dev.squelch_dbuv, Some(5.0));
    assert_eq!(preset_label(reset.dev.preset), "1.01");
    assert!(!reset.dev.pilot && reset.nav.path.is_empty());
    assert_eq!(
        press(menu, &adv.nav, &adv.dev, &[Down, Set]).nav.path,
        [7],
        "Exit в подменю — на Advanced"
    );
    assert!(
        press(menu, &n0, &d0, &[Set, Down, Set]).nav.path.is_empty(),
        "Exit в главном — на стандартный экран"
    );
}

#[test]
fn transmitter_menu() {
    let menu = tx_menu();
    let (n0, d0) = (Nav::default(), tx0());
    let sens = press(menu, &n0, &d0, &[Set, Set, Up, Set]);
    assert_eq!(
        sens.dev.sensitivity_db,
        d0.sensitivity_db + 6.0,
        "Sensitivity шагом 6 дБ"
    );
    let pw = press(menu, &n0, &d0, &[Set, Down, Down, Set, Up, Up, Set, Up, Set]);
    assert_eq!(
        pw.dev.power_mw, 30.0,
        "Advanced → RF Power: Low 10 / Standard 30 мВт"
    );
    let mm = press(menu, &n0, &d0, &[Set, Up, Up, Up, Up, Set, Up, Set]);
    assert_eq!(
        mm.dev.mute_mode,
        MuteMode::Rf,
        "Mute Mode — Disabled / AF On/Off / RF On/Off"
    );
}
