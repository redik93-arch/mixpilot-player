//! Пробные уроки: выдуманные, короткие, со своим звуком. По ним редактор проверяет, что урок
//! проходится от первого экрана до отчёта: в тестах и в `mixpilot-editor --smoke`. Второй урок —
//! подсказками у мест окна, как знакомство с редактором.
//!
//! Уроки курса сюда не попадают: они лежат отдельно от кода редактора.

use mixpilot_editor_audio::{SampleFormat, WavWriter};
use std::path::{Path, PathBuf};

/// Имя пробного урока.
pub const ID: &str = "probe-trim-01";
/// Частота и длина пробной записи. Частота нарочно не та, что у большинства звуковых карт:
/// тогда проверяется и пересчёт частоты при воспроизведении.
pub const RATE: u32 = 44_100;
pub const SECONDS: u32 = 4;

const LESSON: &str = r#"version: 2
kind: editor
id: probe-trim-01
title: Пробная обрезка
description: Выдуманный урок, по которому редактор проверяет сам себя.
module: Проба
order: 9.2
material: media/talk.wav
template: template.rpp
render:
  format: wav
  bounds: project
steps:
  - id: mark
    title: Поставь маркер
    theory: basics.md
    slides:
      - image: img/wave.png
        text: Так запись выглядит на **ленте**.
      - text: Маркер ставится клавишей **M**, имя ему даёт Shift+M.
    text: |-
      Руками:

      1. Нажми пробел и послушай запись.
      2. Поставь маркер и назови его **начало**.
    hints:
      - Маркер ставится клавишей M.
      - Имя маркеру даёт двойной щелчок по его флажку.
    checks:
      - id: m-start
        type: marker
        name: начало
        message: Есть маркер «начало»
        theory: basics.md
      - id: played
        type: seen
        what: playing
        severity: soft
        message: Запись слушали
    quiz:
      - q: Чем ставится маркер?
        options: [Клавишей M, Пробелом]
        answer: 0
        why: Клавиша M ставит маркер там, где курсор.
        theory: basics.md
  - id: trim
    title: Обрежь начало
    text: Подрежь левый край элемента на полсекунды или больше и подвинь элемент к началу проекта.
    checks:
      - id: src-start
        type: item
        track: 1
        prop: srcStart
        min: 0.5
        message: Начало подрезано
      - id: like-teacher
        type: item
        track: 1
        prop: srcStart
        near: ref
        tolerance: 0.3
        severity: soft
        message: Начало там же, где у преподавателя
  - id: export
    title: Собери готовый файл
    text: Нажми «Проверить» — редактор соберёт готовый файл и измерит его.
    checks:
      - id: built
        type: render
        prop: exists
        message: Готовый файл собран
      - id: length
        type: result
        prop: duration
        max: 3.6
        message: Файл не длиннее 3,6 секунды
      - id: no-clips
        type: result
        prop: clips
        max: 0
        message: Перегруза нет
      - id: loud-as-teacher
        type: result
        prop: lufs
        near: ref
        tolerance: 1
        severity: soft
        message: Громкость как у преподавателя
quiz:
  - q: Что меняется в записи на диске, когда двигают край элемента?
    options: [Ничего, Запись становится короче]
    answer: 0
    why: "Элемент — окно в запись. Край двигается туда и обратно, а файл цел."
"#;

const THEORY: &str = "# Маркеры и края\n\n\
Маркер — флажок на линейке времени. Он ничего не меняет в звуке и нужен, чтобы **найти место** снова.\n\n\
Край элемента двигается мышью. Запись на диске при этом не меняется:\n\n\
- потянул край внутрь — элемент стал короче;\n\
- потянул обратно — звук вернулся.\n";

/// Имя пробного урока подсказками.
pub const TOUR_ID: &str = "probe-tour-01";

