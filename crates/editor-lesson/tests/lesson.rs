//! Чтение файла урока.

mod common;

use common::{changed, lesson, lesson_dir, lesson_with_a_return, parse, FakeDisk, LESSON};
use mixpilot_editor_core::{BandKind, EffectType};
use mixpilot_editor_lesson::lesson::{
    effect_type_of, images_in, normalized, Anchor, AudioFormat, BandField, BandSel, Check, CheckKind, Disk,
    EnvelopeProp, Equals, FxProp, ItemProp, ItemSel, Lesson, MarkerProp, Near, ProjectProp, RelativeProp,
    RenderBounds, RenderFormat, ResultProp, SeenWhat, Severity, SourceProp, TrackProp, TrackRef, Versus,
    View, When, FILE,
};
use std::path::{Path, PathBuf};

#[test]
fn the_head_of_a_lesson_is_read() {
    let lesson = lesson();
    assert_eq!(lesson.id, "probe-cut-01");
    assert_eq!(lesson.title, "Пробный монтаж");
    assert_eq!(lesson.description, "Выдуманный урок для автотестов редактора.");
    assert_eq!(lesson.module, "Проба");
    assert_eq!(lesson.full_title(), "Проба · Пробный монтаж");
    assert_eq!(lesson.order, 9.1);
    assert_eq!(lesson.dir, lesson_dir());
    assert_eq!(lesson.theory_dir, lesson_dir().join("theory"));
    assert_eq!(
        lesson.material.as_deref(),
        Some(Path::new("/lessons/media/talk.wav"))
    );
    assert_eq!(lesson.screencast, Some(lesson_dir().join("screen.mp4")));
    assert_eq!(lesson.solution_after, 3);
    assert!(!lesson.ribbon);
    // отпечаток считается по тексту файла: поменялся урок — поменялся отпечаток
    assert_eq!(lesson.rev.len(), 16);
    assert_ne!(
        lesson.rev,
        parse(&changed("Пробный монтаж", "Пробный монтаж 2")).unwrap().rev
    );

    let render = lesson.render.as_ref().expect("у урока есть готовый файл");
    assert_eq!(render.format, RenderFormat::Wav);
    assert_eq!(render.bounds, RenderBounds::Project);
    assert_eq!((render.srate, render.channels), (None, None));
    let target = render.target.expect("названа цель");
    assert_eq!((target.lufs, target.true_peak), (Some(-16.0), Some(-1.0)));

    assert!(lesson.uses_reference());
    assert!(lesson.uses_render());
    assert!(lesson.uses_material_measure());
    assert_eq!(lesson.blockers(), Vec::<String>::new());
}

#[test]
fn a_lesson_names_its_project_and_the_teachers_solution() {
    // у урока свой проект, а файла .mixproj нет: проект соберётся из записи
    let lesson = lesson();
    assert!(lesson.own_project);
    assert_eq!(lesson.template, None);
    // решение преподавателя не названо: оно лежит под обычным именем
    assert_eq!(lesson.reference.project, lesson_dir().join("reference.mixproj"));
    assert_eq!(lesson.reference.wav, lesson_dir().join("reference.wav"));

    // шаблон редактора лежит рядом: берётся он
    let disk = FakeDisk {
        missing: Vec::new(),
        ..FakeDisk::default()
    };
    let with_template = Lesson::parse(&lesson_dir(), LESSON, &disk).unwrap();
    assert_eq!(
        with_template.template,
        Some(lesson_dir().join("template.mixproj"))
    );

    // решение названо своим именем и лежит в подпапке
    let moved = parse(&changed(
        "solutionAfter: 3",
        "solutionAfter: 3\nreference: answers/teacher.mixproj",
    ))
    .unwrap();
    assert_eq!(
        moved.reference.project,
        lesson_dir().join("answers/teacher.mixproj")
    );
    assert_eq!(moved.reference.wav, lesson_dir().join("answers/teacher.wav"));

    // урок без шаблона идёт в том проекте, который открыт
    let open = parse(&changed("template: template.mixproj\n", "")).unwrap();
    assert!(!open.own_project);
    assert_eq!(open.template, None);

    // проект чужой программы — ошибка, а не проект «из записи»
    refused(
        &changed("template: template.mixproj", "template: template.abc"),
        &[
            "в поле template стоит «template.abc»",
            "нужен проект Studio: template.mixproj",
        ],
    );
    refused(
        &changed("solutionAfter: 3", "solutionAfter: 3\nreference: answers/teacher"),
        &["в поле reference стоит «answers/teacher»"],
    );
}

#[test]
fn defaults_are_filled_in() {
    let text =
        "version: 2\nkind: editor\nid: probe-cut-01\ntitle: Коротко\nsteps:\n  - id: one\n    title: Шаг\n";
    let lesson = parse(text).unwrap();
    assert_eq!(lesson.description, "");
    assert_eq!(lesson.module, "");
    assert_eq!(lesson.full_title(), "Коротко");
    assert_eq!(lesson.order, 0.0);
    assert_eq!(lesson.material, None);
    assert_eq!(lesson.render, None);
    assert_eq!(lesson.solution_after, 2);
    assert!(lesson.ribbon);
    assert!(!lesson.own_project);
    assert_eq!(lesson.reference.project, lesson_dir().join("reference.mixproj"));
    let step = &lesson.steps[0];
    assert_eq!((step.text.as_str(), step.theory.as_deref()), ("", None));
    assert!(
        step.hints.is_empty() && step.checks.is_empty() && step.slides.is_empty() && step.quiz.is_empty()
    );
    assert!(lesson.quiz.is_empty());
    assert!(!lesson.uses_reference() && !lesson.uses_render() && !lesson.uses_material_measure());
}

#[test]
fn step_texts_get_the_facts_of_the_recording() {
    let lesson = lesson();
    let step = lesson.step("listen").expect("шаг есть");
    assert_eq!(step.title, "Послушай запись talk.wav");
    assert!(
        step.text
            .starts_with("Запись **talk.wav**: 48000 Гц, каналов: 2, 24 бит.\n"),
        "{}",
        step.text
    );
    assert_eq!(step.theory.as_deref(), Some("basics.md"));
    assert_eq!(step.screencast, Some((0.0, 42.5)));
    assert_eq!(step.hints.len(), 2);
    assert_eq!(step.slides.len(), 2);
    assert_eq!(step.slides[0].image.as_deref(), Some("img/wave.png"));
    assert_eq!(step.slides[1].image, None);
    assert_eq!(step.quiz.len(), 1);
    assert_eq!(step.quiz[0].answer, 0);
    assert_eq!(step.quiz[0].theory.as_deref(), Some("basics.md"));

    assert_eq!(lesson.quiz.len(), 2);
    assert_eq!(lesson.quiz[1].q, "Сколько бит в записи talk.wav?");
    assert_eq!(lesson.quiz[1].options, ["24", "8"]);
    assert_eq!(lesson.quiz[1].why, "");

    // {material} — полный путь к записи, как его пишет система
    let full = parse(&changed("Отрежь тишину", "Открой {material} и отрежь тишину")).unwrap();
    let path = normalized(&lesson_dir().join("../media/talk.wav"));
    assert_eq!(
        full.step("cut").unwrap().text,
        format!(
            "Открой {} и отрежь тишину в начале и поставь маркеры.",
            path.display()
        )
    );
}

