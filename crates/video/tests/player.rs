//! Видео идёт за часами: источник — выдуманное видео, 25 кадров в секунду, ключевой кадр раз в
//! секунду, номер кадра записан в его точках.

use mixpilot_video::{Frame, Player, Source, State};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

const FPS: f64 = 25.0;

struct Fake {
    frames: u32,
    at: u32,
    /// Сломаться на этом кадре.
    broken: Option<u32>,
    /// Сколько расшифровывается кадр.
    cost: Duration,
    /// Перемотка попадает не на ключевой кадр, а на столько кадров позже `time` (как бывает в Wine).
    late: u32,
    seeks: Arc<AtomicU32>,
}

impl Source for Fake {
    fn size(&self) -> (u32, u32) {
        (4, 2)
    }

    fn duration(&self) -> Option<f64> {
        Some(f64::from(self.frames) / FPS)
    }

    fn seek(&mut self, time: f64) -> Result<(), String> {
        self.seeks.fetch_add(1, Ordering::SeqCst);
        // к ключевому кадру не позже `time`
        let frame = (time * FPS + 1e-6).floor().max(0.0) as u32;
        self.at = if self.late > 0 {
            frame + self.late
        } else {
            frame / 25 * 25
        };
        Ok(())
    }

    fn next(&mut self) -> Result<Option<Frame>, String> {
        if self.broken == Some(self.at) {
            return Err(format!("кадр {} испорчен", self.at));
        }
        if self.at >= self.frames {
            return Ok(None);
        }
        let k = self.at;
        self.at += 1;
        std::thread::sleep(self.cost);
        Ok(Some(Frame {
            time: f64::from(k) / FPS,
            width: 4,
            height: 2,
            // номер кадра — в первых двух байтах каждой точки
            rgba: [k as u8, (k >> 8) as u8, 0, 255].repeat(8),
        }))
    }
}

impl Fake {
    fn new(seconds: u32) -> Fake {
        Fake {
            frames: seconds * 25,
            at: 0,
            broken: None,
            cost: Duration::ZERO,
            late: 0,
            seeks: Arc::new(AtomicU32::new(0)),
        }
    }
}

/// Номер кадра по его точкам.
fn number(frame: &Frame) -> u32 {
    u32::from(frame.rgba[0]) | (u32::from(frame.rgba[1]) << 8)
}

struct Test {
    player: Player,
    seeks: Arc<AtomicU32>,
    /// Номер кадра на экране.
    shown: Option<u32>,
    /// Номера всех кадров, что побывали на экране, по порядку.
    seen: Vec<u32>,
    /// Видео идёт; иначе стоит на паузе.
    playing: bool,
}

fn video(seconds: u32, broken: Option<u32>) -> Test {
    Test::of(Fake {
        broken,
        ..Fake::new(seconds)
    })
}

/// Видео, кадр которого расшифровывается `cost`.
fn costly(seconds: u32, cost: Duration) -> Test {
    Test::of(Fake {
        cost,
        ..Fake::new(seconds)
    })
}

impl Test {
    fn of(fake: Fake) -> Test {
        let seeks = fake.seeks.clone();
        Test {
            player: Player::start(move || Ok(Box::new(fake) as Box<dyn Source>), Arc::new(|| {})),
            seeks,
            shown: None,
            seen: Vec::new(),
            playing: true,
        }
    }

    /// Один кадр окна: часы на `t`.
    fn draw(&mut self, t: f64) {
        if let Some(fresh) = self.player.update(t, self.playing) {
            self.shown = Some(number(&fresh));
            self.seen.push(number(&fresh));
        }
    }

