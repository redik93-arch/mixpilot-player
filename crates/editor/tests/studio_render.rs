//! Снимки экранов самостоятельной Studio: вход, начальный экран и окна поверх них.
//!
//! Как и снимки редактора (`render.rs`), они ждут видеокарту или программную отрисовку и в обычный
//! прогон не входят:
//!
//! ```text
//! cargo test -p mixpilot-editor --test studio_render -- --ignored --test-threads=1
//! ```
//!
//! Снимки ложатся в `target/tmp/editor/render/` (светлая тема — в `render-light`), имена у них с
//! «studio». На них смотрят глазами; тест проверяет только, что окно не пустое.

mod common;
#[path = "common/studio.rs"]
mod studio;

use common::window::{click, type_text};
use egui::accesskit::Role;
use egui::Vec2;
use egui_kittest::kittest::Queryable;
use mixpilot_editor::theme;
use std::path::{Path, PathBuf};
use studio::{says, settle, shown, wait, Studio, World, ANNA, BORIS};

/// Окно Studio на обычном экране и на ноутбуке с масштабом 150 %.
const DESK: Vec2 = Vec2::new(1440.0, 860.0);
const LAPTOP: Vec2 = Vec2::new(1280.0, 649.0);

/// Папка снимков: у светлой темы своя.
fn folder() -> &'static str {
    if common::test_theme() == theme::Choice::Light {
        "render-light"
    } else {
        "render"
    }
}

/// Сайт и папка теста. У каждой темы свои: снимки обеих можно снимать одновременно.
fn world(name: &str) -> World {
    World::new(&format!("{}-{name}", folder()))
}

fn shoot(harness: &mut Studio, name: &str) {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join("editor")
        .join(folder());
    std::fs::create_dir_all(&dir).unwrap();
    let image = harness.render().expect("окно нарисовалось");
    image.save(dir.join(name)).unwrap();
    let first = *image.get_pixel(0, 0);
    let other = image.pixels().filter(|pixel| **pixel != first).count();
    assert!(other > 10_000, "{name}: окно пустое");
}

#[test]
#[ignore = "нужна видеокарта"]
fn the_sign_in_screens() {
    let world = world("sign-in");
    let mut window = world.open_sized(Vec::new(), DESK, 1.0);
    shoot(&mut window.harness, "studio-01-first-start.png");
    click(&mut window.harness, "Войти через MChat");
    wait(&mut window.harness, "код на экране", |harness| {
        shown(harness, "Код входа 1234-5678")
    });
    shoot(&mut window.harness, "studio-02-code.png");
    click(&mut window.harness, "Отмена");
    for person in [ANNA, BORIS] {
        world.sign_in(&mut window, person);
        click(&mut window.harness, person.name);
        click(&mut window.harness, "Сменить человека");
    }
    window.second_start(vec![PathBuf::from("Песня.mixproj")], None);
    shoot(&mut window.harness, "studio-03-people.png");
}

#[test]
#[ignore = "нужна видеокарта"]
fn the_home_screen() {
    let world = world("home");
    let saved = world.dir.join("Проповедь 21 декабря.mixproj");
    let mut window = world.open_sized(vec![saved], DESK, 1.0);
    world.sign_in(&mut window, ANNA);
    let harness = &mut window.harness;
    wait(harness, "курсы и записи", |harness| {
        shown(harness, "Задания из курсов MChat") && says(harness, "Не скачано")
    });
    shoot(harness, "studio-04-home-first-day.png");
    click(harness, "Понятно");

    // урок пройден, свой проект сохранён
    click(harness, "Начать урок");
    settle(harness);
    shoot(harness, "studio-05-lesson.png");
    for _ in 0..4 {
        click(harness, "Дальше");
    }
    harness.get_by_role_and_label(Role::Button, "M").click();
    harness.run_steps(3);
    for label in [
        "Дальше",
        "Выключает звук дорожки",
        "Ответить",
        "Дальше",
        "Дальше",
        "Закончить урок",
    ] {
        click(harness, label);
    }
    settle(harness);
    wait(harness, "итог дошёл", |harness| {
        says(harness, "Итог урока отправлен")
    });
    shoot(harness, "studio-06-lesson-end.png");
    click(harness, "К урокам");
    click(harness, "Новый проект");
    let wav = world.dir.join("голос.wav");
    common::tone(&wav, common::RATE, 1, 3.0);
    harness.state_mut().app.editor.import_files(&[wav]);
    settle(harness);
    harness.key_press_modifiers(common::window::CTRL, egui::Key::S);
    harness.run_steps(4);
    shoot(harness, "studio-07-own-project.png");
    click(harness, "На начальный экран");
    click(harness, "Пробное знакомство");
    world.tell(|knows| knows.release = Some("0.3.0"));
    shoot(harness, "studio-08-home.png");

    // то же на экране ноутбука
    drop(window);
    let mut window = world.open_sized(Vec::new(), LAPTOP, 1.5);
    let harness = &mut window.harness;
    wait(harness, "новая версия", |harness| {
        shown(harness, "Обновить до 0.3.0")
    });
    click(harness, "Урок с большой записью");
    shoot(harness, "studio-09-home-laptop.png");
    click(harness, "Обновить до 0.3.0");
    shoot(harness, "studio-10-update.png");
    click(harness, "Позже");
    click(harness, "Справка");
    shoot(harness, "studio-11-help.png");
    click(harness, "Сообщить о проблеме…");
    type_text(harness, "Не слышно записи, хотя полоски уровня двигаются.");
    shoot(harness, "studio-12-issue.png");
    click(harness, "Отправить");
    wait(harness, "номер обращения", |harness| {
        shown(harness, "Обращение № 17 принято")
    });
    shoot(harness, "studio-13-issue-sent.png");
    click(harness, "Закрыть");
    click(harness, "Справка");
    click(harness, "Журнал работы…");
    shoot(harness, "studio-14-journal.png");
}

/// Первый запуск после обновления — удачного и того, которое не встало: полоса с сообщением над
/// начальным экраном.
#[test]
#[ignore = "нужна видеокарта"]
fn the_start_after_an_update() {
    let world = world("after-update");
    let mut window = world.home(ANNA);
    click(&mut window.harness, "Понятно");
    drop(window);
    for (version, words, name) in [
        (
            "0.2.0",
            "Studio обновилась до версии 0.2.0.",
            "studio-15-updated.png",
        ),
        (
            "0.3.0",
            "Обновление до 0.3.0 не установилось",
            "studio-16-update-failed.png",
        ),
    ] {
        // отметка, с которой прошлый запуск закрылся ради установщика
        let dir = world.data().join("update");
        std::fs::create_dir_all(&dir).unwrap();
        let mark = format!(r#"{{"version":"{version}","from":"0.1.0"}}"#);
        std::fs::write(dir.join("started.json"), mark).unwrap();
        let mut window = world.open_sized(Vec::new(), DESK, 1.0);
        wait(
            &mut window.harness,
            "сообщение об обновлении",
            |harness| says(harness, words) && shown(harness, "Задания из курсов MChat"),
        );
        shoot(&mut window.harness, name);
    }
}
