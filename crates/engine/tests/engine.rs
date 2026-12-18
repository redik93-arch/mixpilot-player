//! Проверки звукового ядра без звуковой карты: блоки запрашиваются так же, как их запрашивает
//! драйвер, и сравниваются с исходными сэмплами.

use mixpilot_engine::{new_engine, Clip, Command, Controller, Engine, Song, Track};
use std::sync::Arc;

const RATE: u32 = 48_000;
/// 5 мс затухания на 48 кГц.
const FADE: usize = 240;

/// Узнаваемый «звук» дорожки: значения точно представимы в 24 битах и не повторяются рядом.
fn pattern(track: usize, len: usize) -> Vec<f32> {
    (0..len)
        .map(|i| {
            let v = ((i * 7919 + track * 104_729 + 1) % 16_000_000) as i32 - 8_000_000;
            v as f32 / 8_388_608.0
        })
        .collect()
}

fn track(out: usize, data: &[f32]) -> Track {
    Track {
        name: format!("дорожка {}", out + 1),
        out,
        gain: 1.0,
        clips: vec![Clip {
            start: 0,
            data: Arc::new(data.to_vec()),
            offset: 0,
            len: data.len(),
            gain: 1.0,
        }],
    }
}

fn render(engine: &mut Engine, frames: usize) -> Vec<f32> {
    let mut buf = vec![9.0f32; frames * engine.outs()];
    engine.render(&mut buf, 0);
    buf
}

fn channel(buf: &[f32], outs: usize, ch: usize) -> Vec<f32> {
    buf.chunks(outs).map(|frame| frame[ch]).collect()
}

fn send(controller: &mut Controller, command: Command) {
    controller
        .send(command)
        .expect("очередь команд не должна переполняться");
}

/// Стенд: 13 стемов в выходы 1–11, 13 и 14 (двенадцатого канала в записях нет).
fn stand_song(len: usize) -> (Song, Vec<usize>, Vec<Vec<f32>>) {
    let outs: Vec<usize> = (0..14).filter(|&o| o != 11).collect();
    let data: Vec<Vec<f32>> = outs.iter().map(|&o| pattern(o, len)).collect();
    let tracks = outs.iter().zip(&data).map(|(&o, d)| track(o, d)).collect();
    (Song::from_tracks(RATE, tracks), outs, data)
}

#[test]
fn each_track_goes_to_its_output_sample_exact() {
    let (song, outs, data) = stand_song(RATE as usize);
    let (mut engine, mut ctl) = new_engine(RATE, 14);
    send(&mut ctl, Command::SetSong(Arc::new(song)));
    send(&mut ctl, Command::Play);

    // драйвер просит блоки по 512 кадров
    let mut all = Vec::new();
    while all.len() < RATE as usize * 14 {
        let left = RATE as usize - all.len() / 14;
        all.extend(render(&mut engine, left.min(512)));
    }
    for (&out, expected) in outs.iter().zip(&data) {
        let got = channel(&all, 14, out);
        // после разгона сэмплы совпадают бит в бит
        assert_eq!(&got[FADE + 2..], &expected[FADE + 2..], "выход {}", out + 1);
        // во время разгона звук только тише исходного
        for i in 0..FADE + 2 {
            assert!(
                got[i].abs() <= expected[i].abs() + 1e-9,
                "выход {} кадр {i}",
                out + 1
            );
        }
        assert!(
            got[0].abs() < expected[0].abs().max(1e-6),
            "первый кадр должен быть приглушён"
        );
    }
    assert!(
        channel(&all, 14, 11).iter().all(|&s| s == 0.0),
        "в выход 12 ничего не идёт"
    );

    let snap = ctl.snapshot();
    assert_eq!(snap.pos, RATE as u64);
    assert_eq!(snap.rendered, RATE as u64);
    assert!(!snap.playing && snap.ended, "песня кончилась вместе с блоком");

    // следующий блок: песня кончилась
    let tail = render(&mut engine, 256);
    assert!(tail.iter().all(|&s| s == 0.0));
    let snap = ctl.snapshot();
    assert!(!snap.playing && snap.ended);
    assert_eq!(snap.pos, RATE as u64);
}

