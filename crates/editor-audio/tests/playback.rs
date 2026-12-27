//! Воспроизведение: тесты сами играют роль звуковой карты и забирают звук блоками.

mod common;

use common::{bank, import, mix, noise, run, scratch, secs, write_wav};
use mixpilot_editor_audio::playback::AudioCallback;
use mixpilot_editor_audio::{clock, Player, SampleFormat, SourceBank};
use mixpilot_editor_core::{Action, EffectKind, Project, Reverb, ReverbKind, Time};
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

const RATE: u32 = 48_000;
/// Блок звуковой карты: 10 мс.
const CARD_BLOCK: usize = 480;
/// Длина плавного входа после пуска: 5 мс.
const FADE: usize = 240;

/// Дождаться, пока последняя команда плееру дойдёт до карты. Пустой блок очередь не трогает и
/// провалом не считается: карта только подтверждает сброс.
fn settle(player: &Player, callback: &mut AudioCallback) {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        callback.fill(&mut [], 2);
        if player.settled() {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "команда не дошла до карты за 10 секунд"
        );
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// Забрать у плеера `frames` кадров стерео блоками звуковой карты. Тест забирает звук быстрее,
/// чем он звучал бы, поэтому каждый блок ждёт, пока поток сведения его приготовит: настоящая
/// карта в это время получила бы тишину и записала провал.
fn pull(player: &Player, callback: &mut AudioCallback, frames: usize) -> Vec<f32> {
    settle(player, callback);
    let mut got = Vec::with_capacity(frames * 2);
    let mut block = vec![0.0f32; CARD_BLOCK * 2];
    let deadline = Instant::now() + Duration::from_secs(10);
    while got.len() < frames * 2 {
        let want = (frames - got.len() / 2).min(CARD_BLOCK);
        if callback.queued() < want {
            assert!(Instant::now() < deadline, "звук не пришёл за 10 секунд");
            std::thread::sleep(Duration::from_millis(1));
            continue;
        }
        assert_eq!(callback.fill(&mut block[..want * 2], 2), want);
        got.extend_from_slice(&block[..want * 2]);
    }
    got
}

/// Забирать блоки, как карта, пока из очереди ничего не приходит `quiet` раз подряд. Возвращает
/// всё, что услышала бы карта, вместе с тишиной.
fn drain(player: &Player, callback: &mut AudioCallback, quiet: usize) -> Vec<f32> {
    settle(player, callback);
    let mut heard = Vec::new();
    let mut block = vec![0.0f32; CARD_BLOCK * 2];
    let mut empty = 0;
    while empty < quiet {
        let ready = callback.fill(&mut block, 2);
        heard.extend_from_slice(&block);
        empty = if ready == 0 { empty + 1 } else { 0 };
        std::thread::sleep(Duration::from_millis(1));
    }
    heard
}

/// Ожидаемый звук после пуска: сведение с плавным входом на первых кадрах.
fn faded_in(mut expected: Vec<f32>) -> Vec<f32> {
    for (k, frame) in expected.chunks_exact_mut(2).take(FADE).enumerate() {
        let g = k as f32 / FADE as f32;
        frame[0] *= g;
        frame[1] *= g;
    }
    expected
}

/// Что слышно с повтором: от кадра `from` до конца повтора, потом снова и снова от его начала,
/// всего `frames` кадров.
fn round(
    project: &Project,
    bank: &SourceBank,
    from: i64,
    (start, end): (i64, i64),
    frames: usize,
) -> Vec<f32> {
    let mut heard = Vec::with_capacity(frames * 2);
    let mut at = from;
    while heard.len() < frames * 2 {
        let left = frames - heard.len() / 2;
        let piece = if at < end {
            ((end - at) as usize).min(left)
        } else {
            left
        };
        heard.extend(mix(project, bank, RATE, at, piece));
        at += piece as i64;
        if at == end {
            at = start;
        }
    }
    heard
}

/// Короткая моно-запись в 12 000 кадров (0,25 с) с начала проекта.
fn short_project(dir: &Path) -> Project {
    write_wav(
        &dir.join("short.wav"),
        RATE,
        1,
        SampleFormat::Pcm24,
        &noise(3, 12_000, 24),
    );
    let mut project = Project::new(RATE);
    import(&mut project, &dir.join("short.wav"), Time::ZERO, None);
    project
}

/// Проект из одной стерео-записи в две секунды и одной моно на другой частоте.
fn sample_project(dir: &Path) -> Project {
    write_wav(
        &dir.join("a.wav"),
        RATE,
        2,
        SampleFormat::Pcm24,
        &noise(1, 2 * 96_000, 24),
    );
    write_wav(
        &dir.join("b.wav"),
        44_100,
        1,
        SampleFormat::Pcm16,
        &noise(2, 44_100, 16),
    );
    let mut project = Project::new(RATE);
    import(&mut project, &dir.join("a.wav"), Time::ZERO, None);
    import(&mut project, &dir.join("b.wav"), secs(0.5), None);
    project
}

#[test]
fn playback_gives_the_same_samples_as_the_mixer() {
    let dir = scratch("play-exact");
    let project = Arc::new(sample_project(&dir));
    let bank = bank(&project);
    let (player, mut callback) = Player::new(RATE);
    player.set_project(project.clone(), bank.clone());

    // до пуска карта получает тишину, место стоит
    let mut block = vec![1.0f32; CARD_BLOCK * 2];
    assert_eq!(callback.fill(&mut block, 2), 0);
    assert!(block.iter().all(|&s| s == 0.0));
    let state = player.state();
    assert!(!state.playing && state.position == Time::ZERO && !state.at_end);

    player.play(secs(0.4));
    let heard = pull(&player, &mut callback, 30_000);
    let expected = faded_in(mix(&project, &bank, RATE, 19_200, 30_000));
    assert!(heard == expected, "звук из плеера отличается от сведения");

    // место идёт вслед за тем, что забрала карта
    let state = player.state();
    assert!(state.playing && !state.at_end);
    let frame = state.position.to_frames(RATE);
    assert!(
        (19_200 + 30_000 - CARD_BLOCK as i64..=19_200 + 30_000).contains(&frame),
        "кадр {frame}"
    );
    assert_eq!(state.underruns, 0);
}

#[test]
fn stop_fades_out_and_keeps_the_place() {
    let dir = scratch("play-stop");
    let project = Arc::new(sample_project(&dir));
    let (player, mut callback) = Player::new(RATE);
    player.set_project(project.clone(), bank(&project));
    player.play(Time::ZERO);
    let before = pull(&player, &mut callback, 4800);
    let last = [before[before.len() - 2], before[before.len() - 1]];
    assert!(last[0] != 0.0);

    player.stop();
    let state = player.state();
    assert!(!state.playing);
    let stopped_at = state.position.to_frames(RATE);
    assert!(
        (4800 - CARD_BLOCK as i64..=4800).contains(&stopped_at),
        "кадр {stopped_at}"
    );

    // карта дослушивает очередь до сброса, потом звук сходит к нулю без щелчка и наступает тишина
    let heard = drain(&player, &mut callback, 20);
    let tail = &heard[heard.len() - CARD_BLOCK * 2 * 10..];
    assert!(tail.iter().all(|&s| s == 0.0));
    // место после стопа не двигается
    assert_eq!(player.state().position.to_frames(RATE), stopped_at);
    assert_eq!(player.state().underruns, 0);

    // повторный стоп ничего не меняет, а пуск начинает с нового места
    player.stop();
    player.play(secs(1.0));
    let heard = pull(&player, &mut callback, 2000);
    let expected = faded_in(mix(&project, &bank(&project), RATE, 48_000, 2000));
    assert!(heard == expected);
}

#[test]
fn the_fade_after_a_reset_has_no_click() {
    let dir = scratch("play-ramp");
    // постоянный уровень 0,8: любой скачок виден сразу
    write_wav(
        &dir.join("dc.wav"),
        RATE,
        1,
        SampleFormat::Float32,
        &vec![0.8f32; 96_000],
    );
    let mut project = Project::new(RATE);
    import(&mut project, &dir.join("dc.wav"), Time::ZERO, None);
    let project = Arc::new(project);
    let (player, mut callback) = Player::new(RATE);
    player.set_project(project.clone(), bank(&project));
    player.play(Time::ZERO);
    let mut heard = pull(&player, &mut callback, 4800);
    player.stop();
    heard.extend(drain(&player, &mut callback, 5));
    player.play(secs(1.0));
    heard.extend(pull(&player, &mut callback, 4800));
    let left: Vec<f32> = heard.chunks_exact(2).map(|f| f[0]).collect();
    // вход за 240 кадров, выход за 256: шаг между соседними сэмплами не больше 0,8 / 240
    let worst = left
        .windows(2)
        .map(|w| (w[1] - w[0]).abs())
        .fold(0.0f32, f32::max);
    assert!(worst <= 0.8 / 240.0 + 1e-6, "скачок {worst}");
    assert!(left.contains(&0.8) && left.contains(&0.0));
}

#[test]
fn a_jump_during_playback_continues_from_the_new_place() {
    let dir = scratch("play-jump");
    let project = Arc::new(sample_project(&dir));
    let bank = bank(&project);
    let (player, mut callback) = Player::new(RATE);
    player.set_project(project.clone(), bank.clone());
    player.play(Time::ZERO);
    pull(&player, &mut callback, 9600);
    player.play(secs(1.25));
    // место сразу новое, даже пока карта не забрала ни кадра
    assert_eq!(player.state().position, secs(1.25));
    let heard = pull(&player, &mut callback, 6000);
    let expected = faded_in(mix(&project, &bank, RATE, 60_000, 6000));
    assert!(heard == expected);
    assert_eq!(player.state().underruns, 0);
}

#[test]
fn playback_ends_at_the_end_of_the_project() {
    let dir = scratch("play-end");
    write_wav(
        &dir.join("short.wav"),
        RATE,
        1,
        SampleFormat::Pcm24,
        &noise(3, 12_000, 24),
    );
    let mut project = Project::new(RATE);
    import(&mut project, &dir.join("short.wav"), Time::ZERO, None);
    let project = Arc::new(project);
    let (player, mut callback) = Player::new(RATE);
    player.set_project(project.clone(), bank(&project));
    player.play(secs(0.2));
    let heard = pull(&player, &mut callback, 2400);
    assert!(heard == faded_in(mix(&project, &bank(&project), RATE, 9600, 2400)));
    // дальше проекта нет: до конца блока сведения идёт тишина, потом очередь пустеет
    let rest = drain(&player, &mut callback, 20);
    assert!(rest.iter().all(|&s| s == 0.0));
    let state = player.state();
    assert!(state.playing && state.at_end, "{state:?}");
    assert!(state.position >= project.end());
    // конец проекта — не провал звука
    assert_eq!(state.underruns, 0);
    player.stop();
    assert!(!player.state().playing && !player.state().at_end);

    // пуск правее конца играет тишину и сам не заканчивается
    player.play(secs(5.0));
    let silence = pull(&player, &mut callback, 4800);
    assert!(silence.iter().all(|&s| s == 0.0));
    let state = player.state();
    assert!(state.playing && !state.at_end && state.position > secs(5.0));
}

#[test]
fn playback_goes_on_through_the_tail_of_the_reverb() {
    let dir = scratch("play-tail");
    let mut project = short_project(&dir);
    let track = project.tracks[0].id;
    let reverb = Reverb {
        decay_sec: 0.3,
        mix: 0.5,
        ..ReverbKind::Room.usual()
    };
    run(
        &mut project,
        Action::AddEffect {
            chain: track.into(),
            effect: EffectKind::Reverb(reverb),
            index: None,
        },
    );
    // запись кончается на четверти секунды, а звук — когда затихнет отзвук
    assert_eq!(project.end(), secs(0.25));
    let sound_end = project.sound_end().to_frames_ceil(RATE) as usize;
    assert_eq!(sound_end, 12_000 + 14_400 + 240 + 4800);
    let project = Arc::new(project);
    let (player, mut callback) = Player::new(RATE);
    player.set_project(project.clone(), bank(&project));
    player.play(secs(0.2));
    let heard = pull(&player, &mut callback, sound_end - 9600);
    assert!(heard == faded_in(mix(&project, &bank(&project), RATE, 9600, sound_end - 9600)));
    // за концом записи отзвук ещё слышен
    assert!(heard[(12_000 - 9600 + 2400) * 2..]
        .iter()
        .any(|&s| s.abs() > 1e-3));
    let rest = drain(&player, &mut callback, 20);
    // до конца блока сведения доигрывает остаток хвоста: он уже тише −60 дБ
    assert!(rest.iter().all(|&s| s.abs() < 1e-3));
    let state = player.state();
    assert!(state.playing && state.at_end, "{state:?}");
    assert!(state.position >= project.sound_end());
    assert_eq!(state.underruns, 0);
    player.stop();

    // пуск внутри хвоста тоже доходит до конца и останавливается
    player.play(secs(0.4));
    let tail = pull(&player, &mut callback, sound_end - 19_200);
    assert!(tail == faded_in(mix(&project, &bank(&project), RATE, 19_200, sound_end - 19_200)));
    drain(&player, &mut callback, 20);
    let state = player.state();
    assert!(state.playing && state.at_end, "{state:?}");
    player.stop();

    // а пуск правее хвоста играет тишину и сам не заканчивается
    player.play(secs(5.0));
    let silence = pull(&player, &mut callback, 4800);
    assert!(silence.iter().all(|&s| s == 0.0));
    let state = player.state();
    assert!(state.playing && !state.at_end && state.position > secs(5.0));
}

#[test]
fn an_edit_during_playback_does_not_interrupt_the_sound() {
    let dir = scratch("play-edit");
    let before = Arc::new(sample_project(&dir));
    let bank = bank(&before);
    let (player, mut callback) = Player::new(RATE);
    player.set_project(before.clone(), bank.clone());
    player.play(Time::ZERO);
    let mut heard = pull(&player, &mut callback, 4800);

    // выключаем первую дорожку: дальше должна звучать только вторая
    let mut after = (*before).clone();
    let track = after.tracks[0].id;
    run(&mut after, Action::SetTrackMute { track, mute: true });
    let after = Arc::new(after);
    player.set_project(after.clone(), bank.clone());
    heard.extend(pull(&player, &mut callback, 40_000));
    let total = heard.len() / 2;

    // звук не прерывался: ни одного пропущенного или повторённого кадра
    let old = faded_in(mix(&before, &bank, RATE, 0, total));
    let new = mix(&after, &bank, RATE, 0, total);
    let switch = (0..total)
        .find(|&n| heard[n * 2..n * 2 + 2] != old[n * 2..n * 2 + 2])
        .expect("правка должна стать слышна");
    // правка слышна не раньше, чем её сделали, и не позже, чем через очередь и один блок
    assert!(switch >= 4800, "кадр {switch}");
    assert!(switch < 4800 + 7200 + 1024 + 480, "кадр {switch}");
    assert_eq!(switch % 1024, 0, "переход начинается на границе блока сведения");
    // 5 мс прежнее состояние плавно переходит в новое
    for k in 0..FADE {
        let g = (k + 1) as f32 / FADE as f32;
        for c in 0..2 {
            let at = (switch + k) * 2 + c;
            let want = old[at] + (new[at] - old[at]) * g;
            assert_eq!(heard[at], want, "кадр перехода {k}");
        }
    }
    // а дальше идёт новое состояние, сэмпл в сэмпл
    assert!(heard[(switch + FADE) * 2..] == new[(switch + FADE) * 2..]);
    assert_eq!(player.state().underruns, 0);
}

#[test]
fn a_track_delay_set_during_playback_moves_the_track_without_a_break() {
    let dir = scratch("play-track-delay");
    let before = Arc::new(sample_project(&dir));
    let bank = bank(&before);
    let (player, mut callback) = Player::new(RATE);
    player.set_project(before.clone(), bank.clone());
    player.play(Time::ZERO);
    let mut heard = pull(&player, &mut callback, 4800);
    let mut after = (*before).clone();
    let track = after.tracks[0].id;
    let delay = Time::from_millis(-20);
    run(&mut after, Action::SetTrackDelay { track, delay });
    let after = Arc::new(after);
    player.set_project(after.clone(), bank.clone());
    heard.extend(pull(&player, &mut callback, 40_000));
    let total = heard.len() / 2;

    // место на ленте то же, ни один кадр не пропал и не повторился: меняется только то, что звучит
    let old = faded_in(mix(&before, &bank, RATE, 0, total));
    let new = mix(&after, &bank, RATE, 0, total);
    assert!(old != new);
    let switch = (0..total)
        .find(|&n| heard[n * 2..n * 2 + 2] != old[n * 2..n * 2 + 2])
        .expect("задержка должна стать слышна");
    for k in 0..FADE {
        let g = (k + 1) as f32 / FADE as f32;
        for c in 0..2 {
            let at = (switch + k) * 2 + c;
            assert_eq!(heard[at], old[at] + (new[at] - old[at]) * g, "кадр перехода {k}");
        }
    }
    assert!(heard[(switch + FADE) * 2..] == new[(switch + FADE) * 2..]);
    assert_eq!(player.state().underruns, 0);
}

#[test]
fn a_delayed_track_is_played_to_its_end() {
    let dir = scratch("play-track-delay-end");
    let mut project = short_project(&dir);
    let track = project.tracks[0].id;
    let delay = Time::from_millis(100);
    run(&mut project, Action::SetTrackDelay { track, delay });
    let project = Arc::new(project);
    let bank = bank(&project);
    let (player, mut callback) = Player::new(RATE);
    player.set_project(project.clone(), bank.clone());
    player.play(Time::ZERO);
    // запись в 12 000 кадров звучит на 4 800 кадров позже, и конец её слышно
    let heard = pull(&player, &mut callback, 16_800);
    assert!(heard == faded_in(mix(&project, &bank, RATE, 0, 16_800)));
    assert!(heard[2 * 16_799..].iter().any(|&s| s != 0.0));
    let rest = drain(&player, &mut callback, 20);
    assert!(rest.iter().all(|&s| s == 0.0));
    assert!(player.state().at_end);
}

#[test]
fn an_edit_that_changes_nothing_audible_is_inaudible() {
    let dir = scratch("play-edit-far");
    let before = Arc::new(sample_project(&dir));
    let bank = bank(&before);
    let (player, mut callback) = Player::new(RATE);
    player.set_project(before.clone(), bank.clone());
    player.play(Time::ZERO);
    let mut heard = pull(&player, &mut callback, 2400);
    // маркер и правка далеко справа: на слух ничего не меняется
    let mut after = (*before).clone();
    run(
        &mut after,
        Action::AddMarker {
            pos: secs(1.0),
            name: "начало".into(),
        },
    );
    let item = after.tracks[0].items[0].id;
    run(&mut after, Action::TrimEnd { item, to: secs(1.9) });
    player.set_project(Arc::new(after), bank.clone());
    heard.extend(pull(&player, &mut callback, 30_000));
    assert!(heard == faded_in(mix(&before, &bank, RATE, 0, 32_400)));
}

#[test]
fn mono_and_surround_cards_get_the_right_channels() {
    let dir = scratch("play-channels");
    write_wav(
        &dir.join("lr.wav"),
        RATE,
        2,
        SampleFormat::Float32,
        &[0.5f32, -0.25].repeat(48_000),
    );
    let mut project = Project::new(RATE);
    import(&mut project, &dir.join("lr.wav"), Time::ZERO, None);
    let project = Arc::new(project);

    // моно: полусумма
    let (player, mut callback) = Player::new(RATE);
    player.set_project(project.clone(), bank(&project));
    player.play(Time::ZERO);
    let mut block = vec![9.0f32; CARD_BLOCK];
    let mut ready = 0;
    let deadline = Instant::now() + Duration::from_secs(10);
    while ready < CARD_BLOCK {
        // первые блоки: сброс очереди и плавный вход
        ready = callback.fill(&mut block, 1);
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(1));
    }
    let mut steady = vec![9.0f32; CARD_BLOCK];
    while callback.fill(&mut steady, 1) < CARD_BLOCK {
        std::thread::sleep(Duration::from_millis(1));
    }
    assert!(steady.iter().all(|&s| s == 0.125), "{:?}", &steady[..4]);
    drop(player);

    // шесть каналов: стерео в первых двух, остальные молчат
    let (player, mut callback) = Player::new(RATE);
    player.set_project(project.clone(), bank(&project));
    player.play(Time::ZERO);
    let mut block = vec![9.0f32; CARD_BLOCK * 6];
    loop {
        if callback.fill(&mut block, 6) == CARD_BLOCK && block[0] == 0.5 {
            break;
        }
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(1));
    }
    for frame in block.chunks_exact(6) {
        assert_eq!(frame, [0.5, -0.25, 0.0, 0.0, 0.0, 0.0]);
    }
}

