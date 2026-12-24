//! The gamepad, read on its own thread. While the game runs or the window has
//! no focus the thread sleeps and does not look at the controller at all.

use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use gilrs::{Axis, Button, EventType, Gilrs};

use crate::nav::Input;

/// Before a held direction starts repeating, and between repeats.
const DELAY: Duration = Duration::from_millis(400);
const PERIOD: Duration = Duration::from_millis(110);

/// The stick counts as pushed beyond `PUSH` until it falls under `LET_GO`.
const PUSH: f32 = 0.55;
const LET_GO: f32 = 0.35;

/// Turns held directions into repeated presses.
#[derive(Debug, Default)]
pub struct Repeater {
    /// In order of pressing: the last one repeats.
    held: Vec<(Input, Instant)>,
}

impl Repeater {
    /// Returns the press to deliver now, if this is a new one.
    pub fn press(&mut self, input: Input, now: Instant) -> Option<Input> {
        if self.held.iter().any(|(i, _)| *i == input) {
            return None;
        }
        self.held.push((input, now + DELAY));
        Some(input)
    }

    pub fn release(&mut self, input: Input) {
        self.held.retain(|(i, _)| *i != input);
    }

    pub fn clear(&mut self) {
        self.held.clear();
    }

    pub fn next_deadline(&self) -> Option<Instant> {
        self.held.last().map(|(_, at)| *at)
    }

    pub fn tick(&mut self, now: Instant) -> Option<Input> {
        let (input, at) = self.held.last_mut()?;
        if now < *at {
            return None;
        }
        *at = now + PERIOD;
        Some(*input)
    }
}

/// One stick axis seen as two buttons.
#[derive(Debug, Default)]
struct Stick {
    pushed: Option<Input>,
}

impl Stick {
    /// What was let go and what was pushed.
    fn update(&mut self, value: f32, negative: Input, positive: Input) -> [Option<Input>; 2] {
        let next = match self.pushed {
            Some(i) if i == positive && value > LET_GO => Some(i),
            Some(i) if i == negative && value < -LET_GO => Some(i),
            _ if value > PUSH => Some(positive),
            _ if value < -PUSH => Some(negative),
            _ => None,
        };
        if next == self.pushed {
            return [None, None];
        }
        [std::mem::replace(&mut self.pushed, next), next]
    }
}

fn button(b: Button) -> Option<Input> {
    match b {
        Button::DPadUp => Some(Input::Up),
        Button::DPadDown => Some(Input::Down),
        Button::DPadLeft => Some(Input::Left),
        Button::DPadRight => Some(Input::Right),
        Button::South => Some(Input::Accept),
        Button::East => Some(Input::Back),
        Button::Start => Some(Input::Menu),
        Button::Select => Some(Input::System),
        _ => None,
    }
}

/// Lets the interface stop and resume the reading.
#[derive(Clone)]
pub struct Gate(Arc<(Mutex<bool>, Condvar)>);

impl Gate {
    pub fn set(&self, active: bool) {
        *self.0 .0.lock().expect("gate") = active;
        self.0 .1.notify_all();
    }

    fn open(&self) -> bool {
        *self.0 .0.lock().expect("gate")
    }

    fn wait(&self) {
        let mut active = self.0 .0.lock().expect("gate");
        while !*active {
            active = self.0 .1.wait(active).expect("gate");
        }
    }
}

/// Starts reading. `deliver` runs on the reading thread.
pub fn start(deliver: impl Fn(Input) + Send + 'static) -> Gate {
    let gate = Gate(Arc::new((Mutex::new(true), Condvar::new())));
    let thread_gate = gate.clone();
    std::thread::spawn(move || match Gilrs::new() {
        Ok(gilrs) => read(gilrs, &thread_gate, deliver),
        Err(e) => eprintln!("afk-ui: no se puede leer el mando: {e}"),
    });
    gate
}

fn read(mut gilrs: Gilrs, gate: &Gate, deliver: impl Fn(Input)) {
    let mut repeater = Repeater::default();
    let (mut x, mut y) = (Stick::default(), Stick::default());
    loop {
        if !gate.open() {
            gate.wait();
            // What happened meanwhile was meant for the game.
            while gilrs.next_event().is_some() {}
            repeater.clear();
            (x, y) = (Stick::default(), Stick::default());
        }
        // Wakes now and then to notice that the gate closed.
        let timeout = repeater
            .next_deadline()
            .map_or(Duration::from_millis(250), |at| {
                at.saturating_duration_since(Instant::now())
            });
        let event = gilrs.next_event_blocking(Some(timeout));
        if !gate.open() {
            continue;
        }
        let mut changes: [Option<(Input, bool)>; 2] = [None, None];
        match event.map(|e| e.event) {
            Some(EventType::ButtonPressed(b, _)) => changes[0] = button(b).map(|i| (i, true)),
            Some(EventType::ButtonReleased(b, _)) => changes[0] = button(b).map(|i| (i, false)),
            Some(EventType::AxisChanged(axis, value, _)) => {
                let [off, on] = match axis {
                    Axis::LeftStickX | Axis::DPadX => x.update(value, Input::Left, Input::Right),
                    // Up is positive.
                    Axis::LeftStickY | Axis::DPadY => y.update(value, Input::Down, Input::Up),
                    _ => [None, None],
                };
                changes = [off.map(|i| (i, false)), on.map(|i| (i, true))];
            }
            Some(EventType::Disconnected) => repeater.clear(),
            _ => {}
        }
        let now = Instant::now();
        for (input, pressed) in changes.into_iter().flatten() {
            if !pressed {
                repeater.release(input);
            } else if matches!(input, Input::Accept | Input::Back | Input::Menu | Input::System) {
                deliver(input);
            } else if let Some(input) = repeater.press(input, now) {
                deliver(input);
            }
        }
        if let Some(input) = repeater.tick(now) {
            deliver(input);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_held_direction_repeats_after_a_pause() {
        let t = Instant::now();
        let ms = |n| t + Duration::from_millis(n);
        let mut r = Repeater::default();
        assert_eq!(r.press(Input::Right, t), Some(Input::Right));
        assert_eq!(r.press(Input::Right, ms(10)), None);
        assert_eq!(r.tick(ms(399)), None);
        assert_eq!(r.tick(ms(400)), Some(Input::Right));
        assert_eq!(r.tick(ms(450)), None);
        assert_eq!(r.tick(ms(510)), Some(Input::Right));
        r.release(Input::Right);
        assert_eq!(r.tick(ms(2000)), None);
        assert_eq!(r.next_deadline(), None);
    }

    #[test]
    fn the_stick_does_not_flicker_near_the_threshold() {
        let mut s = Stick::default();
        let mut update = |v| s.update(v, Input::Left, Input::Right);
        assert_eq!(update(0.5), [None, None]);
        assert_eq!(update(0.6), [None, Some(Input::Right)]);
        assert_eq!(update(0.4), [None, None]);
        assert_eq!(update(0.3), [Some(Input::Right), None]);
        assert_eq!(update(-0.9), [None, Some(Input::Left)]);
        assert_eq!(update(0.9), [Some(Input::Left), Some(Input::Right)]);
    }
}