#[test]
fn seek_on_the_fly_fades_out_jumps_and_fades_in() {
    let (song, _, data) = stand_song(RATE as usize);
    let (mut engine, mut ctl) = new_engine(RATE, 14);
    send(&mut ctl, Command::SetSong(Arc::new(song)));
    send(&mut ctl, Command::Play);
    render(&mut engine, 1000);

    send(&mut ctl, Command::Seek(20_000));
    let buf = render(&mut engine, 2000);
    let got = channel(&buf, 14, 0);
    // затухание заняло FADE или FADE+1 кадр (округление шага), дальше идёт новое место
    let jump = (FADE..=FADE + 1)
        .find(|&j| got[j + FADE + 2..] == data[0][20_000 + FADE + 2..20_000 + 2000 - j])
        .expect("после перемотки должен звучать фрагмент с позиции 20000");
    assert_eq!(ctl.snapshot().pos, 20_000 + (2000 - jump) as u64);
    // перед прыжком доигрывается старое место, затухая
    for i in 0..jump {
        assert!(got[i].abs() <= data[0][1000 + i].abs() + 1e-9);
    }
    // щелчка нет: вокруг прыжка звук около нуля
    assert!(got[jump - 1].abs() < 0.01 && got[jump].abs() < 0.01);
}

#[test]
fn seek_while_stopped_is_immediate() {
    let (song, _, data) = stand_song(RATE as usize);
    let (mut engine, mut ctl) = new_engine(RATE, 14);
    send(&mut ctl, Command::SetSong(Arc::new(song)));
    send(&mut ctl, Command::Seek(30_000));
    let silent = render(&mut engine, 100);
    assert!(silent.iter().all(|&s| s == 0.0));
    assert_eq!(ctl.snapshot().pos, 30_000);

    send(&mut ctl, Command::Play);
    let buf = render(&mut engine, 1000);
    assert_eq!(
        channel(&buf, 14, 5)[FADE + 2..],
        data[5][30_000 + FADE + 2..31_000]
    );
}

#[test]
fn stop_holds_position_and_play_resumes() {
    let (song, _, data) = stand_song(RATE as usize);
    let (mut engine, mut ctl) = new_engine(RATE, 14);
    send(&mut ctl, Command::SetSong(Arc::new(song)));
    send(&mut ctl, Command::Play);
    render(&mut engine, 1000);

    send(&mut ctl, Command::Stop);
    let buf = render(&mut engine, 1000);
    let got = channel(&buf, 14, 3);
    assert!(
        got[FADE + 1..].iter().all(|&s| s == 0.0),
        "после затухания тишина"
    );
    assert!(got[..FADE / 2].iter().any(|&s| s != 0.0), "затухание, а не обрыв");
    let snap = ctl.snapshot();
    assert!(!snap.playing);
    let held = snap.pos as usize;
    assert!(held == 1000 + FADE || held == 1000 + FADE + 1, "позиция {held}");

    // тишина не двигает позицию
    render(&mut engine, 5000);
    assert_eq!(ctl.snapshot().pos as usize, held);

    send(&mut ctl, Command::Play);
    let buf = render(&mut engine, 1000);
    assert_eq!(
        channel(&buf, 14, 3)[FADE + 2..],
        data[3][held + FADE + 2..held + 1000]
    );
}

#[test]
fn gain_ramps_smoothly_and_lands_exactly() {
    let (song, _, data) = stand_song(RATE as usize);
    let (mut engine, mut ctl) = new_engine(RATE, 14);
    send(&mut ctl, Command::SetSong(Arc::new(song)));
    send(&mut ctl, Command::Play);
    render(&mut engine, 1000);

    // +6,02 дБ на первой дорожке: виртуальный преамп
    send(&mut ctl, Command::SetGain { track: 0, gain: 2.0 });
    let buf = render(&mut engine, 3000);
    let got = channel(&buf, 14, 0);
    let ramp = 960; // 20 мс
    for i in 0..3000 {
        let x = data[0][1000 + i];
        if i >= ramp {
            assert_eq!(got[i], x * 2.0, "кадр {i}: после перехода гейн ровно 2");
        } else {
            assert!(got[i].abs() >= x.abs() - 1e-9 && got[i].abs() <= (x * 2.0).abs() + 1e-9);
        }
    }
    // гейн не скачет: множитель растёт без ступеней
    let factor = |i: usize| got[i] / data[0][1000 + i];
    assert!(factor(10) < factor(400) && factor(400) < factor(900));
    // соседняя дорожка не тронута
    assert_eq!(channel(&buf, 14, 1), data[1][1000..4000]);

    // на стопе гейн ставится сразу
    send(&mut ctl, Command::Stop);
    render(&mut engine, 1000);
    send(&mut ctl, Command::SetGain { track: 1, gain: 0.5 });
    send(&mut ctl, Command::Seek(10_000));
    send(&mut ctl, Command::Play);
    let buf = render(&mut engine, 1000);
    let got = channel(&buf, 14, 1);
    for i in FADE + 2..1000 {
        assert_eq!(got[i], data[1][10_000 + i] * 0.5);
    }
}

