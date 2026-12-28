//! Файл проекта: что в нём написано, как он сохраняется и что не открывается.

use mixpilot_editor_core::file::{self, FileError, Look};
use mixpilot_editor_core::{Action, Channels, FadeShape, Project, Time};
use std::fs;
use std::path::{Path, PathBuf};

/// Пустая папка для одного теста.
fn scratch(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join("editor-core-file")
        .join(name);
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn secs(s: f64) -> Time {
    Time::from_secs_f64(s)
}

fn path_text(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

/// Проект с записью по пути `media`, разрезом, фейдом, маркером и регионом.
fn sample_project(media: &Path) -> Project {
    let mut project = Project::new(48_000);
    let run = |project: &mut Project, action: Action| {
        let (next, outcome) = project.applied(&action).unwrap();
        *project = next;
        outcome
    };
    let outcome = run(
        &mut project,
        Action::ImportFile {
            path: path_text(media),
            sample_rate: 44_100,
            channels: 2,
            frames: 44_100 * 90,
            track: None,
            pos: Time::ZERO,
        },
    );
    let item = outcome.items[0];
    run(
        &mut project,
        Action::Split {
            items: vec![item],
            at: secs(30.0),
        },
    );
    run(
        &mut project,
        Action::SetFadeIn {
            item,
            len: secs(0.5),
            shape: FadeShape::Smooth,
        },
    );
    run(
        &mut project,
        Action::SetTrackGain {
            track: outcome.track.unwrap(),
            gain_db: -3.5,
        },
    );
    run(
        &mut project,
        Action::AddMarker {
            pos: secs(4.25),
            name: "начало".into(),
        },
    );
    run(
        &mut project,
        Action::AddRegion {
            from: secs(40.0),
            to: secs(50.0),
            name: "молитва".into(),
        },
    );
    project
}

#[test]
fn saved_project_opens_the_same() {
    let dir = scratch("round-trip");
    let project = sample_project(Path::new("/записи/вне проекта/проповедь.wav"));
    let path = dir.join("урок.mixproj");
    file::save(&path, &project).unwrap();
    assert_eq!(file::load(&path).unwrap(), project);
}

#[test]
fn recordings_inside_the_project_folder_move_with_it() {
    let dir = scratch("portable");
    let old = dir.join("проект");
    fs::create_dir_all(old.join("media")).unwrap();
    let project = sample_project(&old.join("media").join("проповедь.wav"));
    file::save(&old.join("урок.mixproj"), &project).unwrap();

    let text = fs::read_to_string(old.join("урок.mixproj")).unwrap();
    assert!(
        text.contains(r#""path": "media/проповедь.wav""#),
        "путь в файле относительный:\n{text}"
    );

    let new = dir.join("перенесли");
    fs::rename(&old, &new).unwrap();
    let opened = file::load(&new.join("урок.mixproj")).unwrap();
    assert_eq!(
        opened.sources[0].path,
        path_text(&new.join("media").join("проповедь.wav"))
    );
    assert_eq!(opened.tracks, project.tracks);
}

#[test]
fn saving_again_keeps_the_previous_file_as_backup() {
    let dir = scratch("backup");
    let path = dir.join("урок.mixproj");
    let first = sample_project(Path::new("/записи/проповедь.wav"));
    file::save(&path, &first).unwrap();
    assert!(
        !dir.join("урок.mixproj.bak").exists(),
        "у первого сохранения копии нет"
    );

    let (second, _) = first
        .applied(&Action::AddMarker {
            pos: secs(60.0),
            name: "конец".into(),
        })
        .unwrap();
    file::save(&path, &second).unwrap();
    assert_eq!(file::load(&path).unwrap(), second);
    assert_eq!(file::load(&dir.join("урок.mixproj.bak")).unwrap(), first);
    assert!(
        !dir.join("урок.mixproj.tmp").exists(),
        "временный файл не остаётся"
    );
}

#[test]
fn a_copy_is_written_like_the_project_but_keeps_no_backup() {
    let dir = scratch("copy");
    let path = dir.join("урок.mixproj.autosave");
    let first = sample_project(&dir.join("media").join("проповедь.wav"));
    file::save_copy(&path, &first, &Look::default()).unwrap();
    let (second, _) = first
        .applied(&Action::AddMarker {
            pos: secs(60.0),
            name: "конец".into(),
        })
        .unwrap();
    file::save_copy(&path, &second, &Look::default()).unwrap();
    assert_eq!(file::load(&path).unwrap(), second);
    // записи в папке копии записаны от неё, как в проекте
    let text = fs::read_to_string(&path).unwrap();
    assert!(text.contains(r#""path": "media/проповедь.wav""#), "{text}");
    assert!(!dir.join("урок.mixproj.autosave.bak").exists());
    assert!(!dir.join("урок.mixproj.autosave.tmp").exists());
}

#[test]
fn the_file_is_readable_text_with_a_stable_shape() {
    let mut project = Project::new(48_000);
    let (next, outcome) = project
        .applied(&Action::ImportFile {
            path: "/записи/а.wav".into(),
            sample_rate: 48_000,
            channels: 1,
            frames: 48_000,
            track: None,
            pos: Time::ZERO,
        })
        .unwrap();
    project = next;
    let (next, _) = project
        .applied(&Action::SetFadeOut {
            item: outcome.items[0],
            len: Time::from_millis(250),
            shape: FadeShape::EqualPower,
        })
        .unwrap();
    project = next;
    let text = file::to_text(&project, Path::new("/проекты"));
    // формат версии 1: меняется только вместе с номером версии и чтением старых файлов
    let expected = r#"{
  "format": "mixpilot-project",
  "version": 1,
  "ticksPerSecond": 705600000,
  "project": {
    "sampleRate": 48000,
    "sources": [
      {
        "id": 1,
        "path": "/записи/а.wav",
        "sampleRate": 48000,
        "channels": 1,
        "frames": 48000
      }
    ],
    "tracks": [
      {
        "id": 2,
        "name": "а",
        "gainDb": 0.0,
        "pan": 0.0,
        "mute": false,
        "solo": false,
        "items": [
          {
            "id": 3,
            "source": 1,
            "name": "а",
            "pos": 0,
            "len": 705600000,
            "offset": 0,
            "gainDb": 0.0,
            "mute": false,
            "fadeIn": {
              "len": 0,
              "shape": "linear"
            },
            "fadeOut": {
              "len": 176400000,
              "shape": "equal-power"
            }
          }
        ]
      }
    ],
    "markers": [],
    "nextId": 4
  }
}
"#;
    assert_eq!(text, expected);
    assert_eq!(file::from_text(&text, Path::new("/проекты")).unwrap(), project);
}

#[test]
fn how_the_project_lies_on_the_screen_is_kept_beside_it() {
    let dir = scratch("look");
    let path = dir.join("урок.mixproj");
    let project = sample_project(&dir.join("проповедь.wav"));
    let track = project.tracks[0].id;
    let look = Look {
        track_heights: [(track, 1.5)].into(),
    };
    file::save_with(&path, &project, &look).unwrap();
    assert_eq!(file::load_with(&path).unwrap(), (project.clone(), look.clone()));
    assert_eq!(file::load(&path).unwrap(), project, "проекту вид не мешает");
    // копия на случай сбоя помнит вид тоже
    file::save_copy(&path, &project, &look).unwrap();
    assert_eq!(file::load_with(&path).unwrap().1, look);

    // формат файла прежний: Studio, которая о виде не знает, откроет такой проект
    let text = fs::read_to_string(&path).unwrap();
    assert!(text.contains("\"version\": 1,"), "{text}");
    let height = format!(
        "  \"look\": {{\n    \"trackHeights\": {{\n      \"{}\": 1.5\n    }}\n  }}",
        track.0
    );
    assert!(text.contains(&height), "{text}");
    // рассказать не о чем — в файле о виде ни слова
    file::save_with(&path, &project, &Look::default()).unwrap();
    assert_eq!(fs::read_to_string(&path).unwrap(), file::to_text(&project, &dir));
    assert!(!fs::read_to_string(&path).unwrap().contains("look"));

    // непонятный вид — не повод не открыть проект
    for odd in [
        "null",
        "7",
        "[]",
        r#"{"trackHeights": 5}"#,
        r#"{"trackHeights": {"первая": 2}}"#,
        r#"{"trackHeights": {"2": "высокая"}, "zoom": 3}"#,
    ] {
        let place = height.split_once(": ").unwrap().1;
        fs::write(&path, text.replacen(place, odd, 1)).unwrap();
        let (read, look) = file::load_with(&path).unwrap_or_else(|why| panic!("{odd}: {why}"));
        assert_eq!((read, look), (project.clone(), Look::default()), "{odd}");
    }
    fs::write(
        &path,
        text.replacen("\"trackHeights\"", "\"zoom\": 3, \"trackHeights\"", 1),
    )
    .unwrap();
    assert_eq!(file::load_with(&path).unwrap().1, look, "лишнее пропускается");
}

#[test]
fn the_master_is_written_only_when_it_was_touched() {
    let dir = Path::new("/проекты");
    let mut project = Project::new(48_000);
    assert!(!file::to_text(&project, dir).contains("master"));
    project = project
        .applied(&Action::SetMasterGain { gain_db: -3.0 })
        .unwrap()
        .0;
    project = project.applied(&Action::SetMasterMute { mute: true }).unwrap().0;
    let text = file::to_text(&project, dir);
    assert!(
        text.contains("\"master\": {\n      \"gainDb\": -3.0,\n      \"mute\": true\n    }"),
        "{text}"
    );
    assert_eq!(file::from_text(&text, dir).unwrap(), project);

    // хватает чего-то одного: одной громкости или одного заглушения
    for action in [
        Action::SetMasterGain { gain_db: -3.0 },
        Action::SetMasterMute { mute: true },
    ] {
        let touched = Project::new(48_000).applied(&action).unwrap().0;
        let text = file::to_text(&touched, dir);
        assert!(text.contains("\"master\""), "{action:?}: {text}");
        assert_eq!(file::from_text(&text, dir).unwrap(), touched);
    }
}

#[test]
fn the_channel_mode_is_written_only_when_it_was_changed() {
    let dir = Path::new("/проекты");
    // запись вне папки проекта: путь к ней в файле один и тот же в Linux и в Windows
    let (project, _) = Project::new(48_000)
        .applied(&Action::ImportFile {
            path: "/записи/запись.wav".into(),
            sample_rate: 48_000,
            channels: 2,
            frames: 48_000,
            track: None,
            pos: Time::ZERO,
        })
        .unwrap();
    assert!(!file::to_text(&project, dir).contains("channels\": \"stereo"));
    let item = project.tracks[0].items[0].id;
    for mode in [Channels::MonoLeft, Channels::Reverse] {
        let (changed, _) = project
            .applied(&Action::SetItemChannels { item, channels: mode })
            .unwrap();
        let text = file::to_text(&changed, dir);
        assert!(
            text.contains(&format!(
                "\"mute\": false,\n            \"channels\": \"{}\",",
                mode.code()
            )),
            "{text}"
        );
        assert_eq!(file::from_text(&text, dir).unwrap(), changed);
    }
    // файл, где режима нет, открывается со стерео
    let text = file::to_text(&project, dir);
    assert_eq!(
        file::from_text(&text, dir).unwrap().tracks[0].items[0].channels,
        Channels::Stereo
    );
}

#[test]
fn the_volume_envelope_is_written_only_when_it_has_points() {
    let dir = Path::new("/проекты");
    let (mut project, outcome) = Project::new(48_000)
        .applied(&Action::ImportFile {
            path: "/записи/запись.wav".into(),
            sample_rate: 48_000,
            channels: 2,
            frames: 48_000 * 10,
            track: None,
            pos: Time::ZERO,
        })
        .unwrap();
    let track = outcome.track.unwrap();
    assert!(!file::to_text(&project, dir).contains("volumeEnvelope"));
    for (pos, gain_db) in [(secs(1.0), 0.0), (secs(1.5), -6.5)] {
        project = project
            .applied(&Action::AddEnvelopePoint { track, pos, gain_db })
            .unwrap()
            .0;
    }
    let text = file::to_text(&project, dir);
    let expected = format!(
        r#""solo": false,
        "volumeEnvelope": [
          {{
            "pos": {},
            "gainDb": 0.0
          }},
          {{
            "pos": {},
            "gainDb": -6.5
          }}
        ],
        "items": ["#,
        secs(1.0).0,
        secs(1.5).0
    );
    assert!(text.contains(&expected), "{text}");
    assert_eq!(file::from_text(&text, dir).unwrap(), project);

    // точки не по порядку или вне пределов: файл испорчен, и проект не открывается
    for broken in [
        text.replace("\"gainDb\": -6.5", "\"gainDb\": -60.0"),
        text.replace(&secs(1.5).0.to_string(), "0"),
        text.replace(&format!("\"pos\": {}", secs(1.0).0), "\"pos\": -1"),
    ] {
        match file::from_text(&broken, dir) {
            Err(FileError::Format(why)) => assert!(why.contains("огибающая дорожки"), "{why}"),
            other => panic!("испорченный файл открылся: {other:?}"),
        }
    }
}

#[test]
fn files_that_are_not_projects_are_refused_with_a_reason() {
    let dir = Path::new("/проекты");
    let reason = |text: &str| match file::from_text(text, dir) {
        Err(FileError::Format(why)) => why,
        other => panic!("ожидался отказ, а получилось {other:?}"),
    };
    assert!(reason("это не json").contains("не читается"));
    assert!(reason(r#"{"format":"other","version":1}"#).contains("не проект MixPilot Studio"));
    assert!(
        reason(r#"{"format":"mixpilot-project","version":7,"ticksPerSecond":705600000,"project":{}}"#)
            .contains("более новой версией")
    );
    assert!(
        reason(r#"{"format":"mixpilot-project","version":1,"ticksPerSecond":1000,"project":{}}"#)
            .contains("единица времени")
    );

    // элемент ссылается на запись, которой нет
    let good = file::to_text(&sample_project(Path::new("/записи/проповедь.wav")), dir);
    let broken = good.replacen(r#""source": 1"#, r#""source": 77"#, 1);
    assert_ne!(good, broken);
    assert!(
        reason(&broken).contains("на запись, которой нет"),
        "{}",
        reason(&broken)
    );

    let missing = file::load(Path::new("/нет/такого/файла.mixproj"));
    assert!(matches!(missing, Err(FileError::Io(..))));
}

#[test]
fn a_project_with_a_track_delay_is_written_as_format_four() {
    let dir = Path::new("/проекты");
    let version = |project: &Project| {
        let text = file::to_text(project, dir);
        assert_eq!(&file::from_text(&text, dir).unwrap(), project, "{text}");
        text.lines()
            .find_map(|line| line.trim().strip_prefix("\"version\": "))
            .expect("в файле есть номер формата")
            .trim_end_matches(',')
            .parse::<u32>()
            .unwrap()
    };
    let project = sample_project(Path::new("/записи/проповедь.wav"));
    assert_eq!(version(&project), 1);
    let track = project.tracks[0].id;
    let delayed = |project: &Project, ms: f64| {
        let action = Action::SetTrackDelay {
            track,
            delay: Time::from_millis_f64(ms),
        };
        project.applied(&action).unwrap().0
    };
    // без номера прежняя версия открыла бы проект и молча сыграла дорожку не на месте
    let late = delayed(&project, -42.05);
    assert_eq!(version(&late), 4);
    let text = file::to_text(&late, dir);
    assert!(text.contains("\"delay\": -29670480,"), "{text}");
    // задержки не стало: файл опять такой, какой читает и прежняя версия
    assert_eq!(
        file::to_text(&delayed(&late, 0.0), dir),
        file::to_text(&project, dir)
    );
    assert!(!file::to_text(&project, dir).contains("delay"));

    // набранное руками мимо пределов
    let broken = text.replacen("\"delay\": -29670480,", "\"delay\": 7056000000,", 1);
    let why = file::from_text(&broken, dir).unwrap_err().to_string();
    assert!(why.contains("задержка больше секунды"), "{why}");
}

#[test]
fn defaults_fill_in_fields_a_hand_written_file_leaves_out() {
    let text = r#"{
      "format": "mixpilot-project", "version": 1, "ticksPerSecond": 705600000,
      "project": {
        "sampleRate": 44100,
        "sources": [{"id": 1, "path": "media/a.wav", "sampleRate": 44100, "channels": 2, "frames": 441000}],
        "tracks": [{"id": 2, "name": "A", "items": [
          {"id": 3, "source": 1, "name": "a", "pos": 0, "len": 7056000000, "offset": 0}
        ]}],
        "nextId": 4
      }
    }"#;
    let project = file::from_text(text, Path::new("/проекты/урок")).unwrap();
    let item = &project.tracks[0].items[0];
    assert_eq!(item.len, secs(10.0));
    assert_eq!(item.fade_in.len, Time::ZERO);
    assert_eq!(project.tracks[0].gain_db, 0.0);
    assert!(project.markers.is_empty());
    assert!(project.master.is_default(), "файл без мастера: мастер на 0 дБ");
    assert!(project.sources[0].path.ends_with("a.wav") && project.sources[0].path.contains("урок"));
}
