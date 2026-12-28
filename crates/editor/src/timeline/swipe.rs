//! Рабочее поле под двумя пальцами: на трекпаде Mac его ведут, как лист на столе. Вверх и вниз едут
//! дорожки, вбок — время, а масштаб стоит: его меняет щипок. С ⌘ пальцы меняют высоту дорожек, с ⌥ —
//! громкость элемента. Колеса мыши это не касается.
//!
//! Ровно вдоль оси пальцы не идут никогда, и вслед за лентой качались бы дорожки. Поэтому поле,
//! которое повели вдоль одной оси, едет только по ней, пока пальцы не свернут. Наискосок оно едет,
//! когда наискосок его и ведут.

use egui::{vec2, Event, MouseWheelSource, TouchPhase, Vec2};

/// Столько точек пальцы должны пройти, чтобы стало ясно, куда их ведут.
const CLEAR: f32 = 8.0;
/// Во столько раз ход вдоль оси больше хода поперёк, пока поле едет только по ней.
const STRAIGHT: f32 = 1.5;
/// То же для поля, которое ведут наискосок: дрогнувшие пальцы его не останавливают.
const STRAIGHTENED: f32 = 2.0;
/// За столько секунд прежний ход пальцев забывается…
const MEMORY: f64 = 0.15;
/// …но не раньше, чем они пройдут столько точек: куда ведут медленно, видно не сразу.
const TRAIL: f32 = 30.0;
/// Пальцы стояли столько секунд — куда их поведут теперь, решается заново.
const REST: f64 = 0.3;

/// По какой оси едет поле.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Way {
    /// Вбок, по времени.
    Time,
    /// Вверх и вниз, по дорожкам.
    Tracks,
    /// Наискосок.
    Both,
}

/// Движение двух пальцев по трекпаду.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Swipe {
    /// Двигают пальцами, а не колесом мыши.
    pub(super) on: bool,
    /// Пальцы подняли с разгона: движение гаснет само.
    run: bool,
    /// Пальцы двигались с зажатой клавишей: ⌘ меняет высоту дорожек, ⌥ — громкость элемента.
    with_key: bool,
    /// По какой оси. `None` — пальцы прошли ещё слишком мало.
    way: Option<Way>,
    /// Куда пальцы шли в последние мгновения, точки.
    lately: Vec2,
    /// Когда они сдвинулись в последний раз, секунды часов окна.
    at: f64,
}

impl Swipe {
    /// Узнать из событий кадра, чем двигают: пальцами или колесом мыши. О том, что пальцы коснулись
    /// трекпада, macOS говорит отдельно. Мышь с плавным колесом шлёт такие же мелкие шаги, но без
    /// начала и конца, и остаётся мышью.
    pub(super) fn watch(&mut self, events: &[Event]) {
        for event in events {
            let Event::MouseWheel {
                source,
                phase,
                modifiers,
                ..
            } = event
            else {
                continue;
            };
            let with_key = modifiers.alt || modifiers.command;
            match (source, phase) {
                (MouseWheelSource::Trackpad, TouchPhase::Start) => {
                    *self = Swipe {
                        on: true,
                        with_key,
                        ..Swipe::default()
                    };
                }
                // клавишу отпускают и раньше, чем поднимут пальцы
                (MouseWheelSource::Trackpad, TouchPhase::Move) => self.with_key |= with_key,
                (MouseWheelSource::Momentum, TouchPhase::Start | TouchPhase::Move) => {
                    self.on = true;
                    self.run = true;
                }
                _ => self.on = false,
            }
        }
    }

    /// Поле едет с разгона, а вели его без клавиши. ⌘ нажали уже потом и для другого, для ⌘Z или ⌘S:
    /// высоты дорожек она не меняет.
    pub(super) fn coasts(&self) -> bool {
        self.on && self.run && !self.with_key
    }

