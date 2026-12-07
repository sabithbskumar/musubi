//! Natural scrolling on top of egui's.
//!
//! - Touchpad (egui gets these in points): follows the fingers one-to-one, with no added delay,
//!   and glides on after they lift, slowing down the way phones and GTK apps do. Wayland leaves
//!   this momentum to each app, and egui doesn't do it.
//! - Mouse wheel (in lines): slow notches stay precise; spinning the wheel goes further per
//!   notch, up to [`MAX_GAIN`] times.

use std::collections::VecDeque;

use egui::{Event, MouseWheelUnit, RawInput, Vec2};

/// Points per wheel notch (egui's own default is 40).
const LINE: f32 = 50.0;
/// Below this wheel speed (points per second) notches aren't sped up.
const CALM: f32 = 300.0;
/// How much more speed adds one more times the distance.
const RAMP: f32 = 700.0;
/// The most a wheel notch is multiplied by.
const MAX_GAIN: f32 = 4.0;
/// A pause this long (seconds) starts a new wheel gesture.
const PAUSE: f64 = 0.25;

/// Moving the pointer this far (points) during a glide stops it: a finger is on the touchpad.
const TOUCH_MOVE: f32 = 3.0;
/// No touchpad event for this long (seconds) means the fingers lifted.
const LIFT: f64 = 0.05;
/// How far back (seconds) the release speed is measured over.
const WINDOW: f64 = 0.08;
/// Glides slower than this (points per second) don't start, and stop when they get there.
const MIN_GLIDE: f32 = 60.0;
const MAX_GLIDE: f32 = 8000.0;
/// The glide's speed falls by e every this many seconds.
const TAU: f32 = 0.35;
/// egui smooths (delays) any point step at least this long, so steps are cut smaller.
const SMOOTH_STEP: f32 = 7.5;

#[derive(Default)]
pub struct Accel {
    epoch: Option<std::time::Instant>,
    last_frame: Option<f64>,
    // Wheel.
    last_notch: Option<f64>,
    speed: f32,
    // Touchpad.
    recent: VecDeque<(f64, Vec2)>,
    glide: Vec2,
    /// The pointer's last position, and how far it has moved since the glide started.
    pointer: Option<egui::Pos2>,
    moved: f32,
    repaint_after: Option<f64>,
    /// Set while gliding before the lift is certain: how far the glide has gone so far.
    ahead: Option<Vec2>,
}

impl Accel {
    /// [`Self::apply`] with the time taken from the clock.
    pub fn apply_now(&mut self, input: &mut RawInput) {
        let now = self.epoch.get_or_insert_with(std::time::Instant::now).elapsed().as_secs_f64();
        self.repaint_after = self.apply(input, now);
    }

    /// Asks for the next frame a glide or lift check needs. Call during the frame: egui drops
    /// delayed repaint requests made before the frame starts (in the raw input hook).
    pub fn request_repaint(&self, ctx: &egui::Context) {
        if let Some(after) = self.repaint_after {
            ctx.request_repaint_after(std::time::Duration::from_secs_f64(after));
        }
    }

