//! Эффекты дорожки в проекте: цепочка, настройки, обход, отпечаток шума и файл проекта.

use mixpilot_editor_core::effect::{BAND_GAIN_MAX_DB, FREQ_MAX, FREQ_MIN, WIDTH_MIN};
use mixpilot_editor_core::{
    file, Action, ActionError, Band, BandKind, Denoise, EffectId, EffectKind, EffectType, Gate, NoiseProfile,
    Project, Time, TrackId,
};
use std::path::Path;

const RATE: u32 = 48_000;

fn apply(project: &mut Project, action: Action) -> mixpilot_editor_core::Outcome {
    let (next, outcome) = project
        .applied(&action)
        .unwrap_or_else(|e| panic!("действие {action:?} не выполнилось: {e}"));
    *project = next;
    outcome
}

fn fails(project: &Project, action: Action) -> ActionError {
    project.applied(&action).expect_err("действие должно отказать")
}

/// Проект с пустой дорожкой.
fn with_track() -> (Project, TrackId) {
    let mut project = Project::new(RATE);
    let outcome = apply(
        &mut project,
        Action::AddTrack {
            name: "Голос".into(),
            index: None,
        },
    );
    (project, outcome.track.unwrap())
}

fn add(project: &mut Project, track: TrackId, kind: EffectType, index: Option<usize>) -> EffectId {
    apply(
        project,
        Action::AddEffect {
            track,
            effect: kind.fresh(),
            index,
        },
    )
    .effect
    .unwrap()
}

fn chain(project: &Project, track: TrackId) -> Vec<(&'static str, bool)> {
    project
        .track(track)
        .unwrap()
        .fx
        .iter()
        .map(|e| (e.title(), e.enabled))
        .collect()
}

fn profile() -> NoiseProfile {
    NoiseProfile {
        rate: RATE,
        bins: (0..1025).map(|k| -70.0 - k as f32 * 0.01).collect(),
        from: Time::from_secs(12),
        len: Time::from_millis(1500),
    }
}

#[test]
fn effects_line_up_in_the_order_they_are_put() {
    let (mut project, track) = with_track();
    assert!(!project.track(track).unwrap().has_active_effects());
    let eq = add(&mut project, track, EffectType::Equalizer, None);
    let gate = add(&mut project, track, EffectType::Gate, None);
    // шумоподавление между ними: место в цепочке названо
    let denoise = add(&mut project, track, EffectType::Denoise, Some(1));
    assert_eq!(
        chain(&project, track),
        [("Эквалайзер", true), ("Шумоподавление", true), ("Гейт", true)]
    );
    assert!(project.track(track).unwrap().has_active_effects());
    let ids: Vec<EffectId> = project.track(track).unwrap().fx.iter().map(|e| e.id).collect();
    assert_eq!(ids, [eq, denoise, gate]);
    // номера эффектов из общего счётчика, они не совпадают с номерами дорожек
    assert!(eq.0 > track.0 && gate.0 > eq.0 && denoise.0 > gate.0);
    // место дальше конца — конец
    let last = add(&mut project, track, EffectType::Equalizer, Some(99));
    assert_eq!(project.track(track).unwrap().fx[3].id, last);

    // переставить: гейт первым, потом эквалайзер в самый конец
    apply(
        &mut project,
        Action::MoveEffect {
            track,
            effect: gate,
            index: 0,
        },
    );
    apply(
        &mut project,
        Action::MoveEffect {
            track,
            effect: eq,
            index: 10,
        },
    );
    let order: Vec<EffectId> = project.track(track).unwrap().fx.iter().map(|e| e.id).collect();
    assert_eq!(order, [gate, denoise, last, eq]);
    // на то же место — ничего не изменилось
    assert_eq!(
        fails(
            &project,
            Action::MoveEffect {
                track,
                effect: gate,
                index: 0
            }
        ),
        ActionError::Nothing("ничего не изменилось")
    );

    apply(
        &mut project,
        Action::RemoveEffect {
            track,
            effect: denoise,
        },
    );
    assert_eq!(
        chain(&project, track),
        [("Гейт", true), ("Эквалайзер", true), ("Эквалайзер", true)]
    );
    assert!(matches!(
        fails(
            &project,
            Action::RemoveEffect {
                track,
                effect: denoise
            }
        ),
        ActionError::Invalid(_)
    ));
    assert_eq!(
        fails(
            &project,
            Action::AddEffect {
                track: TrackId(999),
                effect: EffectType::Gate.fresh(),
                index: None
            }
        ),
        ActionError::NoTrack(TrackId(999))
    );
    assert_eq!(project.validate(), Ok(()));
}

#[test]
fn a_bypassed_effect_stays_in_the_chain() {
    let (mut project, track) = with_track();
    let gate = add(&mut project, track, EffectType::Gate, None);
    apply(
        &mut project,
        Action::SetEffectEnabled {
            track,
            effect: gate,
            enabled: false,
        },
    );
    assert_eq!(chain(&project, track), [("Гейт", false)]);
    assert!(!project.track(track).unwrap().has_active_effects());
    let on = Action::SetEffectEnabled {
        track,
        effect: gate,
        enabled: true,
    };
    assert_eq!(on.label(), "Включить эффект");
    apply(&mut project, on);
    assert!(project.track(track).unwrap().has_active_effects());
}