    /// Часы стоят на `t`: окно рисует кадр за кадром, пока на экране не окажется `frame` (или
    /// не пройдут две секунды).
    fn settle(&mut self, t: f64, frame: u32) -> &mut Self {
        let until = Instant::now() + Duration::from_secs(2);
        while Instant::now() < until {
            self.draw(t);
            if self.shown == Some(frame) {
                break;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        assert_eq!(self.shown, Some(frame), "часы на {t} с");
        assert_eq!(self.player.shown(), Some(f64::from(frame) / FPS));
        self
    }

    /// Часы стоят на `t` дольше, чем перемотки ждут своей очереди: перемотка, если она нужна,
    /// успела бы случиться.
    fn stay(&mut self, t: f64) -> &mut Self {
        let until = Instant::now() + Duration::from_millis(400);
        while Instant::now() < until {
            self.draw(t);
            std::thread::sleep(Duration::from_millis(1));
        }
        assert_eq!(self.player.retry_in(), None, "перемотка не ждёт очереди");
        self
    }

    fn seeks(&self) -> u32 {
        self.seeks.load(Ordering::SeqCst)
    }
}

#[test]
fn the_picture_follows_the_clock() {
    let mut test = video(4, None);
    // часы идут кусками по 1/60 с, как кадры окна: на экране всегда последний кадр, которому пора
    for step in 0..=180 {
        let t = f64::from(step) / 60.0;
        let frame = (t * FPS + 1e-9).floor() as u32;
        test.settle(t, frame);
    }
    assert_eq!(test.seeks(), 0, "подряд — без перемоток");
    assert!(matches!(test.player.state(), State::Ready { size: (4, 2), duration: Some(d) } if d == 4.0));
}

#[test]
fn a_jump_back_rewinds_to_the_exact_frame() {
    let mut test = video(10, None);
    test.settle(5.0, 125);
    let seeks = test.seeks();
    // назад, в середину второй секунды: с ключевого кадра 2.0 до кадра 2.36
    test.settle(2.37, 59);
    assert_eq!(test.seeks(), seeks + 1);
    // стоим: больше ничего не перематывается
    test.stay(2.37);
    assert_eq!(test.seeks(), seeks + 1);
    assert_eq!(test.shown, Some(59));
}

#[test]
fn after_a_rewind_the_wanted_frame_comes_straight_away() {
    for playing in [true, false] {
        // кадр — 2 мс: от ключевого кадра 2.0 до кадра 2.92 — 23 кадра, 46 мс
        let mut test = costly(10, Duration::from_millis(2));
        test.playing = playing;
        test.settle(5.0, 125);
        test.seen.clear();
        test.settle(2.92, 73);
        assert_eq!(
            test.seen,
            [73],
            "кадры от ключевого до нужного на экран не попадают (видео идёт: {playing})"
        );
    }
}

#[test]
fn on_pause_the_picture_is_exactly_that_of_the_clock() {
    let mut test = video(10, None);
    test.playing = false;
    test.settle(2.04, 51);
    // шаг назад на 10 мс — уже предыдущий кадр
    test.settle(2.03, 50).stay(2.02);
    assert_eq!(test.shown, Some(50));
    let seeks = test.seeks();
    test.settle(1.99, 49);
    assert_eq!(test.seeks(), seeks + 1);
    // шаг вперёд — следующий кадр уже расшифрован, перематывать незачем
    test.settle(2.0, 50);
    assert_eq!(test.seeks(), seeks + 1);
}

#[test]
fn on_the_go_a_small_step_back_is_no_rewind() {
    let mut test = video(10, None);
    test.settle(2.04, 51);
    let seeks = test.seeks();
    // часы звука поправились на 10 мс назад: кадр остаётся
    test.stay(2.03);
    assert_eq!(test.shown, Some(51));
    assert_eq!(test.seeks(), seeks);
}

#[test]
fn a_rewind_right_after_another_waits_and_tells_when_to_ask_again() {
    let mut test = video(10, None);
    test.playing = false;
    // с начала видео прыжок на 5.0 — перемотка
    test.settle(0.0, 0).settle(5.0, 125);
    assert_eq!(test.seeks(), 1);
    test.draw(4.5);
    let wait = test.player.retry_in().expect("перемотка ждёт своей очереди");
    assert!(wait <= Duration::from_millis(300), "{wait:?}");
    assert_eq!(test.seeks(), 1);
    test.settle(4.5, 112);
    assert_eq!(test.player.retry_in(), None);
    assert_eq!(test.seeks(), 2);
}

#[test]
fn a_short_step_ahead_is_caught_up_a_long_one_is_a_jump() {
    let mut test = video(10, None);
    test.settle(1.0, 25);
    test.settle(1.6, 40);
    assert_eq!(test.seeks(), 0, "полсекунды вперёд поток догоняет сам");
    test.settle(7.5, 187);
    assert_eq!(test.seeks(), 1);
}

#[test]
fn a_lesson_that_starts_mid_video_does_not_decode_from_the_start() {
    // кадр — 2 мс: прочитать 42 секунды подряд — две секунды
    let mut test = costly(60, Duration::from_millis(2));
    test.settle(42.0, 1050);
    assert_eq!(test.seeks(), 1);
}

#[test]
fn before_the_start_and_after_the_end_the_edge_frames_stay() {
    for playing in [true, false] {
        let mut test = video(2, None);
        test.playing = playing;
        test.settle(-3.0, 0);
        test.settle(1.5, 37);
        // за концом видео — последний кадр
        test.settle(3.5, 49);
        let seeks = test.seeks();
        test.stay(3.5);
        assert_eq!(test.seeks(), seeks, "стоим за концом — больше не перематываем");
        assert_eq!(test.player.shown(), Some(49.0 / FPS));
    }
}

#[test]
fn a_video_that_does_not_open_says_why() {
    let player = Player::start(|| Err("нет файла".to_string()), Arc::new(|| {}));
    let until = Instant::now() + Duration::from_secs(2);
    while player.state() == State::Opening && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(1));
    }
    assert_eq!(player.state(), State::Failed("нет файла".into()));
}