#[test]
fn every_kind_of_check_is_read() {
    let lesson = lesson();
    let listen = &lesson.step("listen").unwrap().checks;
    // без своего имени проверка зовётся по шагу и номеру
    assert_eq!(listen[0].id, "listen-1");
    assert_eq!(listen[0].severity, Severity::Soft);
    assert_eq!(listen[0].message, "Запись прослушана");
    assert_eq!(
        listen[0].kind,
        CheckKind::Seen {
            what: SeenWhat::Playing,
            track: None
        }
    );
    assert_eq!(listen[1].id, "one-item");
    assert_eq!(listen[1].severity, Severity::Hard);
    assert_eq!(listen[1].theory.as_deref(), Some("basics.md"));
    assert_eq!(listen[1].when, When::Live);
    assert_eq!(listen[1].cond.equals, Some(Equals::Number(1.0)));
    assert_eq!(
        listen[1].kind,
        CheckKind::Item {
            track: TrackRef::Number(1),
            item: ItemSel::All,
            prop: ItemProp::Count
        }
    );
    assert_eq!(
        listen.iter().map(|check| check.type_name()).collect::<Vec<_>>(),
        ["seen", "item"]
    );

    let cut = &lesson.step("cut").unwrap().checks;
    let kinds: Vec<&str> = cut.iter().map(|check| check.type_name()).collect();
    assert_eq!(
        kinds,
        [
            "item", "item", "gap", "overlap", "marker", "marker", "marker", "region", "track", "track",
            "project", "project", "action", "action", "seen", "relative", "source", "source", "source"
        ]
    );
    assert_eq!(
        cut[0].kind,
        CheckKind::Item {
            track: TrackRef::Name("Речь".into()),
            item: ItemSel::First,
            prop: ItemProp::SrcStart
        }
    );
    assert_eq!(
        (cut[0].cond.near, cut[0].cond.tolerance),
        (Some(Near::Reference), Some(0.25))
    );
    assert!(cut[0].uses_reference());
    assert_eq!(
        cut[1].kind,
        CheckKind::Item {
            track: TrackRef::Number(1),
            item: ItemSel::Nth(2),
            prop: ItemProp::Name
        }
    );
    assert_eq!(cut[1].cond.matches.as_deref(), Some(r"talk\.wav$"));
    assert_eq!(
        cut[2].kind,
        CheckKind::Gap {
            track: TrackRef::Number(1),
            overlap: false
        }
    );
    assert_eq!(cut[2].cond.max, Some(0.05));
    assert_eq!(
        cut[3].kind,
        CheckKind::Gap {
            track: TrackRef::Number(1),
            overlap: true
        }
    );
    // маркер с именем без prop — «есть ли такой», без имени — «сколько их»
    assert_eq!(
        cut[4].kind,
        CheckKind::Marker {
            region: false,
            name: Some("начало".into()),
            prop: MarkerProp::Exists
        }
    );
    assert_eq!(
        cut[5].kind,
        CheckKind::Marker {
            region: false,
            name: Some("начало".into()),
            prop: MarkerProp::Pos
        }
    );
    assert_eq!(
        (cut[5].cond.near, cut[5].cond.tolerance),
        (Some(Near::Value(1.5)), Some(0.5))
    );
    assert!(!cut[5].uses_reference());
    assert_eq!(
        cut[6].kind,
        CheckKind::Marker {
            region: false,
            name: None,
            prop: MarkerProp::Count
        }
    );
    assert_eq!(
        cut[7].kind,
        CheckKind::Marker {
            region: true,
            name: Some("вступление".into()),
            prop: MarkerProp::Length
        }
    );
    assert_eq!(
        cut[8].kind,
        CheckKind::Track {
            track: None,
            prop: TrackProp::Count,
            to: None
        }
    );
    assert_eq!(
        cut[9].kind,
        CheckKind::Track {
            track: Some(TrackRef::Number(1)),
            prop: TrackProp::Mute,
            to: None
        }
    );
    assert_eq!(cut[9].cond.equals, Some(Equals::Flag(false)));
    // «частота как у записи» становится числом при чтении урока
    assert_eq!(
        cut[10].kind,
        CheckKind::Project {
            prop: ProjectProp::Srate
        }
    );
    assert_eq!(cut[10].cond.equals, Some(Equals::Number(48_000.0)));
    assert_eq!(
        cut[11].kind,
        CheckKind::Project {
            prop: ProjectProp::Saved
        }
    );
    assert_eq!(cut[11].cond.equals, Some(Equals::Flag(true)));
    // проверка по действиям мягкая, как бы её ни назвали
    assert_eq!(
        cut[12].kind,
        CheckKind::Action {
            names: vec!["Разрезать".into(), "split".into()],
            used: true
        }
    );
    assert_eq!(cut[12].severity, Severity::Soft);
    assert_eq!(
        cut[13].kind,
        CheckKind::Action {
            names: vec!["Удалить".into()],
            used: false
        }
    );
    assert_eq!(
        cut[14].kind,
        CheckKind::Seen {
            what: SeenWhat::Mute,
            track: Some(TrackRef::Number(1))
        }
    );
    assert_eq!(
        cut[15].kind,
        CheckKind::Relative {
            a: (TrackRef::Number(1), RelativeProp::Vol),
            b: (TrackRef::Number(2), RelativeProp::Pan)
        }
    );
    assert_eq!((cut[15].cond.min, cut[15].cond.max), (Some(-3.0), Some(3.0)));
    // без отрезков вырезанное берётся из решения преподавателя
    assert_eq!(
        cut[16].kind,
        CheckKind::Source {
            track: TrackRef::Number(1),
            prop: SourceProp::Removed,
            intervals: None,
            file: None
        }
    );
    assert!(cut[16].uses_reference());
    assert_eq!(
        cut[17].kind,
        CheckKind::Source {
            track: TrackRef::Number(1),
            prop: SourceProp::Kept,
            intervals: Some(vec![(1.5, 10.0), (12.0, 20.5)]),
            file: Some("talk.wav".into())
        }
    );
    assert_eq!(cut[17].cond.tolerance, Some(0.4));
    assert!(!cut[17].uses_reference());
    assert!(!cut[18].uses_reference(), "порядок кусков решения не требует");
    assert!(cut.iter().all(|check| check.when == When::Live));

    let export = &lesson.step("export").unwrap().checks;
    assert_eq!(
        export.iter().map(|check| check.type_name()).collect::<Vec<_>>(),
        ["render", "result", "result", "result", "result", "track", "envelope", "track"]
    );
    // готовый файл проверяется только по кнопке «Проверить»
    assert_eq!(
        export.iter().map(|check| check.when).collect::<Vec<_>>(),
        [
            When::Check,
            When::Check,
            When::Check,
            When::Check,
            When::Check,
            When::Live,
            When::Live,
            When::Live
        ]
    );
    assert_eq!(
        export[1].kind,
        CheckKind::Result {
            prop: ResultProp::Lufs
        }
    );
    assert_eq!(
        (export[1].cond.near, export[1].cond.tolerance),
        (Some(Near::Value(-16.0)), Some(1.0))
    );
    assert_eq!(
        export[3].kind,
        CheckKind::Result {
            prop: ResultProp::Clicks
        }
    );
    assert_eq!(
        (export[3].cond.vs, export[3].cond.max),
        (Some(Versus::Material), Some(0.0))
    );
    assert_eq!(export[4].cond.vs, Some(Versus::Reference));
    assert!(export[4].uses_reference());
}