    /// Rewrites the frame's wheel events in place and adds glide steps. `now` is in seconds.
    /// Returns how soon another frame is needed, if one is.
    pub fn apply(&mut self, input: &mut RawInput, now: f64) -> Option<f64> {
        let dt = self.last_frame.map_or(0.0, |t| (now - t).min(1.0 / 20.0)) as f32;
        self.last_frame = Some(now);
        let mut touching = false;
        let mut out = Vec::with_capacity(input.events.len());
        for e in input.events.drain(..) {
            // Anything that ends a glide lets the pointer catch up first.
            let ends_glide = matches!(e, Event::MouseWheel { .. } | Event::PointerButton { pressed: true, .. } | Event::Key { pressed: true, .. });
            if ends_glide {
                self.glide = Vec2::ZERO;
            }
            match e {
                // Moving the cursor means a finger is on the touchpad again, which catches the
                // glide, as on macOS. That also keeps a glide from carrying on in whatever
                // panel the pointer moves to.
                Event::PointerMoved(p) => {
                    if self.glide != Vec2::ZERO
                        && let Some(prev) = self.pointer
                    {
                        self.moved += (p - prev).length();
                        if self.moved > TOUCH_MOVE {
                            self.glide = Vec2::ZERO;
                            self.ahead = None;
                            self.recent.clear();
                        }
                    }
                    self.pointer = Some(p);
                    out.push(e);
                }
                // Ctrl/Cmd + wheel zooms; leave it alone.
                Event::MouseWheel { modifiers, .. } if modifiers.ctrl || modifiers.command => out.push(e),
                Event::MouseWheel { unit: MouseWheelUnit::Point, delta, modifiers, phase, source } => {
                    touching = true;
                    self.glide = Vec2::ZERO;
                    self.recent.push_back((now, delta));
                    // The fingers were only pausing: take back what the early glide added.
                    let mut d = delta;
                    if let Some(ahead) = &mut self.ahead {
                        for a in 0..2 {
                            if ahead[a] * d[a] > 0.0 {
                                let back = ahead[a].abs().min(d[a].abs()) * d[a].signum();
                                d[a] -= back;
                                ahead[a] -= back;
                            } else {
                                ahead[a] = 0.0;
                            }
                        }
                    }
                    push_points(&mut out, d, modifiers, phase, source);
                }
                Event::MouseWheel { unit: MouseWheelUnit::Line, delta, modifiers, phase, source } => {
                    self.glide = Vec2::ZERO;
                    let points = delta * LINE;
                    let gain = self.wheel_gain(points.length(), now);
                    out.push(Event::MouseWheel { unit: MouseWheelUnit::Point, delta: points * gain, modifiers, phase, source });
                }
                // A click or key press catches a glide, like a finger on a phone.
                Event::PointerButton { pressed: true, .. } | Event::Key { pressed: true, .. } => {
                    self.glide = Vec2::ZERO;
                    self.recent.clear();
                    out.push(e);
                }
                e => out.push(e),
            }
        }
        input.events = out;

        // No touchpad event this frame: the fingers may have lifted. Glide at once (waiting to be
        // sure would stall the page for a few frames), keeping count of how far the glide went
        // ahead in case they were only pausing. After LIFT with no event, they did lift.
        if !touching && let Some(&(last, _)) = self.recent.back() {
            if self.ahead.is_none() {
                self.ahead = Some(Vec2::ZERO);
                self.glide = release_speed(&self.recent, last);
                self.moved = 0.0;
                if self.glide.length() < MIN_GLIDE {
                    self.glide = Vec2::ZERO;
                }
                if self.glide.length() > MAX_GLIDE {
                    self.glide = self.glide.normalized() * MAX_GLIDE;
                }
            }
            if now - last >= LIFT {
                self.recent.clear();
                self.ahead = None;
            }
        }
        if touching {
            self.ahead = None;
        }
        let old = self.recent.iter().take_while(|(t, _)| now - t > WINDOW).count();
        self.recent.drain(..old.min(self.recent.len().saturating_sub(1)));
        if touching {
            // The next frame, if no event comes, starts the glide.
            return Some(0.0);
        }
        if self.glide != Vec2::ZERO {
            let step = self.glide * dt;
            if let Some(ahead) = &mut self.ahead {
                *ahead += step;
            }
            push_points(&mut input.events, step, Default::default(), egui::TouchPhase::Move, egui::MouseWheelSource::Unknown);
            self.glide *= (-dt / TAU).exp();
            if self.glide.length() < MIN_GLIDE {
                self.glide = Vec2::ZERO;
            }
            return Some(0.0);
        }
        None
    }