#[test]
fn a_broken_frame_stops_the_video_with_a_reason() {
    let mut test = video(4, Some(40));
    test.settle(0.2, 5);
    let until = Instant::now() + Duration::from_secs(2);
    while matches!(test.player.state(), State::Ready { .. }) && Instant::now() < until {
        test.draw(1.6);
        std::thread::sleep(Duration::from_millis(1));
    }
    assert_eq!(test.player.state(), State::Failed("кадр 40 испорчен".into()));
}

#[test]
fn the_window_is_woken_when_a_frame_is_due() {
    let woken = Arc::new(AtomicU32::new(0));
    let fake = Fake::new(4);
    let counter = woken.clone();
    let mut player = Player::start(
        move || Ok(Box::new(fake) as Box<dyn Source>),
        Arc::new(move || {
            counter.fetch_add(1, Ordering::SeqCst);
        }),
    );
    // окно один раз сказало «часы на 2.0» и уснуло: перемотка и кадр 2.0 должны его разбудить
    let until = Instant::now() + Duration::from_secs(2);
    while !matches!(player.state(), State::Ready { .. }) && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(1));
    }
    // поток расшифровал начало видео и затих
    std::thread::sleep(Duration::from_millis(200));
    let before = woken.load(Ordering::SeqCst);
    player.update(2.0, false);
    while woken.load(Ordering::SeqCst) == before && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(1));
    }
    assert!(woken.load(Ordering::SeqCst) > before, "окно не разбудили");
    let frame = player.update(2.0, false).expect("кадр 2.0 готов к показу");
    assert_eq!(number(&frame), 50);
}

#[test]
fn a_seek_that_lands_a_bit_late_still_shows_a_picture() {
    for playing in [true, false] {
        let mut test = Test::of(Fake {
            late: 2,
            ..Fake::new(10)
        });
        test.playing = playing;
        // прыжок на 5.0, а источник после перемотки начинает с 5.08: на экране 5.08
        test.settle(0.0, 0).settle(5.0, 127);
        // назад на 2.0, источник начинает с 2.08: на экране 2.08, а не 5.08
        test.settle(2.0, 52).stay(2.0);
        assert_eq!(
            test.seeks(),
            2,
            "кадр чуть впереди часов — не повод перематывать снова (видео идёт: {playing})"
        );
    }
}