#[test]
fn checks_the_editor_cannot_count_stop_a_lesson_only_when_hard() {
    let lesson = lesson();
    let export = &lesson.step("export").unwrap().checks;
    // мягкие непосчитанные проверки урок не останавливают
    assert_eq!(
        export[5].unsupported().as_deref(),
        Some("посылов в Studio пока нет")
    );
    assert_eq!(
        export[6].unsupported().as_deref(),
        Some("в Studio у дорожки есть только огибающая громкости (Volume)")
    );
    assert!(export[7].unsupported().is_some());
    assert!(export[..5].iter().all(|check| check.unsupported().is_none()));
    assert!(lesson.blockers().is_empty());

    let hard = parse(&changed(
        "        equals: 0\n        severity: soft\n        message: Посылов",
        "        equals: 0\n        message: Посылов",
    ))
    .unwrap();
    assert_eq!(
        hard.blockers(),
        ["шаг «export», проверка «export-6»: посылов в Studio пока нет"]
    );

    // у мастера редактор проверяет громкость, заглушение и эффекты, а соло у мастера нет
    let master = parse(&changed(
        "track: 1\n        prop: mute",
        "track: master\n        prop: mute",
    ))
    .unwrap();
    assert!(master.blockers().is_empty(), "{:?}", master.blockers());
    let master_solo = parse(&changed(
        "track: 1\n        prop: mute",
        "track: master\n        prop: solo",
    ))
    .unwrap();
    assert_eq!(
        master_solo.blockers(),
        ["шаг «cut», проверка «cut-10»: у мастера в Studio только громкость, заглушение и эффекты"]
    );

    // готовый файл, какого редактор не пишет
    let mp3 = parse(&changed(
        "format: wav",
        "format: mp3\n  channels: 1\n  srate: 44100",
    ))
    .unwrap();
    let blockers = mp3.blockers();
    assert_eq!(blockers.len(), 3, "{blockers:?}");
    assert!(blockers[0].contains("mp3") && blockers[1].contains("моно") && blockers[2].contains("частота"));
    let selection = parse(&changed("bounds: project", "bounds: timesel")).unwrap();
    assert_eq!(selection.blockers().len(), 1);

    for (from, to, why) in [
        ("prop: srcStart", "prop: fadeInShape", "форму фейда"),
        ("prop: srcStart", "prop: takeVol", "одна громкость"),
        (
            "prop: mute\n        equals: false",
            "prop: armed\n        equals: false",
            "записи со входов",
        ),
        (
            "track: 1\n        prop: mute\n        equals: false",
            "track: master\n        prop: pan\n        max: 0",
            "у мастера в Studio только",
        ),
        (
            "prop: mute\n        equals: false",
            "prop: folderDepth\n        equals: 0",
            "папок",
        ),
        (
            "prop: mute\n        equals: false",
            "prop: sends\n        equals: 0",
            "посылов",
        ),
        (
            "prop: saved\n        equals: true",
            "prop: tabs\n        equals: 1",
            "вкладок нет",
        ),
        ("what: mute\n        track: 1", "what: paused", "паузы"),
        (
            "prop: exists\n        message: Готовый",
            "prop: dither\n        equals: true\n        message: Готовый",
            "настроек готового файла",
        ),
    ] {
        let lesson = parse(&changed(from, to)).unwrap_or_else(|e| panic!("{to}: {e}"));
        let blockers = lesson.blockers();
        assert_eq!(blockers.len(), 1, "{to}: {blockers:?}");
        assert!(blockers[0].contains(why), "{to}: {blockers:?}");
    }
}

/// Урок с ошибкой автора: текст ошибки должен назвать место и суть.
#[track_caller]
fn refused(text: &str, parts: &[&str]) {
    let error = parse(text).expect_err("урок с ошибкой прочитался");
    for part in parts {
        assert!(error.contains(part), "в ошибке нет «{part}»: {error}");
    }
}

