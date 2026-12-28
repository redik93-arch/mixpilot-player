//! Задержка дорожки в звуке: вся дорожка звучит позже или раньше своего места на ленте, а внутри
//! неё ничего не меняется.

mod common;

use common::{bank, import, mix, mix_in_blocks, noise, run, scratch, secs, write_wav};
use mixpilot_editor_audio::{learn_noise, render_to_file, RenderSpec, SampleFormat, SourceBank, WavFile};
use mixpilot_editor_core::{
    Action, Compressor, Denoise, EffectId, EffectKind, FadeShape, Project, Time, TrackId,
};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU32};

const RATE: u32 = 48_000;
/// Столько кадров в миллисекунде.
const MS: i64 = 48;

fn delay(project: &mut Project, track: TrackId, ms: f64) {
    let delay = Time::from_millis_f64(ms);
    run(project, Action::SetTrackDelay { track, delay });
}

fn add(project: &mut Project, track: TrackId, effect: EffectKind) -> EffectId {
    let action = Action::AddEffect {
        chain: track.into(),
        effect,
        index: None,
    };
    run(project, action).effect.unwrap()
}

/// Шум на своей дорожке: в файле 24 бита, чтобы сравнивать бит в бит.
fn hiss(project: &mut Project, dir: &Path, name: &str, seed: u32, frames: usize, pos: Time) -> TrackId {
    let path = dir.join(name);
    write_wav(&path, RATE, 2, SampleFormat::Pcm24, &noise(seed, 2 * frames, 24));
    import(project, &path, pos, None).1
}

/// Две дорожки. На первой всё, что привязано к ленте: запись не с начала, фейды, огибающая.
fn two_tracks(name: &str) -> (Project, SourceBank, TrackId, TrackId) {
    let dir = scratch(name);
    let mut project = Project::new(RATE);
    let voice = hiss(&mut project, &dir, "voice.wav", 11, 30_000, secs(0.1));
    let item = project.track(voice).unwrap().items[0].id;
    for action in [
        Action::SetFadeIn {
            item,
            len: secs(0.05),
            shape: FadeShape::Smooth,
        },
        Action::SetFadeOut {
            item,
            len: secs(0.1),
            shape: FadeShape::Linear,
        },
        Action::AddEnvelopePoint {
            track: voice,
            pos: secs(0.3),
            gain_db: 0.0,
        },
        Action::AddEnvelopePoint {
            track: voice,
            pos: secs(0.4),
            gain_db: -12.0,
        },
        Action::SetTrackPan {
            track: voice,
            pan: 0.25,
        },
    ] {
        run(&mut project, action);
    }
    let music = hiss(&mut project, &dir, "music.wav", 12, 40_000, Time::ZERO);
    let bank = bank(&project);
    (project, bank, voice, music)
}

/// Проект, в котором осталась одна дорожка.
fn alone(project: &Project, track: TrackId) -> Project {
    let mut project = project.clone();
    project.tracks.retain(|have| have.id == track);
    project
}

#[test]
fn a_delayed_track_is_the_same_sound_later_or_earlier() {
    let (project, bank, voice, music) = two_tracks("track-delay-shift");
    let frames = 45_000usize;
    let own = |start, frames| mix(&alone(&project, voice), &bank, RATE, start, frames);
    let other = mix(&alone(&project, music), &bank, RATE, 0, frames);
    for ms in [42i64, -42, 1000, -1000] {
        let mut shifted = project.clone();
        delay(&mut shifted, voice, ms as f64);
        // дорожка целиком сдвинулась, с фейдами и огибающей, а соседняя стоит где стояла
        let want: Vec<f32> = own(-ms * MS, frames)
            .iter()
            .zip(&other)
            .map(|(voice, music)| voice + music)
            .collect();
        let heard = mix(&shifted, &bank, RATE, 0, frames);
        assert!(heard == want, "задержка {ms} мс");
        // и не зависит от того, какими кусками считают и с какого места
        let blocks = mix_in_blocks(&shifted, &bank, RATE, 0, frames, &[1, 77, 512, 4096]);
        assert!(blocks == want, "задержка {ms} мс, блоками");
        let part = mix(&shifted, &bank, RATE, 7_001, 3_000);
        assert!(
            part == want[7_001 * 2..10_001 * 2],
            "задержка {ms} мс, с середины"
        );
    }
    // до начала ленты места нет: у дорожки, которая звучит раньше, срезано то, что туда ушло
    let mut early = alone(&project, music);
    delay(&mut early, music, -10.0);
    let plain = mix(&alone(&project, music), &bank, RATE, 0, frames);
    let heard = mix(&early, &bank, RATE, 0, frames - 480);
    assert!(heard == plain[480 * 2..]);
    // нулевая задержка не меняет ничего
    let mut back = early.clone();
    delay(&mut back, music, 0.0);
    assert!(mix(&back, &bank, RATE, 0, frames) == plain);
}