#[test]
fn loop_has_exact_length_and_soft_edges() {
    let (song, _, data) = stand_song(RATE as usize);
    let (mut engine, mut ctl) = new_engine(RATE, 14);
    let (start, end) = (10_000usize, 14_800usize); // 0,1 с
    let len = end - start;
    send(&mut ctl, Command::SetSong(Arc::new(song)));
    send(&mut ctl, Command::SetLoop(Some((start as u64, end as u64))));
    send(&mut ctl, Command::Seek(start as u64));
    send(&mut ctl, Command::Play);

    let mut got = Vec::new();
    for _ in 0..(len * 4 / 480) {
        got.extend(channel(&render(&mut engine, 480), 14, 2));
    }
    for pass in 0..4 {
        let turn = &got[pass * len..(pass + 1) * len];
        // середина круга совпадает с исходником: длина круга точная, сдвига нет
        assert_eq!(
            turn[FADE + 2..len - FADE],
            data[2][start + FADE + 2..end - FADE],
            "круг {pass}"
        );
        // края приглушены: на стыке нет щелчка
        assert_eq!(turn[len - 1], 0.0, "круг {pass}: последний кадр");
        assert!(turn[0].abs() < 0.01, "круг {pass}: первый кадр");
    }
    let snap = ctl.snapshot();
    assert!(snap.playing);
    assert_eq!(
        snap.pos as usize, start,
        "после целого числа кругов позиция на начале петли"
    );

    // без петли воспроизведение идёт дальше её конца
    send(&mut ctl, Command::SetLoop(None));
    render(&mut engine, len + 100);
    assert_eq!(ctl.snapshot().pos as usize, end + 100);
}

#[test]
fn stops_at_the_end_and_can_start_again() {
    let data = pattern(0, 5000);
    let (mut engine, mut ctl) = new_engine(RATE, 2);
    send(
        &mut ctl,
        Command::SetSong(Arc::new(Song::from_tracks(RATE, vec![track(1, &data)]))),
    );
    send(&mut ctl, Command::Play);
    let buf = render(&mut engine, 8192);
    let got = channel(&buf, 2, 1);
    assert_eq!(got[FADE + 2..5000], data[FADE + 2..]);
    assert!(got[5000..].iter().all(|&s| s == 0.0));
    let snap = ctl.snapshot();
    assert!(snap.ended && !snap.playing);
    assert_eq!(snap.pos, 5000);

    send(&mut ctl, Command::Seek(0));
    send(&mut ctl, Command::Play);
    let buf = render(&mut engine, 1000);
    assert_eq!(channel(&buf, 2, 1)[FADE + 2..], data[FADE + 2..1000]);
    assert!(!ctl.snapshot().ended);

    // блок драйвера кончился ровно с песней: конец виден сразу, не дожидаясь следующего блока
    render(&mut engine, 4000);
    let snap = ctl.snapshot();
    assert!(snap.ended && !snap.playing);
    assert_eq!(snap.pos, 5000);
    send(&mut ctl, Command::Seek(1000));
    send(&mut ctl, Command::Play);
    render(&mut engine, 0);
    assert!(ctl.snapshot().playing && !ctl.snapshot().ended);

    // можно и не останавливаться в конце: позиция идёт дальше в тишине
    send(&mut ctl, Command::SetStopAtEnd(false));
    render(&mut engine, 6000);
    let snap = ctl.snapshot();
    assert!(snap.playing && !snap.ended);
    assert_eq!(snap.pos, 7000);
}