#[test]
fn a_card_at_another_rate_plays_at_its_own_rate() {
    let dir = scratch("play-rate");
    let project = Arc::new(sample_project(&dir));
    let bank = bank(&project);
    // проект на 48 кГц, карта на 44,1 кГц
    let (player, mut callback) = Player::new(44_100);
    assert_eq!(player.rate(), 44_100);
    player.set_project(project.clone(), bank.clone());
    player.play(secs(0.5));
    let heard = pull(&player, &mut callback, 10_000);
    let mut expected = mix(&project, &bank, 44_100, 22_050, 10_000);
    for (k, frame) in expected.chunks_exact_mut(2).take(220).enumerate() {
        let g = k as f32 / 220.0;
        frame[0] *= g;
        frame[1] *= g;
    }
    assert!(heard == expected);
    let position = player.state().position;
    assert!(position > secs(0.7) && position <= secs(0.5) + Time::from_frames(10_000, 44_100));
}

#[test]
fn an_empty_queue_during_playback_is_counted() {
    let dir = scratch("play-underrun");
    let project = Arc::new(sample_project(&dir));
    let (player, mut callback) = Player::new(RATE);
    player.set_project(project.clone(), bank(&project));
    player.play(Time::ZERO);
    pull(&player, &mut callback, 480);
    // карта просит сразу две секунды: столько наготове не бывает
    let mut huge = vec![0.0f32; 96_000 * 2];
    let ready = callback.fill(&mut huge, 2);
    assert!(ready < 96_000);
    assert_eq!(player.state().underruns, 1);
    // недостающее заполнено без щелчка и без мусора
    assert!(huge[(ready + 256) * 2..].iter().all(|&s| s == 0.0));
}