#[test]
fn a_broken_head_is_refused_with_the_place() {
    refused("", &["lesson.yaml пуст"]);
    refused("- 1\n- 2\n", &["урок: здесь нужен блок полей"]);
    refused("version: 2\n  kind: [", &["lesson.yaml не читается: строка"]);
    refused(
        &changed("version: 2", "version: 1"),
        &["Studio читает формат урока 2", "стоит 1"],
    );
    refused(&changed("version: 2\n", ""), &["урок: нет поля version"]);
    refused(
        &changed("kind: editor", "kind: mixer"),
        &["не урок курса «Звукоредактор»", "«mixer»"],
    );
    refused(
        &changed("id: probe-cut-01", "id: Probe Cut"),
        &["id «Probe Cut» не годится"],
    );
    refused(
        &changed("id: probe-cut-01", "id: probe-cut-02"),
        &["id урока «probe-cut-02» должен совпадать с именем папки «probe-cut-01»"],
    );
    refused(&changed("title: Пробный монтаж\n", ""), &["урок: нет поля title"]);
    refused(
        &changed("title: Пробный монтаж", "title: 15"),
        &["в поле title нужен текст"],
    );
    refused(
        &changed("title: Пробный монтаж", "title:"),
        &["урок: поле title пустое"],
    );
    refused(
        &changed("title: Пробный монтаж", "title: ' '"),
        &["урок: поле title пустое"],
    );
    refused(
        &changed("order: 9.1", "order: первый"),
        &["урок: в поле order нужно число"],
    );
    refused(
        &changed("solutionAfter: 3", "solutionAfter: -1"),
        &["solutionAfter нужно целое число не меньше 0"],
    );
    refused(
        &changed("solutionAfter: 3", "solutionAfter: 1.5"),
        &["solutionAfter нужно целое число"],
    );
    refused(
        &changed("ribbon: false", "ribbon: нет"),
        &["в поле ribbon нужно true или false"],
    );
    refused(
        &changed("ribbon: false", "ribbon: false\ncolour: red"),
        &[
            "урок: незнакомое поле colour",
            "Поля здесь: version, kind, id, title",
        ],
    );
    refused(
        &changed("format: wav", "format: ogg"),
        &["готовый файл (render)", "«ogg»", "wav, mp3, flac"],
    );
    refused(
        &changed("bounds: project", "bounds: project\n  channels: 6"),
        &["каналов (channels) один или два"],
    );
    refused(
        &changed("bounds: project", "bounds: project\n  srate: 500"),
        &["srate нужно целое число не меньше 8000"],
    );
    refused(
        &changed("truePeak: -1.0", "peak: -1.0"),
        &["цель готового файла", "незнакомое поле peak"],
    );
    refused(
        &changed("steps:\n", "steps: []\nold:\n"),
        &["в нём нет ни одного шага"],
    );
    refused(
        &changed("  - id: cut\n", "  - id: listen\n"),
        &["шаг «listen» встречается дважды"],
    );
    refused(
        &changed("  - id: cut\n", "  - id: Cut 2\n"),
        &["шаг 2: id «Cut 2» не годится"],
    );
    refused(
        &changed("    title: Убери лишнее\n", ""),
        &["шаг «cut»: нет поля title"],
    );

    // чего нет на диске
    let missing = |path: PathBuf| {
        let disk = FakeDisk {
            missing: vec![path],
            ..FakeDisk::default()
        };
        Lesson::parse(&lesson_dir(), LESSON, &disk).unwrap_err().0
    };
    let error = missing(PathBuf::from("/lessons/media/talk.wav"));
    assert!(
        error.starts_with("нет записи урока: ") && error.contains("talk.wav"),
        "{error}"
    );
    assert!(missing(lesson_dir().join("screen.mp4")).starts_with("нет скринкаста: "));
    assert_eq!(
        missing(lesson_dir().join("theory/basics.md")),
        "шаг «listen»: нет файла теории theory/basics.md"
    );
    assert_eq!(
        missing(lesson_dir().join("theory/img/wave.png")),
        "шаг «listen», картинка 1: нет файла theory/img/wave.png"
    );

    // запись не читается, а урок спрашивает её формат
    let disk = FakeDisk {
        format: Err("это не WAV".into()),
        ..FakeDisk::default()
    };
    let error = Lesson::parse(&lesson_dir(), LESSON, &disk).unwrap_err().0;
    assert_eq!(
        error,
        "{material.srate}: запись урока не читается как WAV: это не WAV"
    );

    // урок без записи, а в тексте её имя
    refused(
        &changed("material: ../media/talk.wav\ntemplate: template.mixproj\n", ""),
        &["{material.name}: у урока нет записи (поле material)"],
    );
    // свой проект, а собрать его не из чего
    let text = "version: 2\nkind: editor\nid: probe-cut-01\ntitle: Т\ntemplate: template.mixproj\nsteps:\n  - id: a\n    title: Ш\n";
    refused(text, &["проекту ученика не из чего собраться"]);
}

#[test]
fn broken_steps_are_refused_with_the_place() {
    refused(
        &changed(
            "screencast: { from: 0, to: 42.5 }",
            "screencast: { from: 50, to: 42.5 }",
        ),
        &["шаг «listen»: конец фрагмента скринкаста раньше начала"],
    );
    refused(
        &changed("screencast: { from: 0, to: 42.5 }", "screencast: { from: 0 }"),
        &["шаг «listen»: у фрагмента скринкаста нужны from и to"],
    );
    refused(
        &changed("screencast: screen.mp4\n", ""),
        &["шаг «listen»: фрагмент скринкаста задан, а у урока нет screencast"],
    );
    refused(
        &changed("      - Пробел включает воспроизведение.", "      - 12"),
        &["шаг «listen»: подсказка 12 должна быть текстом"],
    );
    refused(
        &changed(
            "      - text: А это подпись без картинки.",
            "      - image: img/wave.png",
        ),
        &["шаг «listen», картинка 2: нет поля text"],
    );
    // картинка названа в тексте задания, а файла нет
    let disk = FakeDisk {
        missing: vec![lesson_dir().join("theory/img/none.png")],
        ..FakeDisk::default()
    };
    let text = changed(
        "![Запись на ленте](img/wave.png)",
        "![Запись на ленте](img/wave.png) ![ещё](img/none.png)",
    );
    assert_eq!(
        Lesson::parse(&lesson_dir(), &text, &disk).unwrap_err().0,
        "шаг «listen»: в тексте стоит картинка img/none.png, а файла theory/img/none.png нет"
    );
    refused(
        &changed("        options: [Пробелом, Клавишей M]\n", ""),
        &["мини-тест, вопрос 1: нет вариантов ответа"],
    );
    refused(
        &changed("options: [Пробелом, Клавишей M]", "options: [Пробелом]"),
        &["шаг «listen», мини-тест, вопрос 1: вариантов ответа от двух до шести, а здесь 1"],
    );
    refused(
        &changed(
            "options: [Пробелом, Клавишей M]\n        answer: 0",
            "options: [Пробелом, Клавишей M]\n        answer: 2",
        ),
        &["верным назван вариант 2, а вариантов 2 (счёт с нуля)"],
    );
    refused(
        &changed(
            "options: [Пробелом, Клавишей M]\n        answer: 0",
            "options: [Пробелом, Клавишей M]",
        ),
        &["мини-тест, вопрос 1: не назван верный вариант"],
    );
    refused(
        &changed(
            "options: ['{material.bits}', '8']",
            "options: ['{material.bits}', 8]",
        ),
        &["тест урока, вопрос 2", "вариант ответа 8 должен быть текстом"],
    );
    refused(
        &changed(
            "quiz:\n  - q: Что показывает LUFS?",
            "quiz: []\nextra:\n  - q: Что показывает LUFS?",
        ),
        &["тест урока: вопросов от одного до 12, а здесь 0"],
    );
}

