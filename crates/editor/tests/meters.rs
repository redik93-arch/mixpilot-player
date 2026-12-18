//! Индикаторы уровня в редакторе: что звучит на каждой дорожке и на мастере, цифры пиков, их сброс
//! и то, что индикаторы забывают. Звук «играет» карта теста, экран заменяют вызовы `tick`.

mod common;

use common::{editor, scratch, steady_tone, Card, RATE};
use mixpilot_editor::editor::Editor;
use mixpilot_editor::meters::Channel;
use mixpilot_editor_core::{Action, TrackId};

/// Множитель громкости в децибелах.
fn gain(db: f32) -> f32 {
    10f32.powf(db / 20.0)
}

fn near(value: f32, wanted: f32) -> bool {
    (value - wanted).abs() < 1e-3
}

/// Редактор с двумя дорожками ровного тона на −6 дБFS: 440 Гц на первой, 660 Гц на второй.
fn two_tones(name: &str) -> (Editor, Card, TrackId, TrackId) {
    let dir = scratch(name);
    let (first, second) = (dir.join("первая.wav"), dir.join("вторая.wav"));
    steady_tone(&first, RATE, 3.0, 440.0, -6.0);
    steady_tone(&second, RATE, 3.0, 660.0, -6.0);
    let (mut editor, card) = editor();
    assert_eq!(editor.import_files(&[first, second]), 2);
    let tracks = &editor.project().tracks;
    let (a, b) = (tracks[0].id, tracks[1].id);
    (editor, card, a, b)
}

/// Звук идёт `frames` кадров, потом экран забирает пики.
fn listen(editor: &mut Editor, card: &mut Card, frames: usize) {
    assert_eq!(card.play(editor.player(), frames), frames);
    editor.tick();
}

#[test]
fn each_track_is_metered_after_its_gain_and_pan_and_the_master_after_everything() {
    let (mut editor, mut card, first, second) = two_tones("meters-levels");
    editor.apply(Action::SetTrackGain {
        track: first,
        gain_db: -6.0,
    });
    editor.apply(Action::SetTrackPan {
        track: second,
        pan: -1.0,
    });
    editor.set_master_gain(-3.0);
    assert_eq!(
        editor.meters().track(first),
        [Channel::default(); 2],
        "звука ещё не было"
    );
    editor.toggle_play();
    listen(&mut editor, &mut card, RATE as usize / 2);

    let [left, right] = editor.meters().track(first);
    assert!(
        near(left.peak, gain(-12.0)) && near(right.peak, gain(-12.0)),
        "{left:?} {right:?}"
    );
    assert!(
        (left.level_db + 12.0).abs() < 0.1,
        "столбик стоит на пике: {left:?}"
    );
    // вторая дорожка уведена влево: в правом канале её нет
    let [left, right] = editor.meters().track(second);
    assert!(near(left.peak, gain(-6.0)), "{left:?}");
    assert_eq!(right.peak, 0.0);
    assert_eq!(right.level_db, f32::NEG_INFINITY);
    // мастер — то, что ушло в карту: громче всего левый канал, где звучат обе дорожки
    let [left, right] = editor.meters().master();
    assert!(near(left.peak, card.peak), "{left:?} и карта {}", card.peak);
    assert!(near(right.peak, gain(-12.0) * gain(-3.0)), "{right:?}");
    assert!(editor.meters().moving());
}

#[test]
fn a_muted_master_is_silent_while_the_tracks_still_show_their_sound() {
    let (mut editor, mut card, first, _) = two_tones("meters-master-mute");
    editor.set_master_mute(true);
    editor.toggle_play();
    listen(&mut editor, &mut card, RATE as usize / 4);
    assert_eq!(card.peak, 0.0, "мастер заглушён: в карту идёт тишина");
    assert_eq!(editor.meters().master(), [Channel::default(); 2]);
    let [left, _] = editor.meters().track(first);
    assert!(
        near(left.peak, gain(-6.0)),
        "дорожку видно и при заглушённом мастере: {left:?}"
    );
}

#[test]
fn peaks_stay_after_the_sound_and_are_reset_one_meter_at_a_time() {
    let (mut editor, mut card, first, second) = two_tones("meters-reset");
    editor.toggle_play();
    listen(&mut editor, &mut card, RATE as usize / 4);
    editor.toggle_play();
    editor.tick();
    assert!(!editor.playing());
    // звук стоит, а цифры пиков на месте; столбики опускаются сами
    assert!(near(editor.meters().track(first)[0].peak, gain(-6.0)));
    assert!(editor.meters().moving());

    editor.reset_track_peak(first);
    assert_eq!(editor.meters().track(first)[0].peak, 0.0);
    assert_eq!(editor.meters().track(first)[1].peak, 0.0);
    assert!(
        near(editor.meters().track(second)[0].peak, gain(-6.0)),
        "соседняя дорожка не сброшена"
    );
    assert!(editor.meters().master()[0].peak > 0.0);
    editor.reset_master_peak();
    assert_eq!(editor.meters().master()[0].peak, 0.0);
    assert_eq!(editor.meters().master()[1].peak, 0.0);
    assert!(near(editor.meters().track(second)[0].peak, gain(-6.0)));
}

#[test]
fn the_meters_forget_a_removed_track_and_a_whole_closed_project() {
    let (mut editor, mut card, first, second) = two_tones("meters-forget");
    editor.toggle_play();
    listen(&mut editor, &mut card, RATE as usize / 4);
    assert!(editor.meters().track(second)[0].peak > 0.0);
    assert!(editor.remove_track(second));
    listen(&mut editor, &mut card, RATE as usize / 4);
    assert_eq!(
        editor.meters().track(second),
        [Channel::default(); 2],
        "дорожки нет"
    );
    assert!(editor.meters().track(first)[0].peak > 0.0);

    editor.new_project();
    editor.tick();
    assert_eq!(editor.meters().track(first), [Channel::default(); 2]);
    assert_eq!(editor.meters().master(), [Channel::default(); 2]);
    assert!(!editor.meters().moving());
}