#[test]
fn clips_respect_position_offset_and_length() {
    let data = Arc::new(pattern(7, 5000));
    let song = Song::from_tracks(
        RATE,
        vec![Track {
            name: "с отступом".into(),
            out: 0,
            gain: 1.0,
            clips: vec![
                Clip {
                    start: 1000,
                    data: data.clone(),
                    offset: 500,
                    len: 2000,
                    gain: 1.0,
                },
                Clip {
                    start: 4000,
                    data: data.clone(),
                    offset: 0,
                    len: 100,
                    gain: 1.0,
                },
            ],
        }],
    );
    assert_eq!(song.frames, 4100);
    let (mut engine, mut ctl) = new_engine(RATE, 1);
    send(&mut ctl, Command::SetSong(Arc::new(song)));
    send(&mut ctl, Command::Play);
    let got = render(&mut engine, 4100);
    assert!(got[..1000].iter().all(|&s| s == 0.0));
    assert_eq!(got[1000..3000], data[500..2500]);
    assert!(got[3000..4000].iter().all(|&s| s == 0.0));
    assert_eq!(got[4000..4100], data[..100]);
}

#[test]
fn clip_gain_scales_only_its_clip() {
    let left = Arc::new(pattern(3, 1000));
    let right = Arc::new(pattern(4, 1000));
    let clip = |start: u64, data: &Arc<Vec<f32>>, gain: f32| Clip {
        start,
        data: data.clone(),
        offset: 0,
        len: data.len(),
        gain,
    };
    let song = Song::from_tracks(
        RATE,
        vec![Track {
            name: "с громкостью кусков".into(),
            out: 0,
            gain: 1.0,
            clips: vec![
                // кусок с громкостью 1 уходит как есть, рядом с ним кусок вдвое тише
                clip(0, &left, 1.0),
                clip(2000, &left, 0.5),
                // два канала стереофайла в одном месте, каждый вполовину: моно-сумма (L + R) / 2
                clip(4000, &left, 0.5),
                clip(4000, &right, 0.5),
            ],
        }],
    );
    let (mut engine, mut ctl) = new_engine(RATE, 1);
    send(&mut ctl, Command::SetSong(Arc::new(song)));
    send(&mut ctl, Command::Play);
    let got = render(&mut engine, 5000);
    assert_eq!(got[FADE..1000], left[FADE..]);
    let half: Vec<f32> = left.iter().map(|s| s * 0.5).collect();
    assert_eq!(got[2000..3000], half[..]);
    let sum: Vec<f32> = left
        .iter()
        .zip(right.iter())
        .map(|(l, r)| l * 0.5 + r * 0.5)
        .collect();
    assert_eq!(got[4000..5000], sum[..]);
}

#[test]
fn test_tone_sounds_in_one_output_only() {
    let (mut engine, mut ctl) = new_engine(RATE, 14);
    send(
        &mut ctl,
        Command::Tone {
            out: Some(4),
            freq: 1000.0,
            gain: 0.1,
        },
    );
    let buf = render(&mut engine, 4800);
    for out in 0..14 {
        let peak = channel(&buf, 14, out).iter().fold(0.0f32, |m, s| m.max(s.abs()));
        if out == 4 {
            assert!((peak - 0.1).abs() < 0.001, "уровень тона {peak}");
        } else {
            assert_eq!(peak, 0.0, "выход {} должен молчать", out + 1);
        }
    }
    // ровно 1000 Гц: за 4800 кадров сто периодов, значит сто переходов через ноль вверх
    let tone = channel(&buf, 14, 4);
    let crossings = tone.windows(2).filter(|w| w[0] < 0.0 && w[1] >= 0.0).count();
    assert!((99..=101).contains(&crossings), "переходов {crossings}");

    // переезд на другой выход и выключение идут без обрыва
    send(
        &mut ctl,
        Command::Tone {
            out: Some(9),
            freq: 1000.0,
            gain: 0.1,
        },
    );
    let buf = render(&mut engine, 2000);
    assert!(channel(&buf, 14, 4)[FADE + 2..].iter().all(|&s| s == 0.0));
    assert!(channel(&buf, 14, 9)[1000..].iter().any(|&s| s.abs() > 0.09));
    send(
        &mut ctl,
        Command::Tone {
            out: None,
            freq: 1000.0,
            gain: 0.0,
        },
    );
    let buf = render(&mut engine, 2000);
    assert!(buf[(FADE + 2) * 14..].iter().all(|&s| s == 0.0));
}

