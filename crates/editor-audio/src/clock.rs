//! Часы звука: одни на воспроизведение и на запись.
//!
//! Запись ложится под музыку, если известно, когда каждый звук был слышен и когда записан. Карты
//! сообщают это по часам системы, и [`CardClock`] переводит их время в общие часы.

use std::sync::atomic::{AtomicI64, Ordering::SeqCst};
use std::sync::OnceLock;
use std::time::Instant;

/// Сколько наносекунд идут часы. Нуля не бывает: им отмечают «ещё не было».
pub fn now() -> u64 {
    static STARTED: OnceLock<Instant> = OnceLock::new();
    let started = STARTED.get_or_init(Instant::now);
    started.elapsed().as_nanos() as u64 + 1
}

/// Сколько наносекунд длятся `frames` кадров.
pub fn frames_nanos(frames: u64, rate: u32) -> u64 {
    (frames as u128 * 1_000_000_000 / u128::from(rate.max(1))) as u64
}

/// Сколько кадров умещается в `nanos` наносекунд, до ближайшего кадра.
pub fn nanos_frames(nanos: u64, rate: u32) -> u64 {
    ((nanos as u128 * u128::from(rate) + 500_000_000) / 1_000_000_000) as u64
}

/// Часы открытой звуковой карты относительно общих: и те и другие идут ровно, поэтому разницу
/// достаточно узнать один раз, до первого блока.
pub(crate) struct CardClock(AtomicI64);

/// Разница ещё не известна.
const UNKNOWN: i64 = i64::MIN;

#[cfg_attr(not(any(windows, target_os = "macos")), allow(dead_code))]
impl CardClock {
    pub fn new() -> CardClock {
        CardClock(AtomicI64::new(UNKNOWN))
    }

    /// Карта открыта: на её часах сейчас `card` наносекунд.
    pub fn set(&self, card: u128) {
        self.0.store(now() as i64 - card as i64, SeqCst);
    }

    /// Момент `card` на часах карты — по общим часам.
    fn ours(&self, card: u128) -> u64 {
        match self.0.load(SeqCst) {
            UNKNOWN => now(),
            ahead => (card as i64).saturating_add(ahead).max(1) as u64,
        }
    }

    /// Когда станет слышен первый кадр блока, за которым пришла карта. `called` и `playback` —
    /// время вызова и время звука, которые назвала библиотека, `block` — сколько длится блок.
    pub fn heard_at(&self, called: u128, playback: u128, block: u64) -> u64 {
        let playback = self.ours(playback);
        if stamped_by_sound(self.ours(called).saturating_sub(now()), block) {
            playback.saturating_sub(block)
        } else {
            playback
        }
    }

    /// Когда записан первый кадр блока, который пришёл со входа. `called` и `captured` — время
    /// вызова и время записи, которые назвала библиотека.
    pub fn captured_at(&self, called: u128, captured: u128, block: u64) -> u64 {
        let captured = self.ours(captured);
        if stamped_by_sound(now().saturating_sub(self.ours(called)), block) {
            captured + block
        } else {
            captured
        }
    }
}

/// macOS вызывает обработчик не со временем вызова, а со временем самого звука: выхода — когда блок
/// пойдёт на карту, входа — когда он с неё пришёл. Библиотека cpal принимает это время за «сейчас»
/// и считает длину блока дважды. Узнать такое время легко: от «сейчас» оно отстоит (`apart`) почти
/// на блок. В Windows время звука и вызова названы верно.
fn stamped_by_sound(apart: u64, block: u64) -> bool {
    cfg!(target_os = "macos") && apart >= block / 2
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_clock_runs_forward_and_is_never_zero() {
        let first = now();
        assert!(first > 0);
        assert!(now() >= first);
    }

    #[test]
    fn frames_turn_into_time_and_back() {
        assert_eq!(frames_nanos(480, 48_000), 10_000_000);
        assert_eq!(nanos_frames(10_000_000, 48_000), 480);
        // третий кадр на 44,1 кГц — не целое число наносекунд, а обратно всё равно он
        for rate in [44_100, 48_000, 96_000, 192_000] {
            for frames in [0, 1, 3, 441, 1_000_003] {
                assert_eq!(nanos_frames(frames_nanos(frames, rate), rate), frames, "{rate}");
            }
        }
        // сутки записи счёт не переполняют
        assert_eq!(
            nanos_frames(frames_nanos(86_400 * 192_000, 192_000), 192_000),
            86_400 * 192_000
        );
    }

    #[test]
    fn a_card_tells_the_time_by_its_own_clock() {
        let card = CardClock::new();
        // на часах карты давно за полночь
        let start = 5_000_000_000_000u128;
        let before = now();
        card.set(start);
        let after = now();
        let heard = card.heard_at(start, start + 30_000_000, 10_000_000);
        assert!(
            (before + 30_000_000..=after + 30_000_000).contains(&heard),
            "{heard}"
        );
        let captured = card.captured_at(start, start - 12_000_000, 10_000_000);
        // «раньше» не уходит за ноль, даже если часы только пошли
        let low = before.saturating_sub(12_000_000).max(1);
        assert!((low..=after).contains(&captured), "{captured}");
    }

    #[test]
    fn an_unknown_card_clock_means_now() {
        let card = CardClock::new();
        let before = now();
        let heard = card.heard_at(77, 99, 10_000_000);
        assert!((before..=now()).contains(&heard));
    }
}
