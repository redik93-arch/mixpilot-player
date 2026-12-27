//! Комната: в ней микрофон теста слышит колонку теста. Звук проходит от неё до микрофона путь, о
//! котором система программе не говорит.

use super::mic::Mic;
use super::{Card, RATE};
use mixpilot_editor_audio::clock;
use std::time::Duration;

const MS: u64 = 1_000_000;
/// Сколько вход слушает до первого звука, мс.
const EARLY: u64 = 200;
/// Сколько прошло с начала щелчков, мс: дольше, чем программа их слушает.
const AGO: u64 = 4_200;

/// Проиграть в карту `card` щелчки, которые программа только что пустила, и дать микрофону `mic` их
/// услышать на `late` мс позже, чем знает система. `loud` — во сколько раз громче или тише они
/// доходят.
///
/// Всё это уже прошло: щелчки начались [`AGO`] назад, и дожидаться их конца тесту не нужно.
pub fn carry(card: &mut Card, mic: &Mic, late: f64, loud: f32) {
    // часы звука идут от начала программы: первому измерению нужно, чтобы время накопилось
    while clock::now() < (AGO + EARLY) * MS {
        std::thread::sleep(Duration::from_millis(5));
    }
    let heard = clock::now() - AGO * MS;
    let sound = card.listen(RATE as usize * 9 / 2, heard);
    let frames = |ms: f64| (ms * f64::from(RATE) / 1000.0).round() as usize;
    let mut arrived = vec![0.0f32; frames(EARLY as f64 + late)];
    arrived.extend(sound.iter().map(|sample| sample * loud));
    // в комнате не бывает совсем тихо: шум на −60 дБ
    let mut seed = 1u32;
    for sample in &mut arrived {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        *sample += ((seed >> 16) as f32 / 32_768.0 - 1.0) * 0.001;
    }
    // микрофон включён во второй канал, в первом тишина
    let stereo: Vec<f32> = arrived.iter().flat_map(|sample| [0.0, *sample]).collect();
    mic.say(&stereo, heard - EARLY * MS);
}