#[test]
fn the_silent_card_drives_playback_in_real_time() {
    let dir = scratch("play-null");
    let project = Arc::new(sample_project(&dir));
    let player = Player::open_default();
    if player.output_name() != Some(mixpilot_editor_audio::output::NULL_NAME) {
        // на этой машине нашлась настоящая карта: проверка рассчитана на «карту без звука»
        return;
    }
    assert_eq!(player.rate(), 48_000);
    player.set_project(project.clone(), bank(&project));
    player.play(secs(0.1));
    let started = Instant::now();
    while player.state().position < secs(0.3) {
        assert!(
            started.elapsed() < Duration::from_secs(10),
            "звук не идёт: {:?}",
            player.state()
        );
        std::thread::sleep(Duration::from_millis(5));
    }
    // 0,2 секунды звука идут не быстрее 0,2 секунды времени
    assert!(
        started.elapsed() >= Duration::from_millis(150),
        "{:?}",
        started.elapsed()
    );
    player.stop();
    let stopped = player.state().position;
    std::thread::sleep(Duration::from_millis(50));
    assert_eq!(player.state().position, stopped);
    // в Windows и macOS «карта без звука» работает только взамен настоящей, и плеер говорит
    // почему; на других системах она и есть обычный выход
    assert_eq!(
        player.output_problem().is_some(),
        cfg!(any(windows, target_os = "macos")),
        "{:?}",
        player.output_problem()
    );
}