#[test]
fn equalizer_bands_stay_inside_their_limits() {
    let (mut project, track) = with_track();
    let eq = add(&mut project, track, EffectType::Equalizer, None);
    let mut notch = Band::new(BandKind::Notch, 2870.0);
    notch.width = 0.001;
    let mut loud = Band::new(BandKind::Peak, 50_000.0);
    loud.gain_db = 40.0;
    let mut low = Band::new(BandKind::HighPass, 100.0);
    low.freq = 1.0;
    apply(
        &mut project,
        Action::SetEqualizer {
            track,
            effect: eq,
            bands: vec![low, notch, loud],
        },
    );
    let EffectKind::Equalizer(settings) = &project.track(track).unwrap().fx[0].kind else {
        panic!("не эквалайзер");
    };
    let got: Vec<(BandKind, f32, f32, f32)> = settings
        .bands
        .iter()
        .map(|b| (b.kind, b.freq, b.gain_db, b.width))
        .collect();
    assert_eq!(
        got,
        [
            (BandKind::HighPass, FREQ_MIN, 0.0, 1.0),
            (BandKind::Notch, 2870.0, 0.0, WIDTH_MIN),
            (BandKind::Peak, FREQ_MAX, BAND_GAIN_MAX_DB, 1.0),
        ]
    );
    // не число — отказ, и не у эквалайзера полос не бывает
    let mut broken = Band::new(BandKind::Peak, 1000.0);
    broken.gain_db = f32::NAN;
    assert!(matches!(
        fails(
            &project,
            Action::SetEqualizer {
                track,
                effect: eq,
                bands: vec![broken]
            }
        ),
        ActionError::Invalid(_)
    ));
    let gate = add(&mut project, track, EffectType::Gate, None);
    assert!(matches!(
        fails(
            &project,
            Action::SetEqualizer {
                track,
                effect: gate,
                bands: Vec::new()
            }
        ),
        ActionError::Invalid(_)
    ));
    assert!(matches!(
        fails(
            &project,
            Action::SetEqualizer {
                track,
                effect: eq,
                bands: vec![Band::new(BandKind::Peak, 500.0); 17]
            }
        ),
        ActionError::Invalid(_)
    ));
}

#[test]
fn the_noise_profile_is_taken_and_dropped_as_its_own_step() {
    let (mut project, track) = with_track();
    let denoise = add(&mut project, track, EffectType::Denoise, None);
    let mode = |project: &Project| {
        let params = project.track(track).unwrap().fx[0].kind.params();
        (params[0].english, params[0].text.clone())
    };
    assert_eq!(mode(&project), ("Mode", "нет отпечатка: шум не убирается".into()));
    let take = Action::SetNoiseProfile {
        track,
        effect: denoise,
        profile: Some(profile()),
    };
    assert_eq!(take.label(), "Снять отпечаток шума");
    apply(&mut project, take);
    assert_eq!(mode(&project), ("Mode", "вычитание шума по отпечатку".into()));
    // глубина и порог отпечаток не трогают
    apply(
        &mut project,
        Action::SetDenoise {
            track,
            effect: denoise,
            reduction_db: 60.0,
            threshold_db: -3.5,
        },
    );
    let EffectKind::Denoise(settings) = &project.track(track).unwrap().fx[0].kind else {
        panic!("не шумоподавление");
    };
    assert_eq!((settings.reduction_db, settings.threshold_db), (40.0, -3.5));
    assert_eq!(settings.profile, Some(profile()));
    let params = project.track(track).unwrap().fx[0].kind.params();
    let shown: Vec<(&str, &str, String)> = params
        .iter()
        .map(|p| (p.name, p.english, p.text.clone()))
        .collect();
    assert_eq!(
        shown,
        [
            ("Режим", "Mode", "вычитание шума по отпечатку".to_string()),
            ("Глубина", "Reduction", "+40,0 дБ".to_string()),
            ("Порог", "Threshold", "−3,5 дБ".to_string()),
        ]
    );
    assert_eq!((params[1].value, params[2].value), (40.0, -3.5));

    // испорченный отпечаток не принимается
    let mut bad = profile();
    bad.bins.truncate(1000);
    assert!(matches!(
        fails(
            &project,
            Action::SetNoiseProfile {
                track,
                effect: denoise,
                profile: Some(bad)
            }
        ),
        ActionError::Invalid(_)
    ));
    let drop = Action::SetNoiseProfile {
        track,
        effect: denoise,
        profile: None,
    };
    assert_eq!(drop.label(), "Сбросить отпечаток шума");
    apply(&mut project, drop);
    assert_eq!(mode(&project).1, "нет отпечатка: шум не убирается");
}

