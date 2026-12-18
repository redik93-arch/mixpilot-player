//! Проверка настройки комплекта. Пункты идут в том порядке, в каком комплект настраивают на площадке:
//! питание → частоты → squelch → синхронизация и pilot → чувствительность → мощность → антенны → выход под
//! пульт. Каждый пункт смотрит на настройки приборов и на то, что база видит и слышит, и говорит по-русски,
//! что не так.

use std::collections::HashSet;

use crate::edit::pair_tx;
use crate::freq::{conflicts, DEFAULT_COMPAT};
use crate::g3::gkrch;
use crate::model::{
    tx_on_air, AudioState, MuteMode, RxResult, RxState, Scene, SimResult, TxState, RX_WINDOW,
};
use crate::units::{dbm_to_dbuv, fmt_mhz, js_round, num, sdb, tv_channel_of};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TaskStatus {
    /// Всё так.
    Ok,
    /// Есть что поправить.
    Todo,
    /// С этим комплектом лучше не сделать.
    Warn,
}

#[derive(Clone, Debug)]
pub struct PracticeTask {
    pub id: &'static str,
    pub title: &'static str,
    /// Как это делают и зачем.
    pub why: &'static str,
    pub status: TaskStatus,
    pub issues: Vec<String>,
}

#[derive(Clone, Copy, Debug)]
pub struct Zone {
    pub lo: f64,
    pub hi: f64,
}
/// Зона пиков на входе пульта, dBFS — как в уроках курса звукооператора.
pub const CONSOLE_ZONE: Zone = Zone { lo: -18.0, hi: -6.0 };
/// Подходящие пики модуляции: громче всего, что будет на концерте, но без PEAK.
pub const MOD_ZONE: Zone = Zone { lo: -6.0, hi: -1.0 };
/// Запас сигнала над порогом squelch, чтобы певец мог ходить по сцене, дБ.
pub const SQUELCH_MARGIN: f64 = 20.0;

pub fn audio_text(a: AudioState) -> &'static str {
    match a {
        AudioState::Clean => "чисто",
        AudioState::Noisy => "шумит",
        AudioState::Breaking => "рвётся",
        AudioState::Hiss => "шипит",
        AudioState::Interference => "помеха",
        AudioState::Silent => "тишина — нажат MUTE на передатчике",
        AudioState::Muted => "молчит",
    }
}

struct Pair<'a> {
    name: String,
    rx: &'a RxState,
    tx: Option<&'a TxState>,
    res: &'a RxResult,
}

