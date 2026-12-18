//! Пики для индикаторов уровня: что каждая дорожка дала после своей громкости и панорамы и что
//! вышло из мастера. Пики считаются рядом со звуком и звука не меняют.

mod common;

use common::{bank, import, left, peak, right, run, scratch, sine, write_wav};
use mixpilot_editor_audio::{Levels, Mixer, SampleFormat, SourceBank, METER_TRACKS};
use mixpilot_editor_core::{Action, Project, Time, TrackId};

const RATE: u32 = 48_000;

/// Две дорожки: на первой стерео-синус (слева 0,5, справа 0,25), на второй моно-синус 0,4,
/// сдвинутый влево и тише на 6 дБ.
fn two_tracks(name: &str) -> (Project, SourceBank, TrackId, TrackId) {
    let dir = scratch(name);
    let frames = RATE as usize;
    let (l, r) = (sine(RATE, 1000.0, frames, 0.5), sine(RATE, 1000.0, frames, 0.25));
    let stereo: Vec<f32> = l.iter().zip(&r).flat_map(|(l, r)| [*l, *r]).collect();
    write_wav(&dir.join("a.wav"), RATE, 2, SampleFormat::Float32, &stereo);
    write_wav(
        &dir.join("b.wav"),
        RATE,
        1,
        SampleFormat::Float32,
        &sine(RATE, 500.0, frames, 0.4),
    );
    let mut project = Project::new(RATE);
    let (_, first) = import(&mut project, &dir.join("a.wav"), Time::ZERO, None);
    let (_, second) = import(&mut project, &dir.join("b.wav"), Time::ZERO, None);
    run(
        &mut project,
        Action::SetTrackGain {
            track: second,
            gain_db: -6.0,
        },
    );
    run(
        &mut project,
        Action::SetTrackPan {
            track: second,
            pan: -0.5,
        },
    );
    let bank = bank(&project);
    (project, bank, first, second)
}

/// Свести 0,1 с с пиками и вернуть звук и пики.
fn metered(project: &Project, bank: &SourceBank) -> (Vec<f32>, Levels) {
    let mut mixer = Mixer::new(RATE);
    mixer.set_metering(true);
    let mut out = vec![0.0f32; 4800 * 2];
    mixer.render(project, bank, 0, &mut out);
    (out, mixer.take_levels())
}

fn close(a: [f32; 2], b: [f32; 2]) -> bool {
    (a[0] - b[0]).abs() < 1e-6 && (a[1] - b[1]).abs() < 1e-6
}

#[test]
fn each_track_is_metered_after_its_fader_and_the_master_after_everything() {
    let (mut project, bank, first, second) = two_tracks("levels-tracks");
    let (out, levels) = metered(&project, &bank);
    // пики не меняют звука: сведение без них даёт те же сэмплы
    assert_eq!(out, common::mix(&project, &bank, RATE, 0, 4800));
    assert_eq!(levels.track(first), Some([0.5, 0.25]));
    // вторая дорожка тише на 6 дБ, а сдвиг влево наполовину убавляет правый канал
    let gain = 10f32.powf(-6.0 / 20.0);
    let second_peak = levels.track(second).unwrap();
    assert!(close(second_peak, [0.4 * gain, 0.2 * gain]), "{second_peak:?}");
    assert_eq!(levels.master, [peak(&left(&out)), peak(&right(&out))]);
    assert!(levels.master[0] > 0.5);

    // мастер тише: его пик опустился, а пики дорожек стоят до мастера и не изменились
    run(&mut project, Action::SetMasterGain { gain_db: -6.0 });
    let (quieter, after_master) = metered(&project, &bank);
    assert!(close(after_master.track(first).unwrap(), [0.5, 0.25]));
    assert!(close(after_master.track(second).unwrap(), second_peak));
    assert_eq!(
        after_master.master,
        [peak(&left(&quieter)), peak(&right(&quieter))]
    );
    assert!((after_master.master[0] / levels.master[0] - gain).abs() < 1e-3);

    // заглушённый мастер: в выходе тишина, индикатор мастера на нуле, дорожки живут
    run(&mut project, Action::SetMasterMute { mute: true });
    let (silent, muted) = metered(&project, &bank);
    assert!(silent.iter().all(|s| *s == 0.0));
    assert_eq!(muted.master, [0.0, 0.0]);
    assert!(close(muted.track(first).unwrap(), [0.5, 0.25]));
    assert!(close(muted.track(second).unwrap(), second_peak));
}