#[test]
fn broken_checks_are_refused_with_the_place() {
    refused(
        &changed(
            "      - type: seen\n        what: playing",
            "      - what: playing",
        ),
        &["шаг «listen», проверка «listen-1»: нет поля type"],
    );
    refused(
        &changed("type: gap", "type: hole"),
        &["шаг «cut», проверка «cut-3»: незнакомый вид проверки «hole»"],
    );
    refused(
        &changed("        message: Запись прослушана\n", ""),
        &["проверка «listen-1»: нет поля message"],
    );
    refused(
        &changed(
            "severity: soft\n        message: Запись прослушана",
            "severity: mild\n        message: Запись прослушана",
        ),
        &["в поле severity стоит «mild»", "hard, soft"],
    );
    refused(
        &changed("      - id: one-item", "      - id: listen-1"),
        &["шаг «listen»: проверка «listen-1» встречается дважды"],
    );
    refused(
        &changed("track: 1\n        prop: count", "prop: count"),
        &["проверка «one-item»: не названа дорожка (поле track)"],
    );
    refused(
        &changed("track: 1\n        prop: count", "track: 0\n        prop: count"),
        &["в поле track нужна дорожка: номер с единицы, имя или master"],
    );
    refused(
        &changed(
            "prop: count\n        equals: 1",
            "prop: colour\n        equals: 1",
        ),
        &["в поле prop стоит «colour»", "count, start, end"],
    );
    refused(
        &changed("prop: count\n        equals: 1", "equals: 1"),
        &["не сказано, что проверять у элемента"],
    );
    refused(
        &changed(
            "prop: srcStart\n        near: ref\n        tolerance: 0.25",
            "prop: chanMode\n        equals: mono-x",
        ),
        &["проверка «src-start»: режима каналов «mono-x» нет; есть stereo, reverse, mono, mono-l, mono-r"],
    );
    refused(
        &changed("item: first", "item: middle"),
        &["в поле item нужен номер элемента с единицы или first, last, all"],
    );
    refused(
        &changed("near: ref\n        tolerance: 0.25", "near: ref"),
        &["проверка «src-start»: near без допуска"],
    );
    refused(
        &changed(
            "near: ref\n        tolerance: 0.25",
            "near: ref\n        tolerance: 0",
        ),
        &["допуск tolerance должен быть больше нуля"],
    );
    refused(
        &changed(
            "near: ref\n        tolerance: 0.25",
            "near: teacher\n        tolerance: 1",
        ),
        &["в поле near нужно число или ref"],
    );
    refused(
        &changed(r"matches: 'talk\.wav$'", "matches: 'talk(wav'"),
        &["образец matches «talk(wav» не читается"],
    );
    refused(
        &changed("max: 0.05", "max: много"),
        &["проверка «cut-3»: в поле max нужно число"],
    );
    refused(
        &changed("max: 0.05", "max: 0.05\n        vs: ref"),
        &["проверка «cut-3»: незнакомое поле vs"],
    );
    refused(
        &changed(
            "name: начало\n        message: Есть",
            "prop: pos\n        message: Есть",
        ),
        &["marker prop: pos без имени"],
    );
    refused(
        &changed("track: 1\n        prop: mute", "prop: mute"),
        &["track prop: mute без дорожки"],
    );
    refused(
        &changed("track: 1\n        prop: mute", "track: 1\n        prop: sendTo"),
        &["sendTo без поля to"],
    );
    refused(
        &changed(
            "prop: saved\n        equals: true",
            "prop: saved\n        equals: material",
        ),
        &["equals: material бывает только у project prop: srate"],
    );
    refused(
        &changed("name: [Разрезать, split]", "name: []"),
        &["в поле name нужно название действия или их список"],
    );
    refused(
        &changed("name: [Разрезать, split]", "name: [Разрезать, 5]"),
        &["название действия 5 должно быть текстом"],
    );
    refused(
        &changed("used: false", "used: 0"),
        &["в поле used нужно true или false"],
    );
    refused(
        &changed("what: mute\n        track: 1", "what: mute"),
        &["seen mute без дорожки"],
    );
    refused(
        &changed("what: playing", "what: dancing"),
        &["в поле what стоит «dancing»"],
    );
    refused(
        &changed("what: playing", "what: playing\n        max: 1"),
        &["проверка «listen-1»: незнакомое поле max"],
    );
    refused(
        &changed("a: { track: 1 }", "a: { prop: vol }"),
        &["сторона a: не названа дорожка"],
    );
    refused(
        &changed("        b: { track: 2, prop: pan }\n", ""),
        &["проверка «cut-16»: нет поля b"],
    );
    refused(
        &changed("intervals: [[1.5, 10], [12, 20.5]]", "intervals: [[10, 1.5]]"),
        &["intervals — пары [от, до]"],
    );
    refused(
        &changed("intervals: [[1.5, 10], [12, 20.5]]", "intervals: []"),
        &["список intervals пуст"],
    );
    refused(
        &changed("prop: order", "prop: order\n        intervals: [[1, 2]]"),
        &["source prop: order не берёт intervals"],
    );
    refused(
        &changed("vs: material", "vs: template"),
        &["в поле vs стоит «template», а нужно material или ref"],
    );

    // готовый файл проверяют, а в уроке про него ни слова
    let without_render = LESSON.replacen(
        "render:\n  format: wav\n  bounds: project\n  target: { lufs: -16, truePeak: -1.0 }\n",
        "",
        1,
    );
    assert_ne!(without_render, LESSON);
    refused(
        &without_render,
        &["проверка «export-1»: render prop: exists, а у урока нет блока render"],
    );
    let text = without_render.replacen(
        "      - type: render\n        prop: exists\n        message: Готовый файл собран\n",
        "",
        1,
    );
    assert_ne!(text, without_render);
    refused(
        &text,
        &["проверкам по готовому файлу (type: result) нужен блок render у урока"],
    );
}

#[test]
fn a_check_can_wait_for_another_check_of_its_step() {
    let text = lesson_with_a_return();
    let lesson = parse(&text).unwrap();
    let checks = &lesson.step("cut").unwrap().checks;
    let released = checks.iter().find(|check| check.id == "released").unwrap();
    assert_eq!(released.after.as_deref(), Some("pressed"));
    // без поля after проверка никого не ждёт
    assert!(checks
        .iter()
        .filter(|check| check.id != "released")
        .all(|check| check.after.is_none()));

    // ждать можно только проверку того же шага
    refused(
        &text.replacen("after: pressed", "after: one-item", 1),
        &["шаг «cut»: проверка «released» ждёт проверку «one-item» (поле after), а выше в этом шаге такой нет"],
    );
    // и только ту, что стоит выше: ни себя, ни следующую
    refused(
        &text.replacen("after: pressed", "after: released", 1),
        &[
            "проверка «released» ждёт проверку «released»",
            "выше в этом шаге такой нет",
        ],
    );
    let swapped = text.replacen("        after: pressed\n", "", 1).replacen(
        "      - id: pressed\n",
        "      - id: pressed\n        after: released\n",
        1,
    );
    assert!(swapped.contains("after: released"));
    refused(
        &swapped,
        &[
            "проверка «pressed» ждёт проверку «released»",
            "выше в этом шаге такой нет",
        ],
    );
    // проверку по готовому файлу не ждут: она считается только по кнопке
    let after_render = changed(
        "        equals: 0\n        severity: soft\n        message: Посылов с дорожки нет\n",
        "        equals: 0\n        severity: soft\n        after: export-1\n        message: Посылов с дорожки нет\n",
    );
    refused(
        &after_render,
        &[
            "шаг «export»: проверка «export-6» ждёт проверку «export-1» (поле after)",
            "считается только по кнопке «Проверить»",
        ],
    );
    // а проверка по готовому файлу ждать живую может
    let render_after = changed(
        "      - type: result\n        prop: lufs\n",
        "      - type: result\n        after: export-1\n        prop: lufs\n",
    );
    refused(&render_after, &["считается только по кнопке «Проверить»"]);
    let render_after = changed(
        "      - type: render\n        prop: exists\n        message: Готовый файл собран\n",
        "      - id: quiet\n        type: track\n        track: 1\n        prop: mute\n        equals: false\n        \
         message: Дорожка звучит\n      - type: render\n        after: quiet\n        prop: exists\n        \
         message: Готовый файл собран\n",
    );
    let lesson = parse(&render_after).unwrap();
    let built = &lesson.step("export").unwrap().checks[1];
    assert_eq!((built.when, built.after.as_deref()), (When::Check, Some("quiet")));
}