    /// Пальцы прошли `by` точек к моменту `now`: на сколько из них едет поле.
    pub(super) fn lead(&mut self, by: Vec2, now: f64) -> Vec2 {
        if self.run && self.with_key {
            // клавишу уже отпустили, а разгон ещё идёт: высота или громкость готовы, и поле стоит
            return Vec2::ZERO;
        }
        let still = (now - self.at).max(0.0);
        self.at = now;
        // разгон везёт поле туда же, куда вели пальцы
        let decided = self.run && self.way.is_some();
        if still > REST && !decided {
            self.way = None;
            self.lately = Vec2::ZERO;
        }
        let fade = (still / MEMORY).min((by.length() / TRAIL) as f64);
        self.lately = self.lately * (-fade).exp() as f32 + by;
        let (time, tracks) = (self.lately.x.abs(), self.lately.y.abs());
        if time.max(tracks) >= CLEAR && !decided {
            let straight = match self.way {
                Some(Way::Both) => STRAIGHTENED,
                _ => STRAIGHT,
            };
            self.way = Some(if time > straight * tracks {
                Way::Time
            } else if tracks > straight * time {
                Way::Tracks
            } else {
                Way::Both
            });
        }
        match self.way {
            Some(Way::Both) => by,
            Some(Way::Time) => vec2(by.x, 0.0),
            Some(Way::Tracks) => vec2(0.0, by.y),
            // первые точки поле проходит по той оси, вдоль которой пальцы прошли больше
            None if time >= tracks => vec2(by.x, 0.0),
            None => vec2(0.0, by.y),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Modifiers, MouseWheelUnit};

    const FRAME: f64 = 1.0 / 60.0;

    fn wheel(source: MouseWheelSource, phase: TouchPhase) -> Event {
        Event::MouseWheel {
            unit: MouseWheelUnit::Point,
            delta: vec2(0.0, 1.0),
            phase,
            source,
            modifiers: Modifiers::NONE,
        }
    }

    /// Пальцы, которые ведут поле кадр за кадром.
    struct Fingers {
        swipe: Swipe,
        now: f64,
    }

    impl Fingers {
        fn down() -> Fingers {
            let mut swipe = Swipe::default();
            swipe.watch(&[wheel(MouseWheelSource::Trackpad, TouchPhase::Start)]);
            Fingers { swipe, now: 10.0 }
        }

        /// Провести `frames` кадров по `by` точек: сколько проехало поле.
        fn go(&mut self, frames: usize, by: impl Fn(usize) -> Vec2) -> Vec2 {
            (0..frames).fold(Vec2::ZERO, |moved, frame| {
                self.now += FRAME;
                moved + self.swipe.lead(by(frame), self.now)
            })
        }
    }

    #[test]
    fn a_crooked_swipe_moves_the_field_straight() {
        // пальцы идут по дуге: сначала под тридцать градусов к оси, потом всё ровнее и чуть обратно
        let arc = |frame: usize| (0.5 - frame as f32 * 0.03) * 12.0;
        let across = Fingers::down().go(30, |frame| vec2(-12.0, arc(frame)));
        assert_eq!(across, vec2(-360.0, 0.0));
        let down = Fingers::down().go(30, |frame| vec2(arc(frame), -12.0));
        assert_eq!(down, vec2(0.0, -360.0));
    }

    #[test]
    fn slow_fingers_do_not_shake_it_either() {
        // первая точка пришлась поперёк, а дальше — вбок
        let mut fingers = Fingers::down();
        let moved = fingers.go(1, |_| vec2(0.0, 1.0)) + fingers.go(60, |_| vec2(1.0, 0.3));
        assert!(moved.x >= 58.0, "время проехало {}", moved.x);
        assert!(moved.y <= 1.6, "дорожки сдвинулись на {}", moved.y);
        // и наискосок поле едет, как бы медленно его ни вели
        let moved = Fingers::down().go(400, |_| vec2(0.2, 0.2));
        assert!(moved.x > 75.0 && moved.y > 70.0, "поле проехало {moved:?}");
    }

    #[test]
    fn a_slanting_swipe_moves_it_both_ways() {
        let mut fingers = Fingers::down();
        // пальцы дрожат: то чуть ровнее, то чуть круче, и начинают почти вбок
        let shaking = |frame: usize| {
            let shake = if frame.is_multiple_of(2) { 3.0 } else { -3.0 };
            vec2(10.0 + shake, -10.0 + shake)
        };
        let moved = fingers.go(30, shaking);
        assert!(moved.x > 280.0 && moved.y < -280.0, "поле проехало {moved:?}");
        // повели ровно вбок — и дорожки больше не качаются
        fingers.go(30, |_| vec2(20.0, 4.0));
        assert_eq!(fingers.go(30, |_| vec2(20.0, 4.0)), vec2(600.0, 0.0));
        // и снова наискосок, не отрывая пальцев: через четверть секунды поле едет и так
        fingers.go(17, |_| vec2(10.0, -10.0));
        assert_eq!(fingers.go(30, |_| vec2(10.0, -10.0)), vec2(300.0, -300.0));
    }

    #[test]
    fn fingers_that_turn_take_the_field_with_them() {
        let mut fingers = Fingers::down();
        assert_eq!(fingers.go(30, |_| vec2(12.0, 1.0)), vec2(360.0, 0.0));
        // не отрывая пальцев, повели вниз, а потом снова вбок
        let down = fingers.go(30, |_| vec2(1.0, 12.0));
        assert!(down.y > 280.0, "дорожки проехали только {}", down.y);
        assert!(down.x < 20.0, "а время — {}", down.x);
        assert_eq!(fingers.go(10, |_| vec2(1.0, 12.0)), vec2(0.0, 120.0));
        let across = fingers.go(30, |_| vec2(-12.0, 1.0));
        assert!(across.x < -280.0, "время проехало только {}", across.x);
        // постояли, не отрывая пальцев: новое движение слушается сразу
        fingers.now += 0.5;
        assert_eq!(fingers.go(1, |_| vec2(0.0, 3.0)), vec2(0.0, 3.0));
    }

    #[test]
    fn the_run_after_the_fingers_keeps_their_way() {
        let lifted = [
            wheel(MouseWheelSource::Trackpad, TouchPhase::End),
            wheel(MouseWheelSource::Momentum, TouchPhase::Start),
        ];
        let mut fingers = Fingers::down();
        fingers.go(20, |_| vec2(20.0, 4.0));
        fingers.swipe.watch(&lifted[..1]);
        assert!(!fingers.swipe.on);
        fingers.swipe.watch(&lifted[1..]);
        assert!(fingers.swipe.on);
        // разгон гаснет медленно, и под конец его шаги меньше точки
        let run = fingers.go(120, |frame| vec2(20.0, 4.0) * 0.96_f32.powi(frame as i32));
        assert!(run.x > 400.0);
        assert_eq!(run.y, 0.0);
        fingers
            .swipe
            .watch(&[wheel(MouseWheelSource::Momentum, TouchPhase::End)]);
        assert!(!fingers.swipe.on);

        // пальцы меняли высоту дорожек с ⌘ или громкость с ⌥: разгон после них поле не везёт
        for modifiers in [Modifiers::COMMAND, Modifiers::ALT] {
            let mut fingers = Fingers::down();
            fingers.swipe.watch(&[
                Event::MouseWheel {
                    unit: MouseWheelUnit::Point,
                    delta: vec2(0.0, 20.0),
                    phase: TouchPhase::Move,
                    source: MouseWheelSource::Trackpad,
                    modifiers,
                },
                wheel(MouseWheelSource::Trackpad, TouchPhase::Move),
            ]);
            fingers.swipe.watch(&lifted);
            assert!(fingers.swipe.on, "и мышью он от этого не становится");
            assert_eq!(fingers.go(30, |_| vec2(0.0, 20.0)), Vec2::ZERO);
        }
    }

    #[test]
    fn a_mouse_is_not_taken_for_fingers() {
        let on = |events: &[Event]| {
            let mut swipe = Swipe::default();
            swipe.watch(events);
            swipe.on
        };
        // колесо в Windows, колесо на Mac и мышь с плавным колесом на Mac
        for source in [
            MouseWheelSource::Unknown,
            MouseWheelSource::Wheel,
            MouseWheelSource::Trackpad,
        ] {
            assert!(!on(&[wheel(source, TouchPhase::Move)]), "{source:?}");
        }
        let fingers = wheel(MouseWheelSource::Trackpad, TouchPhase::Start);
        assert!(on(std::slice::from_ref(&fingers)));
        // за мышь взялись, пока пальцы лежат на трекпаде
        assert!(!on(&[fingers, wheel(MouseWheelSource::Wheel, TouchPhase::Move)]));
    }
}
