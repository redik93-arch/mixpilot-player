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

use common::window::{click, down, lesson_window, move_to, right_click, settle, settle_lesson, up, Window};
use common::{deaf_player, scratch, secs, steady_tone, tone, RATE};
use egui::{Key, Modifiers, Pos2, Vec2};
use egui_kittest::kittest::Queryable;
use egui_kittest::Harness;
use mixpilot_editor::app::EditorApp;
use mixpilot_editor::dialogs::Scripted;
use mixpilot_editor::pane::PaneAction;
use mixpilot_editor::smoke::looks_right;
use mixpilot_editor_core::{Action, FadeShape, Time};
use std::path::{Path, PathBuf};

fn window(scale: f32) -> Window {
    let mut harness = Harness::builder()
        .with_size(Vec2::new(1280.0, 760.0))
        .with_pixels_per_point(scale)
        .build_eframe(|cc| EditorApp::new(&cc.egui_ctx, deaf_player(), Box::new(Scripted::default())));
    harness.run_steps(2);
    harness
}

/// Куда ложатся снимки.
fn shots() -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join("editor")
        .join("render");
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