#[test]
fn gate_settings_have_their_limits_and_names() {
    let (mut project, track) = with_track();
    let gate = add(&mut project, track, EffectType::Gate, None);
    let shown = |project: &Project| -> Vec<(&'static str, String)> {
        project.track(track).unwrap().fx[0]
            .kind
            .params()
            .into_iter()
            .map(|p| (p.english, p.text))
            .collect()
    };
    assert_eq!(
        shown(&project),
        [
            ("Threshold", "−45,0 дБ".to_string()),
            ("Attack", "1,0 мс".to_string()),
            ("Hold", "50 мс".to_string()),
            ("Release", "200 мс".to_string()),
            ("Range", "+40,0 дБ".to_string()),
        ]
    );
    apply(
        &mut project,
        Action::SetGate {
            track,
            effect: gate,
            gate: Gate {
                threshold_db: -100.0,
                attack_ms: 0.0,
                hold_ms: 5000.0,
                release_ms: 1.0,
                range_db: 200.0,
            },
        },
    );
    let EffectKind::Gate(settings) = project.track(track).unwrap().fx[0].kind else {
        panic!("не гейт");
    };
    assert_eq!(
        settings,
        Gate {
            threshold_db: -80.0,
            attack_ms: 0.1,
            hold_ms: 1000.0,
            release_ms: 5.0,
            range_db: 80.0
        }
    );
    assert!(matches!(
        fails(
            &project,
            Action::SetDenoise {
                track,
                effect: gate,
                reduction_db: 10.0,
                threshold_db: 0.0
            }
        ),
        ActionError::Invalid(_)
    ));
}

#[test]
fn effects_are_written_to_the_project_file_and_read_back() {
    let (mut project, track) = with_track();
    let eq = add(&mut project, track, EffectType::Equalizer, None);
    let mut hpf = Band::new(BandKind::HighPass, 100.0);
    hpf.enabled = false;
    apply(
        &mut project,
        Action::SetEqualizer {
            track,
            effect: eq,
            bands: vec![hpf, Band::new(BandKind::Notch, 2870.0)],
        },
    );
    let denoise = add(&mut project, track, EffectType::Denoise, None);
    apply(
        &mut project,
        Action::SetNoiseProfile {
            track,
            effect: denoise,
            profile: Some(profile()),
        },
    );
    let gate = add(&mut project, track, EffectType::Gate, None);
    apply(
        &mut project,
        Action::SetEffectEnabled {
            track,
            effect: gate,
            enabled: false,
        },
    );
    let dir = Path::new("/проекты");
    let text = file::to_text(&project, dir);
    // у эффекта вид словом, у полосы — словом из уроков; включённое не пишется
    assert!(text.contains("\"type\": \"eq\""), "{text}");
    assert!(text.contains("\"type\": \"hpf\""), "{text}");
    assert!(text.contains("\"type\": \"notch\""), "{text}");
    assert!(text.contains("\"type\": \"denoise\""), "{text}");
    assert!(text.contains("\"type\": \"gate\""), "{text}");
    assert_eq!(text.matches("\"enabled\": false").count(), 2, "{text}");
    assert!(!text.contains("\"enabled\": true"), "{text}");
    assert_eq!(file::from_text(&text, dir).unwrap(), project);

    // дорожка без эффектов пишется, как прежде: поля fx нет
    let (plain, _) = with_track();
    assert!(!file::to_text(&plain, dir).contains("\"fx\""));

    // настройки вне пределов в файле — файл не открывается
    let broken = text.replace("\"thresholdDb\": -45.0", "\"thresholdDb\": -500.0");
    assert_ne!(broken, text);
    assert!(file::from_text(&broken, dir).is_err());
    let doubled = text.replacen(&format!("\"id\": {}", gate.0), &format!("\"id\": {}", eq.0), 1);
    assert_ne!(doubled, text);
    assert!(file::from_text(&doubled, dir).is_err());
}

#[test]
fn a_fresh_effect_has_the_usual_settings() {
    assert_eq!(
        EffectType::Denoise.fresh(),
        EffectKind::Denoise(Denoise {
            reduction_db: 18.0,
            threshold_db: 6.0,
            profile: None
        })
    );
    assert_eq!(EffectType::Gate.fresh(), EffectKind::Gate(Gate::default()));
    assert_eq!(EffectType::Equalizer.fresh().describe(), "без полос");
    let notch = Band::new(BandKind::Notch, 2870.0);
    assert_eq!((notch.width, notch.gain_db, notch.enabled), (0.1, 0.0, true));
    assert_eq!(BandKind::from_code(" NOTCH "), Some(BandKind::Notch));
    assert_eq!(BandKind::from_code("band"), None);
    assert_eq!(
        EffectKind::Denoise(Denoise {
            profile: Some(profile()),
            ..Denoise::default()
        })
        .describe(),
        "отпечаток снят (1,5 с), глубина 18,0 дБ, порог +6,0 дБ"
    );
}