#[test]
fn dropping_a_playing_player_does_not_hang() {
    let dir = scratch("play-drop");
    let project = Arc::new(sample_project(&dir));
    for _ in 0..20 {
        let (player, mut callback) = Player::new(RATE);
        player.set_project(project.clone(), bank(&project));
        player.play(Time::ZERO);
        pull(&player, &mut callback, 100);
        drop(player);
        // карта может прийти за звуком и после закрытия плеера
        let mut block = vec![0.0f32; 64];
        callback.fill(&mut block, 2);
    }
    // плеер, у которого карта так и не пришла за звуком
    let (player, _callback) = Player::new(RATE);
    player.play(Time::ZERO);
    player.stop();
    drop(player);
}

#[test]
fn repeat_goes_round_the_loop_without_a_break() {
    let dir = scratch("play-repeat");
    let project = Arc::new(sample_project(&dir));
    let bank = bank(&project);
    let (player, mut callback) = Player::new(RATE);
    player.set_project(project.clone(), bank.clone());
    // повтор с 0,5 до 0,7 с, пуск левее него: звук доходит до конца повтора и идёт с его начала
    player.set_loop(Some((secs(0.5), secs(0.7))));
    assert_eq!(player.loop_range(), Some((secs(0.5), secs(0.7))));
    player.play(secs(0.4));
    let heard = pull(&player, &mut callback, 30_000);
    let expected = faded_in(round(&project, &bank, 19_200, (24_000, 33_600), 30_000));
    assert!(
        heard == expected,
        "звук с повтором отличается от сведения по кругу"
    );
    // 14 400 кадров до конца повтора, потом 15 600 по кругу длиной 9 600: место у кадра 30 000
    let state = player.state();
    let frame = state.position.to_frames(RATE);
    assert!(
        (30_000 - CARD_BLOCK as i64..=30_000).contains(&frame),
        "кадр {frame}"
    );
    assert!(state.playing && !state.at_end);
    assert_eq!(state.underruns, 0);
}

