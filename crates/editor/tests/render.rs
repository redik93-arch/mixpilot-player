//! Снимки окна.
//!
//! Этим тестам нужна видеокарта или программная отрисовка (в Linux это lavapipe из пакета
//! `mesa-vulkan-drivers`), поэтому они отключены в обычном прогоне и запускаются отдельно:
//!
//! ```text
//! cargo test -p mixpilot-editor --test render -- --ignored
//! ```
//!
//! Снимки ложатся в `target/tmp/editor/render/`: на них смотрят глазами. Сам тест проверяет
//! только то, что можно проверить без глаз: окно не пустое, панели, элементы и волна на месте.

mod common;

use common::field::stretch_tracks;
use common::mic::{device, Mic};
use common::room::carry;
use common::window::{
    click, down, drag, key, lesson_window, lesson_window_in, move_to, right_click, settle, settle_lesson, up,
    window_playing, window_with_card, Window, CTRL,
};
use common::{
    deaf_player, harness_theme, plugged, scratch, secs, steady_tone, test_theme, tone, write_solution, RATE,
};
use egui::{Key, Modifiers, Pos2, Vec2};
use egui_kittest::kittest::Queryable;
use egui_kittest::Harness;
use mixpilot_editor::app::EditorApp;
use mixpilot_editor::autosave::Autosave;
use mixpilot_editor::dialogs::Scripted;
use mixpilot_editor::editor::{Editor, InputChannels, InputChoice, InputState};
use mixpilot_editor::media::Spectrum;
use mixpilot_editor::pane::PaneAction;
use mixpilot_editor::probe;
use mixpilot_editor::smoke::looks_right;
use mixpilot_editor::theme;
use mixpilot_editor::view::TimeView;
use mixpilot_editor_audio::{clock, InputError, SampleFormat, WavWriter};
use mixpilot_editor_core::{
    file, Action, Band, BandKind, ChainOf, Channels, EffectType, FadeShape, Limiter, Session, Time,
};
use mixpilot_editor_lesson::session::Regime;
use std::path::{Path, PathBuf};

fn window(scale: f32) -> Window {
    window_sized(Vec2::new(1280.0, 760.0), scale)
}

/// Окно редактора размером `size` точек.
fn window_sized(size: Vec2, scale: f32) -> Window {
    let mut harness = Harness::builder()
        .with_size(size)
        .with_pixels_per_point(scale)
        .with_theme(harness_theme())
        .build_eframe(|cc| {
            let mut app = EditorApp::new(&cc.egui_ctx, deaf_player(), Box::new(Scripted::default()));
            app.set_theme(test_theme(), &cc.egui_ctx);
            app
        });
    harness.run_steps(2);
    harness
}

