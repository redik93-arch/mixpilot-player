//! Пробный урок: выдуманный, короткий, со своим звуком. По нему редактор проверяет, что урок
//! проходится от первого экрана до отчёта: в тестах и в `mixpilot-editor --smoke`.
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

/// Записать пробный урок в папку `dir`: файл урока, запись, теорию и схему. Возвращает папку урока.
pub fn write(dir: &Path) -> std::io::Result<PathBuf> {
    let lesson = dir.join(ID);
    std::fs::create_dir_all(lesson.join("media"))?;
    std::fs::create_dir_all(lesson.join("theory").join("img"))?;
    write_tone(&lesson.join("media").join("talk.wav"), SECONDS)?;
    std::fs::write(lesson.join("theory").join("basics.md"), THEORY)?;
    let picture = lesson.join("theory").join("img").join("wave.png");
    wave_picture()
        .save_with_format(&picture, image::ImageFormat::Png)
        .map_err(std::io::Error::other)?;
    // файл урока пишется последним: пока его нет, урока нет
    std::fs::write(lesson.join("lesson.yaml"), LESSON)?;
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
