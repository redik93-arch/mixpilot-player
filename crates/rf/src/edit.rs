//! Правки площадки с экрана. Антенну передвинули — кабель от рэка до неё сам становится нужной длины
//! (дальше антенна — длиннее кабель и больше потерь).

use crate::model::{AntennaState, ChainEl, Feed, Performer, RxState, Scene, TxState};
use crate::venue::{Pt, Pt3, Venue};

/// Где рэк с базами и сплиттером: сбоку у сцены, оттуда кабели к антеннам.
pub fn rack_pos(v: &Venue) -> Pt {
    Pt {
        x: v.width - 2.5,
        y: 7.5,
    }
}

/// Длина кабеля до антенны: по полу от рэка до стойки, вверх по стойке и метр запаса, округлено вверх до
/// метра.
pub fn cable_length_m(v: &Venue, pos: Pt3) -> f64 {
    let r = rack_pos(v);
    ((pos.x - r.x).hypot(pos.y - r.y) + pos.z + 1.0 - 1e-9)
        .ceil()
        .max(2.0)
}

/// Точка внутри зала (с отступом от стен).
pub fn clamp_to_venue(v: &Venue, p: Pt, margin: f64) -> Pt {
    Pt {
        x: p.x.max(margin).min(v.width - margin),
        y: p.y.max(margin).min(v.depth - margin),
    }
}

/// Первый кабель в тракте от антенны id: новая длина и (по желанию) другая марка.
fn fix_feed(feed: &mut Feed, id: &str, length_m: f64, model: Option<&str>) {
    if feed.antenna != id {
        return;
    }
    if let Some(ChainEl::Cable {
        model: m,
        length_m: l,
    }) = feed
        .chain
        .iter_mut()
        .find(|el| matches!(el, ChainEl::Cable { .. }))
    {
        *l = length_m;
        if let Some(model) = model {
            *m = model.to_string();
        }
    }
}

fn fix_feeds(s: &mut Scene, id: &str, length_m: f64, model: Option<&str>) {
    for rx in &mut s.receivers {
        fix_feed(&mut rx.feeds.a, id, length_m, model);
        if let Some(b) = &mut rx.feeds.b {
            fix_feed(b, id, length_m, model);
        }
    }
}

/// Антенна: позиция, высота, поворот, наклон, модель — что поменяет f; кабель до неё пересчитывается.
pub fn patch_antenna(s: &mut Scene, id: &str, f: impl FnOnce(&mut AntennaState)) {
    let Some(ant) = s.antennas.iter_mut().find(|a| a.id == id) else {
        return;
    };
    f(ant);
    let len = cable_length_m(&s.venue, ant.pos);
    fix_feeds(s, id, len, None);
}

/// Марка кабеля до антенны id (длина остаётся по расстоянию).
pub fn set_cable(s: &mut Scene, id: &str, model: &str) {
    let Some(ant) = s.antennas.iter().find(|a| a.id == id) else {
        return;
    };
    let len = cable_length_m(&s.venue, ant.pos);
    fix_feeds(s, id, len, Some(model));
}

/// Какой кабель идёт к антенне id: марка и длина (по тракту первой базы, где он есть).
pub fn cable_of(s: &Scene, id: &str) -> Option<(String, f64)> {
    s.receivers
        .iter()
        .flat_map(|rx| std::iter::once(&rx.feeds.a).chain(rx.feeds.b.as_ref()))
        .filter(|f| f.antenna == id)
        .find_map(|f| {
            f.chain.iter().find_map(|el| match el {
                ChainEl::Cable { model, length_m } => Some((model.clone(), *length_m)),
                _ => None,
            })
        })
}

pub fn rx_mut<'a>(s: &'a mut Scene, id: &str) -> Option<&'a mut RxState> {
    s.receivers.iter_mut().find(|r| r.id == id)
}
pub fn tx_mut<'a>(s: &'a mut Scene, id: &str) -> Option<&'a mut TxState> {
    s.txs.iter_mut().find(|t| t.id == id)
}
pub fn performer_mut<'a>(s: &'a mut Scene, id: &str) -> Option<&'a mut Performer> {
    s.performers.iter_mut().find(|p| p.id == id)
}

/// Гейн входа пульта, куда приходит база rx_id.
pub fn set_console_gain(s: &mut Scene, rx_id: &str, db: f64) {
    s.mixer.gain_db.insert(rx_id.to_string(), db);
}

/// Передатчик, который по задумке работает с базой (тот же певец: база и передатчик под одним номером).
pub fn pair_tx<'a>(s: &'a Scene, rx_id: &str) -> Option<&'a TxState> {
    s.receivers
        .iter()
        .position(|r| r.id == rx_id)
        .and_then(|i| s.txs.get(i))
}