#[test]
fn replaced_song_is_freed_by_the_controller_not_by_the_audio_thread() {
    let first = Arc::new(Song::from_tracks(RATE, vec![track(0, &pattern(0, 1000))]));
    let second = Arc::new(Song::from_tracks(RATE, vec![track(0, &pattern(1, 1000))]));
    let (mut engine, mut ctl) = new_engine(RATE, 1);

    send(&mut ctl, Command::SetSong(first.clone()));
    render(&mut engine, 64);
    assert_eq!(ctl.snapshot().song_serial, 1);
    assert_eq!(Arc::strong_count(&first), 2);

    send(&mut ctl, Command::SetSong(second.clone()));
    send(&mut ctl, Command::Play);
    let buf = render(&mut engine, 1000);
    assert_eq!(buf[FADE + 2..], pattern(1, 1000)[FADE + 2..]);
    assert_eq!(ctl.snapshot().song_serial, 2);
    // старая песня ждёт в очереди на освобождение
    assert_eq!(Arc::strong_count(&first), 2);
    assert_eq!(ctl.collect_garbage(), 1);
    assert_eq!(Arc::strong_count(&first), 1);
}

#[test]
fn snapshot_tells_when_the_position_will_be_heard() {
    let (song, _, _) = stand_song(RATE as usize);
    let (mut engine, mut ctl) = new_engine(RATE, 14);
    send(&mut ctl, Command::SetSong(Arc::new(song)));
    send(&mut ctl, Command::Play);
    let mut buf = vec![0.0f32; 480 * 14];
    engine.render(&mut buf, 1_000_000_000);
    let snap = ctl.snapshot();
    assert_eq!(snap.pos, 480);
    // блок в 480 кадров длится 10 мс: позиция 480 прозвучит через 10 мс после начала блока
    assert_eq!(snap.playback_ns, 1_010_000_000);
}

#[test]
fn large_and_odd_blocks_give_the_same_sound() {
    let (song, _, data) = stand_song(40_000);
    let song = Arc::new(song);
    let mut results = Vec::new();
    for block in [1usize, 37, 512, 4096, 10_000] {
        let (mut engine, mut ctl) = new_engine(RATE, 14);
        send(&mut ctl, Command::SetSong(song.clone()));
        send(&mut ctl, Command::Play);
        let mut got = Vec::new();
        while got.len() < 30_000 * 14 {
            let left = 30_000 - got.len() / 14;
            got.extend(render(&mut engine, left.min(block)));
        }
        results.push(got);
    }
    for other in &results[1..] {
        assert!(
            results[0] == *other,
            "звук не должен зависеть от размера блока драйвера"
        );
    }
    assert_eq!(
        channel(&results[0], 14, 13)[FADE + 2..],
        data[12][FADE + 2..30_000]
    );
}

#[test]
fn song_change_while_playing_fades_out_and_later_commands_go_to_the_new_song() {
    let first = Arc::new(Song::from_tracks(RATE, vec![track(0, &pattern(0, 48_000))]));
    let second = Arc::new(Song::from_tracks(RATE, vec![track(1, &pattern(1, 48_000))]));
    let (mut engine, mut ctl) = new_engine(RATE, 2);
    send(&mut ctl, Command::SetSong(first.clone()));
    send(&mut ctl, Command::Play);
    render(&mut engine, 1000);

    // сменить песню на ходу и сразу настроить новую: позиция, гейн, пуск
    send(&mut ctl, Command::SetSong(second.clone()));
    send(&mut ctl, Command::Seek(5000));
    send(&mut ctl, Command::SetGain { track: 0, gain: 0.5 });
    send(&mut ctl, Command::Play);
    let buf = render(&mut engine, 2000);
    let old = channel(&buf, 2, 0);
    let new = channel(&buf, 2, 1);

    let snap = ctl.snapshot();
    assert_eq!(snap.song_serial, 2);
    assert!(snap.playing && !snap.busy);
    assert_eq!(snap.commands, ctl.sent());
    // сколько кадров блока ушло на затухание прежней песни
    let fade_out = 2000 - (snap.pos as usize - 5000);
    assert!(
        (FADE..=FADE + 2).contains(&fade_out),
        "затухание заняло {fade_out} кадров"
    );

    // прежняя песня затихает плавно и дальше молчит
    let first_src = pattern(0, 48_000);
    for i in 0..fade_out {
        assert!(old[i].abs() <= first_src[1000 + i].abs() + 1e-9, "кадр {i}");
    }
    assert!(old[fade_out - 1].abs() < 0.01, "к смене песни звук почти на нуле");
    assert!(old[fade_out..].iter().all(|&s| s == 0.0));

    // новая начинается сразу за ней: с позиции 5000 и с гейном 0,5; перемотка и гейн достались ей
    let second_src = pattern(1, 48_000);
    assert!(new[..fade_out].iter().all(|&s| s == 0.0));
    for i in fade_out + FADE + 2..2000 {
        assert_eq!(new[i], second_src[5000 + i - fade_out] * 0.5, "кадр {i}");
    }

    // прежняя песня освобождается управляющим потоком
    assert_eq!(Arc::strong_count(&first), 2);
    assert_eq!(ctl.collect_garbage(), 1);
    assert_eq!(Arc::strong_count(&first), 1);
}