/// Все пункты проверки по порядку.
pub fn practice(scene: &Scene, sim: &SimResult) -> Vec<PracticeTask> {
    let v = &scene.venue;
    let pairs: Vec<Pair> = scene
        .receivers
        .iter()
        .zip(&sim.receivers)
        .map(|(rx, res)| {
            let tx = pair_tx(scene, &rx.id);
            Pair {
                name: tx.map_or_else(|| rx.name.clone(), |t| t.name.clone()),
                rx,
                tx,
                res,
            }
        })
        .collect();
    let name_of_tx = |id: Option<&String>| -> String {
        scene
            .txs
            .iter()
            .find(|t| Some(&t.id) == id)
            .map_or_else(|| "—".into(), |t| t.name.clone())
    };
    let mut tasks = Vec::new();
    let mut add = |id, title, why, issues: Vec<String>, unfixable: bool| {
        let status = if issues.is_empty() {
            TaskStatus::Ok
        } else if unfixable {
            TaskStatus::Warn
        } else {
            TaskStatus::Todo
        };
        tasks.push(PracticeTask {
            id,
            title,
            why,
            status,
            issues,
        });
    };

    // 1. питание
    let mut issues = Vec::new();
    for p in &pairs {
        let Some(tx) = p.tx else { continue };
        if !tx.on {
            issues.push(format!("{}: передатчик выключен", p.name));
        } else if tx.battery < 0.3 {
            issues.push(format!(
                "{}: батарея {} % — поменяйте",
                p.name,
                num(js_round(tx.battery * 100.0))
            ));
        }
        if tx.on && tx.mute_switch && tx.mute_mode != MuteMode::Off {
            issues.push(format!("{}: нажат MUTE", p.name));
        }
    }
    add(
        "power-on",
        "Передатчики включены, батарейки свежие",
        "Начинают с питания: на севшей батарее передатчик теряет мощность, а на пустой — замолкает посреди песни.",
        issues,
        false,
    );

    // 2. частоты
    let mut issues = Vec::new();
    for (i, a) in pairs.iter().enumerate() {
        for b in &pairs[i + 1..] {
            if (a.rx.freq_mhz - b.rx.freq_mhz).abs() < 0.0005 {
                issues.push(format!(
                    "{} и {}: одна частота {} МГц",
                    a.name,
                    b.name,
                    fmt_mhz(a.rx.freq_mhz)
                ));
            }
        }
    }
    if issues.is_empty() {
        let freqs: Vec<f64> = pairs.iter().map(|p| p.rx.freq_mhz).collect();
        let mut seen = HashSet::new();
        for c in conflicts(&freqs, DEFAULT_COMPAT) {
            let who = pairs
                .iter()
                .find(|p| (p.rx.freq_mhz - c.f_mhz).abs() < 0.0005)
                .map_or_else(|| fmt_mhz(c.f_mhz), |p| p.name.clone());
            let line = format!("{who}: {}", c.reason);
            if seen.insert(line.clone()) {
                issues.push(line);
            }
        }
    }
    for p in &pairs {
        if let Some(n) = tv_channel_of(p.rx.freq_mhz).filter(|n| v.tv.iter().any(|s| s.n == *n)) {
            issues.push(format!(
                "{}: {} МГц — в ТВК {n}, там работает телевидение",
                p.name,
                fmt_mhz(p.rx.freq_mhz)
            ));
        }
        let legal = gkrch(p.rx.freq_mhz, 1.0, false);
        if !legal.ok {
            issues.push(format!(
                "{}: {} МГц — {}",
                p.name,
                fmt_mhz(p.rx.freq_mhz),
                legal.text
            ));
        }
    }
    add(
        "freq",
        "Частоты: разные, совместимые, без телевидения",
        "На базе Easy Setup → Scan New List (свои передатчики выключены), потом Current List: каждой базе — своя свободная ячейка одной группы.",
        issues,
        false,
    );

    // 3. squelch
    let mut issues = Vec::new();
    for p in &pairs {
        let Some(sq) = p.rx.squelch_dbuv else {
            issues.push(format!(
                "{}: squelch выключен — без передатчика база шипит",
                p.name
            ));
            continue;
        };
        // шум канала без передатчиков (чужие передатчики и интермодуляция — это про частоты, squelch их не
        // лечит)
        let idle = dbm_to_dbuv(p.res.noise_dbm);
        let need = (idle + 2.01).ceil();
        let tv = tv_channel_of(p.rx.freq_mhz);
        let on_tv = tv.is_some_and(|n| v.tv.iter().any(|s| s.n == n));
        if idle >= sq - 2.0 {
            issues.push(if need <= 25.0 {
                // ступени squelch нечётные: 5, 7 … 25
                let odd = if need % 2.0 != 0.0 { need } else { need + 1.0 };
                format!(
                    "{}: шум в канале {} дБмкВ, squelch {} — поставьте не меньше {}",
                    p.name,
                    num(js_round(idle)),
                    num(sq),
                    num(odd)
                )
            } else if on_tv {
                format!(
                    "{}: шум в канале {} дБмкВ — в ТВК {} работает телевидение, даже squelch 25 не закроет: смените частоту",
                    p.name,
                    num(js_round(idle)),
                    tv.unwrap_or_default()
                )
            } else {
                format!(
                    "{}: шум в канале {} дБмкВ — даже squelch 25 не закроет: уберите антенны подальше от экрана, генератора и блоков питания",
                    p.name,
                    num(js_round(idle))
                )
            });
        }
        if p.res.rf_dbm.is_finite() && p.res.tx.is_some() && dbm_to_dbuv(p.res.rf_dbm) - sq < SQUELCH_MARGIN {
            issues.push(format!(
                "{}: сигнал всего на {} дБ выше squelch — на краю сцены будет рваться",
                p.name,
                num(js_round(dbm_to_dbuv(p.res.rf_dbm) - sq))
            ));
        }
    }
    add(
        "squelch",
        "Squelch выше шума зала",
        "Передатчик выключен — полоска RF на базе показывает шум. Порог ставят чуть выше неё: тогда без передатчика база молчит, а не шипит.",
        issues,
        false,
    );

    // 4. синхронизация и имена
    let mut issues = Vec::new();
    for p in &pairs {
        let Some(tx) = p.tx.filter(|t| tx_on_air(t)) else {
            continue;
        };
        match &p.res.tx {
            Some(id) if *id == tx.id => {}
            None => issues.push(format!(
                "{}: база не слышит свой передатчик (база {}, передатчик {} МГц)",
                p.name,
                fmt_mhz(p.rx.freq_mhz),
                fmt_mhz(tx.freq_mhz)
            )),
            Some(_) => issues.push(format!(
                "{}: база слышит передатчик «{}»",
                p.name,
                name_of_tx(p.res.tx.as_ref())
            )),
        }
    }
    add(
        "sync",
        "Каждая база слышит свой передатчик (Sync)",
        "Easy Setup → Sync и поднести передатчик ИК-окном к базе: он возьмёт частоту, имя и pilot.",
        issues,
        false,
    );
    let mut issues = Vec::new();
    for p in &pairs {
        if p.rx.lcd_name.trim().is_empty() {
            issues.push(format!("{}: на базе нет имени", p.name));
        } else if let Some(tx) = p.tx.filter(|t| t.lcd_name != p.rx.lcd_name) {
            let on_tx = if tx.lcd_name.is_empty() {
                "—"
            } else {
                tx.lcd_name.as_str()
            };
            issues.push(format!(
                "{}: на базе «{}», на передатчике «{on_tx}»",
                p.name, p.rx.lcd_name
            ));
        }
    }
    add(
        "names",
        "Имена на базах и передатчиках",
        "Name на базе (до 8 знаков) — Sync перенесёт имя на передатчик. С именами в темноте за кулисами не перепутаешь.",
        issues,
        false,
    );

    // 5. pilot
    let mut issues = Vec::new();
    for p in &pairs {
        if !p.rx.pilot {
            issues.push(format!("{}: на базе Pilot Tone выключен", p.name));
        } else if p.tx.is_some_and(|t| !t.pilot) {
            issues.push(format!(
                "{}: на передатчике pilot выключен — база будет молчать",
                p.name
            ));
        }
    }
    add(
        "pilot",
        "Pilot-тон на базе и передатчике",
        "С pilot-тоном база открывается только для своего передатчика: в паузах не лезут шум и чужие сигналы, а на базе видна его батарея.",
        issues,
        false,
    );

    // 6. чувствительность
    let mut issues = Vec::new();
    for p in &pairs {
        let Some(tx) = p.tx else { continue };
        let Some(perf) = scene.performers.iter().find(|x| x.id == tx.performer) else {
            continue;
        };
        let m = perf.loudness_db + tx.sensitivity_db;
        if m >= 0.0 {
            issues.push(format!(
                "{}: пики {} дБ, горит PEAK — убавьте чувствительность (сейчас {} дБ)",
                p.name,
                sdb(m),
                sdb(tx.sensitivity_db)
            ));
        } else if m < MOD_ZONE.lo {
            issues.push(format!(
                "{}: пики {} дБ — тихо, прибавьте чувствительность (сейчас {} дБ)",
                p.name,
                sdb(m),
                sdb(tx.sensitivity_db)
            ));
        }
    }
    add(
        "sens",
        "Чувствительность: пики −6…−1 дБ, PEAK не горит",
        "Певец поёт громче всего, что будет на концерте; Sensitivity на передатчике — так, чтобы PEAK на базе почти загорался, но не горел.",
        issues,
        false,
    );

    // 7. мощность
    let mut unfixable = false;
    let mut issues = Vec::new();
    for p in &pairs {
        let Some(tx) = p.tx else { continue };
        let legal = gkrch(tx.freq_mhz, tx.power_mw, v.outdoor);
        if !legal.ok && gkrch(tx.freq_mhz, 1.0, false).ok {
            let note = if v.outdoor {
                " (у G3 меньше 10 мВт не бывает)"
            } else {
                ""
            };
            issues.push(format!(
                "{}: {} мВт — {}{note}",
                p.name,
                num(tx.power_mw),
                legal.text
            ));
            if v.outdoor {
                unfixable = true;
            }
        } else if !v.outdoor && tx.power_mw > 10.0 {
            issues.push(format!(
                "{}: {} мВт — в зале хватает Low 10 мВт, лишняя мощность даёт интермодуляцию",
                p.name,
                num(tx.power_mw)
            ));
        }
    }
    let warn = unfixable && issues.iter().all(|s| s.contains("G3"));
    add(
        "power",
        "Мощность передатчиков минимальная",
        "Мощность — минимально достаточная: меньше интермодуляции между передатчиками и дольше живёт батарея.",
        issues,
        warn,
    );

    // 8. антенны
    let mut issues = Vec::new();
    for p in &pairs {
        if p.res.tx.is_none() {
            continue;
        }
        let mut out: Vec<String> = Vec::new();
        for b in std::iter::once(&p.res.a).chain(p.res.b.as_ref()) {
            if !b.wanted_dbm.is_finite() {
                continue;
            }
            if b.wanted_dbm < RX_WINDOW.lo {
                out.push(format!(
                    "{}: антенна {} — {} dBm, слабее окна",
                    p.name,
                    b.antenna,
                    sdb(b.wanted_dbm)
                ));
            } else if b.wanted_dbm > RX_WINDOW.hi {
                out.push(format!(
                    "{}: антенна {} — {} dBm, перегруз",
                    p.name,
                    b.antenna,
                    sdb(b.wanted_dbm)
                ));
            }
        }
        if p.res.overload && !out.iter().any(|s| s.contains("перегруз")) {
            out.push(format!("{}: на входе слишком сильный сигнал — перегруз", p.name));
        }
        issues.extend(out);
    }
    add(
        "rf",
        "На входах базы −20…−60 dBm, обе антенны",
        "Окно входа базы — от −20 до −60 dBm на обеих антеннах. Слабее — ставьте антенны ближе к сцене, выше голов и разворачивайте на сцену; сильнее −20 — перегруз.",
        issues,
        false,
    );

    // 9. выход базы под пульт
    let mut issues = Vec::new();
    for p in &pairs {
        let Some(d) = p.res.console_dbfs.filter(|_| p.res.audio != AudioState::Muted) else {
            continue;
        };
        if d > CONSOLE_ZONE.hi {
            issues.push(format!(
                "{}: пики на пульте {} dBFS — громко, убавьте гейн или AF Out",
                p.name,
                sdb(d)
            ));
        } else if d < CONSOLE_ZONE.lo {
            issues.push(format!(
                "{}: пики на пульте {} dBFS — тихо, прибавьте гейн или AF Out",
                p.name,
                sdb(d)
            ));
        }
    }
    add(
        "level",
        "Выход базы и гейн пульта: пики −18…−6 dBFS",
        "AF Out — под вход пульта (микрофонный: −24…−6 дБ, линейный: 0…+18 дБ), дальше гейн пульта, пока пики не встанут в зону −18…−6 dBFS.",
        issues,
        false,
    );

    // 10. итог
    let mut issues = Vec::new();
    for p in &pairs {
        let mine = p.tx.map(|t| &t.id);
        if p.res.audio == AudioState::Clean && p.res.tx.as_ref() == mine {
            continue;
        }
        let what = match &p.res.tx {
            Some(id) if Some(id) != mine => format!("слышен «{}»", name_of_tx(Some(id))),
            _ => audio_text(p.res.audio).to_string(),
        };
        issues.push(format!("{}: {what}", p.name));
    }
    add(
        "clean",
        "Все звучат чисто",
        "Итог: каждая база слышит свой передатчик без шума и помех.",
        issues,
        false,
    );
    tasks
}