#[test]
fn repeat_of_the_whole_project_does_not_end() {
    let dir = scratch("play-repeat-all");
    let project = Arc::new(short_project(&dir));
    let bank = bank(&project);
    let (player, mut callback) = Player::new(RATE);
    player.set_project(project.clone(), bank.clone());
    player.set_loop(Some((Time::ZERO, project.end())));
    player.play(secs(0.2));
    // до конца проекта 2 400 кадров, ровно пять блоков карты
    let mut heard = pull(&player, &mut callback, 2_400);
    // место дошло до конца проекта и стоит там, пока карта не попросит дальше, а звук не кончился
    std::thread::sleep(Duration::from_millis(20));
    let state = player.state();
    assert_eq!(state.position.to_frames(RATE), 12_000);
    assert!(state.playing && !state.at_end, "{state:?}");
    // следующий блок звучит с начала проекта, и место вместе с ним
    heard.extend(pull(&player, &mut callback, CARD_BLOCK));
    std::thread::sleep(Duration::from_millis(20));
    assert_eq!(player.state().position.to_frames(RATE), CARD_BLOCK as i64);
    heard.extend(pull(&player, &mut callback, 40_000 - 2_400 - CARD_BLOCK));
    assert!(heard == faded_in(round(&project, &bank, 9_600, (0, 12_000), 40_000)));
    let state = player.state();
    assert!(state.playing && !state.at_end, "{state:?}");
    assert!(state.position < project.end());
    assert_eq!(state.underruns, 0);

    // повтор выключили: звук доигрывает до конца проекта и кончается
    player.set_loop(None);
    assert_eq!(player.loop_range(), None);
    let rest = drain(&player, &mut callback, 20);
    assert!(rest.iter().any(|&s| s != 0.0));
    let state = player.state();
    assert!(state.playing && state.at_end, "{state:?}");
}

#[test]
fn a_new_loop_is_heard_without_a_break() {
    let dir = scratch("play-repeat-change");
    let project = Arc::new(sample_project(&dir));
    let bank = bank(&project);
    let (player, mut callback) = Player::new(RATE);
    player.set_project(project.clone(), bank.clone());
    player.set_loop(Some((secs(0.5), secs(1.5))));
    player.play(secs(0.5));
    let mut heard = pull(&player, &mut callback, 4_800);
    // повтор укоротили, пока звук идёт: очередь не сбрасывается, звук доходит до нового конца
    // и идёт по новому кругу
    player.set_loop(Some((secs(0.5), secs(1.0))));
    heard.extend(pull(&player, &mut callback, 50_000));
    let expected = faded_in(round(&project, &bank, 24_000, (24_000, 48_000), 54_800));
    assert!(heard == expected, "звук прервался или пошёл не по новому кругу");
    assert_eq!(player.state().underruns, 0);
}

