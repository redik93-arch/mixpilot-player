//! Готовый файл: что в него попадает и что остаётся на диске.

mod common;

use common::{bank, import, mix, noise, run, scratch, secs, write_wav};
use mixpilot_editor_audio::{render_to_file, RenderError, RenderSpec, SampleFormat, WavFile};
use mixpilot_editor_core::{Action, FadeShape, Project, Time};
use std::fs;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};

fn read_all(path: &Path) -> (WavFile, Vec<f32>) {
    let file = WavFile::open(path).unwrap();
    let info = file.info();
    let mut out = vec![0.0f32; info.frames as usize * info.channels as usize];
    file.read(0, &mut out, &mut Vec::new()).unwrap();
    (file, out)
}

/// Две дорожки: стерео с фейдами и моно на другой частоте.
fn sample_project(dir: &Path) -> Project {
    write_wav(
        &dir.join("a.wav"),
        48_000,
        2,
        SampleFormat::Pcm24,
        &noise(1, 2 * 40_000, 24),
    );
    write_wav(
        &dir.join("b.wav"),
        44_100,
        1,
        SampleFormat::Pcm16,
        &noise(2, 30_000, 16),
    );
    let mut project = Project::new(48_000);
    let (a, _) = import(&mut project, &dir.join("a.wav"), Time::ZERO, None);
    let (_, track) = import(&mut project, &dir.join("b.wav"), secs(0.25), None);
    run(
        &mut project,
        Action::SetFadeIn {
            item: a,
            len: secs(0.1),
            shape: FadeShape::Smooth,
        },
    );
    run(
        &mut project,
        Action::SetFadeOut {
            item: a,
            len: secs(0.2),
            shape: FadeShape::EqualPower,
        },
    );
    run(&mut project, Action::SetTrackPan { track, pan: 0.3 });
    // два шума по половине шкалы в сумме вышли бы за полную: вторую дорожку делаем тише
    run(&mut project, Action::SetTrackGain { track, gain_db: -9.0 });
    project
}

#[test]
fn the_file_holds_exactly_what_the_mixer_gives() {
    let dir = scratch("render-float");
    let project = sample_project(&dir);
    let bank = bank(&project);
    let mut spec = RenderSpec::whole_project(&project, dir.join("out.wav"));
    assert_eq!(
        (spec.sample_rate, spec.channels, spec.format),
        (48_000, 2, SampleFormat::Pcm24)
    );
    spec.format = SampleFormat::Float32;
    let progress = AtomicU32::new(0);
    let report = render_to_file(&project, &bank, &spec, &progress, &AtomicBool::new(false))
        .unwrap()
        .unwrap();
    // проект кончается там, где кончается последняя запись
    let frames = project.end().to_frames_ceil(48_000);
    assert_eq!(report.frames, frames as u64);
    assert_eq!(progress.load(Relaxed), 1000);
    let (file, samples) = read_all(&spec.path);
    assert_eq!(
        (file.info().sample_rate, file.info().channels, file.info().float),
        (48_000, 2, true)
    );
    let expected = mix(&project, &bank, 48_000, 0, frames as usize);
    assert!(samples == expected, "файл отличается от сведения");
    let peak = expected.iter().fold(0.0f32, |m, s| m.max(s.abs()));
    assert_eq!(report.peak, peak);
    assert_eq!(report.over, 0);
    assert!(!dir.join("out.wav.tmp").exists());
}

#[test]
fn the_master_is_in_the_finished_file() {
    let dir = scratch("render-master");
    let mut project = sample_project(&dir);
    let render = |project: &Project, name: &str| {
        let spec = RenderSpec::whole_project(project, dir.join(name));
        let report = render_to_file(
            project,
            &bank(project),
            &spec,
            &AtomicU32::new(0),
            &AtomicBool::new(false),
        )
        .unwrap()
        .unwrap();
        (report, read_all(&spec.path).1)
    };
    let (loud, _) = render(&project, "loud.wav");
    run(&mut project, Action::SetMasterGain { gain_db: -6.0 });
    let (quiet, samples) = render(&project, "quiet.wav");
    // в файле ровно то, что слышно: сведение вместе с мастером
    let frames = project.end().to_frames_ceil(48_000) as usize;
    let expected = mix(&project, &bank(&project), 48_000, 0, frames);
    let step = 1.0 / 8_388_608.0;
    assert!(samples
        .iter()
        .zip(&expected)
        .all(|(got, want)| (got - want).abs() <= step));
    assert!(
        (quiet.peak / loud.peak - 0.501).abs() < 0.01,
        "{} и {}",
        quiet.peak,
        loud.peak
    );

    // заглушённый мастер: готовый файл той же длины, но тихий
    run(&mut project, Action::SetMasterMute { mute: true });
    let (silent, samples) = render(&project, "silent.wav");
    assert_eq!(silent.frames, quiet.frames);
    assert_eq!(silent.peak, 0.0);
    assert!(samples.iter().all(|&s| s == 0.0));
}