/// Куда ложатся снимки.
fn shots() -> PathBuf {
    // снимки светлой темы — в своей папке: `MIXPILOT_THEME=light`
    let folder = if test_theme() == theme::Choice::Light {
        "render-light"
    } else {
        "render"
    };
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("editor").join(folder);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// Снять окно в файл и вернуть снимок для проверки.
fn shoot(harness: &mut Window, name: &str) -> egui::ColorImage {
    let image = harness.render().expect("окно нарисовалось");
    image.save(shots().join(name)).unwrap();
    egui::ColorImage::from_rgba_unmultiplied(
        [image.width() as usize, image.height() as usize],
        image.as_raw(),
    )
}

/// Проект, на котором видно всё, что умеет лента: две дорожки, разрез, фейды, выделение,
/// заглушённая дорожка, маркеры и курсор.
fn busy_project(harness: &mut Window, name: &str) {
    let dir = scratch(name);
    let (voice, music) = (dir.join("голос ведущего.wav"), dir.join("музыка.wav"));
    tone(&voice, RATE, 1, 6.0);
    tone(&music, 44_100, 2, 9.0);
    let editor = &mut harness.state_mut().editor;
    assert_eq!(editor.import_files(&[voice, music]), 2);
    editor.clear_selection();
    let (top, bottom) = {
        let project = editor.project();
        (project.tracks[0].items[0].id, project.tracks[1].items[0].id)
    };
    editor.click_item(top, false);
    editor.set_cursor(secs(2.5));
    editor.split();
    let fade = |len: f64, shape| (secs(len), shape);
    let (len, shape) = fade(0.8, FadeShape::Smooth);
    editor.apply(Action::SetFadeIn {
        item: top,
        len,
        shape,
    });
    let (len, shape) = fade(2.0, FadeShape::EqualPower);
    editor.apply(Action::SetFadeOut {
        item: bottom,
        len,
        shape,
    });
    editor.apply(Action::SetItemGain {
        item: bottom,
        gain_db: -6.0,
    });
    let track = editor.project().tracks[1].id;
    editor.apply(Action::SetTrackGain { track, gain_db: -4.5 });
    editor.apply(Action::AddMarker {
        pos: secs(1.0),
        name: "начало".into(),
    });
    editor.apply(Action::AddMarker {
        pos: secs(7.5),
        name: String::new(),
    });
    editor.apply(Action::AddRegion {
        from: secs(4.0),
        to: secs(5.5),
        name: "припев".into(),
    });
    editor.set_cursor(secs(3.25));
    editor.fit_pending = true;
}

#[test]
#[ignore = "нужна видеокарта или программная отрисовка"]
fn the_empty_window() {
    let mut harness = window(1.0);
    let image = shoot(&mut harness, "01-пустой-проект.png");
    assert_eq!(image.size, [1280, 760]);
    // записи нет: нет ни элементов, ни волны
    assert!(looks_right(&image).is_err());
}

/// Распаковка, которая дошла до 42 % и стоит: на снимке виден её ход.
#[cfg(unix)]
fn stuck_unpacker(dir: &Path) -> mixpilot_editor::unpack::Unpacker {
    use std::os::unix::fs::PermissionsExt;
    let program = dir.join("распаковка.sh");
    let script = "#!/bin/sh\necho '{\"t\":\"read\",\"share\":0.42}'\nexec sleep 100\n";
    std::fs::write(&program, script).unwrap();
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
    mixpilot_editor::unpack::Unpacker::new(program, Some(dir.join("копии")))
}

#[test]
#[cfg(unix)]
#[ignore = "нужна видеокарта или программная отрисовка"]
fn a_recording_that_is_being_unpacked() {
    use mixpilot_editor::media::Wave;
    let dir = scratch("render-unpack");
    let songs = ["голос ведущего.mp3", "Музыка.m4a", "Хор.flac"].map(|name| dir.join(name));
    for song in &songs {
        std::fs::write(song, song.to_string_lossy().as_bytes()).unwrap();
    }
    let music = dir.join("музыка.wav");
    tone(&music, 44_100, 2, 9.0);
    // проект со сжатой записью, которую ещё надо распаковать
    let mut session = Session::new(mixpilot_editor_core::Project::new(RATE));
    for (path, rate, channels) in [(&songs[0], 44_100, 1), (&music, 44_100, 2)] {
        let import = Action::ImportFile {
            path: path.to_string_lossy().into_owned(),
            sample_rate: rate,
            channels,
            frames: u64::from(rate) * 9,
            track: None,
            pos: Time::ZERO,
        };
        session.apply(import).unwrap();
    }
    let project = dir.join(format!("Служение.{}", file::EXTENSION));
    file::save(&project, session.project()).unwrap();

    for (size, scale, name) in [
        (Vec2::new(1280.0, 760.0), 1.0, "02-распаковка.png"),
        (Vec2::new(1280.0, 649.0), 1.5, "02-распаковка-ноутбук.png"),
        (Vec2::new(853.0, 533.0), 1.0, "02-распаковка-маленькое-окно.png"),
    ] {
        let mut harness = window_sized(size, scale);
        let editor = &mut harness.state_mut().editor;
        editor.set_unpacker(stuck_unpacker(&dir));
        assert!(editor.open_project(&project));
        editor.import_files(&songs[1..]);
        for _ in 0..200 {
            harness.run_steps(1);
            let editor = &harness.state().editor;
            let [voice, music] = [0, 1].map(|n| editor.project().sources[n].id);
            let unpacking = editor.preparing(voice).is_some_and(|share| share > 0.4);
            if unpacking && matches!(editor.wave_of(music), Some(Wave::Ready(_))) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        harness.run_steps(2);
        let image = shoot(&mut harness, name);
        looks_right(&image).unwrap();
        assert!(
            harness.query_by_label_contains("Распаковка: ").is_some(),
            "{name}"
        );
        click(&mut harness, "Отмена");
        assert!(!harness.state().editor.importing());
    }
}

#[test]
#[ignore = "нужна видеокарта или программная отрисовка"]
fn a_project_on_the_tape() {
    let mut harness = window(1.0);
    busy_project(&mut harness, "render-project");
    settle(&mut harness);
    let image = shoot(&mut harness, "02-проект.png");
    looks_right(&image).unwrap();

    // заглушённая дорожка сереет
    let track = harness.state().editor.project().tracks[0].id;
    harness.state_mut().editor.set_track_mute(track, true);
    harness.run_steps(2);
    shoot(&mut harness, "03-дорожка-заглушена.png");
}

#[test]
#[ignore = "нужна видеокарта или программная отрисовка"]
fn a_sharp_screen_draws_the_same_window_with_twice_the_detail() {
    let mut harness = window(2.0);
    busy_project(&mut harness, "render-sharp");
    settle(&mut harness);
    let image = shoot(&mut harness, "04-экран-двойной-плотности.png");
    assert_eq!(image.size, [2560, 1520]);
    looks_right(&image).unwrap();
}

#[test]
#[ignore = "нужна видеокарта или программная отрисовка"]
fn zooming_in_goes_down_to_single_samples() {
    let mut harness = window(1.0);
    busy_project(&mut harness, "render-zoom");
    settle(&mut harness);
    // до десятков кадров на точку экрана: волна читается из самой записи
    for _ in 0..10 {
        harness.state_mut().editor.zoom(1.5);
    }
    harness.run_steps(2);
    shoot(&mut harness, "05-крупно.png");
    // до отдельных сэмплов: ломаная с точками
    for _ in 0..11 {
        harness.state_mut().editor.zoom(1.5);
    }
    harness.run_steps(2);
    shoot(&mut harness, "06-сэмплы.png");
}

#[test]
#[ignore = "нужна видеокарта или программная отрисовка"]
fn the_menu_and_the_unsaved_question() {
    let mut harness = window(1.0);
    busy_project(&mut harness, "render-menu");
    settle(&mut harness);
    harness.get_by_label("Правка").click();
    harness.run_steps(3);
    shoot(&mut harness, "07-меню.png");
    harness.key_press(Key::Escape);
    harness.run_steps(3);
    // «Вид → Оформление»: светлая или тёмная тема
    harness.get_by_label("Вид").click();
    harness.run_steps(3);
    harness.get_by_label("Оформление").hover();
    harness.run_steps(3);
    shoot(&mut harness, "07b-оформление.png");
    harness.key_press(Key::Escape);
    harness.run_steps(3);

    harness.key_press_modifiers(Modifiers::COMMAND, Key::N);
    harness.run_steps(3);
    assert!(harness.state().asking());
    shoot(&mut harness, "08-вопрос-о-несохранённом.png");
}

#[test]
#[ignore = "нужна видеокарта или программная отрисовка"]
fn gestures_show_what_they_do() {
    let mut harness = window(1.0);
    busy_project(&mut harness, "render-gestures");
    settle(&mut harness);
    let lane =
        |harness: &Window, number: usize| harness.get_by_label(&format!("Лента дорожки {number}")).rect();
    let x_of = |harness: &Window, time: Time| {
        lane(harness, 1).left() + harness.state().editor.view.x_of(time) as f32
    };
    let (top, bottom) = (lane(&harness, 1), lane(&harness, 2));
    let title = top.top() + 5.0 + 8.5;

    // указатель над ручкой фейда: видно, за что он возьмёт
    harness.event(egui::Event::PointerMoved(Pos2::new(
        x_of(&harness, secs(0.8)),
        title,
    )));
    harness.run_steps(2);
    shoot(&mut harness, "09-указатель-над-ручкой-фейда.png");

    // правый край левого элемента тянут к маркеру: край прилип, рядом подпись
    let grab = Pos2::new(x_of(&harness, secs(2.5)) - 2.0, top.center().y);
    down(&mut harness, grab, Modifiers::NONE);
    move_to(&mut harness, grab - egui::vec2(120.0, 0.0));
    let near_marker = Pos2::new(x_of(&harness, secs(1.0)) + 4.0, top.center().y);
    move_to(&mut harness, near_marker);
    assert_eq!(harness.state().editor.drag().unwrap().snapped(), Some(secs(1.0)));
    shoot(&mut harness, "10-край-прилип-к-маркеру.png");
    harness.key_press(Key::Escape);
    harness.run_steps(2);
    up(&mut harness, near_marker);

    // правую половину верхней дорожки несут на нижнюю. После разреза выделены обе половины:
    // выделение снято, чтобы ехала одна
    harness.state_mut().editor.clear_selection();
    let grab = Pos2::new(x_of(&harness, secs(4.5)), top.center().y);
    let over = Pos2::new(grab.x + 60.0, bottom.center().y);
    down(&mut harness, grab, Modifiers::NONE);
    move_to(&mut harness, grab + egui::vec2(30.0, 40.0));
    move_to(&mut harness, over);
    shoot(&mut harness, "11-элемент-несут-на-другую-дорожку.png");
    up(&mut harness, over);
    assert_eq!(harness.state().editor.project().tracks[1].items.len(), 2);

    // фейд в конце нижнего элемента делают длиннее
    let item = harness.state().editor.project().tracks[1].items[0].clone();
    let handle = Pos2::new(
        x_of(&harness, item.end() - item.fade_out.len),
        bottom.top() + 5.0 + 8.5,
    );
    down(&mut harness, handle, Modifiers::NONE);
    move_to(&mut harness, handle - egui::vec2(40.0, 0.0));
    move_to(&mut harness, handle - egui::vec2(90.0, 0.0));
    shoot(&mut harness, "12-фейд-тянут-за-ручку.png");
    up(&mut harness, handle - egui::vec2(90.0, 0.0));
}

#[test]
#[ignore = "нужна видеокарта или программная отрисовка"]
fn the_exported_file_and_its_numbers() {
    let mut harness = window(1.0);
    let dir = scratch("render-export");
    let wav = dir.join("диктор.wav");
    steady_tone(&wav, RATE, 6.0, 1000.0, -14.0);
    {
        let editor = &mut harness.state_mut().editor;
        editor.set_cursor(secs(0.75));
        assert_eq!(editor.import_files(&[wav]), 1);
        // жёсткий стык без фейда: в готовом файле он щёлкнет
        editor.clear_selection();
        for at in [secs(3.0), secs(3.4) + Time::from_frames(12, RATE)] {
            editor.set_cursor(at);
            editor.split();
        }
        let middle = editor.project().tracks[0].items[1].id;
        editor.click_item(middle, false);
        editor.delete(true);
        editor.export_wav(&dir.join("выпуск 12.wav"));
    }
    settle(&mut harness);
    assert!(harness.state().editor.last_export().is_some());
    harness.get_by_label("выпуск 12.wav");
    let image = shoot(&mut harness, "13-готовый-файл.png");
    looks_right(&image).unwrap();
}

#[test]
#[ignore = "нужна видеокарта или программная отрисовка"]
fn markers_are_named_and_carried_by_their_flags() {
    let mut harness = window(1.0);
    busy_project(&mut harness, "render-markers");
    settle(&mut harness);
    let ruler = harness.get_by_label("Линейка времени").rect();
    let x_of = |harness: &Window, time: Time| ruler.left() + harness.state().editor.view.x_of(time) as f32;

    // новый маркер с именем: поле стоит на линейке у его флажка, имя набирают сразу
    harness.state_mut().editor.set_cursor(secs(8.4));
    harness.run_steps(2);
    harness.key_press_modifiers(Modifiers::SHIFT, Key::M);
    harness.run_steps(2);
    harness.event(egui::Event::Text("коне".into()));
    harness.run_steps(2);
    assert!(harness.state().naming_marker().is_some());
    shoot(&mut harness, "14-имя-маркера-набирают.png");
    harness.event(egui::Event::Text("ц".into()));
    harness.key_press(Key::Enter);
    harness.run_steps(3);
    assert!(harness.state().naming_marker().is_none());
    let names: Vec<&str> = harness
        .state()
        .editor
        .project()
        .markers
        .iter()
        .map(|m| m.name.as_str())
        .collect();
    assert_eq!(names, ["начало", "припев", "", "конец"]);

    // указатель постоял над флажком: подсказка говорит, что с ним можно сделать
    let grab = harness.get_by_label("Маркер начало").rect().center();
    harness.event(egui::Event::PointerMoved(grab));
    harness.run_steps(6);
    harness.get_by_label_contains("Двойной щелчок — имя");
    shoot(&mut harness, "15-указатель-над-флажком.png");

    // флажок «начало» несут к стыку элементов: маркер прилип, рядом подпись, а подсказки уже нет
    let near_joint = Pos2::new(
        grab.x + x_of(&harness, secs(2.5)) - x_of(&harness, secs(1.0)) - 4.0,
        grab.y,
    );
    down(&mut harness, grab, Modifiers::NONE);
    move_to(&mut harness, grab + egui::vec2(40.0, 0.0));
    move_to(&mut harness, near_joint);
    assert_eq!(harness.state().editor.drag().unwrap().snapped(), Some(secs(2.5)));
    assert!(harness.query_by_label_contains("Двойной щелчок — имя").is_none());
    shoot(&mut harness, "16-маркер-несут-за-флажок.png");
    up(&mut harness, near_joint);
    assert_eq!(harness.state().editor.project().markers[0].pos, secs(2.5));

    // меню флажка по правой кнопке
    harness.get_by_label("Маркер конец").click_secondary();
    harness.run_steps(3);
    harness.get_by_label("Удалить маркер");
    shoot(&mut harness, "17-меню-флажка.png");
}

/// Регион из выделения времени: Shift+R кладёт его полосу на линейку, у региона своё меню.
#[test]
#[ignore = "нужна видеокарта или программная отрисовка"]
fn a_region_is_made_from_the_selected_time() {
    let mut harness = window(1.0);
    busy_project(&mut harness, "render-regions");
    settle(&mut harness);
    let tape = Tape::of(&harness);
    let (flags, _) = tape.flags();
    // полоса будущего региона правее его флажка с номером
    let band = Tape::cut(flags, tape.x(6.0) + 20.0, tape.x(7.0) - 3.0);
    let area = (band.width() * band.height()) as usize;
    let image = harness.render().expect("окно нарисовалось");
    let before = egui::ColorImage::from_rgba_unmultiplied(
        [image.width() as usize, image.height() as usize],
        image.as_raw(),
    );
    assert_eq!(amber_pixels(&before, band), 0, "до региона полосы нет");
    let chorus = Tape::cut(flags, tape.x(4.0) + 60.0, tape.x(5.5) - 3.0);
    assert!(
        amber_pixels(&before, chorus) * 2 > (chorus.width() * chorus.height()) as usize,
        "полоса региона «припев»: {}",
        amber_pixels(&before, chorus)
    );

    harness.state_mut().editor.select_time(secs(6.0), secs(7.0));
    harness.run_steps(2);
    harness.key_press_modifiers(Modifiers::SHIFT, Key::R);
    harness.run_steps(3);
    assert!(harness.query_by_label("Регион 3").is_some());
    let image = shoot(&mut harness, "37-регион-из-выделения.png");
    assert!(
        amber_pixels(&image, band) * 2 > area,
        "полоса нового региона: {} из {area}",
        amber_pixels(&image, band)
    );
    // выделение осталось: его полоса ниже, под полосой регионов, и регион она не закрашивает
    let (_, under_flags) = tape.flags();
    let selected = Tape::cut(under_flags, tape.x(6.0) + 3.0, tape.x(7.0) - 3.0);
    assert!(
        turquoise_pixels(&image, selected) * 2 > (selected.width() * selected.height()) as usize,
        "выделение на линейке: {}",
        turquoise_pixels(&image, selected)
    );
    assert_eq!(turquoise_pixels(&image, band), 0, "полоса региона своим цветом");

    // меню региона по правой кнопке
    harness.get_by_label("Регион припев").click_secondary();
    harness.run_steps(3);
    harness.get_by_label("Курсор в конец региона");
    shoot(&mut harness, "38-меню-региона.png");
}

/// Имя элемента набирают прямо на ленте, на полосе его имени (F2 или двойной щелчок).
#[test]
#[ignore = "нужна видеокарта или программная отрисовка"]
fn an_item_name_is_typed_on_the_tape() {
    let mut harness = window(1.0);
    busy_project(&mut harness, "render-item-name");
    settle(&mut harness);
    let item = harness.state().editor.project().tracks[0].items[1].id;
    harness.state_mut().editor.click_item(item, false);
    harness.run_steps(2);
    harness.key_press(Key::F2);
    harness.run_steps(2);
    harness.event(egui::Event::Text("вступление".into()));
    harness.run_steps(3);
    assert_eq!(harness.state().naming_item(), Some(item));
    shoot(&mut harness, "39-имя-элемента-набирают.png");
    harness.key_press(Key::Enter);
    harness.run_steps(3);
    assert_eq!(
        harness
            .state()
            .editor
            .project()
            .item(item)
            .map(|it| it.name.as_str()),
        Some("вступление")
    );
}

/// Повтор включён (кнопка у паузы горит синим, как включённые привязка и кроссфейд), а в часах
/// набирают время курсора.
#[test]
#[ignore = "нужна видеокарта или программная отрисовка"]
fn repeat_and_a_typed_time_in_the_transport() {
    let mut harness = window(1.0);
    busy_project(&mut harness, "render-repeat");
    settle(&mut harness);
    let editor = &mut harness.state_mut().editor;
    editor.select_time(secs(1.0), secs(3.0));
    editor.set_repeat(true);
    harness.run_steps(2);
    harness.key_press_modifiers(Modifiers::COMMAND, Key::J);
    harness.run_steps(2);
    harness.event(egui::Event::Text("12:34".into()));
    harness.run_steps(3);
    let on = harness.get_by_label("Повтор").rect();
    let off = harness.get_by_label("В конец").rect();
    let image = shoot(&mut harness, "40-повтор-и-время-курсора.png");
    // горит только кнопка повтора
    assert!(bluish_pixels(&image, on) > 200, "{}", bluish_pixels(&image, on));
    assert_eq!(bluish_pixels(&image, off), 0);
    harness.key_press(Key::Enter);
    harness.run_steps(3);
    assert_eq!(harness.state().editor.cursor(), secs(754.0));
}

/// Мастер первой строкой над дорожками: громкость −3 дБ, M горит красным, а надпись в его строке
/// говорит, что не слышно ничего.
#[test]
#[ignore = "нужна видеокарта или программная отрисовка"]
fn the_master_over_the_tracks() {
    let mut harness = window(1.0);
    busy_project(&mut harness, "render-master");
    settle(&mut harness);
    let editor = &mut harness.state_mut().editor;
    editor.set_master_gain(-3.0);
    editor.set_master_mute(true);
    harness.run_steps(2);
    let master = harness.get_by_label("M мастера").rect();
    let track = harness.get_all_by_label("M").next().expect("M дорожки").rect();
    let strip = egui::Rect::from_min_max(
        egui::pos2(master.right() + 120.0, master.top() - 8.0),
        egui::pos2(master.right() + 600.0, master.bottom() + 8.0),
    );
    let image = shoot(&mut harness, "41-мастер.png");
    assert!(red_pixels(&image, master) > 200, "{}", red_pixels(&image, master));
    assert_eq!(red_pixels(&image, track), 0, "M дорожки не горит");
    assert!(
        red_pixels(&image, strip) > 100,
        "надпись о тишине: {}",
        red_pixels(&image, strip)
    );
}

/// Панели дорожек: у выбранной номер на синей полосе слева, у каждой ползунок громкости и ручка
/// панорамы, под дорожками кнопка новой дорожки.
#[test]
#[ignore = "нужна видеокарта или программная отрисовка"]
fn the_track_panels() {
    let mut harness = window(1.0);
    busy_project(&mut harness, "render-tracks");
    settle(&mut harness);
    let editor = &mut harness.state_mut().editor;
    let first = editor.project().tracks[0].id;
    editor.apply(Action::SetTrackPan {
        track: first,
        pan: -0.3,
    });
    editor.add_track(true);
    editor.select_track(first);
    harness.run_steps(2);
    let stripe = |number: usize| {
        let panel = harness.get_by_label(&format!("Панель дорожки {number}")).rect();
        egui::Rect::from_min_size(panel.min, egui::vec2(3.0, panel.height()))
    };
    let (chosen, other) = (stripe(1), stripe(2));
    assert!(harness.query_by_label("+ Новая дорожка").is_some());
    let image = shoot(&mut harness, "42-дорожки.png");
    looks_right(&image).unwrap();
    assert!(
        accent_pixels(&image, chosen) > 200,
        "{}",
        accent_pixels(&image, chosen)
    );
    assert_eq!(accent_pixels(&image, other), 0, "другая дорожка не выбрана");
}

/// Дорожки с галочками: подсвечены они, а выбранную видно по полоске с номером. Потом Ctrl+A при
/// открытом микшере и меню «Дорожка», в котором видно, сколько дорожек удалится.
#[test]
#[ignore = "нужна видеокарта или программная отрисовка"]
fn the_ticked_tracks() {
    let mut harness = window_sized(Vec2::new(1280.0, 800.0), 1.0);
    busy_project(&mut harness, "render-ticks");
    settle(&mut harness);
    let editor = &mut harness.state_mut().editor;
    for _ in 0..3 {
        editor.add_track(true);
    }
    let tracks: Vec<_> = editor.project().tracks.iter().map(|track| track.id).collect();
    editor.apply(Action::SetTrackDelay {
        track: tracks[1],
        delay: Time::from_millis(-42),
    });
    editor.select_track(tracks[0]);
    harness.run_steps(2);
    let tick = |harness: &Window, number: usize| {
        let name = format!("Выделить дорожку {number}");
        harness.get_by_label(&name).rect()
    };
    for number in [2, 4] {
        let place = tick(&harness, number).center();
        down(&mut harness, place, Modifiers::NONE);
        up(&mut harness, place);
    }
    move_to(&mut harness, Pos2::new(700.0, 740.0));
    let (chosen, ticked, other) = (tick(&harness, 1), tick(&harness, 2), tick(&harness, 3));
    let image = shoot(&mut harness, "79-галочки.png");
    looks_right(&image).unwrap();
    // квадрат отмеченной дорожки залит цветом акцента, у остальных он пуст
    let lit = |place: egui::Rect| accent_pixels(&image, place);
    assert!(lit(ticked) > 90, "{}", lit(ticked));
    assert_eq!(lit(other), 0);
    assert!(lit(chosen) > 300, "полоска выбранной дорожки: {}", lit(chosen));
    // подсвечена панель отмеченной дорожки, а не выбранной
    let fill = |place: egui::Rect| image[(place.right() as usize + 3, place.top() as usize + 3)];
    assert_eq!(fill(ticked), theme::panel_selected());
    assert_eq!(
        (fill(chosen), fill(other)),
        (theme::track_panel(), theme::track_panel())
    );

    key(&mut harness, CTRL, Key::M);
    key(&mut harness, CTRL, Key::A);
    click(&mut harness, "Дорожка");
    shoot(&mut harness, "80-выделено-всё.png");
}

/// Режим каналов: одна и та же запись, у которой звучит только левый канал, на двух дорожках.
/// Сверху стерео (две волны, правая пустая), снизу моно из левого канала (одна волна посередине
/// и подпись «моно L» у имени). Потом меню элемента с подменю «Режим каналов».
#[test]
#[ignore = "нужна видеокарта или программная отрисовка"]
fn the_channel_mode_on_the_tape() {
    let mut harness = window(1.0);
    let dir = scratch("render-channels");
    let wav = dir.join("интервью.wav");
    let frames = 6 * RATE as usize;
    let mut samples = Vec::with_capacity(frames * 2);
    for n in 0..frames {
        let t = n as f64 / f64::from(RATE);
        let voice =
            0.6 * (2.0 * std::f64::consts::PI * 220.0 * t).sin() * (0.3 + 0.7 * (t * 3.0).sin().abs());
        samples.extend_from_slice(&[voice as f32, 0.0]);
    }
    let mut writer = WavWriter::create(&wav, RATE, 2, SampleFormat::Pcm16).unwrap();
    writer.write(&samples).unwrap();
    writer.finish().unwrap();
    let editor = &mut harness.state_mut().editor;
    assert_eq!(editor.import_files(&[wav.clone(), wav]), 2);
    let second = editor.project().tracks[1].items[0].id;
    editor.apply(Action::SetItemChannels {
        item: second,
        channels: Channels::MonoLeft,
    });
    editor.clear_selection();
    editor.set_cursor(Time::ZERO);
    settle(&mut harness);

    // полоса посередине волны: у стерео там промежуток между волнами каналов, у моно — сама волна
    let lane =
        |harness: &Window, number: usize| harness.get_by_label(&format!("Лента дорожки {number}")).rect();
    let middle = |harness: &Window, number: usize| {
        let lane = lane(harness, number);
        // волна лежит под заголовком элемента (17 точек) от верхнего края до нижнего
        let (top, bottom) = (lane.top() + 5.0 + 17.0 + 1.0, lane.bottom() - 7.0);
        let end = lane.left() + harness.state().editor.view.x_of(Time::from_secs_f64(6.0)) as f32;
        egui::Rect::from_x_y_ranges(
            lane.left() + 10.0..=end.min(lane.right()) - 10.0,
            (top + bottom) / 2.0 - 3.0..=(top + bottom) / 2.0 + 3.0,
        )
    };
    let (stereo, mono) = (middle(&harness, 1), middle(&harness, 2));
    let image = shoot(&mut harness, "43-режим-каналов.png");
    looks_right(&image).unwrap();
    let (stereo_columns, mono_columns) = (wave_columns(&image, stereo), wave_columns(&image, mono));
    let width = mono.width() as usize;
    assert!(width > 300, "{width}");
    assert!(
        stereo_columns * 20 < width,
        "у стерео посередине промежуток: {stereo_columns} из {width}"
    );
    assert!(
        mono_columns * 10 > width * 9,
        "у моно посередине волна: {mono_columns} из {width}"
    );

    // меню элемента и подменю: отмечен режим элемента
    let at = Pos2::new(lane(&harness, 2).left() + 120.0, lane(&harness, 2).center().y);
    right_click(&mut harness, at);
    click(&mut harness, "Режим каналов");
    harness.get_by_label("Моно (левый)");
    shoot(&mut harness, "44-меню-режима-каналов.png");
}

/// Огибающая громкости: полоса под дорожкой, на ней четыре точки, которые опускают одно слово
/// на 9 дБ, и подпись точки под указателем.
#[test]
#[ignore = "нужна видеокарта или программная отрисовка"]
fn the_volume_envelope_under_the_track() {
    let mut harness = window(1.0);
    let wav = scratch("render-envelope").join("интервью.wav");
    tone(&wav, RATE, 2, 6.0);
    let editor = &mut harness.state_mut().editor;
    assert_eq!(editor.import_files(&[wav]), 1);
    let track = editor.project().tracks[0].id;
    for (at, gain_db) in [(1.0, 0.0), (1.4, -9.0), (2.6, -9.0), (3.0, 0.0)] {
        editor.apply(Action::AddEnvelopePoint {
            track,
            pos: secs(at),
            gain_db,
        });
    }
    editor.toggle_envelope(track);
    editor.clear_selection();
    editor.set_cursor(Time::ZERO);
    settle(&mut harness);
    let lane = harness.get_by_label("Полоса огибающей дорожки 1").rect();
    let view = harness.state().editor.view;
    let x = |at: f64| lane.left() + view.x_of(secs(at)) as f32;
    // под указателем вторая точка: у неё подпись с громкостью и местом
    harness.event(egui::Event::PointerMoved(Pos2::new(
        x(1.4),
        envelope_y(lane, -9.0),
    )));
    harness.run_steps(2);
    let image = shoot(&mut harness, "45-огибающая-громкости.png");
    looks_right(&image).unwrap();
    // столбец в пять точек вокруг момента `at` и полоса в девять точек вокруг громкости `db`
    let around = |at: f64, db: f32| {
        egui::Rect::from_x_y_ranges(
            x(at) - 2.5..=x(at) + 2.5,
            envelope_y(lane, db) - 4.5..=envelope_y(lane, db) + 4.5,
        )
    };
    let line = |at: f64, db: f32| violet_pixels(&image, around(at, db));
    // до первой точки и после последней линия на 0 дБ, между внутренними — на −9 дБ
    let seen = [line(0.5, 0.0), line(2.0, -9.0), line(4.5, 0.0)];
    assert!(seen.iter().all(|&count| count >= 3), "{seen:?}");
    let missing = [line(0.5, -9.0), line(2.0, 0.0), line(4.5, -9.0)];
    assert_eq!(missing, [0, 0, 0], "линия там, где её быть не должно");
}

/// Запись для окна эффектов: фон (шипение и гул 50 Гц) всю дорогу, с первой секунды голос —
/// тон 330 Гц, который то громче, то тише, а с 2,75 до 3,25 секунды поверх него шипящая «с».
fn sermon(path: &Path, seconds: f64) {
    let frames = (RATE as f64 * seconds).round() as usize;
    let mut seed: u32 = 7;
    let mut last = 0.0;
    let mut samples = Vec::with_capacity(frames * 2);
    for n in 0..frames {
        let t = n as f64 / RATE as f64;
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        let white = (seed >> 8) as f64 / (1u32 << 24) as f64 * 2.0 - 1.0;
        let mut sample = 0.01 * white + 0.03 * (2.0 * std::f64::consts::PI * 50.0 * t).sin();
        if t >= 1.0 {
            sample += 0.3 * (2.0 * std::f64::consts::PI * 330.0 * t).sin() * (t * 2.0).sin().abs();
        }
        if (2.75..3.25).contains(&t) {
            // разность соседних отсчётов шума: почти вся его сила выше 4 кГц
            sample += 0.125 * (white - last);
        }
        last = white;
        samples.extend_from_slice(&[sample as f32, sample as f32]);
    }
    let mut writer = WavWriter::create(path, RATE, 2, SampleFormat::Float32).unwrap();
    writer.write(&samples).unwrap();
    writer.finish().unwrap();
}

/// Сколько точек области окрашено в сторону цвета `color` (и полупрозрачной заливкой тоже).
fn tinted_pixels(image: &egui::ColorImage, area: egui::Rect, color: egui::Color32, share: f32) -> usize {
    let (xs, ys) = (
        area.left().ceil().max(0.0) as usize..(area.right().floor() as usize).min(image.size[0]),
        area.top().ceil().max(0.0) as usize..(area.bottom().floor() as usize).min(image.size[1]),
    );
    ys.flat_map(|y| xs.clone().map(move |x| (x, y)))
        .filter(|(x, y)| tinted(image.pixels[y * image.size[0] + x], color, share))
        .count()
}

/// Окно эффектов дорожки: цепочка из семи эффектов, у каждого свой экран и ручки. Эквалайзер —
/// кривая с цветными полосами и ручками на ней, шумоподавление — отпечаток шума, гейт,
/// компрессор и лимитер — график «вход и выход» с точкой звука и метром сжатия, де-эссер —
/// провал на его частоте, ревербератор — затухание отзвука. Звук идёт: показания живые. Кнопка
/// FX дорожки нажата.
#[test]
#[ignore = "нужна видеокарта или программная отрисовка"]
fn the_effects_window_of_a_track() {
    let (mut harness, mut card) = window_with_card(1.0);
    let wav = scratch("render-effects").join("проповедь.wav");
    sermon(&wav, 6.0);
    let editor = &mut harness.state_mut().editor;
    assert_eq!(editor.import_files(&[wav]), 1);
    let track = editor.project().tracks[0].id;
    // окно эффектов большое и закроет ленту: что она нарисована, видно до него
    settle(&mut harness);
    looks_right(&picture(&mut harness)).unwrap();
    let editor = &mut harness.state_mut().editor;
    editor.open_effects(track);
    let eq = editor.add_effect(track, EffectType::Equalizer).unwrap();
    let mut body = Band::new(BandKind::Peak, 400.0);
    body.gain_db = -4.0;
    let mut air = Band::new(BandKind::HighShelf, 8000.0);
    air.gain_db = 3.0;
    let bands = vec![
        Band::new(BandKind::HighPass, 100.0),
        body,
        Band::new(BandKind::Notch, 2870.0),
        air,
    ];
    editor.apply(Action::SetEqualizer {
        chain: track.into(),
        effect: eq,
        bands,
    });
    let denoise = editor.add_effect(track, EffectType::Denoise).unwrap();
    editor.select_time(secs(0.1), secs(0.9));
    assert!(editor.learn_noise_from_selection(track, denoise));
    let gate = editor.add_effect(track, EffectType::Gate).unwrap();
    let compressor = editor.add_effect(track, EffectType::Compressor).unwrap();
    let deesser = editor.add_effect(track, EffectType::DeEsser).unwrap();
    let limiter = editor.add_effect(track, EffectType::Limiter).unwrap();
    // лимитер с усилением: голос упирается в потолок
    editor.apply(Action::SetLimiter {
        chain: track.into(),
        effect: limiter,
        limiter: Limiter {
            gain_db: 12.0,
            ..Limiter::default()
        },
    });
    let reverb = editor.add_effect(track, EffectType::Reverb).unwrap();
    editor.clear_selection();
    editor.choose_effect(eq);
    settle(&mut harness);
    let graph = harness.get_by_label("График эквалайзера").rect();
    // указатель над ручкой выреза (она на краю его провала): рядом с ней его частота и ширина
    let plot = mixpilot_editor::effects::eq_plot(graph);
    harness.event(egui::Event::PointerMoved(Pos2::new(plot.x(2870.0), plot.y(0.3))));
    harness.run_steps(2);
    let image = shoot(&mut harness, "47-эффекты-эквалайзер.png");
    for band in 0..4 {
        let seen = tinted_pixels(&image, graph, theme::band(band), 0.7);
        assert!(
            seen > 150,
            "ручка и колокол полосы {} на графике: {seen} точек",
            band + 1
        );
    }

    harness.state_mut().editor.choose_effect(denoise);
    harness.event(egui::Event::PointerMoved(Pos2::new(5.0, 700.0)));
    harness.run_steps(3);
    let print = harness.get_by_label("Отпечаток шума").rect();
    let image = shoot(&mut harness, "48-эффекты-шумоподавление.png");
    assert!(red_pixels(&image, print) > 150, "линия отпечатка шума");

    // звук пошёл со второй секунды, где голос громкий: у эффектов появились показания
    harness.state_mut().editor.set_cursor(secs(2.0));
    harness.state_mut().editor.choose_effect(gate);
    harness.run_steps(2);
    harness.state_mut().editor.toggle_play();
    let quarter = RATE as usize / 4;
    // семь эффектов в отладочной сборке разгоняются дольше, чем карта ждёт звука
    card.wait_for_sound(harness.state().editor.player());
    let mut play = |harness: &mut Window| {
        assert_eq!(card.play(harness.state().editor.player(), quarter), quarter);
        harness.run_steps(1);
    };
    play(&mut harness);
    let image = shoot(&mut harness, "49-эффекты-гейт.png");
    // голос громче порога: гейт открыт, и огонёк рядом с этими словами горит зелёным
    let words = harness.get_by_label("открыт: звук идёт как есть").rect();
    let led = egui::Rect::from_min_max(
        Pos2::new(words.left() - 22.0, words.top() - 2.0),
        words.left_bottom(),
    );
    assert!(
        tinted_pixels(&image, led, theme::ok(), 0.6) > 20,
        "огонёк открытого гейта: {}",
        tinted_pixels(&image, led, theme::ok(), 0.6)
    );

    harness.state_mut().editor.choose_effect(compressor);
    harness.run_steps(2);
    play(&mut harness);
    let image = shoot(&mut harness, "49b-эффекты-компрессор.png");
    let squeeze = harness.get_by_label("Компрессор: сжатие").rect();
    assert!(
        tinted_pixels(&image, squeeze, theme::warning(), 0.6) > 40,
        "компрессор сжимает: столбик метра"
    );

    harness.state_mut().editor.choose_effect(limiter);
    harness.run_steps(2);
    play(&mut harness);
    let image = shoot(&mut harness, "49d-эффекты-лимитер.png");
    let squeeze = harness.get_by_label("Лимитер: сжатие").rect();
    assert!(
        tinted_pixels(&image, squeeze, theme::warning(), 0.6) > 10,
        "лимитер держит потолок: столбик метра"
    );

    // здесь в записи шипящая «с»
    harness.state_mut().editor.choose_effect(deesser);
    harness.run_steps(2);
    play(&mut harness);
    let image = shoot(&mut harness, "49c-эффекты-де-эссер.png");
    let screen = harness.get_by_label("График де-эссера").rect();
    assert!(
        tinted_pixels(&image, screen, theme::warning(), 0.6) > 100,
        "де-эссер убавляет «с»: жёлтый провал"
    );

    harness.state_mut().editor.toggle_play();
    harness.state_mut().editor.choose_effect(reverb);
    harness.run_steps(3);
    let image = shoot(&mut harness, "49e-эффекты-ревербератор.png");
    let tail = harness.get_by_label("График ревербератора").rect();
    assert!(
        tinted_pixels(&image, tail, theme::accent(), 0.6) > 300,
        "затухание отзвука на графике"
    );

    // закрытая кнопка FX горит зелёным, пока на дорожке есть включённые эффекты, а эффекты в
    // обходе её не зажигают
    harness.state_mut().editor.close_effects();
    harness.run_steps(3);
    let button = harness.get_by_label("Эффекты дорожки 1").rect();
    let lit = green_pixels(&picture(&mut harness), button);
    for effect in [eq, denoise, gate, compressor, deesser, limiter, reverb] {
        harness
            .state_mut()
            .editor
            .set_effect_enabled(track, effect, false);
    }
    harness.run_steps(3);
    let bypassed = green_pixels(&picture(&mut harness), button);
    assert!(
        lit * 2 > (button.width() * button.height()) as usize && bypassed == 0,
        "подсвечено {lit} точек из {}, в обходе {bypassed}",
        (button.width() * button.height()) as usize
    );
}

/// Окно эффектов на маленьком экране: окно Studio 853×533 точки (экран 1280×800 при масштабе
/// 150 %) и самое маленькое, 820×420. Окно эффектов помещается по ширине (цепочка уже), а что не
/// влезло по высоте, прокручивается: и экран эквалайзера, и кнопка «Добавить полосу» достижимы.
#[test]
#[ignore = "нужна видеокарта или программная отрисовка"]
fn the_effects_window_fits_a_small_screen() {
    for (size, scale, name, master) in [
        (
            Vec2::new(853.0, 533.0),
            1.5,
            "49f-эффекты-853x533-150.png",
            "49l-эффекты-мастера-853x533-150.png",
        ),
        (
            Vec2::new(820.0, 420.0),
            1.0,
            "49g-эффекты-820x420.png",
            "49m-эффекты-мастера-820x420.png",
        ),
    ] {
        let mut harness = window_sized(size, scale);
        let wav = scratch("render-effects-small").join("запись.wav");
        tone(&wav, RATE, 2, 3.0);
        let editor = &mut harness.state_mut().editor;
        assert_eq!(editor.import_files(&[wav]), 1);
        let track = editor.project().tracks[0].id;
        editor.clear_selection();
        editor.open_effects(track);
        let eq = editor.add_effect(track, EffectType::Equalizer).unwrap();
        let mut body = Band::new(BandKind::Peak, 400.0);
        body.gain_db = -4.0;
        let mut air = Band::new(BandKind::HighShelf, 8000.0);
        air.gain_db = 3.0;
        editor.apply(Action::SetEqualizer {
            chain: track.into(),
            effect: eq,
            bands: vec![
                Band::new(BandKind::HighPass, 100.0),
                body,
                Band::new(BandKind::Notch, 2870.0),
                air,
            ],
        });
        for kind in [EffectType::Compressor, EffectType::Reverb] {
            editor.add_effect(track, kind).unwrap();
        }
        editor.choose_effect(eq);
        settle(&mut harness);
        let screen = egui::Rect::from_min_size(Pos2::ZERO, size);
        let inside = |harness: &Window, label: &str| {
            let rect = harness.get_by_label(label).rect();
            assert!(
                rect.left() >= screen.left() && rect.right() <= screen.right(),
                "{name}: «{label}» вышло за экран по ширине: {rect:?}"
            );
            rect
        };
        // цепочка над настройками: имена эффектов целиком, кнопки — у выбранного
        for (label, title) in [
            ("1. Эквалайзер", "1. Эквалайзер"),
            ("2. Компрессор", "2. Компрессор"),
            ("3. Ревербератор", "3. Ревербератор"),
        ] {
            let rect = inside(&harness, label);
            let text = harness.get_by_label(label).rect();
            assert!(rect.width() >= text.width(), "{name}: {title}");
        }
        assert!(
            harness.query_by_label("Ниже эффект 2").is_none(),
            "кнопки только у выбранного"
        );
        inside(&harness, "Ниже эффект 1");
        let chain = harness.get_by_label("3. Ревербератор").rect();
        let graph = inside(&harness, "График эквалайзера");
        assert!(chain.bottom() < graph.top(), "{name}: цепочка над настройками");
        shoot(&mut harness, name);
        // что не влезло по высоте, прокручивается
        harness.get_by_label("Добавить полосу").scroll_to_me();
        harness.run_steps(3);
        let add = inside(&harness, "Добавить полосу");
        assert!(
            add.bottom() <= screen.bottom(),
            "{name}: кнопка «Добавить полосу» за нижним краем: {add:?}"
        );
        // у ревербератора тоже всё на месте
        let reverb = harness.state().editor.project().tracks[0].fx[2].id;
        harness.state_mut().editor.choose_effect(reverb);
        harness.run_steps(3);
        inside(&harness, "График ревербератора");
        harness.get_by_label("Доля ревербератора").scroll_to_me();
        harness.run_steps(3);
        let mix = inside(&harness, "Доля ревербератора");
        assert!(mix.bottom() <= screen.bottom(), "{name}: {mix:?}");
        // и у мастера: ручки лимитера, а под ними предупреждение о громкости после него
        let editor = &mut harness.state_mut().editor;
        editor.open_effects(ChainOf::Master);
        editor.add_effect(ChainOf::Master, EffectType::Limiter).unwrap();
        editor.set_master_gain(3.0);
        harness.run_steps(3);
        inside(&harness, "График лимитера");
        shoot(&mut harness, master);
        let warning = "Громкость мастера стоит после лимитера";
        harness.get_by_label_contains(warning).scroll_to_me();
        harness.run_steps(3);
        let text = harness.get_by_label_contains(warning).rect();
        assert!(
            screen.contains_rect(text),
            "{master}: предупреждение за краем: {text:?}"
        );
    }
}

/// Эффекты мастера: кнопки FX на его строке и в микшере и окно «Эффекты мастера», где лимитер
/// держит потолок, пока звук идёт. Громкость мастера выше нуля стоит после лимитера, и окно об
/// этом предупреждает.
#[test]
#[ignore = "нужна видеокарта или программная отрисовка"]
fn the_effects_window_of_the_master() {
    let (mut harness, mut card) = window_with_card(1.0);
    let dir = scratch("render-master-effects");
    let (voice, music) = (dir.join("голос ведущего.wav"), dir.join("музыка.wav"));
    sermon(&voice, 6.0);
    steady_tone(&music, RATE, 6.0, 330.0, -12.0);
    let editor = &mut harness.state_mut().editor;
    assert_eq!(editor.import_files(&[voice, music]), 2);
    editor.clear_selection();
    settle(&mut harness);
    looks_right(&picture(&mut harness)).unwrap();
    let editor = &mut harness.state_mut().editor;
    editor.open_effects(ChainOf::Master);
    harness.run_steps(3);
    shoot(&mut harness, "49h-эффекты-мастера-пусто.png");

    let editor = &mut harness.state_mut().editor;
    let eq = editor.add_effect(ChainOf::Master, EffectType::Equalizer).unwrap();
    let mut air = Band::new(BandKind::HighShelf, 9000.0);
    air.gain_db = 2.0;
    editor.apply(Action::SetEqualizer {
        chain: ChainOf::Master,
        effect: eq,
        bands: vec![Band::new(BandKind::HighPass, 40.0), air],
    });
    editor
        .add_effect(ChainOf::Master, EffectType::Compressor)
        .unwrap();
    let limiter = editor.add_effect(ChainOf::Master, EffectType::Limiter).unwrap();
    // лимитер с усилением: сумма дорожек упирается в потолок
    editor.apply(Action::SetLimiter {
        chain: ChainOf::Master,
        effect: limiter,
        limiter: Limiter {
            gain_db: 14.0,
            ..Limiter::default()
        },
    });
    editor.set_cursor(secs(2.0));
    harness.run_steps(2);
    harness.state_mut().editor.toggle_play();
    let quarter = RATE as usize / 4;
    card.wait_for_sound(harness.state().editor.player());
    assert_eq!(card.play(harness.state().editor.player(), quarter), quarter);
    harness.run_steps(1);
    let image = shoot(&mut harness, "49i-эффекты-мастера-лимитер.png");
    let squeeze = harness.get_by_label("Лимитер: сжатие").rect();
    assert!(
        tinted_pixels(&image, squeeze, theme::warning(), 0.6) > 10,
        "лимитер мастера держит потолок: столбик метра"
    );
    harness.state_mut().editor.toggle_play();
    harness.state_mut().editor.set_master_gain(3.0);
    harness.run_steps(3);
    shoot(&mut harness, "49j-эффекты-мастера-громкость-после-лимитера.png");
    harness.state_mut().editor.set_master_gain(0.0);

    // окно закрыто: обе кнопки FX мастера горят зелёным, пока у него есть включённые эффекты
    harness.state_mut().editor.close_effects();
    harness.state_mut().editor.set_mixer_open(true);
    harness.run_steps(3);
    let image = shoot(&mut harness, "49k-мастер-с-эффектами-и-микшер.png");
    let buttons = ["FX мастера", "FX мастера в микшере"].map(|name| harness.get_by_label(name).rect());
    for button in buttons {
        let lit = green_pixels(&image, button);
        assert!(
            lit * 2 > (button.width() * button.height()) as usize,
            "подсвечено {lit} точек из {}",
            (button.width() * button.height()) as usize
        );
    }
    let ids: Vec<_> = harness
        .state()
        .editor
        .project()
        .master
        .fx
        .iter()
        .map(|e| e.id)
        .collect();
    for effect in ids {
        harness
            .state_mut()
            .editor
            .set_effect_enabled(ChainOf::Master, effect, false);
    }
    harness.run_steps(3);
    let image = picture(&mut harness);
    for button in buttons {
        assert_eq!(
            green_pixels(&image, button),
            0,
            "эффекты в обходе кнопку не зажигают"
        );
    }
}

/// Нарисовать окно и вернуть картинку, не сохраняя её.
fn picture(harness: &mut Window) -> egui::ColorImage {
    let image = harness.render().expect("окно нарисовалось");
    egui::ColorImage::from_rgba_unmultiplied(
        [image.width() as usize, image.height() as usize],
        image.as_raw(),
    )
}

/// Цветность точки: насколько её каналы отходят от их среднего. У серого её нет.
fn chroma(color: egui::Color32) -> [f32; 3] {
    let (r, g, b) = (f32::from(color.r()), f32::from(color.g()), f32::from(color.b()));
    let mean = (r + g + b) / 3.0;
    [r - mean, g - mean, b - mean]
}

/// Окрашена ли точка в сторону цвета `color`: её цветность того же направления и не меньше доли
/// `share` от цветности самого цвета. Так ловится и полупрозрачная заливка этим цветом поверх
/// серого фона окна — в светлой теме и в тёмной.
fn tinted(pixel: egui::Color32, color: egui::Color32, share: f32) -> bool {
    let (p, c) = (chroma(pixel), chroma(color));
    let length = |v: [f32; 3]| (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    let (lp, lc) = (length(p), length(c));
    let dot = p[0] * c[0] + p[1] * c[1] + p[2] * c[2];
    lp >= share * lc && dot >= 0.9 * lp * lc
}

/// Точки цвета горящего переключателя (открытое окно FX, повтор).
fn bluish_pixels(image: &egui::ColorImage, area: egui::Rect) -> usize {
    let (xs, ys) = (
        area.left().ceil().max(0.0) as usize..(area.right().floor() as usize).min(image.size[0]),
        area.top().ceil().max(0.0) as usize..(area.bottom().floor() as usize).min(image.size[1]),
    );
    ys.flat_map(|y| xs.clone().map(move |x| (x, y)))
        .filter(|(x, y)| tinted(image.pixels[y * image.size[0] + x], theme::toggle_on(), 0.7))
        .count()
}

/// Решение преподавателя с огибающей: «Показать решение» само открывает полосу огибающей, и на
/// ней пунктиром его линия.
#[test]
#[ignore = "нужна видеокарта или программная отрисовка"]
fn the_teachers_envelope_opens_its_lane() {
    let dir = scratch("render-solution-envelope");
    let lesson_dir = probe::write(&dir.join("lessons")).unwrap();
    let mut solution = Session::new(write_solution(&lesson_dir, 0.1, 3.0));
    let track = solution.project().tracks[0].id;
    for (at, gain_db) in [(1.0, 0.0), (1.3, -12.0), (2.0, -12.0), (2.3, 0.0)] {
        solution
            .apply(Action::AddEnvelopePoint {
                track,
                pos: secs(at),
                gain_db,
            })
            .unwrap();
    }
    file::save(&lesson_dir.join("reference.mixproj"), solution.project()).unwrap();
    let size = Vec2::new(1500.0, 820.0);
    let mut window = lesson_window_in(&dir, &lesson_dir, Some(Regime::Learn), None, size, 1.0);
    let harness = &mut window.harness;
    click(harness, "Начать урок");
    settle(harness);
    assert!(harness.query_by_label("Полоса огибающей дорожки 1").is_none());
    // у второй дорожки ученика полоса открыта, но решения для неё у преподавателя нет
    let editor = &mut harness.state_mut().editor;
    let second = editor.add_track(true).expect("вторая дорожка");
    editor.toggle_envelope(second);
    settle(harness);
    click(harness, "Проверить");
    click(harness, "Проверить");
    click(harness, "Показать решение");
    harness.run_steps(3);
    let lane = harness.get_by_label("Полоса огибающей дорожки 1").rect();
    let image = shoot(harness, "46-огибающая-решения.png");
    looks_right(&image).unwrap();
    let view = harness.state().editor.view;
    let x = |at: f64| lane.left() + view.x_of(secs(at)) as f32;
    let band = |from: f64, to: f64, db: f32| {
        egui::Rect::from_x_y_ranges(
            x(from)..=x(to),
            envelope_y(lane, db) - 4.5..=envelope_y(lane, db) + 4.5,
        )
    };
    // пунктир решения на −12 дБ между внутренними точками и на 0 дБ до первой
    let dashed = [
        solution_pixels(&image, band(1.4, 1.9, -12.0)),
        solution_pixels(&image, band(0.2, 0.9, 0.0)),
    ];
    assert!(dashed.iter().all(|&count| count >= 20), "{dashed:?}");
    assert_eq!(solution_pixels(&image, band(1.4, 1.9, 0.0)), 0);
    // своих точек у ученика нет: его линия бледная, на 0 дБ
    assert_eq!(violet_pixels(&image, band(1.4, 1.9, -12.0)), 0);
    // на полосе второй дорожки решения нет; её пересекает только линия маркера преподавателя
    let other = harness.get_by_label("Полоса огибающей дорожки 2").rect();
    assert!(other.bottom() <= image.size[1] as f32, "{other:?}");
    let on_other = |from: f64, to: f64, db: f32| {
        egui::Rect::from_x_y_ranges(
            x(from)..=x(to),
            envelope_y(other, db) - 4.5..=envelope_y(other, db) + 4.5,
        )
    };
    let elsewhere = [
        solution_pixels(&image, on_other(1.4, 1.9, -12.0)),
        solution_pixels(&image, on_other(0.2, 0.9, 0.0)),
    ];
    assert_eq!(elsewhere, [0, 0]);
}

/// Высота громкости `db` на полосе огибающей: +12 дБ в восьми точках от её верха, −24 дБ в
/// восьми точках от низа.
fn envelope_y(lane: egui::Rect, db: f32) -> f32 {
    let (top, bottom) = (lane.top() + 8.0, lane.bottom() - 8.0);
    top + (12.0 - db) / 36.0 * (bottom - top)
}

/// Точка нарисована цветом огибающей почти в полную силу: сиреневым.
fn violet(pixel: egui::Color32) -> bool {
    tinted(pixel, theme::envelope(), 0.6)
}

fn violet_pixels(image: &egui::ColorImage, area: egui::Rect) -> usize {
    let (xs, ys) = (
        area.left().ceil().max(0.0) as usize..(area.right().floor() as usize).min(image.size[0]),
        area.top().ceil().max(0.0) as usize..(area.bottom().floor() as usize).min(image.size[1]),
    );
    ys.flat_map(|y| xs.clone().map(move |x| (x, y)))
        .filter(|(x, y)| violet(image.pixels[y * image.size[0] + x]))
        .count()
}

/// Сколько столбцов области задевает волна: точки цвета волны в любой строке столбца.
fn wave_columns(image: &egui::ColorImage, area: egui::Rect) -> usize {
    let wave = |pixel: egui::Color32| {
        let (r, g, b) = (i32::from(pixel.r()), i32::from(pixel.g()), i32::from(pixel.b()));
        let near = |value: i32, of: u8| (value - i32::from(of)).abs() <= 14;
        let color = theme::wave();
        near(r, color.r()) && near(g, color.g()) && near(b, color.b())
    };
    let ys = area.top().ceil().max(0.0) as usize..(area.bottom().floor() as usize).min(image.size[1]);
    (area.left().ceil().max(0.0) as usize..(area.right().floor() as usize).min(image.size[0]))
        .filter(|&x| ys.clone().any(|y| wave(image.pixels[y * image.size[0] + x])))
        .count()
}

/// Точка нарисована цветом выбора: полоса выбранной дорожки.
fn accent(pixel: egui::Color32) -> bool {
    tinted(pixel, theme::accent(), 0.7)
}

fn accent_pixels(image: &egui::ColorImage, area: egui::Rect) -> usize {
    let (xs, ys) = (
        area.left().ceil().max(0.0) as usize..(area.right().floor() as usize).min(image.size[0]),
        area.top().ceil().max(0.0) as usize..(area.bottom().floor() as usize).min(image.size[1]),
    );
    ys.flat_map(|y| xs.clone().map(move |x| (x, y)))
        .filter(|(x, y)| accent(image.pixels[y * image.size[0] + x]))
        .count()
}

/// Сколько строк точек внутри `area` — от первой до последней — задеты такими точками.
fn rows_with(image: &egui::ColorImage, area: egui::Rect, such: impl Fn(egui::Color32) -> bool) -> usize {
    let (xs, ys) = (
        area.left().ceil().max(0.0) as usize..(area.right().floor() as usize).min(image.size[0]),
        area.top().ceil().max(0.0) as usize..(area.bottom().floor() as usize).min(image.size[1]),
    );
    let has = |y: &usize| xs.clone().any(|x| such(image.pixels[y * image.size[0] + x]));
    match (ys.clone().find(has), ys.clone().rev().find(has)) {
        (Some(first), Some(last)) => last - first + 1,
        _ => 0,
    }
}

/// Точка нарисована красным: кнопка заглушения горит, надпись предупреждает.
fn red(pixel: egui::Color32) -> bool {
    let (r, g, b) = (i32::from(pixel.r()), i32::from(pixel.g()), i32::from(pixel.b()));
    r - g >= 40 && r - b >= 40
}

fn red_pixels(image: &egui::ColorImage, area: egui::Rect) -> usize {
    let (xs, ys) = (
        area.left().ceil().max(0.0) as usize..(area.right().floor() as usize).min(image.size[0]),
        area.top().ceil().max(0.0) as usize..(area.bottom().floor() as usize).min(image.size[1]),
    );
    ys.flat_map(|y| xs.clone().map(move |x| (x, y)))
        .filter(|(x, y)| red(image.pixels[y * image.size[0] + x]))
        .count()
}

/// Точка нарисована цветом звучащего места: зелёным, в том числе вполсилы на тёмном.
fn green(pixel: egui::Color32) -> bool {
    let (r, g, b) = (i32::from(pixel.r()), i32::from(pixel.g()), i32::from(pixel.b()));
    g - r >= 20 && g - b >= 12
}

fn green_pixels(image: &egui::ColorImage, area: egui::Rect) -> usize {
    let (xs, ys) = (
        area.left().ceil().max(0.0) as usize..(area.right().floor() as usize).min(image.size[0]),
        area.top().ceil().max(0.0) as usize..(area.bottom().floor() as usize).min(image.size[1]),
    );
    ys.flat_map(|y| xs.clone().map(move |x| (x, y)))
        .filter(|(x, y)| green(image.pixels[y * image.size[0] + x]))
        .count()
}

/// Меню правой кнопки: у элемента — громкость, заглушение, разрез и удаление, у фейда — форма.
#[test]
#[ignore = "нужна видеокарта или программная отрисовка"]
fn the_item_menu_and_the_fade_shapes() {
    let mut harness = window(1.0);
    busy_project(&mut harness, "render-item-menu");
    settle(&mut harness);
    let lane =
        |harness: &Window, number: usize| harness.get_by_label(&format!("Лента дорожки {number}")).rect();
    let x_of = |harness: &Window, time: Time| {
        lane(harness, 1).left() + harness.state().editor.view.x_of(time) as f32
    };

    // правая кнопка на нижнем элементе: его меню. Громкость элемента написана и в меню, и рядом
    // с его именем на ленте
    let at = Pos2::new(x_of(&harness, secs(4.6)), lane(&harness, 2).center().y);
    right_click(&mut harness, at);
    harness.get_by_label("Заглушить элемент");
    shoot(&mut harness, "26-меню-элемента.png");
    harness.key_press(Key::Escape);
    harness.run_steps(2);
    assert!(harness.query_by_label("Заглушить элемент").is_none());

    // правая кнопка на фейде в начале верхнего элемента: формы фейда, нынешняя отмечена
    let at = Pos2::new(x_of(&harness, secs(0.4)), lane(&harness, 1).center().y);
    right_click(&mut harness, at);
    harness.get_by_label("Форма фейда в начале");
    shoot(&mut harness, "27-меню-формы-фейда.png");
}

/// Точка нарисована цветом выделения времени, хотя бы вполсилы: так залита полоса на линейке.
fn turquoise(pixel: egui::Color32) -> bool {
    tinted(pixel, theme::time_sel(), 0.2)
}

fn turquoise_pixels(image: &egui::ColorImage, area: egui::Rect) -> usize {
    let (xs, ys) = (
        area.left().ceil().max(0.0) as usize..(area.right().floor() as usize).min(image.size[0]),
        area.top().ceil().max(0.0) as usize..(area.bottom().floor() as usize).min(image.size[1]),
    );
    ys.flat_map(|y| xs.clone().map(move |x| (x, y)))
        .filter(|(x, y)| turquoise(image.pixels[y * image.size[0] + x]))
        .count()
}

/// Точка нарисована цветом маркеров вполсилы, как полоса региона: жёлтым поверх тёмного, у
/// которого красного и зелёного заметно больше, чем синего.
fn amber(pixel: egui::Color32) -> bool {
    let (r, g, b) = (i32::from(pixel.r()), i32::from(pixel.g()), i32::from(pixel.b()));
    r - b >= 25 && g - b >= 15
}

fn amber_pixels(image: &egui::ColorImage, area: egui::Rect) -> usize {
    let (xs, ys) = (
        area.left().ceil().max(0.0) as usize..(area.right().floor() as usize).min(image.size[0]),
        area.top().ceil().max(0.0) as usize..(area.bottom().floor() as usize).min(image.size[1]),
    );
    ys.flat_map(|y| xs.clone().map(move |x| (x, y)))
        .filter(|(x, y)| amber(image.pixels[y * image.size[0] + x]))
        .count()
}

/// Точка нарисована цветом кривой фейда: серым, у которого красного, зелёного и синего почти
/// поровну (в тёмной теме светлым, в светлой тёмным). Волна и рамки элементов бирюзовые.
fn fade_line(pixel: egui::Color32) -> bool {
    let (r, g, b) = (i32::from(pixel.r()), i32::from(pixel.g()), i32::from(pixel.b()));
    let bright = if theme::is_light() { 40..150 } else { 110..235 };
    bright.contains(&r) && (r - g).abs() <= 25 && (g - b).abs() <= 25
}

fn fade_line_pixels(image: &egui::ColorImage, area: egui::Rect) -> usize {
    let (xs, ys) = (
        area.left().ceil().max(0.0) as usize..(area.right().floor() as usize).min(image.size[0]),
        area.top().ceil().max(0.0) as usize..(area.bottom().floor() as usize).min(image.size[1]),
    );
    ys.flat_map(|y| xs.clone().map(move |x| (x, y)))
        .filter(|(x, y)| fade_line(image.pixels[y * image.size[0] + x]))
        .count()
}

/// Сумма яркостей точек снимка внутри `area`.
fn brightness(image: &egui::ColorImage, area: egui::Rect) -> u64 {
    let (xs, ys) = (
        area.left().ceil().max(0.0) as usize..(area.right().floor() as usize).min(image.size[0]),
        area.top().ceil().max(0.0) as usize..(area.bottom().floor() as usize).min(image.size[1]),
    );
    ys.flat_map(|y| xs.clone().map(move |x| (x, y)))
        .map(|(x, y)| {
            let pixel = image.pixels[y * image.size[0] + x];
            u64::from(pixel.r()) + u64::from(pixel.g()) + u64::from(pixel.b())
        })
        .sum()
}

/// Выделение времени: его тянут по линейке, оно лежит полосой на линейке и лёгкой заливкой на
/// дорожках, у него своё меню, а после «Удалить выделенную область» на стыке кроссфейд.
#[test]
#[ignore = "нужна видеокарта или программная отрисовка"]
fn the_time_selection_on_the_tape() {
    let mut harness = window(1.0);
    busy_project(&mut harness, "render-time-selection");
    settle(&mut harness);
    let tape = Tape::of(&harness);
    let image = harness.render().expect("окно нарисовалось");
    let before = egui::ColorImage::from_rgba_unmultiplied(
        [image.width() as usize, image.height() as usize],
        image.as_raw(),
    );
    assert_eq!(
        turquoise_pixels(&before, tape.ruler),
        0,
        "до выделения бирюзового нет"
    );

    // выделение тянут по линейке: у указателя написано, что выделено
    let y = tape.ruler.bottom() - 6.0;
    let (from, to) = (Pos2::new(tape.x(2.0), y), Pos2::new(tape.x(3.0), y));
    down(&mut harness, from, Modifiers::NONE);
    move_to(&mut harness, Pos2::new(tape.x(2.5), y));
    move_to(&mut harness, to);
    assert!(harness
        .state()
        .readout()
        .is_some_and(|text| text.starts_with("Выделено")));
    shoot(&mut harness, "33-выделение-тянут-по-линейке.png");
    up(&mut harness, to);
    let (start, end) = harness.state().editor.time_selection().expect("время выделено");
    let image = shoot(&mut harness, "34-выделение-времени.png");

    // на линейке полоса во всю ширину выделения, и больше нигде
    let (_, under_flags) = tape.flags();
    let (x0, x1) = (
        tape.lane.left() + tape.view.x_of(start) as f32,
        tape.lane.left() + tape.view.x_of(end) as f32,
    );
    let inside = Tape::cut(under_flags, x0 + 3.0, x1 - 3.0);
    let area = (inside.width() * inside.height()) as usize;
    assert!(
        turquoise_pixels(&image, inside) * 2 > area,
        "полоса выделения на линейке: {} из {area}",
        turquoise_pixels(&image, inside)
    );
    for outside in [
        Tape::cut(tape.ruler, tape.ruler.left(), x0 - 3.0),
        Tape::cut(tape.ruler, x1 + 3.0, tape.ruler.right()),
    ] {
        assert_eq!(turquoise_pixels(&image, outside), 0, "линейка вне выделения");
    }
    // конец выделения — линия через дорожки и место под ними. На начале стоит курсор: его
    // белая линия рисуется поверх
    let column = Tape::cut(tape.below, x1 - 1.5, x1 + 1.5);
    assert!(
        turquoise_pixels(&image, column) > 20,
        "край выделения под дорожками"
    );
    assert_eq!(
        harness.state().editor.cursor(),
        start,
        "курсор в начале выделения"
    );
    // на дорожке внутри выделения заливка (в тёмной теме светлее, чем было, в светлой темнее),
    // а вне его всё как было
    let lane = Tape::cut(tape.lane, x0 + 3.0, x1 - 3.0);
    let (was, now) = (brightness(&before, lane), brightness(&image, lane));
    assert!(
        now.abs_diff(was) * 100 > was * 2,
        "заливка выделения: было {was}, стало {now}"
    );
    let away = Tape::cut(tape.lane, tape.x(5.8), tape.x(7.0));
    assert_eq!(
        brightness(&image, away),
        brightness(&before, away),
        "вне выделения"
    );

    // правая кнопка на линейке: меню выделения
    right_click(&mut harness, Pos2::new(tape.x(2.5), y));
    harness.get_by_label("Снять выделение");
    shoot(&mut harness, "35-меню-выделения.png");

    // «Удалить выделенную область»: кусок ушёл, правее подтянулось, стык сошёлся кроссфейдом
    click(&mut harness, "Удалить выделенную область");
    assert_eq!(harness.state().editor.time_selection(), None);
    let editor = &mut harness.state_mut().editor;
    editor.view.px_per_sec = 4000.0;
    editor.view.left = start.as_secs_f64() - 0.04;
    settle(&mut harness);
    let image = shoot(&mut harness, "36-стык-с-кроссфейдом.png");
    let tape = Tape::of(&harness);
    assert_eq!(turquoise_pixels(&image, tape.ruler), 0, "выделения больше нет");
    // на стыке крест из двух кривых. У левого края кроссфейда вверху проходит только кривая
    // затухания левого куска, хотя он лежит под правым: правый там только начинает звучать
    let (band, _) = tape.waves();
    let joint = start.as_secs_f64();
    let (xa, xb) = (tape.x(joint - 0.005), tape.x(joint + 0.005));
    let corner = egui::Rect::from_x_y_ranges(
        xa + 2.0..=xa + (xb - xa) * 0.3,
        band.top() - 1.0..=band.top() + band.height() * 0.2,
    );
    assert!(
        fade_line_pixels(&image, corner) >= 4,
        "кривая затухания левого куска: {} точек",
        fade_line_pixels(&image, corner)
    );
    // а внизу там же только кривая нарастания правого
    let low = egui::Rect::from_x_y_ranges(
        xa + 2.0..=xa + (xb - xa) * 0.3,
        band.bottom() - band.height() * 0.45..=band.bottom(),
    );
    assert!(
        fade_line_pixels(&image, low) >= 4,
        "кривая нарастания правого куска: {} точек",
        fade_line_pixels(&image, low)
    );
}

/// Точка нарисована цветом решения преподавателя, хотя бы вполсилы: розовым поверх тёмного. Так
/// видны и бледные линии его маркеров, а других розовых цветов в окне нет.
fn pink(pixel: egui::Color32) -> bool {
    let (r, g, b) = (i32::from(pixel.r()), i32::from(pixel.g()), i32::from(pixel.b()));
    r >= 100 && r - g >= 50 && b - g >= 30
}

/// Сколько точек снимка внутри `area` нарисовано цветом решения преподавателя. Столбцы ближе
/// трёх точек к одному из `skip` не считаются: так в счёт не попадают линии его маркеров.
fn solution_pixels_except(image: &egui::ColorImage, area: egui::Rect, skip: &[f32]) -> usize {
    let (xs, ys) = (
        area.left().ceil().max(0.0) as usize..(area.right().floor() as usize).min(image.size[0]),
        area.top().ceil().max(0.0) as usize..(area.bottom().floor() as usize).min(image.size[1]),
    );
    ys.flat_map(|y| xs.clone().map(move |x| (x, y)))
        .filter(|(x, _)| skip.iter().all(|column| (*x as f32 - column).abs() > 3.0))
        .filter(|(x, y)| pink(image.pixels[y * image.size[0] + x]))
        .count()
}

fn solution_pixels(image: &egui::ColorImage, area: egui::Rect) -> usize {
    solution_pixels_except(image, area, &[])
}

/// Где на снимке окна лента первой дорожки, линейка и место под дорожками, и где на них
/// момент времени.
struct Tape {
    lane: egui::Rect,
    ruler: egui::Rect,
    below: egui::Rect,
    view: TimeView,
}

impl Tape {
    fn of(harness: &Window) -> Tape {
        let lane = harness.get_by_label("Лента дорожки 1").rect();
        let ruler = harness.get_by_label("Линейка времени").rect();
        let bar = harness.get_by_label("Прокрутка ленты").rect();
        let below = egui::Rect::from_min_max(
            Pos2::new(lane.left(), lane.bottom() + 4.0),
            Pos2::new(lane.right(), bar.top() - 4.0),
        );
        Tape {
            lane,
            ruler,
            below,
            view: harness.state().editor.view,
        }
    }

    fn x(&self, seconds: f64) -> f32 {
        self.lane.left() + self.view.x_of(secs(seconds)) as f32
    }

    /// Часть `area` между точками `from` и `to` по горизонтали.
    fn cut(area: egui::Rect, from: f32, to: f32) -> egui::Rect {
        egui::Rect::from_min_max(
            Pos2::new(from.max(area.left()), area.top()),
            Pos2::new(to.min(area.right()), area.bottom()),
        )
    }

    /// Столбец `area` шириной в пять точек вокруг момента `at`.
    fn column(&self, area: egui::Rect, at: f64) -> egui::Rect {
        let x = self.x(at);
        Tape::cut(area, x - 2.5, x + 2.5)
    }

    /// Полоса имени элемента на ленте.
    fn titles(&self) -> egui::Rect {
        let lane = self.lane;
        egui::Rect::from_x_y_ranges(lane.x_range(), lane.top() + 6.0..=lane.top() + 21.0)
    }

    /// Полоса ленты, где у элемента волна и кривые фейдов, и её верхняя половина: в ней край
    /// рамки не задевает кривая фейда, которая у края у самого низа.
    fn waves(&self) -> (egui::Rect, egui::Rect) {
        let lane = self.lane;
        let band = egui::Rect::from_x_y_ranges(lane.x_range(), lane.top() + 23.0..=lane.bottom() - 7.0);
        let upper = egui::Rect::from_x_y_ranges(lane.x_range(), band.top()..=band.center().y);
        (band, upper)
    }

    /// Полоса имён маркеров на линейке, без её краёв, и линейка под ней.
    fn flags(&self) -> (egui::Rect, egui::Rect) {
        let ruler = self.ruler;
        (
            egui::Rect::from_x_y_ranges(ruler.x_range(), ruler.top() + 5.0..=ruler.top() + 14.0),
            egui::Rect::from_x_y_ranges(ruler.x_range(), ruler.top() + 19.0..=ruler.bottom() - 2.0),
        )
    }
}

/// Решение преподавателя: кнопка под кнопками шага, пунктир на ленте и описание на панели.
#[test]
#[ignore = "нужна видеокарта или программная отрисовка"]
fn the_teachers_solution_on_the_tape() {
    let dir = scratch("render-solution");
    let lesson_dir = probe::write(&dir.join("lessons")).unwrap();
    // в решении, кроме обрезки с фейдами и маркера, есть регион
    let mut solution = Session::new(write_solution(&lesson_dir, 0.6, 3.2));
    solution
        .apply(Action::AddRegion {
            from: secs(1.6),
            to: secs(2.3),
            name: "фраза".into(),
        })
        .unwrap();
    file::save(&lesson_dir.join("reference.mixproj"), solution.project()).unwrap();
    let size = Vec2::new(1500.0, 820.0);
    let mut window = lesson_window_in(&dir, &lesson_dir, Some(Regime::Learn), None, size, 1.0);
    let harness = &mut window.harness;
    click(harness, "Начать урок");
    settle(harness);
    let tape = |harness: &Window| harness.get_by_label("Лента дорожки 1").rect();
    // нигде в окне, кроме того, что рисует решение: на ленте, на линейке и под дорожками
    let nowhere = |image: &egui::ColorImage, at: &Tape| {
        let seen = [at.lane, at.ruler, at.below].map(|area| solution_pixels(image, area));
        assert_eq!(seen, [0, 0, 0], "цветом решения нарисовано точек: {seen:?}");
    };

    // решение записано, но ученик ещё не пробовал сам: кнопка закрыта, на ленте только его запись
    let image = shoot(harness, "28-урок-решение-закрыто.png");
    nowhere(&image, &Tape::of(harness));

    click(harness, "Проверить");
    click(harness, "Проверить");
    click(harness, "Показать решение");
    // панель доезжает до описания решения
    harness.run_steps(3);
    let image = shoot(harness, "29-урок-решение-на-ленте.png");
    looks_right(&image).unwrap();
    // пунктир решения на ленте: рамка элемента преподавателя, его фейды и линия его маркера
    let drawn = solution_pixels(&image, tape(harness));
    assert!(drawn > 300, "цветом решения на ленте нарисовано точек: {drawn}");

    // и по частям. Элемент преподавателя взял запись с 0,6 по 3,2 с, у ученика она лежит с нуля:
    // рамка стоит с 0,6 по 3,2 с, левее и правее на ленте решения нет
    let at = Tape::of(harness);
    let count = |area: egui::Rect| solution_pixels(&image, area);
    let (lane, (band, upper)) = (at.lane, at.waves());
    let edges = [count(at.column(upper, 0.6)), count(at.column(upper, 3.2))];
    let outside = [
        count(Tape::cut(lane, lane.left(), at.x(0.6) - 4.0)),
        count(Tape::cut(lane, at.x(3.2) + 4.0, lane.right())),
    ];
    // кривые фейдов в полосе волны: прямой 0,2 с в начале и плавный 0,5 с в конце
    let fades = [
        count(Tape::cut(band, at.x(0.6) + 6.0, at.x(0.8) - 6.0)),
        count(Tape::cut(band, at.x(2.7) + 6.0, at.x(3.2) - 6.0)),
    ];
    // и идут в нужную сторону: в начале кривая поднимается от низа полосы, в конце опускается
    // от её верха
    let (low, high) = (
        egui::Rect::from_x_y_ranges(band.x_range(), band.center().y..=band.bottom()),
        egui::Rect::from_x_y_ranges(band.x_range(), band.top()..=band.center().y - 1.0),
    );
    let rising = [
        count(Tape::cut(low, at.x(0.6) + 6.0, at.x(0.7) - 3.0)),
        count(Tape::cut(high, at.x(0.6) + 6.0, at.x(0.7) - 3.0)),
    ];
    let falling = [
        count(Tape::cut(high, at.x(2.7) + 6.0, at.x(2.9))),
        count(Tape::cut(low, at.x(2.7) + 6.0, at.x(2.9))),
    ];
    // подпись «решение» в полосе имени; линии маркеров преподавателя идут и через неё
    let lines = [at.x(1.0), at.x(1.6), at.x(2.3)];
    let titles = Tape::cut(at.titles(), at.x(0.6) + 4.0, at.x(3.2) - 4.0);
    let tag = solution_pixels_except(&image, titles, &lines);
    // верх и низ рамки: пунктир во всю длину элемента преподавателя, чуть выше элемента ученика
    let rows = |y: f32| egui::Rect::from_x_y_ranges(at.x(0.6) + 4.0..=at.x(3.2) - 4.0, y - 1.5..=y + 1.5);
    let frame = [
        solution_pixels_except(&image, rows(lane.top() + 2.5), &lines),
        solution_pixels_except(&image, rows(lane.bottom() - 3.5), &lines),
    ];
    // флажки преподавателя слева от линии маркера «начало» и от конца региона «фраза»; левее
    // первого и правее конца региона на линейке ничего
    let (names, under) = at.flags();
    let flags = [
        count(Tape::cut(names, at.x(1.0) - 40.0, at.x(1.0) - 4.0)),
        count(Tape::cut(names, at.x(2.3) - 30.0, at.x(2.3) - 4.0)),
    ];
    // регион «фраза» на линейке — пунктирная полоса с 1,6 по 2,3 с; левее его флажка только полоса
    let edge_rows =
        egui::Rect::from_x_y_ranges(at.ruler.x_range(), at.ruler.top() + 1.0..=at.ruler.top() + 4.0);
    let region = count(Tape::cut(edge_rows, at.x(1.6) + 4.0, at.x(2.0)));
    let ruler_outside = [
        count(Tape::cut(at.ruler, at.ruler.left(), at.x(1.0) - 70.0)),
        count(Tape::cut(at.ruler, at.x(2.3) + 4.0, at.ruler.right())),
    ];
    // линии маркера и обоих концов региона идут через линейку и под дорожками, а больше
    // под дорожками ничего нет
    let marker_lines = [
        count(at.column(under, 1.0)),
        count(at.column(at.below, 1.0)),
        count(at.column(at.below, 1.6)),
        count(at.column(at.below, 2.3)),
    ];
    let below_between = [count(at.column(at.below, 0.6)), count(at.column(at.below, 1.3))];
    // пороги взяты с запасом: в Linux с программной отрисовкой точек примерно втрое больше
    assert!(edges.iter().all(|&n| n > 30), "края рамки: {edges:?}");
    assert!(frame.iter().all(|&n| n > 100), "верх и низ рамки: {frame:?}");
    assert_eq!(outside, [0, 0], "решение вне рамки элемента преподавателя");
    assert!(fades.iter().all(|&n| n > 30), "кривые фейдов: {fades:?}");
    assert!(
        rising[0] > 10 && rising[1] == 0,
        "фейд в начале поднимается: {rising:?}"
    );
    assert!(
        falling[0] > 10 && falling[1] == 0,
        "фейд в конце опускается: {falling:?}"
    );
    assert!(tag > 60, "подпись «решение»: {tag}");
    assert!(flags.iter().all(|&n| n > 40), "флажки преподавателя: {flags:?}");
    assert!(region > 10, "полоса региона на линейке: {region}");
    assert_eq!(ruler_outside, [0, 0], "на линейке вне решения");
    let enough = marker_lines
        .iter()
        .zip([6, 100, 100, 100])
        .all(|(&n, least)| n > least);
    assert!(enough, "линии маркеров: {marker_lines:?}");
    assert_eq!(below_between, [0, 0], "под дорожками вне линий маркеров");

    // ученик режет по-своему и ставит свой маркер: видно, насколько его края разошлись с решением
    {
        let editor = &mut harness.state_mut().editor;
        let item = editor.project().tracks[0].items[0].id;
        editor.apply(Action::TrimStart { item, to: secs(0.9) });
        editor.apply(Action::TrimEnd { item, to: secs(3.5) });
        editor.apply(Action::SetFadeIn {
            item,
            len: secs(0.5),
            shape: FadeShape::Linear,
        });
        editor.set_cursor(secs(1.3));
        let marker = editor.add_marker().unwrap();
        editor.rename_marker(marker, "начало");
        editor.set_cursor(secs(2.0));
    }
    harness.run_steps(2);
    let image = shoot(harness, "30-урок-решение-и-своя-обрезка.png");
    assert!(solution_pixels(&image, tape(harness)) > 300);
    // кусок записи у ученика остался на месте: и рамка решения стоит там же
    let at = Tape::of(harness);
    let (_, upper) = at.waves();
    let edges = [0.6, 3.2].map(|edge| solution_pixels(&image, at.column(upper, edge)));
    assert!(edges.iter().all(|&n| n > 30), "края рамки: {edges:?}");

    // от записи ученика остался конец, которого у преподавателя нет: решение стоит там, где оно
    // стоит у преподавателя, и на нём это написано
    {
        let editor = &mut harness.state_mut().editor;
        let item = editor.project().tracks[0].items[0].id;
        editor.apply(Action::SetFadeIn {
            item,
            len: Time::ZERO,
            shape: FadeShape::Linear,
        });
        editor.apply(Action::TrimStart { item, to: secs(3.3) });
    }
    harness.run_steps(2);
    let image = shoot(harness, "31-урок-решение-без-своего-куска.png");
    assert!(solution_pixels(&image, tape(harness)) > 300);
    let at = Tape::of(harness);
    let (lane, upper) = (at.lane, at.waves().1);
    let edge = solution_pixels(&image, at.column(upper, 2.6));
    let right = solution_pixels(&image, Tape::cut(lane, at.x(2.6) + 4.0, lane.right()));
    let titles = Tape::cut(at.titles(), at.x(0.0) + 4.0, at.x(2.6) - 4.0);
    let long = solution_pixels_except(&image, titles, &[at.x(1.0), at.x(1.6), at.x(2.3)]);
    assert!(edge > 30, "правый край рамки на 2,6 с: {edge}");
    assert_eq!(right, 0, "правее рамки решения");
    assert!(
        long * 2 > tag * 5,
        "подпись про кусок записи, которого нет, длиннее «решение»: {long} против {tag}"
    );

    // «Скрыть решение»: лента снова без пунктира
    click(harness, "Скрыть решение");
    let image = shoot(harness, "32-урок-решение-скрыто.png");
    nowhere(&image, &Tape::of(harness));
}

/// Панель урока на всех её экранах: первый экран, шаг со схемой и подсказкой, мини-тест, шаг с
/// готовым файлом, итог.
#[test]
#[ignore = "нужна видеокарта или программная отрисовка"]
fn the_lesson_pane() {
    let size = Vec2::new(1500.0, 820.0);
    let mut window = lesson_window("render-lesson", None, size, 1.0);
    let harness = &mut window.harness;
    // часы занятия в тесте двигает тест: так в итоге видно время шагов
    let pass = |seconds: i64| window.now.set(window.now.get() + seconds * 1000);
    let image = shoot(harness, "18-урок-первый-экран.png");
    assert_eq!(image.size, [1500, 820]);
    // урок ещё не начат: на ленте пусто
    assert!(looks_right(&image).is_err());

    click(harness, "Начать урок");
    settle(harness);
    click(harness, "Подсказка (2)");
    // задание прокручивается к новой подсказке за пару кадров
    harness.run_steps(3);
    let image = shoot(harness, "19-урок-шаг-со-схемой-и-подсказкой.png");
    // панель урока ленту не закрывает: запись урока и её волна на месте
    looks_right(&image).unwrap();

    {
        let editor = &mut harness.state_mut().editor;
        editor.set_cursor(secs(1.0));
        let marker = editor.add_marker().unwrap();
        editor.rename_marker(marker, "начало");
    }
    pass(95);
    harness.run_steps(2);
    click(harness, "Проверить");
    click(harness, "Дальше");
    harness.run_steps(2);
    shoot(harness, "20-урок-мини-тест.png");
    click(harness, "Пробелом");
    click(harness, "Ответить");
    shoot(harness, "21-урок-мини-тест-с-разбором.png");
    click(harness, "Дальше");

    // второй шаг: край подрезан мало, «Проверить» показывает ошибку
    {
        let editor = &mut harness.state_mut().editor;
        let item = editor.project().tracks[0].items[0].id;
        editor.apply(Action::TrimStart { item, to: secs(0.2) });
    }
    pass(40);
    click(harness, "Проверить");
    shoot(harness, "22-урок-ошибка-на-шаге.png");
    {
        let editor = &mut harness.state_mut().editor;
        let item = editor.project().tracks[0].items[0].id;
        editor.apply(Action::TrimStart { item, to: secs(0.7) });
        editor.apply(Action::Move {
            items: vec![item],
            delta: secs(-0.7),
            track_delta: 0,
        });
    }
    pass(75);
    harness.run_steps(2);
    click(harness, "Дальше");
    pass(20);
    click(harness, "Проверить");
    settle_lesson(harness);
    shoot(harness, "23-урок-готовый-файл.png");

    pass(10);
    click(harness, "Закончить урок");
    harness.run_steps(2);
    let image = shoot(harness, "24-урок-итог.png");
    looks_right(&image).unwrap();
    let ctx = harness.ctx.clone();
    harness
        .state_mut()
        .act(PaneAction::AnswerQuiz(vec![Some(0)]), &ctx);
    harness.run_steps(2);
    shoot(harness, "25-урок-итог-с-тестом.png");
    assert!(window.opened.borrow().is_empty());
}

/// Шаг урока на трёх размерах окна из плана компоновки: 1280×800, 1280×720 и 853×533 (это
/// 1280×800 при масштабе 150 %). Задание, проверки и кнопки внизу панели видны на всех.
#[test]
#[ignore = "нужна видеокарта или программная отрисовка"]
fn the_lesson_step_at_the_test_sizes() {
    for (size, scale, name) in [
        (Vec2::new(1280.0, 800.0), 1.0, "56-урок-шаг-1280x800.png"),
        (Vec2::new(1280.0, 720.0), 1.0, "57-урок-шаг-1280x720.png"),
        (Vec2::new(853.0, 533.0), 1.5, "58-урок-шаг-853x533-150.png"),
    ] {
        let mut window = lesson_window(&format!("render-sizes-{}", size.y), None, size, scale);
        let harness = &mut window.harness;
        click(harness, "Начать урок");
        settle(harness);
        click(harness, "Подсказка (2)");
        harness.run_steps(3);
        let image = shoot(harness, name);
        let pixels = (size * scale).round();
        assert_eq!(image.size, [pixels.x as usize, pixels.y as usize]);
    }
}

/// Запись со звоном: тихое шипение, тон с гармониками, как у голоса, а с первой по вторую
/// секунду поверх — ровный свист 2500 Гц.
fn ringing(path: &Path, seconds: f64) {
    let frames = (RATE as f64 * seconds).round() as usize;
    let mut seed: u32 = 11;
    let mut samples = Vec::with_capacity(frames * 2);
    for n in 0..frames {
        let t = n as f64 / RATE as f64;
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        let white = (seed >> 8) as f64 / (1u32 << 24) as f64 * 2.0 - 1.0;
        let tau = 2.0 * std::f64::consts::PI;
        let voice = (1..=6)
            .map(|k| 0.12 / k as f64 * (tau * 180.0 * k as f64 * t).sin())
            .sum::<f64>()
            * (t * 2.5).sin().abs();
        let mut sample = 0.003 * white + voice;
        if (1.0..2.0).contains(&t) {
            sample += 0.05 * (tau * 2500.0 * t).sin();
        }
        samples.extend_from_slice(&[sample as f32, sample as f32]);
    }
    let mut writer = WavWriter::create(path, RATE, 2, SampleFormat::Float32).unwrap();
    writer.write(&samples).unwrap();
    writer.finish().unwrap();
}

/// Свист спектрограммы: самые яркие цвета её шкалы, от оранжевого к светло-жёлтому.
fn hot(pixel: egui::Color32) -> bool {
    pixel.r() >= 230 && pixel.g() >= 130 && pixel.b() <= 190
}

/// Сколько столбцов точек в `area`, где есть хоть одна яркая точка.
fn hot_columns(image: &egui::ColorImage, area: egui::Rect) -> usize {
    let ys = area.top().ceil().max(0.0) as usize..(area.bottom().floor() as usize).min(image.size[1]);
    (area.left().ceil().max(0.0) as usize..(area.right().floor() as usize).min(image.size[0]))
        .filter(|x| ys.clone().any(|y| hot(image.pixels[y * image.size[0] + x])))
        .count()
}

/// Спектрограмма вместо волны: свист — яркая черта на своей высоте и только там, где он звучит,
/// а под указателем — его частота.
#[test]
#[ignore = "нужна видеокарта или программная отрисовка"]
fn the_spectrogram_shows_a_ringing_whistle_as_a_line() {
    let mut harness = window(1.0);
    let wav = scratch("render-spectrogram").join("песня.wav");
    ringing(&wav, 3.0);
    let editor = &mut harness.state_mut().editor;
    assert_eq!(editor.import_files(&[wav]), 1);
    editor.clear_selection();
    editor.set_cursor(Time::ZERO);
    editor.set_spectrogram(true);
    settle(&mut harness);
    let lane = harness.get_by_label("Лента дорожки 1").rect();
    let view = harness.state().editor.view;
    let x = |at: f64| lane.left() + view.x_of(secs(at)) as f32;
    // спектрограмма занимает полосу волны: под заголовком элемента и до нижнего края
    let (top, bottom) = (lane.top() + 5.0 + 17.0 + 1.0, lane.bottom() - 7.0);
    let share = (2500f32 / 40.0).ln() / 400f32.ln();
    let y = bottom - share * (bottom - top);
    harness.event(egui::Event::PointerMoved(Pos2::new(x(1.5), y)));
    harness.run_steps(2);
    let image = shoot(&mut harness, "50-спектрограмма.png");
    let strip = |from: f64, to: f64| egui::Rect::from_x_y_ranges(x(from)..=x(to), y - 3.0..=y + 3.0);
    let whistle = strip(1.1, 1.4);
    let width = whistle.width() as usize;
    let lit = hot_columns(&image, whistle);
    assert!(
        lit * 10 >= width * 9,
        "черта свиста: яркое в {lit} столбцах из {width}"
    );
    let (before, after) = (
        hot_columns(&image, strip(0.2, 0.8)),
        hot_columns(&image, strip(2.2, 2.8)),
    );
    assert_eq!((before, after), (0, 0), "до свиста и после него черты нет");
}

/// Две дорожки ровного тона: первая на −12 дБFS, вторая на −3 дБFS и с громкостью +6 дБ, то есть
/// громче полной шкалы. Мастер на −6 дБ. Звук «сыгран» картой полсекунды.
fn loud_and_quiet(harness: &mut Window, card: &mut common::Card, name: &str) {
    let dir = scratch(name);
    let (quiet, loud) = (dir.join("голос.wav"), dir.join("музыка.wav"));
    steady_tone(&quiet, RATE, 4.0, 440.0, -12.0);
    steady_tone(&loud, RATE, 4.0, 220.0, -3.0);
    let editor = &mut harness.state_mut().editor;
    assert_eq!(editor.import_files(&[quiet, loud]), 2);
    editor.clear_selection();
    let (first, second) = (editor.project().tracks[0].id, editor.project().tracks[1].id);
    editor.apply(Action::SetTrackGain {
        track: second,
        gain_db: 6.0,
    });
    // тихая дорожка уведена влево: правый столбик её индикатора пуст
    editor.apply(Action::SetTrackPan {
        track: first,
        pan: -1.0,
    });
    editor.set_master_gain(-6.0);
    editor.set_cursor(secs(0.5));
    settle(harness);
    harness.state_mut().editor.toggle_play();
    let played = card.play(harness.state().editor.player(), RATE as usize / 2);
    assert_eq!(played, RATE as usize / 2);
    harness.run_steps(1);
}

/// Индикаторы уровня во время звука: у дорожек столбиком по правому краю их панелей, у мастера
/// полосой в его строке над дорожками. Тихая дорожка зелёная, громкая дошла до красного, и её
/// цифра пика красная. Потом то же в микшере (Ctrl+M) и окно «Параметры проекта» (Alt+Enter).
#[test]
#[ignore = "нужна видеокарта или программная отрисовка"]
fn the_meters_the_mixer_and_the_project_settings() {
    let (mut harness, mut card) = window_with_card(1.0);
    loud_and_quiet(&mut harness, &mut card, "render-meters");
    // столбик индикатора — у правого края панели дорожки, во всю её высоту
    let column = |harness: &Window, label: &str| {
        let panel = harness.get_by_label(label).rect();
        egui::Rect::from_min_max(
            Pos2::new(panel.right() - 14.0, panel.top() + 8.0),
            Pos2::new(panel.right() - 4.0, panel.bottom() - 7.0),
        )
    };
    let (quiet, loud) = (
        column(&harness, "Панель дорожки 1"),
        column(&harness, "Панель дорожки 2"),
    );
    let loud_number = harness.get_by_label("Пик дорожки 2").rect();
    let master_number = harness.get_by_label("Пик левого канала мастера").rect();
    let master = egui::Rect::from_min_max(
        Pos2::new(master_number.left() - 340.0, master_number.top() + 12.0),
        Pos2::new(master_number.left() - 4.0, master_number.top() + 36.0),
    );
    let image = shoot(&mut harness, "51-индикаторы.png");
    assert!(
        green_pixels(&image, quiet) > 200,
        "{}",
        green_pixels(&image, quiet)
    );
    assert_eq!(
        alarm_pixels(&image, quiet),
        0,
        "тихая дорожка до красного не дошла"
    );
    assert_eq!(amber_pixels(&image, quiet), 0, "и до жёлтого тоже");
    // левый канал — левый столбик, правый — правый
    let middle = quiet.center().x;
    let (left_half, right_half) = (
        egui::Rect::from_x_y_ranges(quiet.left()..=middle - 0.5, quiet.y_range()),
        egui::Rect::from_x_y_ranges(middle + 0.5..=quiet.right(), quiet.y_range()),
    );
    assert!(
        green_pixels(&image, left_half) > 100,
        "{}",
        green_pixels(&image, left_half)
    );
    assert_eq!(
        green_pixels(&image, right_half),
        0,
        "тихая дорожка уведена влево: справа пусто"
    );
    assert!(alarm_pixels(&image, loud) > 20, "{}", alarm_pixels(&image, loud));
    assert!(amber_pixels(&image, loud) > 40, "{}", amber_pixels(&image, loud));
    assert!(
        alarm_pixels(&image, loud_number) > 10,
        "цифра пика громкой дорожки красная"
    );
    assert!(
        amber_pixels(&image, master) > 40,
        "{}",
        amber_pixels(&image, master)
    );
    assert_eq!(alarm_pixels(&image, master), 0, "мастер не перегружен");

    // микшер: у каждой дорожки фейдер и индикатор, слева мастер
    harness.key_press_modifiers(Modifiers::COMMAND, Key::M);
    harness.run_steps(2);
    let played = card.play(harness.state().editor.player(), RATE as usize / 4);
    assert_eq!(played, RATE as usize / 4);
    harness.run_steps(2);
    let (first, second) = (
        harness.get_by_label("Фейдер дорожки 1").rect(),
        harness.get_by_label("Фейдер дорожки 2").rect(),
    );
    let loud_peak = harness.get_by_label("Пик дорожки 2 в микшере").rect();
    harness.get_by_label("Фейдер мастера");
    let image = shoot(&mut harness, "52-микшер.png");
    looks_right(&image).unwrap();
    // индикатор столбика стоит справа от фейдера, на высоту его хода: у тихой дорожки, уведённой
    // влево, светится только левый столбик
    let meter = egui::Rect::from_x_y_ranges(
        first.right() + 6.0..=first.right() + 18.0,
        first.top() + 6.0..=first.bottom() - 6.0,
    );
    let middle = meter.center().x;
    let (left_half, right_half) = (
        egui::Rect::from_x_y_ranges(meter.left()..=middle - 0.5, meter.y_range()),
        egui::Rect::from_x_y_ranges(middle + 0.5..=meter.right(), meter.y_range()),
    );
    assert!(
        green_pixels(&image, left_half) > 200,
        "{}",
        green_pixels(&image, left_half)
    );
    assert_eq!(green_pixels(&image, right_half), 0);
    assert!(
        alarm_pixels(&image, loud_peak) > 10,
        "цифра пика громкой дорожки и в микшере красная"
    );
    // ручка фейдера: плашка в рамке цвета ручек; у громкой дорожки (+6 дБ) она выше, чем у тихой
    // (0 дБ). Середина ручки — между верхним и нижним краем рамки
    let knob = |area: egui::Rect| {
        let ys = area.top() as usize..area.bottom() as usize;
        let x = area.center().x as usize;
        let edge = theme::knob_edge();
        let light: Vec<usize> = ys
            .filter(|y| {
                let pixel = image.pixels[y * image.size[0] + x];
                pixel.r().abs_diff(edge.r()) <= 10
                    && pixel.g().abs_diff(edge.g()) <= 10
                    && pixel.b().abs_diff(edge.b()) <= 10
            })
            .collect();
        light.iter().sum::<usize>() / light.len().max(1)
    };
    assert!(
        knob(second) + 10 < knob(first),
        "{} {}",
        knob(second),
        knob(first)
    );

    // параметры проекта
    harness.state_mut().editor.toggle_play();
    harness.key_press_modifiers(Modifiers::ALT, Key::Enter);
    harness.run_steps(2);
    assert!(harness.state().project_settings_open());
    harness.get_by_label("48 кГц");
    shoot(&mut harness, "53-параметры-проекта.png");
}

/// Редактор с записью `голос.wav` из `dir`, который пишет копию через минуту после правки.
fn crashing_editor(dir: &Path) -> Editor {
    let wav = dir.join("голос.wav");
    tone(&wav, RATE, 1, 4.0);
    let (mut editor, _card) = common::editor();
    editor.set_autosave(Autosave::new(
        Some(dir.join("копии")),
        std::time::Duration::from_secs(60),
    ));
    editor.import_files(&[wav]);
    editor
}

/// Довести дело до копии и бросить редактор, ничего не убрав: так выглядит сбой.
fn crash(mut editor: Editor) {
    let now = std::time::Instant::now();
    editor.autosave_tick(now);
    editor.autosave_tick(now + std::time::Duration::from_secs(60));
    assert!(editor.autosave().copy().is_some());
}

#[test]
#[ignore = "нужна видеокарта или программная отрисовка"]
fn the_autosave_questions() {
    let dir = scratch("render-autosave");
    // проект сохранили, потом правили, и редактор пропал
    let project = dir.join("песня.mixproj");
    let mut editor = crashing_editor(&dir);
    assert!(editor.save_as(&project));
    editor.apply(Action::AddMarker {
        pos: secs(1.0),
        name: "куплет".into(),
    });
    crash(editor);
    let mut harness = window(1.0);
    let ctx = harness.ctx.clone();
    harness.state_mut().open_paths(&[project], &ctx);
    harness.run_steps(3);
    assert!(harness
        .query_by_label_contains("У проекта «песня» есть автосохранение от ")
        .is_some());
    shoot(&mut harness, "54-автосохранение-проекта.png");

    // проект так и не сохранили
    crash(crashing_editor(&dir));
    let mut harness = window(1.0);
    let state = harness.state_mut();
    state.editor.set_autosave(Autosave::new(
        Some(dir.join("копии")),
        std::time::Duration::from_secs(60),
    ));
    state.offer_leftovers();
    harness.run_steps(3);
    assert!(harness
        .query_by_label_contains("Осталось автосохранение от ")
        .is_some());
    shoot(&mut harness, "55-автосохранение-без-файла.png");
}

/// Точка нарисована красным цветом перегруза, а не жёлтым: у жёлтого зелёного много.
fn alarm(pixel: egui::Color32) -> bool {
    pixel.r() >= 200 && pixel.g() <= 130 && pixel.b() <= 130
}

fn alarm_pixels(image: &egui::ColorImage, area: egui::Rect) -> usize {
    let (xs, ys) = (
        area.left().ceil().max(0.0) as usize..(area.right().floor() as usize).min(image.size[0]),
        area.top().ceil().max(0.0) as usize..(area.bottom().floor() as usize).min(image.size[1]),
    );
    ys.flat_map(|y| xs.clone().map(move |x| (x, y)))
        .filter(|(x, y)| alarm(image.pixels[y * image.size[0] + x]))
        .count()
}

#[test]
#[ignore = "нужна видеокарта или программная отрисовка"]
fn a_tour_lesson_hints_at_the_places_of_the_window() {
    let dir = scratch("render-tour");
    let lesson_dir = probe::write_tour(&dir.join("lessons")).unwrap();
    let size = Vec2::new(1280.0, 760.0);
    let mut window = lesson_window_in(&dir, &lesson_dir, Some(Regime::Learn), None, size, 1.0);
    let harness = &mut window.harness;
    harness.run_steps(3);
    shoot(harness, "60-знакомство-начало.png");
    click(harness, "Начать урок");
    settle(harness);
    shoot(harness, "61-знакомство-меню.png");
    click(harness, "Дальше");
    shoot(harness, "62-знакомство-кнопки-со-схемой.png");
    click(harness, "Дальше");
    shoot(harness, "63-знакомство-дорожки.png");
    click(harness, "Дальше");
    shoot(harness, "64-знакомство-панель-дорожки.png");
    click(harness, "Дальше");
    click(harness, "Подсказка (1)");
    // у задания окно не притемнено: оно выглядит как обычно
    let image = shoot(harness, "65-знакомство-задание.png");
    looks_right(&image).unwrap();
    click(harness, "Скрыть подсказку");
    shoot(harness, "66-знакомство-подсказка-убрана.png");
    click(harness, "Показать подсказку");
    harness
        .get_by_role_and_label(egui::accesskit::Role::Button, "M")
        .click();
    harness.run_steps(3);
    click(harness, "Дальше");
    shoot(harness, "67-знакомство-мини-тест.png");
    click(harness, "Выключает звук дорожки");
    click(harness, "Ответить");
    click(harness, "Дальше");
    shoot(harness, "68-знакомство-транспорт.png");
    click(harness, "Дальше");
    shoot(harness, "69-знакомство-часы.png");
    click(harness, "Закончить урок");
    settle(harness);
    shoot(harness, "70-знакомство-итог.png");
}

/// Звук, похожий на пение: слоги с паузами. `peak` — самый громкий сэмпл, два канала.
fn singing(peak: f32, seconds: f64) -> Vec<f32> {
    let frames = (seconds * f64::from(RATE)) as usize;
    (0..frames)
        .flat_map(|frame| {
            let t = frame as f32 / RATE as f32;
            let syllable = (t * 7.0).sin().max(0.0) * (0.55 + 0.45 * (t * 1.7).sin());
            let voice = (t * 1382.0).sin() * 0.7 + (t * 2764.0).sin() * 0.3;
            let sample = voice * syllable * peak;
            [sample, sample * 0.6]
        })
        .collect()
}

/// Рисовать кадры, пока вход или запись не станут такими, как нужно снимку.
fn until(harness: &mut Window, done: impl Fn(&Editor) -> bool) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while !done(&harness.state().editor) {
        assert!(std::time::Instant::now() < deadline, "за 20 секунд не дождались");
        std::thread::sleep(std::time::Duration::from_millis(1));
        harness.step();
    }
    harness.run_steps(2);
}

fn open(editor: &Editor) -> bool {
    matches!(editor.input_state(), InputState::Open { .. })
}

/// Музыка на первой дорожке и две дорожки для записи: «Вокал» и «Гитара», готовые к ней.
fn ready_to_record(harness: &mut Window, name: &str) -> std::sync::Arc<Mic> {
    let dir = scratch(name);
    let music = dir.join("минус.wav");
    tone(&music, 44_100, 2, 9.0);
    let mic = Mic::new(RATE, 2);
    let editor = &mut harness.state_mut().editor;
    editor.use_inputs(mic.clone(), Some(dir.join("Музыка")));
    assert_eq!(editor.import_files(&[music]), 1);
    for name in ["Вокал", "Гитара"] {
        let track = editor.add_track(true).unwrap();
        editor.rename_track(track, name);
        editor.arm(track);
    }
    editor.set_cursor(secs(1.0));
    settle_input(harness);
    mic
}

/// Дождаться входа и волны: пока вход открыт, окно рисуется всё время.
fn settle_input(harness: &mut Window) {
    until(harness, open);
    let built = |editor: &Editor| {
        let sources = &editor.project().sources;
        sources.iter().all(|source| {
            matches!(
                editor.wave_of(source.id),
                Some(mixpilot_editor::media::Wave::Ready(_))
            )
        })
    };
    until(harness, built);
}

#[test]
#[ignore = "нужна видеокарта или программная отрисовка"]
fn recording_from_an_input() {
    let (mut harness, mut card) = window_with_card(1.0);
    let mic = ready_to_record(&mut harness, "render-record");
    let tracks: Vec<_> = harness
        .state()
        .editor
        .project()
        .tracks
        .iter()
        .map(|t| t.id)
        .collect();
    // дорожки готовы: под каждой её вход, уровень и слова о нём
    mic.say(&singing(0.42, 0.6), clock::now());
    harness.run_steps(2);
    shoot(&mut harness, "71-запись-готовы.png");
    key(&mut harness, CTRL, Key::M);
    shoot(&mut harness, "72-запись-готовы-микшер.png");
    key(&mut harness, CTRL, Key::M);

    // идёт запись: музыка играет, волна растёт
    harness
        .state_mut()
        .editor
        .set_input_channels(tracks[2], InputChannels::Stereo(0));
    key(&mut harness, CTRL, Key::R);
    until(&mut harness, |editor| editor.recording());
    let heard = clock::now() + 20_000_000;
    let frames = 5 * RATE as usize;
    assert_eq!(
        card.play_heard_at(harness.state().editor.player(), frames, heard),
        frames
    );
    for piece in 0..10u64 {
        mic.say(&singing(0.7, 0.5), heard + piece * 500_000_000);
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    until(&mut harness, |editor| {
        editor
            .live_take(tracks[1])
            .is_some_and(|take| take.len >= secs(4.8))
    });
    shoot(&mut harness, "73-идёт-запись.png");
    key(&mut harness, Modifiers::NONE, Key::Space);
    until(&mut harness, |editor| !editor.recording());
    settle_input(&mut harness);
    let image = shoot(&mut harness, "74-запись-легла.png");
    looks_right(&image).unwrap();

    // список входов под дорожкой
    mic.plug_in(vec![
        device("laptop", "Микрофон (Realtek High Definition Audio)", 2, true),
        device("usb", "Focusrite Scarlett 2i2 USB", 2, false),
        device("ui24", "Soundcraft Ui24R USB", 32, false),
    ]);
    click(&mut harness, "Вход записи дорожки 2");
    until(&mut harness, |editor| editor.input_devices().len() == 3);
    shoot(&mut harness, "75-запись-список-входов.png");
    key(&mut harness, Modifiers::NONE, Key::Escape);

    // вход вынули: что делать, сказано под дорожкой
    mic.refuse(Some(InputError::Gone));
    mic.unplug();
    until(&mut harness, |editor| {
        matches!(editor.input_state(), InputState::Failed(_))
    });
    shoot(&mut harness, "76-запись-вход-отключён.png");
}

/// Напоминание о задержке записи и её окно: до измерения, пока звучат щелчки, когда число ждёт, пока
/// его применят, когда применено и когда щелчков не слышно.
#[test]
#[ignore = "нужна видеокарта или программная отрисовка"]
fn the_recording_delay_window() {
    for (size, scale, small) in [
        (Vec2::new(1280.0, 760.0), 1.0, false),
        (Vec2::new(853.0, 533.0), 1.5, true),
    ] {
        let name = |what: &str| match small {
            true => format!("задержка-записи-{what}-853x533-150.png"),
            false => format!("задержка-записи-{what}.png"),
        };
        let (player, mut speakers, _) = plugged("Out 1-2 (MOTU M Series)");
        let mut harness = window_playing(player, size, scale);
        harness.state_mut().editor.remind_of_delay(false);
        let mic = ready_to_record(&mut harness, "render-delay");
        mic.plug_in(vec![
            device("laptop", "Микрофон (Realtek High Definition Audio)", 2, true),
            device("motu", "In 1-2 (MOTU M Series)", 2, false),
        ]);
        harness.state_mut().editor.choose_input(Some(InputChoice {
            id: "motu".into(),
            name: "In 1-2 (MOTU M Series)".into(),
        }));
        until(&mut harness, open);
        if !small {
            click(&mut harness, "Транспорт");
            shoot(&mut harness, &name("меню"));
            key(&mut harness, Modifiers::NONE, Key::Escape);
        }
        // дорожку готовят к записи, а задержка не настроена: программа о ней напоминает
        for track in ["Запись на дорожку 2", "Запись на дорожку 3"] {
            click(&mut harness, track);
        }
        harness.state_mut().editor.remind_of_delay(true);
        click(&mut harness, "Запись на дорожку 2");
        until(&mut harness, open);
        mic.say(&singing(0.42, 0.6), clock::now());
        harness.run_steps(2);
        shoot(&mut harness, &name("напоминание"));
        click(&mut harness, "Больше не напоминать");
        shoot(&mut harness, &name("напоминание-галочка"));
        click(&mut harness, "Больше не напоминать");
        click(&mut harness, "Позже");
        // то же перед самой записью, если дорожку к ней не готовили
        click(&mut harness, "Запись на дорожку 2");
        key(&mut harness, CTRL, Key::R);
        until(&mut harness, open);
        shoot(&mut harness, &name("напоминание-перед-записью"));

        click(&mut harness, "Измерить");
        mic.say(&singing(0.2, 0.6), clock::now());
        harness.run_steps(3);
        shoot(&mut harness, &name("до"));
        click(&mut harness, "Измерить");
        carry(&mut speakers, &mic, 42.31, 0.6);
        harness.run_steps(1);
        // щелчки в этом тесте уже отзвучали: полоска полная
        shoot(&mut harness, &name("слушаю"));
        until(&mut harness, |editor| !editor.measuring_delay());
        shoot(&mut harness, &name("измерено"));
        assert!(harness
            .query_by_label_contains("записанное приходит на 42,3 мс позже музыки")
            .is_some());
        click(&mut harness, "Применить задержку");
        shoot(&mut harness, &name("применено"));
        click(&mut harness, "Измерить заново");
        carry(&mut speakers, &mic, 42.31, 0.0);
        until(&mut harness, |editor| !editor.measuring_delay());
        shoot(&mut harness, &name("не-слышно"));
        click(&mut harness, "Измерить заново");
        carry(&mut speakers, &mic, 20.0, 0.6);
        until(&mut harness, |editor| !editor.measuring_delay());
        shoot(&mut harness, &name("измерено-другое"));
        click(&mut harness, "Закрыть, не применяя");
        if !small {
            click(&mut harness, "Транспорт");
            shoot(&mut harness, &name("меню-применено"));
        }
    }
}

/// Задержка дорожек: часы в их панелях, окошко с числом и ряд в микшере.
#[test]
#[ignore = "нужна видеокарта или программная отрисовка"]
fn the_delay_of_a_track() {
    for (size, scale, small) in [
        (Vec2::new(1280.0, 760.0), 1.0, false),
        (Vec2::new(853.0, 533.0), 1.5, true),
    ] {
        let name = |what: &str| match small {
            true => format!("задержка-дорожки-{what}-853x533-150.png"),
            false => format!("задержка-дорожки-{what}.png"),
        };
        let (player, _, _) = plugged("Out 1-2 (MOTU M Series)");
        let mut harness = window_playing(player, size, scale);
        let dir = scratch("render-track-delay");
        let files = ["минус.wav", "вокал.wav", "зал.wav"].map(|name| dir.join(name));
        for file in &files {
            tone(file, 44_100, 2, 9.0);
        }
        let editor = &mut harness.state_mut().editor;
        for (file, ms) in files.iter().zip([0.0, -42.05, 250.0]) {
            editor.unselect_track();
            assert_eq!(editor.import_files(std::slice::from_ref(file)), 1);
            let track = editor.project().tracks.last().unwrap().id;
            editor.apply(Action::SetTrackDelay {
                track,
                delay: Time::from_millis_f64(ms),
            });
        }
        let voice = editor.project().tracks[1].id;
        editor.select_track(voice);
        until(&mut harness, |editor| {
            let sources = &editor.project().sources;
            sources.iter().all(|source| {
                matches!(
                    editor.wave_of(source.id),
                    Some(mixpilot_editor::media::Wave::Ready(_))
                )
            })
        });
        shoot(&mut harness, &name("панели"));
        click(&mut harness, "Задержка дорожки 2");
        shoot(&mut harness, &name("окошко"));
        key(&mut harness, Modifiers::NONE, Key::Escape);
        if !small {
            click(&mut harness, "Дорожка");
            shoot(&mut harness, &name("меню"));
            key(&mut harness, Modifiers::NONE, Key::Escape);
        }
        harness.state_mut().editor.set_mixer_open(true);
        harness.run_steps(3);
        shoot(&mut harness, &name("микшер"));
    }
}

/// Самое тесное окно: ноутбук с масштабом 150 % и рядом панель урока.
#[test]
#[ignore = "нужна видеокарта или программная отрисовка"]
fn recording_beside_a_lesson_on_a_small_laptop() {
    let size = Vec2::new(853.0, 533.0);
    let mut window = lesson_window("render-record-small", Some(Regime::Learn), size, 1.5);
    let harness = &mut window.harness;
    click(harness, "Начать урок");
    settle(harness);
    let mic = Mic::new(RATE, 2);
    let editor = &mut harness.state_mut().editor;
    editor.use_inputs(mic.clone(), None);
    let track = editor.project().tracks[0].id;
    editor.arm(track);
    until(harness, open);
    mic.say(&singing(0.42, 0.6), clock::now());
    harness.run_steps(2);
    shoot(harness, "77-запись-853x533-150.png");
    key(harness, CTRL, Key::R);
    until(harness, |editor| editor.recording());
    mic.say(&singing(0.7, 2.0), clock::now() + 20_000_000);
    until(harness, |editor| {
        editor.live_take(track).is_some_and(|take| take.len >= secs(1.8))
    });
    shoot(harness, "78-идёт-запись-853x533-150.png");
}

/// Дорожки разной высоты: чем ниже, тем меньше на панели, а волна остаётся видна. Две дорожки отмечены
/// галочками, под первой открыта огибающая.
#[test]
#[ignore = "нужна видеокарта или программная отрисовка"]
fn tracks_of_every_height() {
    let mut harness = window(1.0);
    busy_project(&mut harness, "render-heights");
    let editor = &mut harness.state_mut().editor;
    for _ in 0..4 {
        editor.add_track(true);
    }
    let tracks: Vec<_> = editor.project().tracks.iter().map(|track| track.id).collect();
    editor.toggle_tick(tracks[2]);
    editor.toggle_tick(tracks[4]);
    settle(&mut harness);
    for (number, height) in [(81, 30.0), (82, 38.0), (83, 50.0), (84, 70.0), (85, 240.0)] {
        stretch_tracks(&mut harness, height);
        settle(&mut harness);
        let image = shoot(&mut harness, &format!("{number}-высота-{height}.png"));
        looks_right(&image).unwrap();
        // волну видно на любой: тон в записи вполсилы, и своё место она занимает наполовину
        let lane = harness.get_by_label("Лента дорожки 1").rect();
        let wave = rows_with(&image, lane, |pixel| pixel == theme::wave());
        assert!(wave as f32 > lane.height() * 0.25, "{height}: {wave}");
    }
}

/// Меню «Вид» с командами высоты и инструменты под панелями дорожек: крупно, видно и значки.
#[test]
#[ignore = "нужна видеокарта или программная отрисовка"]
fn the_height_tools() {
    let mut harness = window(2.0);
    busy_project(&mut harness, "render-height-tools");
    settle(&mut harness);
    click(&mut harness, "Вид");
    shoot(&mut harness, "86-меню-вид.png");
    key(&mut harness, Modifiers::NONE, Key::Escape);
    let at = harness.get_by_label("Высота дорожек").rect().center();
    move_to(&mut harness, at);
    shoot(&mut harness, "87-высота-ползунок.png");
}

/// Работа на низких дорожках: две готовы к записи, у первой и у последней открыта огибающая, последняя
/// сделана выше остальных за нижний край. Потом идёт запись, а потом видно спектрограммы.
#[test]
#[ignore = "нужна видеокарта или программная отрисовка"]
fn low_tracks_at_work() {
    let (mut harness, mut card) = window_with_card(1.0);
    let mic = ready_to_record(&mut harness, "render-low-tracks");
    let voice = scratch("render-low-tracks-voice").join("проповедь.wav");
    sermon(&voice, 9.0);
    let editor = &mut harness.state_mut().editor;
    editor.unselect_track();
    assert_eq!(editor.import_files(&[voice]), 1);
    let tracks: Vec<_> = editor.project().tracks.iter().map(|track| track.id).collect();
    editor.toggle_envelope(tracks[0]);
    editor.toggle_envelope(tracks[3]);
    for (pos, gain_db) in [(2.0, 0.0), (3.0, -12.0), (5.0, -3.0)] {
        editor.apply(Action::AddEnvelopePoint {
            track: tracks[3],
            pos: secs(pos),
            gain_db,
        });
    }
    editor.set_cursor(secs(1.0));
    settle_input(&mut harness);
    mic.say(&singing(0.42, 0.6), clock::now());
    harness.run_steps(2);
    stretch_tracks(&mut harness, 34.0);
    let edge = harness.get_by_label("Нижний край дорожки 4").rect().center();
    drag(&mut harness, edge, edge + Vec2::new(0.0, 90.0), Modifiers::NONE);
    let lane = |harness: &Window, number: usize| {
        let label = format!("Лента дорожки {number}");
        harness.get_by_label(&label).rect()
    };
    assert_eq!(
        [1, 2, 3, 4].map(|number| lane(&harness, number).height().round()),
        [34.0, 34.0, 34.0, 124.0]
    );
    let image = shoot(&mut harness, "88-низкие-дорожки-готовы.png");
    // край, который только что тянули, подсвечен во всю ширину панели
    let panel = egui::Rect::from_x_y_ranges(2.0..=258.0, edge.y + 86.0..=edge.y + 92.0);
    let lit = accent_pixels(&image, panel);
    assert!(lit > 240, "{lit}");

    // запись: на низких дорожках растёт волна
    key(&mut harness, CTRL, Key::R);
    until(&mut harness, |editor| editor.recording());
    let heard = clock::now() + 20_000_000;
    let frames = 5 * RATE as usize;
    let played = card.play_heard_at(harness.state().editor.player(), frames, heard);
    assert_eq!(played, frames);
    for piece in 0..10u64 {
        mic.say(&singing(0.7, 0.5), heard + piece * 500_000_000);
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    until(&mut harness, |editor| {
        editor
            .live_take(tracks[1])
            .is_some_and(|take| take.len >= secs(4.8))
    });
    let image = shoot(&mut harness, "89-низкие-дорожки-запись.png");
    for number in [2, 3] {
        let tall = rows_with(&image, lane(&harness, number), red);
        assert!(tall >= 28, "дорожка {number}: {tall}");
    }
    key(&mut harness, Modifiers::NONE, Key::Space);
    until(&mut harness, |editor| !editor.recording());
    settle_input(&mut harness);

    harness.state_mut().editor.set_spectrogram(true);
    until(&mut harness, |editor| {
        let mut sources = editor.project().sources.iter();
        sources.all(|source| matches!(editor.spectrum_of(source.id), Some(Spectrum::Ready(_))))
    });
    shoot(&mut harness, "90-низкие-дорожки-спектрограмма.png");
}

/// Решение преподавателя на низкой дорожке: рамка его элемента видна вокруг элемента ученика, кривые
/// фейдов и подпись — внутри.
#[test]
#[ignore = "нужна видеокарта или программная отрисовка"]
fn the_teachers_solution_on_a_low_track() {
    let dir = scratch("render-solution-low");
    let lesson_dir = probe::write(&dir.join("lessons")).unwrap();
    let solution = Session::new(write_solution(&lesson_dir, 0.6, 3.2));
    file::save(&lesson_dir.join("reference.mixproj"), solution.project()).unwrap();
    let size = Vec2::new(1500.0, 820.0);
    let mut window = lesson_window_in(&dir, &lesson_dir, Some(Regime::Learn), None, size, 1.0);
    let harness = &mut window.harness;
    click(harness, "Начать урок");
    settle(harness);
    click(harness, "Проверить");
    click(harness, "Проверить");
    click(harness, "Показать решение");
    stretch_tracks(harness, 34.0);
    let image = shoot(harness, "91-решение-на-низкой-дорожке.png");
    let at = Tape::of(harness);
    assert_eq!(at.lane.height().round(), 34.0);
    // верх и низ рамки: пунктир во всю длину элемента преподавателя; правее его конца на ленте пусто
    let rows = |y: f32| egui::Rect::from_x_y_ranges(at.x(0.6) + 4.0..=at.x(3.2) - 4.0, y - 1.0..=y + 1.0);
    let frame = [
        solution_pixels(&image, rows(at.lane.top() + 0.5)),
        solution_pixels(&image, rows(at.lane.bottom() - 1.5)),
    ];
    assert!(frame.iter().all(|drawn| *drawn > 150), "{frame:?}");
    let right = Tape::cut(at.lane, at.x(3.2) + 4.0, at.lane.right());
    assert_eq!(solution_pixels(&image, right), 0);
}