    /// The multiplier for a wheel notch of `dist` points at time `now`.
    fn wheel_gain(&mut self, dist: f32, now: f64) -> f32 {
        let dt = self.last_notch.map_or(f64::INFINITY, |t| now - t);
        self.last_notch = Some(now);
        if dt > PAUSE {
            self.speed = 0.0;
            return 1.0;
        }
        // Events can land together in one frame; don't treat that as infinite speed.
        let inst = dist / dt.max(1.0 / 120.0) as f32;
        self.speed = 0.6 * self.speed + 0.4 * inst;
        (1.0 + (self.speed - CALM) / RAMP).clamp(1.0, MAX_GAIN)
    }
}

/// The fingers' speed over the last [`WINDOW`] before they lifted at `last`.
fn release_speed(recent: &VecDeque<(f64, Vec2)>, last: f64) -> Vec2 {
    let window: Vec<_> = recent.iter().filter(|(t, _)| last - t <= WINDOW).collect();
    let Some(&&(first, _)) = window.first() else { return Vec2::ZERO };
    // The first event's movement happened before its timestamp, so it doesn't count.
    let span = (last - first) as f32;
    if window.len() < 2 || span <= 0.0 {
        return Vec2::ZERO;
    }
    window[1..].iter().fold(Vec2::ZERO, |sum, (_, d)| sum + *d) / span
}