/// Урок с местом окна у первого шага.
fn with_anchor(name: &str) -> String {
    changed(
        "    theory: basics.md\n    screencast",
        &format!("    theory: basics.md\n    anchor: {name}\n    screencast"),
    )
}

#[test]
fn a_lesson_in_hints_names_the_places_of_the_window() {
    // обычный урок идёт панелью, и мест окна у него нет
    let plain = lesson();
    assert_eq!(plain.view, View::Pane);
    assert!(plain.steps.iter().all(|step| step.anchor.is_none()));

    let text = with_anchor("transport")
        .replacen("ribbon: false", "ribbon: false\nview: tour", 1)
        .replacen(
            "      - text: А это подпись без картинки.",
            "      - text: А это подпись без картинки.\n        anchor: play",
            1,
        );
    let tour = parse(&text).unwrap();
    assert_eq!(tour.view, View::Tour);
    let step = &tour.steps[0];
    assert_eq!(step.anchor, Some(Anchor::Transport));
    assert_eq!(step.slides[0].anchor, None);
    assert_eq!(step.slides[1].anchor, Some(Anchor::Play));
    assert_eq!(tour.steps[1].anchor, None);
    assert_eq!(
        parse(&changed("ribbon: false", "ribbon: false\nview: pane"))
            .unwrap()
            .view,
        View::Pane
    );

    // каждое место читается по своему имени, и имена не повторяются
    let mut names: Vec<&str> = Anchor::ALL.iter().map(|anchor| anchor.name()).collect();
    for anchor in Anchor::ALL {
        assert_eq!(
            parse(&with_anchor(anchor.name())).unwrap().steps[0].anchor,
            Some(anchor)
        );
    }
    names.sort_unstable();
    names.dedup();
    assert_eq!(names.len(), Anchor::ALL.len());
}

#[test]
fn an_unknown_view_or_place_is_refused_with_the_choices() {
    refused(
        &changed("ribbon: false", "ribbon: false\nview: popup"),
        &["урок: в поле view стоит «popup», а нужно одно из: pane, tour"],
    );
    refused(
        &with_anchor("nowhere"),
        &[
            "шаг «listen»: в поле anchor стоит «nowhere», а нужно одно из: menu, menu-file",
            "transport",
        ],
    );
    refused(
        &changed(
            "      - text: А это подпись без картинки.",
            "      - text: А это подпись без картинки.\n        anchor: [play]",
        ),
        &["шаг «listen», картинка 2: в поле anchor"],
    );
}

#[test]
fn pictures_in_the_task_text_are_found() {
    assert_eq!(
        images_in("![a](img/one.png) и ![б](two.png)"),
        ["img/one.png", "two.png"]
    );
    assert_eq!(images_in("без картинок [ссылка](x.md)"), Vec::<String>::new());
    assert_eq!(images_in("![не закрыто"), Vec::<String>::new());
    assert_eq!(
        images_in("![подпись\nна двух строках](x.png) ![в](y.png)"),
        ["y.png"]
    );
}

#[test]
fn paths_lose_their_dots() {
    assert_eq!(
        normalized(Path::new("/a/b/../c/./d.wav")),
        Path::new("/a/c/d.wav")
    );
    assert_eq!(normalized(Path::new("a/../../b")), Path::new("../b"));
}