#[test]
fn an_untouched_recording_comes_out_byte_for_byte() {
    let dir = scratch("render-identity");
    let samples = noise(9, 2 * 20_000, 24);
    write_wav(&dir.join("in.wav"), 44_100, 2, SampleFormat::Pcm24, &samples);
    let mut project = Project::new(44_100);
    import(&mut project, &dir.join("in.wav"), Time::ZERO, None);
    let spec = RenderSpec::whole_project(&project, dir.join("out.wav"));
    render_to_file(
        &project,
        &bank(&project),
        &spec,
        &AtomicU32::new(0),
        &AtomicBool::new(false),
    )
    .unwrap()
    .unwrap();
    assert_eq!(
        fs::read(dir.join("out.wav")).unwrap(),
        fs::read(dir.join("in.wav")).unwrap()
    );
}

#[test]
fn a_part_of_the_project_and_mono() {
    let dir = scratch("render-part");
    let project = sample_project(&dir);
    let bank = bank(&project);
    let spec = RenderSpec {
        path: dir.join("part.wav"),
        sample_rate: 44_100,
        channels: 1,
        format: SampleFormat::Float32,
        from: secs(0.2),
        to: secs(0.5),
    };
    let report = render_to_file(
        &project,
        &bank,
        &spec,
        &AtomicU32::new(0),
        &AtomicBool::new(false),
    )
    .unwrap()
    .unwrap();
    assert_eq!(report.frames, 13_230);
    let (file, samples) = read_all(&spec.path);
    assert_eq!((file.info().sample_rate, file.info().channels), (44_100, 1));
    // моно — полусумма каналов сведения на частоте файла
    let stereo = mix(&project, &bank, 44_100, 8820, 13_230);
    let expected: Vec<f32> = stereo.chunks_exact(2).map(|f| (f[0] + f[1]) * 0.5).collect();
    assert!(samples == expected);
}

#[test]
fn loud_sound_is_counted_and_clipped_in_integer_files() {
    let dir = scratch("render-over");
    write_wav(
        &dir.join("a.wav"),
        48_000,
        1,
        SampleFormat::Float32,
        &vec![0.5f32; 1000],
    );
    let mut project = Project::new(48_000);
    let (item, _) = import(&mut project, &dir.join("a.wav"), Time::ZERO, None);
    run(&mut project, Action::SetItemGain { item, gain_db: 12.0 });
    let spec = RenderSpec::whole_project(&project, dir.join("out.wav"));
    let report = render_to_file(
        &project,
        &bank(&project),
        &spec,
        &AtomicU32::new(0),
        &AtomicBool::new(false),
    )
    .unwrap()
    .unwrap();
    assert!((report.peak - 1.9905).abs() < 1e-3, "{}", report.peak);
    assert_eq!(report.over, 2000);
    let (_, samples) = read_all(&spec.path);
    assert!(samples.iter().all(|&s| s > 0.999 && s <= 1.0));
}

#[test]
fn cancelling_leaves_no_file_and_keeps_the_old_one() {
    let dir = scratch("render-cancel");
    let project = sample_project(&dir);
    let spec = RenderSpec::whole_project(&project, dir.join("out.wav"));
    fs::write(&spec.path, b"prezhnij fajl").unwrap();
    let result = render_to_file(
        &project,
        &bank(&project),
        &spec,
        &AtomicU32::new(0),
        &AtomicBool::new(true),
    )
    .unwrap();
    assert!(result.is_none());
    assert_eq!(fs::read(&spec.path).unwrap(), b"prezhnij fajl");
    assert!(!dir.join("out.wav.tmp").exists());

    // а законченный рендер прежний файл заменяет
    render_to_file(
        &project,
        &bank(&project),
        &spec,
        &AtomicU32::new(0),
        &AtomicBool::new(false),
    )
    .unwrap()
    .unwrap();
    assert!(WavFile::open(&spec.path).is_ok());
}

#[test]
fn nothing_to_render_and_nowhere_to_write() {
    let dir = scratch("render-errors");
    let empty = Project::new(48_000);
    let spec = RenderSpec::whole_project(&empty, dir.join("out.wav"));
    let never = AtomicBool::new(false);
    let result = render_to_file(&empty, &bank(&empty), &spec, &AtomicU32::new(0), &never);
    assert!(matches!(result, Err(RenderError::Empty)));
    assert!(!spec.path.exists());

    let project = sample_project(&dir);
    let mut spec = RenderSpec::whole_project(&project, dir.join("нет такой папки").join("out.wav"));
    let result = render_to_file(&project, &bank(&project), &spec, &AtomicU32::new(0), &never);
    match result {
        Err(RenderError::Io(path, _)) => assert!(path.to_string_lossy().ends_with("out.wav.tmp")),
        other => panic!("{other:?}"),
    }
    // конец левее начала
    spec.path = dir.join("out.wav");
    spec.from = secs(0.5);
    spec.to = secs(0.5);
    let result = render_to_file(&project, &bank(&project), &spec, &AtomicU32::new(0), &never);
    assert!(matches!(result, Err(RenderError::Empty)));
}