#[test]
fn the_delay_is_taken_in_whole_frames_of_the_sound_card() {
    let (project, bank, voice, _) = two_tracks("track-delay-frames");
    let project = alone(&project, voice);
    for (rate, ms, frames) in [
        (48_000u32, 0.01, 0i64),
        (48_000, 0.02, 1),
        (48_000, -42.05, -2018),
        (44_100, 42.05, 1854),
        (96_000, 0.01, 1),
    ] {
        let mut shifted = project.clone();
        run(
            &mut shifted,
            Action::SetTrackGain {
                track: voice,
                gain_db: -1.0,
            },
        );
        let plain = mix(&shifted, &bank, rate, 9_000 - frames, 4_000);
        delay(&mut shifted, voice, ms);
        assert!(
            mix(&shifted, &bank, rate, 9_000, 4_000) == plain,
            "{ms} мс на {rate} Гц"
        );
    }
}

#[test]
fn the_effects_of_a_delayed_track_go_with_it() {
    let (project, _, voice, _) = two_tracks("track-delay-fx");
    let mut project = alone(&project, voice);
    let bank = bank(&project);
    // у шумоподавления своя задержка, у компрессора своя память
    let denoise = add(&mut project, voice, EffectKind::Denoise(Denoise::default()));
    let ranges = [(secs(0.2), secs(0.4))];
    let profile = learn_noise(&project, &bank, voice, denoise, &ranges).unwrap();
    let learnt = Action::SetNoiseProfile {
        chain: voice.into(),
        effect: denoise,
        profile: Some(profile.clone()),
    };
    run(&mut project, learnt);
    let squeeze = Compressor {
        threshold_db: -30.0,
        ratio: 6.0,
        ..Compressor::default()
    };
    add(&mut project, voice, EffectKind::Compressor(squeeze));

    let plain = mix(&project, &bank, RATE, 2_000, 30_000);
    for ms in [25i64, -25] {
        let mut shifted = project.clone();
        delay(&mut shifted, voice, ms as f64);
        let heard = mix(&shifted, &bank, RATE, 2_000 + ms * MS, 30_000);
        assert!(heard == plain, "задержка {ms} мс");
        // отпечаток шума снимают с того, что стоит на ленте под выделением: задержка ни при чём
        let again = learn_noise(&shifted, &bank, voice, denoise, &ranges).unwrap();
        assert_eq!(again, profile);
    }
}

#[test]
fn the_ready_file_holds_all_of_a_delayed_track() {
    let dir = scratch("track-delay-file");
    let mut project = Project::new(RATE);
    let samples = noise(21, 2 * 20_000, 24);
    write_wav(&dir.join("in.wav"), RATE, 2, SampleFormat::Pcm24, &samples);
    let (_, track) = import(&mut project, &dir.join("in.wav"), Time::ZERO, None);
    let render = |project: &Project, name: &str| {
        let spec = RenderSpec::whole_project(project, dir.join(name));
        let (progress, cancel) = (AtomicU32::new(0), AtomicBool::new(false));
        render_to_file(project, &bank(project), &spec, &progress, &cancel)
            .unwrap()
            .unwrap();
        let file = WavFile::open(&spec.path).unwrap();
        let mut heard = vec![0.0f32; file.info().frames as usize * 2];
        file.read(0, &mut heard, &mut Vec::new()).unwrap();
        heard
    };
    // позже: сначала тишина, а конец записи не обрезан
    delay(&mut project, track, 100.0);
    let late = render(&project, "late.wav");
    assert_eq!(late.len(), 2 * (20_000 + 4_800));
    assert!(late[..2 * 4_800].iter().all(|&s| s == 0.0));
    assert!(late[2 * 4_800..] == samples);
    // раньше: файл прежней длины, в конце тишина
    delay(&mut project, track, -100.0);
    let early = render(&project, "early.wav");
    assert_eq!(early.len(), samples.len());
    assert!(early[..2 * 15_200] == samples[2 * 4_800..]);
    assert!(early[2 * 15_200..].iter().all(|&s| s == 0.0));
}