/// Adds a scroll of `delta` points, cut into steps egui applies at once instead of smoothing.
fn push_points(out: &mut Vec<Event>, delta: Vec2, modifiers: egui::Modifiers, phase: egui::TouchPhase, source: egui::MouseWheelSource) {
    let n = (delta.length() / SMOOTH_STEP).ceil().max(1.0);
    for _ in 0..n as usize {
        out.push(Event::MouseWheel { unit: MouseWheelUnit::Point, delta: delta / n, modifiers, phase, source });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wheel(unit: MouseWheelUnit, y: f32) -> Event {
        Event::MouseWheel {
            unit,
            delta: egui::vec2(0.0, y),
            modifiers: Default::default(),
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Unknown,
        }
    }

    fn total(events: &[Event]) -> f32 {
        events
            .iter()
            .map(|e| match e {
                Event::MouseWheel { delta, .. } => delta.y,
                _ => 0.0,
            })
            .sum()
    }

    /// Feeds `n` events of `step`, `dt` apart, then empty frames at 60 fps for `after` seconds.
    /// Returns (distance while scrolling, distance after).
    fn run(unit: MouseWheelUnit, step: f32, n: usize, dt: f64, after: f64) -> (f32, f32) {
        let mut a = Accel::default();
        let (mut during, mut glide) = (0.0, 0.0);
        let mut t = 0.0;
        for _ in 0..n {
            let mut input = RawInput { events: vec![wheel(unit, step)], ..Default::default() };
            a.apply(&mut input, t);
            assert!(
                input.events.iter().all(|e| matches!(e, Event::MouseWheel { delta, .. } if delta.length() < 8.0) || unit == MouseWheelUnit::Line)
            );
            during += total(&input.events);
            t += dt;
        }
        let end = t + after;
        while t < end {
            let mut input = RawInput::default();
            a.apply(&mut input, t);
            glide += total(&input.events);
            t += 1.0 / 60.0;
        }
        (during, glide)
    }

    #[test]
    fn wheel_speeds_up() {
        // One notch at a time: exactly one line each, and no glide.
        assert_eq!(run(MouseWheelUnit::Line, -1.0, 5, 0.5, 1.0), (-5.0 * LINE, 0.0));
        // Spinning the wheel: further than notches alone, capped.
        let (fast, _) = run(MouseWheelUnit::Line, -1.0, 20, 0.03, 0.0);
        assert!((-20.0 * LINE * MAX_GAIN..-20.0 * LINE * 1.8).contains(&fast), "{fast}");
    }

    #[test]
    fn touchpad_is_one_to_one_then_glides() {
        // Fingers move exactly as far as the touchpad says, even in big steps.
        let (during, glide) = run(MouseWheelUnit::Point, 30.0, 20, 1.0 / 60.0, 3.0);
        assert!((during - 600.0).abs() < 0.01);
        // Then a glide in the same direction: 1800 pt/s with a 0.35 s fall-off goes ~600 pt.
        assert!(glide > 400.0 && glide < 700.0, "{glide}");
        // A slow drag barely glides.
        let (_, glide) = run(MouseWheelUnit::Point, 0.5, 30, 1.0 / 60.0, 3.0);
        assert_eq!(glide, 0.0);
    }

    #[test]
    fn fast_screen_slow_touchpad_stays_one_to_one() {
        // 120 fps, touchpad events every other frame: the early glide in the gaps is taken
        // back, so while the fingers move the page moves exactly as far as they do.
        let mut a = Accel::default();
        let mut moved = 0.0;
        for f in 0..24 {
            let events = if f % 2 == 0 { vec![wheel(MouseWheelUnit::Point, 20.0)] } else { vec![] };
            let mut input = RawInput { events, ..Default::default() };
            a.apply(&mut input, f as f64 / 120.0);
            moved += total(&input.events);
        }
        // 12 events of 20, give or take the early glide in the last gap.
        assert!((moved - 240.0).abs() <= 21.0, "{moved}");
    }

    #[test]
    fn click_catches_glide_and_zoom_is_untouched() {
        let mut a = Accel::default();
        for i in 0..10 {
            a.apply(&mut RawInput { events: vec![wheel(MouseWheelUnit::Point, 30.0)], ..Default::default() }, i as f64 / 60.0);
        }
        a.apply(&mut RawInput::default(), 0.3);
        assert_ne!(a.glide, Vec2::ZERO);
        let click =
            Event::PointerButton { pos: egui::Pos2::ZERO, button: egui::PointerButton::Primary, pressed: true, modifiers: Default::default() };
        let mut input = RawInput { events: vec![click], ..Default::default() };
        a.apply(&mut input, 0.32);
        assert_eq!(total(&input.events), 0.0);
        assert_eq!(a.glide, Vec2::ZERO);

        // Moving the pointer mid-glide goes straight through (hover keeps up) and stops the
        // glide, as a finger on the touchpad would; a pixel of jitter doesn't.
        let mut a = Accel::default();
        let from = egui::pos2(100.0, 100.0);
        a.apply(&mut RawInput { events: vec![Event::PointerMoved(from)], ..Default::default() }, 0.0);
        for i in 1..10 {
            a.apply(&mut RawInput { events: vec![wheel(MouseWheelUnit::Point, 30.0)], ..Default::default() }, i as f64 / 60.0);
        }
        a.apply(&mut RawInput::default(), 0.3);
        a.apply(&mut RawInput { events: vec![Event::PointerMoved(from + egui::vec2(1.0, 0.0))], ..Default::default() }, 0.31);
        assert_ne!(a.glide, Vec2::ZERO);
        let to = egui::pos2(500.0, 10.0);
        let mut input = RawInput { events: vec![Event::PointerMoved(to)], ..Default::default() };
        a.apply(&mut input, 0.32);
        assert!(input.events.iter().any(|e| matches!(e, Event::PointerMoved(p) if *p == to)));
        assert_eq!(a.glide, Vec2::ZERO);
        let mut input = RawInput::default();
        a.apply(&mut input, 0.34);
        assert_eq!(total(&input.events), 0.0);

        let mut input = RawInput { events: vec![wheel(MouseWheelUnit::Line, 1.0)], ..Default::default() };
        if let Event::MouseWheel { modifiers, .. } = &mut input.events[0] {
            modifiers.ctrl = true;
        }
        Accel::default().apply(&mut input, 0.0);
        assert!(matches!(input.events[0], Event::MouseWheel { unit: MouseWheelUnit::Line, .. }));
    }
}