#[test]
fn the_real_disk_reads_a_lesson_folder() {
    let root = std::env::temp_dir().join(format!("mixpilot-lesson-disk-{}", std::process::id()));
    let dir = root.join("probe-cut-01");
    std::fs::create_dir_all(dir.join("theory")).unwrap();
    let text = "version: 2\nkind: editor\nid: probe-cut-01\ntitle: С диска\nsteps:\n  - id: one\n    title: Шаг\n    theory: note.md\n";
    std::fs::write(dir.join("lesson.yaml"), text).unwrap();

    let error = Lesson::load(&dir).unwrap_err().0;
    assert_eq!(error, "шаг «one»: нет файла теории theory/note.md");
    std::fs::write(dir.join("theory/note.md"), "# Заметка\n").unwrap();
    let lesson = Lesson::load(&dir).expect("урок с диска читается");
    assert_eq!(lesson.title, "С диска");
    assert_eq!(
        lesson.rev,
        mixpilot_editor_lesson::stamp::revision(text.as_bytes())
    );
    assert!(lesson.dir.is_absolute());

    // файл в чужой кодировке и папка без урока
    std::fs::write(dir.join("lesson.yaml"), [0xd3u8, 0xf0, 0xee, 0xea]).unwrap();
    assert!(Lesson::load(&dir).unwrap_err().0.contains("не в UTF-8"));
    std::fs::remove_file(dir.join("lesson.yaml")).unwrap();
    assert!(Lesson::load(&dir).unwrap_err().0.contains("не читается"));
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn the_course_of_a_lesson_is_known_without_reading_it_whole() {
    let root = std::env::temp_dir().join(format!("mixpilot-lesson-kind-{}", std::process::id()));
    let kind = |id: &str, text: &str| {
        let dir = root.join(id);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(FILE), text).unwrap();
        Lesson::kind_in(&dir)
    };
    // урок этого курса узнаётся и тогда, когда прочитать его целиком нельзя
    assert_eq!(
        kind("a", "kind: editor\nsteps: потом\n").as_deref(),
        Some("editor")
    );
    assert_eq!(kind("b", "version: 2\nkind: rf\n").as_deref(), Some("rf"));
    // без поля kind урок — на пульте
    assert_eq!(
        kind("c", "version: 1\ntitle: Сцена\n").as_deref(),
        Some("operator")
    );
    // испорченный файл и папка без урока
    assert_eq!(kind("d", "kind: [\n"), None);
    assert_eq!(kind("e", ""), None);
    assert_eq!(kind("f", "просто текст"), None);
    assert_eq!(Lesson::kind_in(&root), None);
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn recordings_can_lie_apart_from_the_lesson() {
    /// Диск, на котором записи лежат в папке `/storage`, а не там, где их назвал урок.
    struct Apart(FakeDisk);

    impl Disk for Apart {
        fn find(&self, named: PathBuf) -> PathBuf {
            Path::new("/storage").join(named.file_name().unwrap())
        }

        fn exists(&self, path: &Path) -> bool {
            self.0.exists(path)
        }

        fn audio_format(&self, path: &Path) -> Result<AudioFormat, String> {
            assert_eq!(path, Path::new("/storage/talk.wav"));
            self.0.audio_format(path)
        }
    }

    let lesson = Lesson::parse(&lesson_dir(), LESSON, &Apart(FakeDisk::default())).unwrap();
    assert_eq!(lesson.material.as_deref(), Some(Path::new("/storage/talk.wav")));
    assert_eq!(
        lesson.screencast.as_deref(),
        Some(Path::new("/storage/screen.mp4"))
    );
    // решение преподавателя и теория остаются у самого урока
    assert_eq!(lesson.reference.wav, lesson_dir().join("reference.wav"));
    assert_eq!(lesson.theory_dir, lesson_dir().join("theory"));
    // записи нет: названо то место, где её искали
    let place = Path::new("/storage").join("talk.wav");
    let missing = Apart(FakeDisk {
        missing: vec![place.clone()],
        ..FakeDisk::default()
    });
    let error = Lesson::parse(&lesson_dir(), LESSON, &missing).unwrap_err().0;
    assert!(
        error.starts_with(&format!("нет записи урока: {}", place.display())),
        "{error}"
    );
}

#[test]
fn a_lesson_is_read_from_its_folder() {
    let root = std::env::temp_dir().join(format!("mixpilot-lesson-folder-{}", std::process::id()));
    let dir = root.join("probe-cut-01");
    std::fs::create_dir_all(&dir).unwrap();
    let error = Lesson::load(&dir).unwrap_err().0;
    assert!(
        error.contains("lesson.yaml") && error.contains("не читается"),
        "{error}"
    );
    let text = "version: 2\nkind: editor\nid: probe-cut-01\ntitle: Коротко\nview: tour\nsteps:\n  - id: one\n    title: Шаг\n    anchor: play\n";
    std::fs::write(dir.join(FILE), text).unwrap();
    let lesson = Lesson::load(&dir).unwrap();
    assert_eq!((lesson.title.as_str(), lesson.view), ("Коротко", View::Tour));
    assert_eq!(lesson.steps[0].anchor, Some(Anchor::Play));
    // отпечаток считается по байтам файла
    assert_eq!(
        lesson.rev,
        mixpilot_editor_lesson::stamp::revision(text.as_bytes())
    );
    std::fs::write(dir.join(FILE), "").unwrap();
    assert_eq!(Lesson::load(&dir).unwrap_err().0, "lesson.yaml пуст");
    let _ = std::fs::remove_dir_all(&root);
}

/// Настоящие уроки курса лежат у автора. Тест читает их, если папка названа:
/// `MIXPILOT_LESSONS=…/lessons cargo test -p mixpilot-editor-lesson --test lesson -- --ignored --nocapture`.
#[test]
#[ignore = "нужна папка с уроками курса: переменная MIXPILOT_LESSONS"]
fn the_lessons_of_the_course_are_read() {
    let root =
        PathBuf::from(std::env::var("MIXPILOT_LESSONS").expect("переменная MIXPILOT_LESSONS не задана"));
    // записей и картинок под рукой может не быть: диск отвечает «есть» на всё
    let disk = FakeDisk {
        missing: Vec::new(),
        format: Ok(AudioFormat {
            sample_rate: 48_000,
            channels: 2,
            bits: 24,
        }),
    };
    let mut read = 0;
    let mut folders: Vec<PathBuf> = std::fs::read_dir(&root)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();
    folders.sort();
    for dir in &folders {
        let Ok(text) = std::fs::read_to_string(dir.join(FILE)) else {
            continue;
        };
        if !text.lines().any(|line| line.trim() == "kind: editor") {
            continue;
        }
        let lesson = Lesson::parse(dir, &text, &disk).unwrap_or_else(|e| panic!("{}: {e}", dir.display()));
        let checks: usize = lesson.steps.iter().map(|step| step.checks.len()).sum();
        let soft_unsupported = lesson
            .steps
            .iter()
            .flat_map(|step| &step.checks)
            .filter(|check| check.severity == Severity::Soft && check.unsupported().is_some())
            .count();
        println!(
            "{}: шагов {}, проверок {checks}, не посчитать мягких {soft_unsupported}, мешает пройти {}",
            lesson.id,
            lesson.steps.len(),
            lesson.blockers().len()
        );
        for blocker in lesson.blockers() {
            println!("    {blocker}");
        }
        read += 1;
    }
    assert!(read > 0, "в папке {} нет уроков редактора", root.display());
}

#[test]
fn a_channel_mode_is_read_as_a_lesson_word_or_a_number() {
    for (equals, number) in [
        ("stereo", 0.0),
        ("reverse", 1.0),
        ("mono", 2.0),
        ("mono-l", 3.0),
        ("MONO-R", 4.0),
        ("3", 3.0),
    ] {
        let lesson = parse(&changed(
            "prop: srcStart\n        near: ref\n        tolerance: 0.25",
            &format!("prop: chanMode\n        equals: {equals}"),
        ))
        .unwrap_or_else(|e| panic!("{equals}: {e}"));
        let check = lesson
            .steps
            .iter()
            .flat_map(|step| &step.checks)
            .find(|check| check.id == "src-start")
            .unwrap();
        assert_eq!(
            check.kind,
            CheckKind::Item {
                track: TrackRef::Name("Речь".into()),
                item: ItemSel::First,
                prop: ItemProp::ChanMode,
            }
        );
        assert_eq!(check.cond.equals, Some(Equals::Number(number)), "{equals}");
        assert_eq!(check.unsupported(), None, "режим каналов редактор проверяет");
    }
}

/// Урок, в котором вместо проверки посылов (export-6) стоит проверка эффекта с полями `fields`.
fn with_fx(fields: &str) -> String {
    changed(
        "      - type: track\n        track: 1\n        prop: sends\n        equals: 0\n",
        &format!("      - type: fx\n        track: 1\n{fields}"),
    )
}

fn fx_check(fields: &str) -> Check {
    let lesson = parse(&with_fx(fields)).unwrap_or_else(|e| panic!("{fields}: {e}"));
    lesson.step("export").unwrap().checks[5].clone()
}

#[test]
fn an_effect_check_reads_what_to_look_at() {
    let plain = fx_check("        name: Parametric EQ\n");
    assert_eq!(
        plain.kind,
        CheckKind::Fx {
            track: TrackRef::Number(1),
            name: "Parametric EQ".into(),
            prop: FxProp::Exists,
            param: None,
            band: None,
            field: BandField::Freq,
            before: None,
        }
    );
    assert_eq!(plain.unsupported(), None);
    let band = fx_check("        name: EQ\n        prop: band\n        band: \"notch|peak\"\n        field: q\n        max: 0.5\n");
    assert!(matches!(
        &band.kind,
        CheckKind::Fx { prop: FxProp::Band, band: Some(BandSel { kinds }), field: BandField::Q, .. }
            if *kinds == [BandKind::Notch, BandKind::Peak]
    ));
    assert_eq!(band.cond.max, Some(0.5));
    let param = fx_check(
        "        name: Noise Gate\n        prop: param\n        param: Threshold\n        max: -25\n",
    );
    assert!(matches!(
        &param.kind,
        CheckKind::Fx { prop: FxProp::Param, param: Some(name), .. } if name == "Threshold"
    ));
    assert_eq!(param.unsupported(), None);
    let order = fx_check("        name: EQ\n        prop: position\n        before: FIR\n");
    assert!(matches!(
        &order.kind,
        CheckKind::Fx { prop: FxProp::Position, before: Some(before), .. } if before == "FIR"
    ));
    assert_eq!(order.unsupported(), None);

    // чего в редакторе нет, урок читает, но не считает
    for (fields, why) in [
        (
            "        name: Хорус\n",
            "эффекта «Хорус» в Studio нет: есть эквалайзер, шумоподавление, гейт, компрессор, де-эссер, \
             лимитер и ревербератор",
        ),
        (
            "        name: EQ\n        prop: position\n        before: Хорус\n",
            "эффекта «Хорус»",
        ),
        (
            "        name: Reverb\n        prop: param\n        param: Room size\n",
            "у эффекта «Ревербератор» в Studio нет параметра «Room size»",
        ),
        (
            "        name: Gate\n        prop: param\n        param: Ratio\n",
            "нет параметра «Ratio»",
        ),
        (
            "        name: Gate\n        prop: band\n        band: hpf\n",
            "только у эквалайзера",
        ),
    ] {
        let check = fx_check(fields);
        let reason = check.unsupported().unwrap_or_default();
        assert!(reason.contains(why), "{fields}: {reason}");
    }
    // эффекты мастера проверяются так же, как эффекты дорожки
    for (fields, why) in [("name: EQ", None), ("name: Хорус", Some("эффекта «Хорус»"))] {
        let master = parse(&changed(
            "      - type: track\n        track: 1\n        prop: sends\n        equals: 0\n",
            &format!("      - type: fx\n        track: master\n        {fields}\n"),
        ))
        .unwrap();
        let check = &master.step("export").unwrap().checks[5];
        assert!(matches!(
            &check.kind,
            CheckKind::Fx {
                track: TrackRef::Master,
                ..
            }
        ));
        let reason = check.unsupported();
        match why {
            None => assert_eq!(reason, None, "{fields}"),
            Some(why) => assert!(reason.unwrap_or_default().contains(why), "{fields}"),
        }
    }

    for (fields, parts) in [
        (
            "        name: EQ\n        prop: param\n",
            &["fx prop: param без поля param"][..],
        ),
        (
            "        name: EQ\n        prop: band\n",
            &["fx prop: band без поля band"],
        ),
        (
            "        name: EQ\n        prop: band\n        band: \"notch|bell\"\n",
            &[
                "незнакомый вид полосы «bell»",
                "hpf, lowshelf, peak, notch, highshelf, lpf",
            ],
        ),
        (
            "        name: EQ\n        prop: band\n        band: 5\n",
            &["в поле band нужен вид полосы: hpf, lowshelf"],
        ),
        (
            "        name: EQ\n        prop: bypass\n",
            &[
                "в поле prop стоит «bypass»",
                "exists, enabled, position, param, band",
            ],
        ),
        (
            "        name: EQ\n        prop: band\n        band: hpf\n        field: width\n",
            &["в поле field"],
        ),
        (
            "        name: EQ\n        prop: param\n        param: 2\n",
            &["в поле param"],
        ),
        ("        prop: exists\n", &["нет поля name"]),
    ] {
        let mut wanted = vec!["проверка «export-6»"];
        wanted.extend_from_slice(parts);
        refused(&with_fx(fields), &wanted);
    }
}

#[test]
fn effects_are_known_by_the_words_lessons_name_them_with() {
    for (name, kind) in [
        ("Parametric EQ", Some(EffectType::Equalizer)),
        ("эквалайзер", Some(EffectType::Equalizer)),
        ("FIR subtract", Some(EffectType::Denoise)),
        ("Denoiser", Some(EffectType::Denoise)),
        ("Noise reduction", Some(EffectType::Denoise)),
        ("шумоподавление", Some(EffectType::Denoise)),
        // гейт против шума — гейт
        ("Noise Gate", Some(EffectType::Gate)),
        ("гейт", Some(EffectType::Gate)),
        ("Vocal Compressor", Some(EffectType::Compressor)),
        ("Comp", Some(EffectType::Compressor)),
        ("Компрессор", Some(EffectType::Compressor)),
        ("Limit", Some(EffectType::Limiter)),
        ("Master Limiter", Some(EffectType::Limiter)),
        ("лимитер", Some(EffectType::Limiter)),
        ("De-esser", Some(EffectType::DeEsser)),
        ("deesser", Some(EffectType::DeEsser)),
        // де-эссер, сделанный компрессором, — де-эссер
        ("De-Esser (compressor)", Some(EffectType::DeEsser)),
        ("де-эссер", Some(EffectType::DeEsser)),
        ("Reverb", Some(EffectType::Reverb)),
        ("ревербератор", Some(EffectType::Reverb)),
        ("Хорус", None),
        ("Delay", None),
        ("  ", None),
    ] {
        assert_eq!(effect_type_of(name), kind, "{name}");
    }
}

#[test]
fn an_envelope_check_reads_what_to_look_at_and_its_window() {
    let envelope = |fields: &str| {
        let lesson =
            parse(&changed("        name: Pan\n", fields)).unwrap_or_else(|e| panic!("{fields}: {e}"));
        lesson.step("export").unwrap().checks[6].clone()
    };
    // по умолчанию огибающая громкости и число её точек, как в приложении MixPilot
    let plain = envelope("");
    assert_eq!(
        plain.kind,
        CheckKind::Envelope {
            track: TrackRef::Number(1),
            name: "Volume".into(),
            prop: EnvelopeProp::Count,
            from: None,
            to: None,
        }
    );
    assert_eq!(
        plain.unsupported(),
        None,
        "огибающую громкости редактор проверяет"
    );
    let range = envelope("        prop: range\n        max: 12\n");
    assert!(matches!(
        range.kind,
        CheckKind::Envelope {
            prop: EnvelopeProp::Range,
            ..
        }
    ));
    assert_eq!(range.cond.max, Some(12.0));
    let window =
        envelope("        name: Громкость дорожки\n        prop: value\n        from: 2.5\n        to: 4\n");
    assert_eq!(
        window.kind,
        CheckKind::Envelope {
            track: TrackRef::Number(1),
            name: "Громкость дорожки".into(),
            prop: EnvelopeProp::Value,
            from: Some(2.5),
            to: Some(4.0),
        }
    );
    assert_eq!(window.unsupported(), None);
    // других огибающих в редакторе нет, у мастера огибающей нет
    assert!(envelope("        name: Pan\n").unsupported().is_some());
    let master = parse(&changed(
        "        track: 1\n        name: Pan\n",
        "        track: master\n",
    ))
    .unwrap();
    assert_eq!(
        master.step("export").unwrap().checks[6].unsupported().as_deref(),
        Some("у мастера в Studio только громкость, заглушение и эффекты")
    );

    refused(
        &changed("        name: Pan\n", "        prop: points\n"),
        &[
            "проверка «export-7»",
            "в поле prop стоит «points»",
            "count, value, range",
        ],
    );
    refused(
        &changed("        name: Pan\n", "        from: 5\n        to: 2\n"),
        &["проверка «export-7»: окно огибающей кончается раньше, чем начинается"],
    );
    refused(
        &changed("        name: Pan\n", "        from: начало\n"),
        &["в поле from нужно число"],
    );
}