#[test]
fn a_loop_too_short_or_left_of_the_start_is_not_repeated() {
    let dir = scratch("play-repeat-none");
    let project = Arc::new(sample_project(&dir));
    let bank = bank(&project);
    let (player, mut callback) = Player::new(RATE);
    player.set_project(project.clone(), bank.clone());
    // 10 мс короче самого короткого повтора
    player.set_loop(Some((secs(0.5), secs(0.51))));
    assert_eq!(player.loop_range(), None);
    // 1 000 кадров длиннее 20 мс, но короче блока сведения (1 024 кадра): в один блок попало бы
    // два перескока
    player.set_loop(Some((secs(0.5), secs(0.5) + Time::from_frames(1_000, RATE))));
    assert_eq!(player.loop_range(), None);
    // левее начала проекта звука нет: повтор начинается с 0:00
    player.set_loop(Some((secs(-0.5), secs(0.3))));
    assert_eq!(player.loop_range(), Some((Time::ZERO, secs(0.3))));
    // повтор левее места пуска: звук идёт, как шёл бы без него
    player.set_loop(Some((secs(0.1), secs(0.3))));
    player.play(secs(0.4));
    let heard = pull(&player, &mut callback, 20_000);
    assert!(heard == faded_in(mix(&project, &bank, RATE, 19_200, 20_000)));
}

#[test]
fn a_loop_past_the_end_of_the_project_comes_back_after_the_silence() {
    let dir = scratch("play-repeat-past");
    let project = Arc::new(short_project(&dir));
    let bank = bank(&project);
    let (player, mut callback) = Player::new(RATE);
    player.set_project(project.clone(), bank.clone());
    // повтор с 0,1 до 0,4 с, а проект кончается на 0,25 с: после конца тишина, потом начало повтора
    player.set_loop(Some((secs(0.1), secs(0.4))));
    player.play(secs(0.2));
    let heard = pull(&player, &mut callback, 30_000);
    assert!(heard == faded_in(round(&project, &bank, 9_600, (4_800, 19_200), 30_000)));
    let state = player.state();
    assert!(state.playing && !state.at_end, "{state:?}");
    assert_eq!(state.underruns, 0);
}

#[test]
fn the_place_jumps_back_together_with_the_sound() {
    let dir = scratch("play-repeat-place");
    let project = Arc::new(sample_project(&dir));
    let (player, mut callback) = Player::new(RATE);
    player.set_project(project.clone(), bank(&project));
    player.set_loop(Some((secs(0.5), secs(0.7))));
    player.play(secs(0.4));
    let frame = |player: &Player| player.state().position.to_frames(RATE);
    pull(&player, &mut callback, 14_160);
    // в этом блоке звук доходит до конца повтора через 240 кадров: место не уходит дальше конца,
    // даже когда весь блок уже отзвучал
    pull(&player, &mut callback, CARD_BLOCK);
    assert!(
        (33_360..=33_600).contains(&frame(&player)),
        "кадр {}",
        frame(&player)
    );
    std::thread::sleep(Duration::from_millis(20));
    assert_eq!(frame(&player), 33_600);
    // следующий блок звучит уже от начала повтора, и место вместе с ним
    pull(&player, &mut callback, CARD_BLOCK);
    assert!(
        (24_240..=24_720).contains(&frame(&player)),
        "кадр {}",
        frame(&player)
    );
}

#[test]
fn a_loop_that_ends_on_the_edge_of_a_mixing_block_goes_round_too() {
    // поток сведения считает звук блоками по 1 024 кадра от места пуска: здесь конец повтора
    // приходится ровно на конец четвёртого блока
    let dir = scratch("play-repeat-edge");
    let project = Arc::new(sample_project(&dir));
    let bank = bank(&project);
    let (player, mut callback) = Player::new(RATE);
    player.set_project(project.clone(), bank.clone());
    let (start, end) = (21_600, 19_200 + 4 * 1_024);
    player.set_loop(Some((
        Time::from_frames(start, RATE),
        Time::from_frames(end, RATE),
    )));
    player.play(secs(0.4));
    let heard = pull(&player, &mut callback, 12_000);
    assert!(heard == faded_in(round(&project, &bank, 19_200, (start, end), 12_000)));
}

#[test]
fn a_jump_while_repeating_forgets_the_turns_of_the_old_place() {
    let dir = scratch("play-repeat-seek");
    let project = Arc::new(sample_project(&dir));
    let bank = bank(&project);
    let (player, mut callback) = Player::new(RATE);
    player.set_project(project.clone(), bank.clone());
    player.set_loop(Some((secs(0.5), secs(0.7))));
    // с 0,6 с до конца повтора 4 800 кадров, а очередь заполнена на 7 200 вперёд: перескок
    // назад в ней уже лежит
    player.play(secs(0.6));
    pull(&player, &mut callback, 960);
    let deadline = Instant::now() + Duration::from_secs(10);
    while callback.queued() < 6_000 {
        assert!(Instant::now() < deadline, "очередь не заполнилась за 10 секунд");
        std::thread::sleep(Duration::from_millis(1));
    }
    // перемотка на 0,55 с: прежний перескок забыт, до нового 7 200 кадров
    player.play(secs(0.55));
    let frame = |player: &Player| player.state().position.to_frames(RATE);
    let mut heard = pull(&player, &mut callback, 6_720);
    assert!(
        (32_640..=33_120).contains(&frame(&player)),
        "кадр {}",
        frame(&player)
    );
    heard.extend(pull(&player, &mut callback, 960));
    assert!(
        (24_000..=24_480).contains(&frame(&player)),
        "кадр {}",
        frame(&player)
    );
    assert!(heard == faded_in(round(&project, &bank, 26_400, (24_000, 33_600), 7_680)));
}