#[test]
fn a_track_is_metered_by_its_own_sound_even_below_zero_and_when_it_cancels_another() {
    let dir = scratch("levels-cancel");
    let frames = RATE as usize / 10;
    let tone = sine(RATE, 1000.0, frames, 0.5);
    let inverted: Vec<f32> = tone.iter().map(|s| -s).collect();
    for (name, samples) in [
        ("tone.wav", tone),
        ("inverted.wav", inverted),
        // звук, который весь ниже нуля, тоже даёт пик
        ("below.wav", vec![-0.3; frames]),
    ] {
        write_wav(&dir.join(name), RATE, 1, SampleFormat::Float32, &samples);
    }
    let mut project = Project::new(RATE);
    let (_, first) = import(&mut project, &dir.join("tone.wav"), Time::ZERO, None);
    let (_, second) = import(&mut project, &dir.join("inverted.wav"), Time::ZERO, None);
    let (_, third) = import(&mut project, &dir.join("below.wav"), Time::ZERO, None);
    run(
        &mut project,
        Action::SetTrackMute {
            track: third,
            mute: true,
        },
    );
    let bank = bank(&project);
    let (out, levels) = metered(&project, &bank);
    assert!(out.iter().all(|s| *s == 0.0), "дорожки гасят друг друга");
    assert_eq!(levels.track(first), Some([0.5, 0.5]));
    assert_eq!(
        levels.track(second),
        Some([0.5, 0.5]),
        "у второй дорожки свой звук, хотя в сумме тишина"
    );
    assert_eq!(levels.master, [0.0, 0.0]);

    run(
        &mut project,
        Action::SetTrackMute {
            track: third,
            mute: false,
        },
    );
    let (out, levels) = metered(&project, &bank);
    assert!(out.iter().all(|s| (*s + 0.3).abs() < 1e-6));
    assert!(close(levels.track(third).unwrap(), [0.3, 0.3]));
    assert!(close(levels.master, [0.3, 0.3]), "{:?}", levels.master);
}

#[test]
fn tracks_that_are_not_heard_are_not_metered() {
    let (mut project, bank, first, second) = two_tracks("levels-unheard");
    run(
        &mut project,
        Action::SetTrackMute {
            track: second,
            mute: true,
        },
    );
    let (out, levels) = metered(&project, &bank);
    assert_eq!(levels.tracks().len(), 1);
    assert_eq!(levels.track(second), None);
    assert_eq!(levels.master, [peak(&left(&out)), peak(&right(&out))]);
    assert_eq!(levels.master, [0.5, 0.25]);

    // соло у второй: первой не слышно, и её индикатор стоит
    run(
        &mut project,
        Action::SetTrackMute {
            track: second,
            mute: false,
        },
    );
    run(
        &mut project,
        Action::SetTrackSolo {
            track: second,
            solo: true,
        },
    );
    let (_, levels) = metered(&project, &bank);
    assert_eq!(levels.track(first), None);
    assert!(levels.track(second).is_some());

    // громкость дорожки на самом низу шкалы — тишина: дорожку не сводят и не меряют
    run(
        &mut project,
        Action::SetTrackGain {
            track: second,
            gain_db: -150.0,
        },
    );
    let (_, levels) = metered(&project, &bank);
    assert_eq!(levels.tracks().len(), 0);
}

#[test]
fn levels_add_up_until_they_are_taken() {
    let (project, bank, first, _) = two_tracks("levels-take");
    let mut mixer = Mixer::new(RATE);
    // без пиков сведение их не считает
    let mut out = vec![0.0f32; 480 * 2];
    mixer.render(&project, &bank, 0, &mut out);
    assert_eq!(mixer.take_levels(), Levels::default());

    mixer.set_metering(true);
    // первые 12 кадров синуса не доходят до вершины, следующие доходят
    let mut head = vec![0.0f32; 6 * 2];
    mixer.render(&project, &bank, 0, &mut head);
    let mut tail = vec![0.0f32; 12 * 2];
    mixer.render(&project, &bank, 6, &mut tail);
    let levels = mixer.take_levels();
    assert_eq!(levels.track(first), Some([0.5, 0.25]));
    // забранные пики начинаются заново
    assert_eq!(mixer.take_levels(), Levels::default());
    mixer.render(&project, &bank, 0, &mut head);
    // шестой кадр синуса в 48 кадров на период: 0,5 · sin(2π · 5/48)
    let early = mixer.take_levels().track(first).unwrap();
    let expected = 0.5 * (2.0 * std::f32::consts::PI * 5.0 / 48.0).sin();
    assert!((early[0] - expected).abs() < 1e-6, "{early:?}");
}

#[test]
fn levels_merge_by_the_loudest_and_keep_a_fixed_number_of_tracks() {
    let mut a = Levels::default();
    a.add_track(TrackId(1), [0.5, 0.1]);
    a.master = [0.5, 0.1];
    let mut b = Levels::default();
    b.add_track(TrackId(1), [0.2, 0.3]);
    b.add_track(TrackId(2), [0.7, 0.7]);
    b.master = [0.2, 0.9];
    a.merge(&b);
    assert_eq!(a.track(TrackId(1)), Some([0.5, 0.3]));
    assert_eq!(a.track(TrackId(2)), Some([0.7, 0.7]));
    assert_eq!(a.master, [0.5, 0.9]);
    // дорожки сверх предела индикатора не получают
    let mut many = Levels::default();
    for id in 0..METER_TRACKS as u64 + 5 {
        many.add_track(TrackId(id), [0.1, 0.1]);
    }
    assert_eq!(many.tracks().len(), METER_TRACKS);
    assert_eq!(many.track(TrackId(METER_TRACKS as u64)), None);
}