/// Пробный урок подсказками: свой текст урока для редактора (`lesson.native.yaml`). Первый шаг
/// только объясняет, второй объясняет и даёт задание с проверкой, подсказкой и мини-тестом,
/// третий объясняет и закрывает урок.
const TOUR: &str = r#"version: 2
kind: editor
id: probe-tour-01
title: Пробное знакомство
description: Выдуманный урок подсказками, по которому редактор проверяет сам себя.
module: Проба
order: 9.1
view: tour
material: media/talk.wav
template: template.rpp
steps:
  - id: window
    title: Окно редактора
    slides:
      - anchor: menu
        text: Вверху — **меню**, в нём все команды.
      - anchor: toolbar
        image: img/wave.png
        text: Под меню — кнопки частых команд.
      - anchor: tracks
        text: Посередине — дорожки с записями.
  - id: mute
    title: Выключи звук дорожки
    anchor: mute
    theory: basics.md
    slides:
      - anchor: track
        text: Слева у дорожки — её панель.
    text: Нажми **M** на панели первой дорожки.
    hints:
      - Кнопка M — на панели дорожки.
    checks:
      - id: muted
        type: track
        track: 1
        prop: mute
        equals: true
        message: Звук дорожки выключен
    quiz:
      - q: Что делает кнопка M?
        options: [Выключает звук дорожки, Ставит маркер]
        answer: 0
  - id: transport
    title: Транспорт
    slides:
      - anchor: play
        text: Эта кнопка запускает запись.
      - anchor: clock
        text: Здесь видно, где курсор.
"#;

/// Тот же урок для другой программы (`lesson.yaml`): редактор его не берёт, пока рядом лежит свой.
const TOUR_ELSEWHERE: &str = r#"version: 2
kind: editor
id: probe-tour-01
title: Пробное знакомство с другой программой
steps:
  - id: window
    title: Окно другой программы
"#;

/// Записать пробный урок в папку `dir`: файл урока, запись, теорию и схему. Возвращает папку урока.
pub fn write(dir: &Path) -> std::io::Result<PathBuf> {
    let lesson = write_files(dir, ID)?;
    // файл урока пишется последним: пока его нет, урока нет
    std::fs::write(lesson.join("lesson.yaml"), LESSON)?;
    Ok(lesson)
}

/// Записать пробный урок подсказками в папку `dir`: оба текста урока, запись, теорию и схему.
/// Возвращает папку урока.
pub fn write_tour(dir: &Path) -> std::io::Result<PathBuf> {
    let lesson = write_files(dir, TOUR_ID)?;
    std::fs::write(lesson.join("lesson.yaml"), TOUR_ELSEWHERE)?;
    std::fs::write(lesson.join("lesson.native.yaml"), TOUR)?;
    Ok(lesson)
}

/// Папка пробного урока `id` в `dir` со всем, кроме файла урока: запись, теория и схема.
fn write_files(dir: &Path, id: &str) -> std::io::Result<PathBuf> {
    let lesson = dir.join(id);
    std::fs::create_dir_all(lesson.join("media"))?;
    std::fs::create_dir_all(lesson.join("theory").join("img"))?;
    write_tone(&lesson.join("media").join("talk.wav"), SECONDS)?;
    std::fs::write(lesson.join("theory").join("basics.md"), THEORY)?;
    let picture = lesson.join("theory").join("img").join("wave.png");
    wave_picture()
        .save_with_format(&picture, image::ImageFormat::Png)
        .map_err(std::io::Error::other)?;
    Ok(lesson)
}

/// Пробная запись: тон, стерео, 16 бит. Громкость плавно ходит, чтобы на ленте волна была видна
/// как волна, а не как брусок.
pub fn write_tone(path: &Path, seconds: u32) -> std::io::Result<()> {
    let mut writer = WavWriter::create(path, RATE, 2, SampleFormat::Pcm16)?;
    let mut block = Vec::with_capacity(2 * 4096);
    for frame in 0..RATE * seconds {
        let t = frame as f32 / RATE as f32;
        let sample = 0.6 * (t * 330.0 * std::f32::consts::TAU).sin() * (0.35 + 0.65 * (t * 2.0).sin().abs());
        block.extend_from_slice(&[sample, sample * 0.8]);
        if block.len() >= 2 * 4096 {
            writer.write(&block)?;
            block.clear();
        }
    }
    writer.write(&block)?;
    writer.finish()?;
    Ok(())
}

/// Схема к первому шагу: волна на тёмном поле.
fn wave_picture() -> image::RgbaImage {
    let (width, height) = (560u32, 248u32);
    image::RgbaImage::from_fn(width, height, |x, y| {
        let t = x as f32 / width as f32;
        let level = (0.25 + 0.7 * (t * 9.0).sin().abs()) * (0.4 + 0.6 * (t * 3.0).cos().abs());
        let middle = height as f32 / 2.0;
        let inside = (y as f32 - middle).abs() < level * middle * 0.9;
        if inside {
            image::Rgba([169, 208, 255, 255])
        } else {
            image::Rgba([30, 58, 92, 255])
        }
    })
}