#[test]
fn an_edit_at_the_turn_of_the_loop_fades_over_the_turn() {
    let dir = scratch("play-repeat-edit");
    let before = Arc::new(sample_project(&dir));
    let bank = bank(&before);
    let (player, mut callback) = Player::new(RATE);
    player.set_project(before.clone(), bank.clone());
    // очередь в 7 200 кадров вмещает семь блоков сведения по 1 024: правка, сделанная при полной
    // очереди, слышна с восьмого блока. Конец повтора — через 100 кадров после его начала
    let switch = 7 * 1_024;
    let (start, end) = (24_000, 19_200 + switch as i64 + 100);
    player.set_loop(Some((
        Time::from_frames(start, RATE),
        Time::from_frames(end, RATE),
    )));
    player.play(secs(0.4));
    settle(&player, &mut callback);
    let deadline = Instant::now() + Duration::from_secs(10);
    while callback.queued() < switch {
        assert!(Instant::now() < deadline, "очередь не заполнилась за 10 секунд");
        std::thread::sleep(Duration::from_millis(1));
    }
    let mut after = (*before).clone();
    let track = after.tracks[0].id;
    run(&mut after, Action::SetTrackMute { track, mute: true });
    let after = Arc::new(after);
    player.set_project(after.clone(), bank.clone());
    let total = 20_000;
    let heard = pull(&player, &mut callback, total);

    // и прежнее, и новое состояние на переходе идут по кругу: первые 100 кадров перехода — до
    // конца повтора, остальные — от его начала
    let old = faded_in(round(&before, &bank, 19_200, (start, end), total));
    let new = round(&after, &bank, 19_200, (start, end), total);
    assert!(heard[..switch * 2] == old[..switch * 2]);
    for k in 0..FADE {
        let g = (k + 1) as f32 / FADE as f32;
        for c in 0..2 {
            let at = (switch + k) * 2 + c;
            let want = old[at] + (new[at] - old[at]) * g;
            assert_eq!(heard[at], want, "кадр перехода {k}");
        }
    }
    assert!(heard[(switch + FADE) * 2..] == new[(switch + FADE) * 2..]);
    assert_eq!(player.state().underruns, 0);
}

/// Индикаторы показывают то, что карта уже получила, а не то, что лежит в очереди наготове:
/// громкий кусок после секунды тишины видно, только когда до него дошёл звук.
#[test]
fn the_meters_show_what_the_card_got_and_not_what_waits_in_the_queue() {
    let dir = scratch("playback-meters");
    let frames = (RATE as f64 * 1.5) as usize;
    let tone = common::sine(RATE, 1000.0, frames, 0.5);
    let late: Vec<f32> = (0..frames)
        .flat_map(|n| {
            // тон звучит с 1 до 1,2 с, до и после него тишина
            let loud = (RATE as usize..RATE as usize * 6 / 5).contains(&n);
            let v = if loud { tone[n] } else { 0.0 };
            [v, v]
        })
        .collect();
    write_wav(&dir.join("late.wav"), RATE, 2, SampleFormat::Float32, &late);
    let mut project = Project::new(RATE);
    let (_, track) = import(&mut project, &dir.join("late.wav"), Time::ZERO, None);
    let bank = bank(&project);
    let (player, mut callback) = Player::new(RATE);
    player.set_project(Arc::new(project), bank);
    player.play(Time::ZERO);
    settle(&player, &mut callback);
    assert_eq!(player.take_levels(), None, "карта ещё ничего не получила");

    // почти секунда тишины ушла в карту, а сведение уже дошло до громкого
    pull(&player, &mut callback, (RATE as f64 * 0.95) as usize);
    let quiet = player.take_levels().expect("пики тишины");
    assert_eq!(quiet.track(track), Some([0.0, 0.0]));
    assert_eq!(quiet.master, [0.0, 0.0]);
    // пока карта не получила новый блок целиком, новых пиков нет
    assert_eq!(player.take_levels(), None);

    pull(&player, &mut callback, (RATE as f64 * 0.2) as usize);
    let loud = player.take_levels().expect("пики громкого");
    assert_eq!(loud.track(track), Some([0.5, 0.5]));
    assert_eq!(loud.master, [0.5, 0.5]);
    // за один раз экран забирает пики многих блоков: остаётся самый громкий, хотя последние
    // блоки уже тихие
    pull(&player, &mut callback, (RATE as f64 * 0.3) as usize);
    let tail = player.take_levels().expect("пики конца");
    assert_eq!(tail.track(track), Some([0.5, 0.5]));
    assert_eq!(tail.master, [0.5, 0.5]);

    // стоп сбрасывает очередь: пики того, что так и не прозвучало, к экрану не приходят и не
    // задерживают пики нового пуска
    player.stop();
    settle(&player, &mut callback);
    for _ in 0..20 {
        callback.fill(&mut [0.0; CARD_BLOCK * 2], 2);
    }
    assert_eq!(player.take_levels(), None);
    player.play(Time::ZERO);
    pull(&player, &mut callback, (RATE as f64 * 0.1) as usize);
    let again = player.take_levels().expect("пики нового пуска");
    assert_eq!(again.track(track), Some([0.0, 0.0]));
}