#[test]
fn snapshot_shows_when_all_commands_have_taken_effect() {
    let first = Arc::new(Song::from_tracks(RATE, vec![track(0, &pattern(0, 48_000))]));
    let second = Arc::new(Song::from_tracks(RATE, vec![track(0, &pattern(1, 48_000))]));
    let (mut engine, mut ctl) = new_engine(RATE, 1);
    send(&mut ctl, Command::SetSong(first));
    send(&mut ctl, Command::Play);
    assert_eq!(ctl.snapshot().commands, 0);
    render(&mut engine, 64);
    let snap = ctl.snapshot();
    assert_eq!((snap.commands, ctl.sent(), snap.busy), (2, 2, false));

    // перемотка на ходу: команда принята сразу, но позиция прыгнет только после затухания
    send(&mut ctl, Command::Seek(10_000));
    assert!(ctl.snapshot().commands < ctl.sent());
    render(&mut engine, 64);
    let snap = ctl.snapshot();
    assert_eq!(snap.commands, ctl.sent());
    assert!(snap.busy && snap.pos < 1000);
    let mut blocks = 0;
    while ctl.snapshot().busy {
        render(&mut engine, 64);
        blocks += 1;
        assert!(blocks < 10, "затухание должно кончиться за 5 мс");
    }
    assert!((10_000..10_064).contains(&ctl.snapshot().pos));
    render(&mut engine, 512); // звук после перемотки снова в полную силу

    // смена песни на ходу: «играть» относится к новой песне и ждёт её
    send(&mut ctl, Command::SetSong(second));
    send(&mut ctl, Command::Play);
    render(&mut engine, 64);
    let snap = ctl.snapshot();
    assert_eq!(snap.commands, ctl.sent() - 1, "вторая команда ждёт смены песни");
    assert!(snap.busy);
    assert_eq!(snap.song_serial, 1);
    let mut blocks = 0;
    while ctl.snapshot().busy || ctl.snapshot().commands < ctl.sent() {
        render(&mut engine, 64);
        blocks += 1;
        assert!(blocks < 10);
    }
    let snap = ctl.snapshot();
    assert_eq!(snap.song_serial, 2);
    assert!(snap.playing);
    assert!(snap.pos < 64, "новая песня играет с начала");
}

#[test]
fn empty_block_applies_commands_without_moving() {
    let song = Arc::new(Song::from_tracks(RATE, vec![track(0, &pattern(0, 48_000))]));
    let (mut engine, mut ctl) = new_engine(RATE, 1);
    send(&mut ctl, Command::SetSong(song));
    send(&mut ctl, Command::Seek(777));
    engine.render(&mut [], 0);
    let snap = ctl.snapshot();
    assert_eq!((snap.pos, snap.rendered, snap.commands), (777, 0, 2));
    assert!(!snap.playing && !snap.busy);

    send(&mut ctl, Command::Play);
    engine.render(&mut [], 0);
    assert!(ctl.snapshot().playing, "пуск принят, хотя звука ещё не было");
    assert_eq!(ctl.snapshot().pos, 777);
}
