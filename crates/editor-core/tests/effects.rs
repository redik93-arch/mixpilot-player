//! Эффекты дорожек и мастера в проекте: цепочка, настройки, обход, отпечаток шума, хвост
//! ревербератора и файл проекта.

use mixpilot_editor_core::effect::{BAND_GAIN_MAX_DB, FREQ_MAX, FREQ_MIN, WIDTH_MIN};
use mixpilot_editor_core::{
    file, Action, ActionError, Band, BandKind, ChainOf, Compressor, DeEsser, Denoise, EffectId, EffectKind,
    EffectType, Equalizer, Gate, Limiter, NoiseProfile, Project, Reverb, ReverbKind, Session, Time, TrackId,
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

fn add(project: &mut Project, of: impl Into<ChainOf>, kind: EffectType, index: Option<usize>) -> EffectId {
    apply(
        project,
        Action::AddEffect {
            chain: of.into(),
            effect: kind.fresh(),
            index,
        },
    )
    .effect
    .unwrap()
}

fn chain(project: &Project, of: impl Into<ChainOf>) -> Vec<(&'static str, bool)> {
    project
        .chain(of.into())
        .unwrap()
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
            chain: track.into(),
            effect: gate,
            index: 0,
        },
    );
    apply(
        &mut project,
        Action::MoveEffect {
            chain: track.into(),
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
                chain: track.into(),
                effect: gate,
                index: 0
            }
        ),
        ActionError::Nothing("ничего не изменилось")
    );

    apply(
        &mut project,
        Action::RemoveEffect {
            chain: track.into(),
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
                chain: track.into(),
                effect: denoise
            }
        ),
        ActionError::Invalid(_)
    ));
    assert_eq!(
        fails(
            &project,
            Action::AddEffect {
                chain: TrackId(999).into(),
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
            chain: track.into(),
            effect: gate,
            enabled: false,
        },
    );
    assert_eq!(chain(&project, track), [("Гейт", false)]);
    assert!(!project.track(track).unwrap().has_active_effects());
    let on = Action::SetEffectEnabled {
        chain: track.into(),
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
            chain: track.into(),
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
                chain: track.into(),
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
                chain: track.into(),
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
                chain: track.into(),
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
        chain: track.into(),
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
            chain: track.into(),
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
                chain: track.into(),
                effect: denoise,
                profile: Some(bad)
            }
        ),
        ActionError::Invalid(_)
    ));
    let drop = Action::SetNoiseProfile {
        chain: track.into(),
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
            chain: track.into(),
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
                chain: track.into(),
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
            chain: track.into(),
            effect: eq,
            bands: vec![hpf, Band::new(BandKind::Notch, 2870.0)],
        },
    );
    let denoise = add(&mut project, track, EffectType::Denoise, None);
    apply(
        &mut project,
        Action::SetNoiseProfile {
            chain: track.into(),
            effect: denoise,
            profile: Some(profile()),
        },
    );
    let gate = add(&mut project, track, EffectType::Gate, None);
    apply(
        &mut project,
        Action::SetEffectEnabled {
            chain: track.into(),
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

#[test]
fn a_new_band_and_a_new_effect_keep_their_limits() {
    // частота новой полосы в пределах слышимого, а без названного места — своя у каждого вида
    assert_eq!(Band::new(BandKind::Peak, 5.0).freq, FREQ_MIN);
    assert_eq!(Band::new(BandKind::LowPass, 96_000.0).freq, FREQ_MAX);
    let defaults: Vec<(BandKind, f32)> = BandKind::ALL
        .iter()
        .map(|kind| (*kind, Band::default_freq(*kind)))
        .collect();
    assert_eq!(
        defaults,
        [
            (BandKind::HighPass, 100.0),
            (BandKind::LowShelf, 200.0),
            (BandKind::Peak, 1000.0),
            (BandKind::Notch, 1000.0),
            (BandKind::HighShelf, 5000.0),
            (BandKind::LowPass, 10_000.0),
        ]
    );

    // эффект, который кладут в цепочку уже настроенным, тоже встаёт в пределы
    let (mut project, track) = with_track();
    let mut loud = Band::new(BandKind::Peak, 1000.0);
    loud.gain_db = 60.0;
    apply(
        &mut project,
        Action::AddEffect {
            chain: track.into(),
            effect: EffectKind::Equalizer(Equalizer { bands: vec![loud] }),
            index: None,
        },
    );
    let EffectKind::Equalizer(eq) = &project.track(track).unwrap().fx[0].kind else {
        panic!("не эквалайзер");
    };
    assert_eq!(eq.bands[0].gain_db, BAND_GAIN_MAX_DB);
    let deep = Gate {
        range_db: 500.0,
        ..Gate::default()
    };
    apply(
        &mut project,
        Action::AddEffect {
            chain: track.into(),
            effect: EffectKind::Gate(deep),
            index: None,
        },
    );
    let EffectKind::Gate(gate) = project.track(track).unwrap().fx[1].kind else {
        panic!("не гейт");
    };
    assert_eq!(gate.range_db, 80.0);
}

#[test]
fn broken_numbers_and_wrong_targets_are_refused() {
    let (mut project, track) = with_track();
    let gate = add(&mut project, track, EffectType::Gate, None);
    let denoise = add(&mut project, track, EffectType::Denoise, None);
    let set_gate = |effect, gate| Action::SetGate {
        chain: track.into(),
        effect,
        gate,
    };
    let broken = Gate {
        hold_ms: f32::NAN,
        ..Gate::default()
    };
    assert!(matches!(
        fails(&project, set_gate(gate, broken)),
        ActionError::Invalid(_)
    ));
    // настройки гейта ставятся только гейту
    assert!(matches!(
        fails(&project, set_gate(denoise, Gate::default())),
        ActionError::Invalid(_)
    ));
    // в отпечатке шума только числа
    for spoiled in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        let mut bad = profile();
        bad.bins[100] = spoiled;
        assert!(bad.validate().is_err(), "{spoiled}");
        assert!(matches!(
            fails(
                &project,
                Action::SetNoiseProfile {
                    chain: track.into(),
                    effect: denoise,
                    profile: Some(bad)
                }
            ),
            ActionError::Invalid(_)
        ));
    }
    assert!(profile().validate().is_ok());
}

#[test]
fn the_bands_of_an_equalizer_are_told_apart_in_its_description() {
    let mut cut = Band::new(BandKind::Peak, 400.0);
    cut.gain_db = -4.0;
    let eq = EffectKind::Equalizer(Equalizer {
        bands: vec![
            Band::new(BandKind::HighPass, 100.0),
            cut,
            Band::new(BandKind::Notch, 2500.0),
        ],
    });
    // в описании полосы через точку с запятой: внутри полосы уже есть запятая
    assert_eq!(
        eq.describe(),
        "ФВЧ 100 Гц; Полоса 400 Гц −4,0 дБ, 1,00 окт; Вырез 2,5 кГц, 0,10 окт"
    );
}

// ---------------------------------------------------------------- компрессор, де-эссер, лимитер, ревербератор

fn shown(project: &Project, track: TrackId, index: usize) -> Vec<(&'static str, &'static str, String)> {
    project.track(track).unwrap().fx[index]
        .kind
        .params()
        .into_iter()
        .map(|p| (p.name, p.english, p.text))
        .collect()
}

#[test]
fn the_menu_lists_seven_effects_in_the_order_of_a_voice_chain() {
    assert_eq!(
        EffectType::ALL.map(EffectType::title),
        [
            "Эквалайзер",
            "Шумоподавление",
            "Гейт",
            "Компрессор",
            "Де-эссер",
            "Лимитер",
            "Ревербератор"
        ]
    );
    for kind in EffectType::ALL {
        assert_eq!(kind.fresh().kind(), kind);
        assert!(!kind.hint().is_empty() && !kind.english().is_empty());
        // обычные настройки уже в своих пределах
        assert_eq!(kind.fresh().clamped().unwrap(), kind.fresh());
    }
}

#[test]
fn the_new_effects_show_their_settings_with_units() {
    let (mut project, track) = with_track();
    for kind in [
        EffectType::Compressor,
        EffectType::DeEsser,
        EffectType::Limiter,
        EffectType::Reverb,
    ] {
        add(&mut project, track, kind, None);
    }
    let text = |index: usize| -> Vec<(&'static str, &'static str, String)> { shown(&project, track, index) };
    let line = |name: &'static str, english: &'static str, value: &str| (name, english, value.to_string());
    assert_eq!(
        text(0),
        [
            line("Порог", "Threshold", "−18,0 дБ"),
            line("Отношение", "Ratio", "3:1"),
            line("Атака", "Attack", "10 мс"),
            line("Восстановление", "Release", "120 мс"),
            line("Колено", "Knee", "+6,0 дБ"),
            line("Усиление", "Makeup gain", "0,0 дБ"),
        ]
    );
    assert_eq!(
        text(1),
        [
            line("Частота", "Frequency", "6 кГц"),
            line("Порог", "Threshold", "−30,0 дБ"),
            line("Глубина", "Range", "+10,0 дБ"),
        ]
    );
    assert_eq!(
        text(2),
        [
            line("Усиление", "Gain", "0,0 дБ"),
            line("Потолок", "Ceiling", "−1,0 дБ"),
            line("Восстановление", "Release", "100 мс"),
        ]
    );
    assert_eq!(
        text(3),
        [
            line("Вид", "Type", "Зал"),
            line("Время", "Decay time", "2,2 с"),
            line("Предзадержка", "Pre-delay", "25 мс"),
            line("Срез низа", "Low cut", "120 Гц"),
            line("Затухание верхов", "High damping", "5 кГц"),
            line("Доля", "Mix", "20 %"),
        ]
    );
    // числа параметров — в тех же единицах, что написаны: доля в процентах, время в секундах
    let reverb = project.track(track).unwrap().fx[3].kind.params();
    assert!(reverb[0].value.is_nan());
    assert!((reverb[1].value - 2.2).abs() < 1e-6);
    assert!((reverb[5].value - 20.0).abs() < 1e-4);
    let comp = project.track(track).unwrap().fx[0].kind.params();
    assert_eq!(comp[1].value, 3.0);

    // и одной строкой, для решения преподавателя словами
    let said: Vec<String> = project
        .track(track)
        .unwrap()
        .fx
        .iter()
        .map(|e| e.kind.describe())
        .collect();
    assert_eq!(
        said,
        [
            "порог −18,0 дБ, отношение 3:1, атака 10 мс, восстановление 120 мс",
            "вокруг 6 кГц, порог −30,0 дБ, глубина 10,0 дБ",
            "потолок −1,0 дБ",
            "зал, время 2,2 с, доля 20 %",
        ]
    );
    let loud = EffectKind::Compressor(Compressor {
        ratio: 2.5,
        makeup_db: 4.0,
        ..Compressor::default()
    });
    assert_eq!(
        loud.describe(),
        "порог −18,0 дБ, отношение 2,5:1, атака 10 мс, восстановление 120 мс, усиление +4,0 дБ"
    );
    let pushed = EffectKind::Limiter(Limiter {
        gain_db: 6.0,
        ..Limiter::default()
    });
    assert_eq!(pushed.describe(), "потолок −1,0 дБ, усиление +6,0 дБ");
}

#[test]
fn the_compressor_curve_bends_at_the_threshold() {
    let hard = Compressor {
        threshold_db: -20.0,
        ratio: 4.0,
        knee_db: 0.0,
        ..Compressor::default()
    };
    // ниже порога не трогает, выше — оставляет четверть превышения
    assert_eq!(hard.reduction_db(-30.0), 0.0);
    assert_eq!(hard.reduction_db(-20.0), 0.0);
    assert!((hard.reduction_db(-8.0) + 9.0).abs() < 1e-5);
    assert!((hard.output_db(0.0) + 15.0).abs() < 1e-5);
    // колено: переход плавный, на пороге уже немного убавляет, за коленом совпадает с изломом
    let soft = Compressor {
        knee_db: 12.0,
        ..hard
    };
    assert_eq!(soft.reduction_db(-26.0), 0.0);
    assert!((soft.reduction_db(-20.0) + 0.75 * 36.0 / 24.0).abs() < 1e-5);
    assert!((soft.reduction_db(-14.0) - hard.reduction_db(-14.0)).abs() < 1e-5);
    let mut last = 0.0;
    for step in 0..=600 {
        let now = soft.reduction_db(-60.0 + step as f32 * 0.1);
        assert!(now <= last + 1e-6, "кривая идёт только вниз");
        last = now;
    }
    // отношение 1:1 ничего не сжимает, усиление поднимает всю кривую
    let flat = Compressor {
        ratio: 1.0,
        makeup_db: 5.0,
        ..hard
    };
    assert_eq!(flat.reduction_db(0.0), 0.0);
    assert_eq!(flat.output_db(-10.0), -5.0);
}

#[test]
fn settings_of_the_new_effects_stay_inside_their_limits() {
    let (mut project, track) = with_track();
    let comp = add(&mut project, track, EffectType::Compressor, None);
    let deesser = add(&mut project, track, EffectType::DeEsser, None);
    let limiter = add(&mut project, track, EffectType::Limiter, None);
    let reverb = add(&mut project, track, EffectType::Reverb, None);
    apply(
        &mut project,
        Action::SetCompressor {
            chain: track.into(),
            effect: comp,
            compressor: Compressor {
                threshold_db: -200.0,
                ratio: 0.2,
                attack_ms: 0.0,
                release_ms: 1.0,
                knee_db: 90.0,
                makeup_db: 60.0,
            },
        },
    );
    apply(
        &mut project,
        Action::SetDeEsser {
            chain: track.into(),
            effect: deesser,
            deesser: DeEsser {
                freq: 100.0,
                threshold_db: 12.0,
                range_db: 90.0,
            },
        },
    );
    apply(
        &mut project,
        Action::SetLimiter {
            chain: track.into(),
            effect: limiter,
            limiter: Limiter {
                gain_db: -6.0,
                ceiling_db: 3.0,
                release_ms: 0.0,
            },
        },
    );
    apply(
        &mut project,
        Action::SetReverb {
            chain: track.into(),
            effect: reverb,
            reverb: Reverb {
                kind: ReverbKind::Plate,
                decay_sec: 60.0,
                predelay_ms: -5.0,
                low_cut_hz: 5.0,
                damping_hz: 100.0,
                mix: 2.0,
            },
        },
    );
    let kinds: Vec<EffectKind> = project
        .track(track)
        .unwrap()
        .fx
        .iter()
        .map(|e| e.kind.clone())
        .collect();
    assert_eq!(
        kinds,
        [
            EffectKind::Compressor(Compressor {
                threshold_db: -60.0,
                ratio: 1.0,
                attack_ms: 0.1,
                release_ms: 10.0,
                knee_db: 24.0,
                makeup_db: 24.0,
            }),
            EffectKind::DeEsser(DeEsser {
                freq: 2000.0,
                threshold_db: 0.0,
                range_db: 24.0,
            }),
            EffectKind::Limiter(Limiter {
                gain_db: 0.0,
                ceiling_db: 0.0,
                release_ms: 10.0,
            }),
            EffectKind::Reverb(Reverb {
                kind: ReverbKind::Plate,
                decay_sec: 10.0,
                predelay_ms: 0.0,
                low_cut_hz: 20.0,
                damping_hz: 1000.0,
                mix: 1.0,
            }),
        ]
    );

    // настройки одного эффекта другому не подходят
    let wrong = [
        Action::SetCompressor {
            chain: track.into(),
            effect: limiter,
            compressor: Compressor::default(),
        },
        Action::SetDeEsser {
            chain: track.into(),
            effect: comp,
            deesser: DeEsser::default(),
        },
        Action::SetLimiter {
            chain: track.into(),
            effect: reverb,
            limiter: Limiter::default(),
        },
        Action::SetReverb {
            chain: track.into(),
            effect: deesser,
            reverb: Reverb::default(),
        },
    ];
    for action in wrong {
        assert!(matches!(fails(&project, action), ActionError::Invalid(_)));
    }
    // и нечисло не проходит
    assert!(matches!(
        fails(
            &project,
            Action::SetCompressor {
                chain: track.into(),
                effect: comp,
                compressor: Compressor {
                    ratio: f32::NAN,
                    ..Compressor::default()
                },
            }
        ),
        ActionError::Invalid(_)
    ));
    assert!(matches!(
        fails(
            &project,
            Action::SetReverb {
                chain: track.into(),
                effect: reverb,
                reverb: Reverb {
                    mix: f32::NAN,
                    ..Reverb::default()
                },
            }
        ),
        ActionError::Invalid(_)
    ));
    // у каждой настройки своё имя в журнале и в отмене
    let names = [
        (
            Action::SetCompressor {
                chain: track.into(),
                effect: comp,
                compressor: Compressor::default(),
            },
            "compressor",
            "Настройка компрессора",
        ),
        (
            Action::SetDeEsser {
                chain: track.into(),
                effect: deesser,
                deesser: DeEsser::default(),
            },
            "de-esser",
            "Настройка де-эссера",
        ),
        (
            Action::SetLimiter {
                chain: track.into(),
                effect: limiter,
                limiter: Limiter::default(),
            },
            "limiter",
            "Настройка лимитера",
        ),
        (
            Action::SetReverb {
                chain: track.into(),
                effect: reverb,
                reverb: Reverb::default(),
            },
            "reverb",
            "Настройка ревербератора",
        ),
    ];
    for (action, code, label) in names {
        assert_eq!((action.code(), action.label()), (code, label));
    }
}

#[test]
fn each_reverb_kind_has_its_usual_settings_and_keeps_the_mix() {
    assert_eq!(Reverb::default(), ReverbKind::Hall.usual());
    for kind in ReverbKind::ALL {
        let usual = kind.usual();
        assert_eq!(usual.kind, kind);
        assert_eq!(usual.clamped().unwrap(), usual);
    }
    // комната короче зала, пластина ярче обоих
    let (room, hall, plate) = (
        ReverbKind::Room.usual(),
        ReverbKind::Hall.usual(),
        ReverbKind::Plate.usual(),
    );
    assert!(room.decay_sec < plate.decay_sec && plate.decay_sec < hall.decay_sec);
    assert!(plate.damping_hz > room.damping_hz && room.damping_hz > hall.damping_hz);
    // смена вида ставит его обычные настройки, а долю отзвука оставляет
    let mine = Reverb {
        decay_sec: 4.0,
        mix: 0.35,
        ..hall
    };
    assert_eq!(mine.of_kind(ReverbKind::Room), Reverb { mix: 0.35, ..room });
    // хвост: предзадержка, время затухания и десятая секунды
    assert_eq!(hall.tail(), Time::from_millis(2200 + 25 + 100));
}

#[test]
fn a_reverb_makes_the_project_sound_longer_than_its_tape() {
    let (mut project, track) = with_track();
    // пустая дорожка с ревербератором не звучит
    let reverb = add(&mut project, track, EffectType::Reverb, None);
    assert_eq!(project.sound_end(), Time::ZERO);
    apply(
        &mut project,
        Action::ImportFile {
            path: "/записи/голос.wav".into(),
            sample_rate: RATE,
            channels: 1,
            frames: 3 * u64::from(RATE),
            track: Some(track),
            pos: Time::from_secs(1),
        },
    );
    let tail = Reverb::default().tail();
    assert_eq!(project.end(), Time::from_secs(4));
    assert_eq!(project.track(track).unwrap().tail(), tail);
    assert_eq!(project.sound_end(), Time::from_secs(4) + tail);
    // компрессор хвоста не даёт, второй ревербератор добавляет свой
    add(&mut project, track, EffectType::Compressor, None);
    assert_eq!(project.sound_end(), Time::from_secs(4) + tail);
    let second = apply(
        &mut project,
        Action::AddEffect {
            chain: track.into(),
            effect: EffectKind::Reverb(ReverbKind::Room.usual()),
            index: None,
        },
    )
    .effect
    .unwrap();
    assert_eq!(
        project.sound_end(),
        Time::from_secs(4) + tail + ReverbKind::Room.usual().tail()
    );
    // ревербератор в обходе не звучит
    for effect in [reverb, second] {
        apply(
            &mut project,
            Action::SetEffectEnabled {
                chain: track.into(),
                effect,
                enabled: false,
            },
        );
    }
    assert_eq!(project.sound_end(), project.end());
}

#[test]
fn a_project_with_the_new_effects_is_written_as_format_two() {
    let dir = Path::new("/проекты");
    let (mut project, track) = with_track();
    add(&mut project, track, EffectType::Equalizer, None);
    add(&mut project, track, EffectType::Gate, None);
    // без новых эффектов формат прежний: такой проект открывает и прежняя версия редактора
    let old = file::to_text(&project, dir);
    assert!(old.contains("\"version\": 1,"), "{old}");

    add(&mut project, track, EffectType::Compressor, None);
    add(&mut project, track, EffectType::DeEsser, None);
    add(&mut project, track, EffectType::Limiter, None);
    let reverb = add(&mut project, track, EffectType::Reverb, None);
    apply(
        &mut project,
        Action::SetReverb {
            chain: track.into(),
            effect: reverb,
            reverb: ReverbKind::Plate.usual(),
        },
    );
    let text = file::to_text(&project, dir);
    assert!(text.contains("\"version\": 2,"), "{text}");
    for kind in ["compressor", "de-esser", "limiter", "reverb"] {
        assert!(text.contains(&format!("\"type\": \"{kind}\"")), "{kind}: {text}");
    }
    // вид ревербератора записан словом в своём поле: слово type занято видом эффекта
    assert!(text.contains("\"space\": \"plate\""), "{text}");
    assert!(text.contains("\"decaySec\": 1.5"), "{text}");
    assert_eq!(file::from_text(&text, dir).unwrap(), project);
    // оба формата читаются
    assert!(file::from_text(&old, dir).is_ok());

    // настройки вне пределов в файле — файл не открывается
    let broken = text.replace("\"decaySec\": 1.5", "\"decaySec\": 500.0");
    assert_ne!(broken, text);
    assert!(file::from_text(&broken, dir).is_err());
    // незнакомый вид помещения — тоже
    let unknown = text.replace("\"space\": \"plate\"", "\"space\": \"cave\"");
    assert!(file::from_text(&unknown, dir).is_err());
}

#[test]
fn the_master_has_its_own_chain() {
    let (mut project, track) = with_track();
    assert!(!project.master.has_active_effects() && project.master.is_default());
    let eq = add(&mut project, ChainOf::Master, EffectType::Equalizer, None);
    let limiter = add(&mut project, ChainOf::Master, EffectType::Limiter, None);
    let compressor = add(&mut project, ChainOf::Master, EffectType::Compressor, Some(1));
    assert_eq!(
        chain(&project, ChainOf::Master),
        [("Эквалайзер", true), ("Компрессор", true), ("Лимитер", true)]
    );
    assert!(project.master.has_active_effects() && !project.master.is_default());
    // цепочка дорожки при этом пустая, а номера эффектов на весь проект одни
    assert_eq!(chain(&project, track), []);
    let gate = add(&mut project, track, EffectType::Gate, None);
    assert!(gate.0 > compressor.0 && compressor.0 > limiter.0 && limiter.0 > eq.0);
    assert!(project.effect(track.into(), gate).is_some());
    assert!(project.effect(ChainOf::Master, gate).is_none());

    // эффект мастера не достать через дорожку, эффект дорожки — через мастер
    for (chain, effect) in [(ChainOf::from(track), limiter), (ChainOf::Master, gate)] {
        for action in [
            Action::RemoveEffect { chain, effect },
            Action::MoveEffect {
                chain,
                effect,
                index: 0,
            },
            Action::SetEffectEnabled {
                chain,
                effect,
                enabled: false,
            },
            Action::SetLimiter {
                chain,
                effect,
                limiter: Limiter::default(),
            },
        ] {
            assert!(
                fails(&project, action.clone()).to_string().contains("эффекта"),
                "{action:?}"
            );
        }
    }

    // переставить, поставить в обход, настроить, убрать
    apply(
        &mut project,
        Action::MoveEffect {
            chain: ChainOf::Master,
            effect: limiter,
            index: 0,
        },
    );
    let outcome = apply(
        &mut project,
        Action::SetEffectEnabled {
            chain: ChainOf::Master,
            effect: compressor,
            enabled: false,
        },
    );
    assert_eq!(outcome.track, None, "действие над мастером дорожку не называет");
    assert_eq!(
        chain(&project, ChainOf::Master),
        [("Лимитер", true), ("Эквалайзер", true), ("Компрессор", false)]
    );
    apply(
        &mut project,
        Action::SetLimiter {
            chain: ChainOf::Master,
            effect: limiter,
            limiter: Limiter {
                gain_db: 4.0,
                // потолка выше нуля у лимитера нет, и число встаёт на край
                ceiling_db: 3.0,
                ..Limiter::default()
            },
        },
    );
    let EffectKind::Limiter(set) = project.effect(ChainOf::Master, limiter).unwrap().kind else {
        panic!("на месте лимитера другой эффект");
    };
    assert_eq!((set.gain_db, set.ceiling_db), (4.0, 0.0));
    apply(
        &mut project,
        Action::RemoveEffect {
            chain: ChainOf::Master,
            effect: eq,
        },
    );
    assert_eq!(
        chain(&project, ChainOf::Master),
        [("Лимитер", true), ("Компрессор", false)]
    );
    // цепочку дорожки всё это не задело
    assert_eq!(chain(&project, track), [("Гейт", true)]);
}

#[test]
fn every_effect_setting_works_on_the_master() {
    let (mut project, _) = with_track();
    let master = ChainOf::Master;
    let ids: Vec<EffectId> = EffectType::ALL
        .into_iter()
        .map(|kind| add(&mut project, master, kind, None))
        .collect();
    let of = |kind: EffectType| {
        ids[EffectType::ALL
            .iter()
            .position(|other| *other == kind)
            .expect("вид эффекта есть в списке")]
    };
    let before = project.clone();
    for action in [
        Action::SetEqualizer {
            chain: master,
            effect: of(EffectType::Equalizer),
            bands: vec![Band::new(BandKind::HighShelf, 9000.0)],
        },
        Action::SetDenoise {
            chain: master,
            effect: of(EffectType::Denoise),
            reduction_db: 12.0,
            threshold_db: 3.0,
        },
        Action::SetNoiseProfile {
            chain: master,
            effect: of(EffectType::Denoise),
            profile: Some(profile()),
        },
        Action::SetGate {
            chain: master,
            effect: of(EffectType::Gate),
            gate: Gate {
                threshold_db: -60.0,
                ..Gate::default()
            },
        },
        Action::SetCompressor {
            chain: master,
            effect: of(EffectType::Compressor),
            compressor: Compressor {
                ratio: 2.0,
                ..Compressor::default()
            },
        },
        Action::SetDeEsser {
            chain: master,
            effect: of(EffectType::DeEsser),
            deesser: DeEsser {
                range_db: 5.0,
                ..DeEsser::default()
            },
        },
        Action::SetLimiter {
            chain: master,
            effect: of(EffectType::Limiter),
            limiter: Limiter {
                release_ms: 200.0,
                ..Limiter::default()
            },
        },
        Action::SetReverb {
            chain: master,
            effect: of(EffectType::Reverb),
            reverb: Reverb {
                mix: 9.0,
                ..Reverb::default()
            },
        },
    ] {
        let changed: Vec<usize> = project
            .applied(&action)
            .unwrap_or_else(|e| panic!("{action:?}: {e}"))
            .0
            .master
            .fx
            .iter()
            .zip(&project.master.fx)
            .enumerate()
            .filter(|(_, (after, before))| after != before)
            .map(|(place, _)| place)
            .collect();
        assert_eq!(changed.len(), 1, "{action:?}: изменились места {changed:?}");
        apply(&mut project, action);
    }
    assert!(project
        .master
        .fx
        .iter()
        .zip(&before.master.fx)
        .all(|(after, before)| after != before && after.id == before.id));
    assert_eq!(project.validate(), Ok(()));
}

#[test]
fn master_effects_are_undone_one_by_one() {
    let mut session = Session::new(Project::new(RATE));
    let effect = session
        .apply(Action::AddEffect {
            chain: ChainOf::Master,
            effect: EffectType::Limiter.fresh(),
            index: None,
        })
        .unwrap()
        .effect
        .unwrap();
    session
        .apply(Action::SetLimiter {
            chain: ChainOf::Master,
            effect,
            limiter: Limiter {
                gain_db: 6.0,
                ..Limiter::default()
            },
        })
        .unwrap();
    let gain = |session: &Session| match session.project().master.fx.first().map(|e| &e.kind) {
        Some(EffectKind::Limiter(limiter)) => Some(limiter.gain_db),
        _ => None,
    };
    assert_eq!(gain(&session), Some(6.0));
    assert!(session.undo());
    assert_eq!(gain(&session), Some(Limiter::default().gain_db));
    assert!(session.undo());
    assert_eq!(gain(&session), None);
    assert!(session.project().master.is_default() && !session.can_undo());
    assert!(session.redo() && session.redo());
    assert_eq!(gain(&session), Some(6.0));
}

#[test]
fn the_reverb_of_the_master_rings_after_the_last_track() {
    let (mut project, track) = with_track();
    let reverb = add(&mut project, ChainOf::Master, EffectType::Reverb, None);
    // звука нет — нет и хвоста: пустой проект остаётся пустым
    assert_eq!(project.sound_end(), Time::ZERO);
    apply(
        &mut project,
        Action::ImportFile {
            path: "/записи/голос.wav".into(),
            sample_rate: RATE,
            channels: 1,
            frames: u64::from(RATE) * 10,
            track: Some(track),
            pos: Time::ZERO,
        },
    );
    let end = Time::from_secs(10);
    let tail = project.master.tail();
    assert!(tail > Time::from_millis(500), "{tail:?}");
    assert_eq!((project.end(), project.sound_end()), (end, end + tail));

    // хвост дорожки доигрывает первым, хвост мастера — после него
    let of_track = add(&mut project, track, EffectType::Reverb, None);
    let track_tail = project.track(track).unwrap().tail();
    assert_eq!(project.sound_end(), end + track_tail + tail);
    for (chain, effect, left) in [
        (ChainOf::Master, reverb, track_tail),
        (track.into(), of_track, Time::ZERO),
    ] {
        apply(
            &mut project,
            Action::SetEffectEnabled {
                chain,
                effect,
                enabled: false,
            },
        );
        assert_eq!(project.sound_end(), end + left, "в обходе хвоста нет");
    }
}

#[test]
fn a_project_with_master_effects_is_written_as_format_three() {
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
    let (mut project, track) = with_track();
    apply(&mut project, Action::SetMasterGain { gain_db: -2.0 });
    assert_eq!(version(&project), 1, "громкость мастера была и раньше");
    add(&mut project, track, EffectType::Compressor, None);
    assert_eq!(version(&project), 2);

    // даже привычный эквалайзер на мастере: прежняя версия его там не прочтёт
    let eq = add(&mut project, ChainOf::Master, EffectType::Equalizer, None);
    assert_eq!(version(&project), 3);
    let bypass = Action::SetEffectEnabled {
        chain: ChainOf::Master,
        effect: eq,
        enabled: false,
    };
    apply(&mut project, bypass);
    assert_eq!(version(&project), 3, "эффект в обходе тоже надо сохранить");
    let text = file::to_text(&project, dir);
    assert!(
        text.contains("\"master\": {\n      \"gainDb\": -2.0,\n      \"mute\": false,\n      \"fx\": ["),
        "{text}"
    );

    // эффектов на мастере не стало: файл опять открывает и прежняя версия
    apply(
        &mut project,
        Action::RemoveEffect {
            chain: ChainOf::Master,
            effect: eq,
        },
    );
    assert_eq!(version(&project), 2);
    assert!(!file::to_text(&project, dir).contains("\"fx\": []"));
}

#[test]
fn a_broken_master_chain_is_refused() {
    let dir = Path::new("/проекты");
    let (mut project, track) = with_track();
    let limiter = add(&mut project, ChainOf::Master, EffectType::Limiter, None);
    let gate = add(&mut project, track, EffectType::Gate, None);
    let reason = |project: &Project| project.validate().expect_err("проект испорчен");

    // настройка вне пределов
    let mut loud = project.clone();
    let EffectKind::Limiter(set) = &mut loud.master.fx[0].kind else {
        panic!("на мастере не лимитер");
    };
    set.ceiling_db = 5.0;
    let why = reason(&loud);
    assert!(why.starts_with("мастер: ") && why.contains("Лимитер"), "{why}");
    assert!(file::from_text(&file::to_text(&loud, dir), dir).is_err());

    // один номер у эффекта мастера и у эффекта дорожки
    let mut twins = project.clone();
    twins.master.fx[0].id = gate;
    assert!(reason(&twins).contains("эффект"), "{}", reason(&twins));
    // и номер, до которого счётчик ещё не дошёл
    let mut early = project.clone();
    early.master.fx[0].id = EffectId(early.next_id + 5);
    assert!(early.validate().is_err());
    assert_eq!(project.validate(), Ok(()));
    assert!(limiter != gate);
}