#[test]
fn a_start_for_a_recording_says_when_it_is_heard_and_goes_on_after_the_end() {
    let dir = scratch("playback-cue");
    let project = short_project(&dir);
    let bank = bank(&project);
    let (player, mut callback) = Player::new(RATE);
    player.set_project(Arc::new(project), bank);
    let cue = player.play_through(secs(0.1));
    assert_eq!(cue.from, secs(0.1));
    settle(&player, &mut callback);
    assert_eq!(player.heard(&cue), None, "звука карта ещё не получила");
    // карта забирает по блоку и каждый раз знает, когда он станет слышен
    let mut block = vec![0.0f32; CARD_BLOCK * 2];
    let deadline = Instant::now() + Duration::from_secs(10);
    let (mut blocks, mut first) = (0u64, None);
    while blocks < 60 {
        assert!(Instant::now() < deadline, "звук не пришёл за 10 секунд");
        if callback.queued() < CARD_BLOCK {
            std::thread::sleep(Duration::from_millis(1));
            continue;
        }
        let heard_at = 5_000_000_000 + blocks * 10_000_000;
        assert_eq!(callback.fill_heard_at(&mut block, 2, heard_at), CARD_BLOCK);
        first.get_or_insert(heard_at);
        assert_eq!(player.heard(&cue), first, "время первого блока, а не последнего");
        blocks += 1;
    }
    // запись кончилась на 0,25 с, а звук дошёл до 0,7 с и идёт дальше
    let state = player.state();
    assert!(state.playing && !state.at_end, "{state:?}");
    assert!(state.position >= secs(0.69), "{state:?}");
    assert!(block.iter().all(|&s| s == 0.0), "после конца проекта — тишина");
    // другая команда — и прежний пуск уже не при чём
    player.play(Time::ZERO);
    pull(&player, &mut callback, CARD_BLOCK);
    assert_eq!(player.heard(&cue), None);
}

#[test]
fn music_that_stumbles_at_the_start_is_heard_later() {
    let dir = scratch("playback-stumble");
    let project = short_project(&dir);
    let bank = bank(&project);
    let (player, mut callback) = Player::new(RATE);
    player.set_project(Arc::new(project), bank);
    let cue = player.play_through(Time::ZERO);
    let deadline = Instant::now() + Duration::from_secs(10);
    // очередь вмещает 150 мс, а карта просит сразу больше: остаток блока — тишина
    let full = RATE as usize * 3 / 20 - 1024;
    while callback.queued() <= full {
        callback.fill(&mut [], 2);
        assert!(Instant::now() < deadline, "звук не пришёл за 10 секунд");
        std::thread::sleep(Duration::from_millis(1));
    }
    let mut block = vec![0.0f32; 8000 * 2];
    let got = callback.fill_heard_at(&mut block, 2, 5_000_000_000);
    assert!(got > full && got < 8000, "{got}");
    assert_eq!(player.heard(&cue), Some(5_000_000_000));
    // дальше музыка идёт позже на всю эту тишину, и её начало для того, кто под неё играет, тоже
    while callback.queued() < CARD_BLOCK {
        assert!(Instant::now() < deadline, "звук не пришёл за 10 секунд");
        std::thread::sleep(Duration::from_millis(1));
    }
    let next = 5_000_000_000 + clock::frames_nanos(8000, RATE);
    callback.fill_heard_at(&mut block[..CARD_BLOCK * 2], 2, next);
    let late = clock::frames_nanos(8000 - got as u64, RATE);
    let heard = player.heard(&cue).unwrap();
    assert!(
        heard.abs_diff(5_000_000_000 + late) <= 1,
        "{heard}, позже на {late}"
    );
    assert_eq!(player.state().underruns, 1);
}

#[test]
fn a_recording_begins_on_the_go_without_stopping_the_music() {
    let dir = scratch("playback-play-on");
    let project = short_project(&dir);
    let bank = bank(&project);
    let (player, mut callback) = Player::new(RATE);
    player.set_project(Arc::new(project), bank);
    assert_eq!(player.play_on(), None, "звук стоит");
    player.play(Time::ZERO);
    // команда ещё в пути к карте: место известно, а когда его станет слышно — нет
    let early = player.play_on().expect("звук идёт");
    assert_eq!((early.from, player.heard(&early)), (Time::ZERO, None));
    settle(&player, &mut callback);

    let mut block = vec![0.0f32; CARD_BLOCK * 2];
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut feed = |callback: &mut AudioCallback, blocks: std::ops::Range<u64>| {
        for number in blocks {
            while callback.queued() < CARD_BLOCK {
                assert!(Instant::now() < deadline, "звук не пришёл за 10 секунд");
                std::thread::sleep(Duration::from_millis(1));
            }
            let heard_at = 5_000_000_000 + number * 10_000_000;
            assert_eq!(callback.fill_heard_at(&mut block, 2, heard_at), CARD_BLOCK);
        }
    };
    feed(&mut callback, 0..12);
    assert_eq!(
        player.heard(&early),
        Some(5_000_000_000),
        "пуск, который был в пути"
    );
    let cue = player.play_on().expect("звук идёт");
    // последним карта получила двенадцатый блок: он начинается на 0,11 с
    assert_eq!(cue.from, secs(0.11));
    assert_eq!(player.heard(&cue), Some(5_110_000_000));
    assert!(player.settled(), "очередь не сброшена: музыка не прерывалась");
    // запись кончается на 0,25 с, а звук идёт дальше
    feed(&mut callback, 12..60);
    let state = player.state();
    assert!(state.playing && !state.at_end, "{state:?}");
    assert!(state.position >= secs(0.59), "{state:?}");
    assert_eq!(
        player.heard(&cue),
        Some(5_110_000_000),
        "место и момент не меняются"
    );

    // по кругу на ходу не пишут: музыка прыгнула бы назад
    player.set_loop(Some((Time::ZERO, secs(0.2))));
    assert_eq!(player.play_on(), None);
}
