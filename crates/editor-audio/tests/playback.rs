//! Воспроизведение: тесты сами играют роль звуковой карты и забирают звук блоками.

mod common;

use common::{bank, import, mix, noise, run, scratch, secs, write_wav};
use mixpilot_editor_audio::playback::AudioCallback;
use mixpilot_editor_audio::{Player, SampleFormat};
use mixpilot_editor_core::{Action, Project, Time};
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
    // в Windows «карта без звука» работает только взамен настоящей, и плеер говорит почему;
    // на других системах она и есть обычный выход
    assert_eq!(
        player.output_problem().is_some(),
        cfg!(windows),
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
