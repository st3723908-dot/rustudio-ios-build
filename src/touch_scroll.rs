use egui::{Event, Modifiers, MouseWheelUnit, PointerButton, Pos2, TouchId, TouchPhase, Vec2};
use rustudio_core::time::Instant;

/// Tracks which side owns each pointer gesture before egui routes it to the
/// editor viewport. UI-originated drags remain UI-owned until their release.
#[derive(Default)]
pub struct ViewportGestureGuard {
    ui_touches: Vec<TouchId>,
    ui_pointer: bool,
    pointer_release_pending: bool,
}

#[derive(Default, Debug)]
pub struct ViewportGestureFrame {
    pub ui_touch_ids: Vec<TouchId>,
    pub ui_pointer_owned: bool,
}

impl ViewportGestureGuard {
    pub fn process(
        &mut self,
        events: &[Event],
        viewport: egui::Rect,
        has_active_input: bool,
        mut is_viewport_target: impl FnMut(Pos2) -> bool,
    ) -> ViewportGestureFrame {
        if self.pointer_release_pending {
            self.ui_pointer = false;
            self.pointer_release_pending = false;
        }

        let mut frame_touches = self.ui_touches.clone();
        for event in events {
            match event {
                Event::Touch { id, phase, pos, .. } => match phase {
                    TouchPhase::Start => {
                        self.ui_touches.retain(|other| other != id);
                        frame_touches.retain(|other| other != id);
                        if !viewport.contains(*pos) || !is_viewport_target(*pos) {
                            self.ui_touches.push(*id);
                            frame_touches.push(*id);
                        }
                    }
                    TouchPhase::Move => {
                        if self.ui_touches.contains(id) && !frame_touches.contains(id) {
                            frame_touches.push(*id);
                        }
                    }
                    TouchPhase::End | TouchPhase::Cancel => {
                        if self.ui_touches.contains(id) && !frame_touches.contains(id) {
                            frame_touches.push(*id);
                        }
                        self.ui_touches.retain(|other| other != id);
                    }
                },
                Event::PointerButton { pos, button: PointerButton::Primary, pressed, .. } => {
                    if *pressed {
                        self.ui_pointer = !viewport.contains(*pos) || !is_viewport_target(*pos);
                        self.pointer_release_pending = false;
                    } else if self.ui_pointer {
                        // Keep this frame blocked too; clear on the next frame.
                        self.pointer_release_pending = true;
                    }
                }
                _ => {}
            }
        }

        let ui_pointer_owned = self.ui_pointer || !frame_touches.is_empty();
        if !has_active_input {
            self.ui_touches.clear();
            if !self.pointer_release_pending {
                self.ui_pointer = false;
            }
        }
        ViewportGestureFrame {
            ui_touch_ids: frame_touches,
            ui_pointer_owned,
        }
    }
}


const START_DISTANCE: f32 = 10.0;
const MIN_FLING: f32 = 240.0;
const STOP_SPEED: f32 = 40.0;
const FRICTION: f32 = 3.2;
// Keep input smoothing independent of the display refresh rate. A fixed
// per-frame multiplier made a scroll feel different at 30, 60 and 120 Hz.
const VELOCITY_RESPONSE: f32 = 18.0;
const HOLD_VELOCITY_DECAY: f32 = 10.0;
const MAX_SCROLL_SPEED: f32 = 4_000.0;
const MAX_FLING_STEP: f32 = 120.0;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Idle,
    Pending,
    Scrolling,
    Passing,
}

/// Converts single-finger vertical touch drags over scrollable UI into
/// `Event::MouseWheel` deltas with fling inertia, while passing short taps,
/// horizontal drags, multi-touch gestures, and ineligible regions (viewport,
/// joystick, customizer) through unchanged.
pub struct TouchScroll {
    mode: Mode,
    id: Option<TouchId>,
    start: Pos2,
    last: Pos2,
    held: Vec<Event>,
    velocity: Vec2,
    fling: bool,
    /// The primary touch whose delayed End/Cancel belongs to an intercepted scroll.
    swallow_touch_id: Option<TouchId>,
    /// Secondary fingers that joined after a vertical panel scroll claimed the gesture.
    suppressed_touches: Vec<TouchId>,
    /// True when an eligible panel gesture began as a synthesized mouse press
    /// before the native TouchStart was delivered (or when no Touch event exists).
    pointer_only: bool,
    tick: Instant,
}

impl Default for TouchScroll {
    fn default() -> Self {
        Self {
            mode: Mode::Idle,
            id: None,
            start: Pos2::ZERO,
            last: Pos2::ZERO,
            held: Vec::new(),
            velocity: Vec2::ZERO,
            fling: false,
            swallow_touch_id: None,
            suppressed_touches: Vec::new(),
            pointer_only: false,
            tick: Instant::now(),
        }
    }
}

fn wheel(delta: Vec2) -> Event {
    Event::MouseWheel {
        unit: MouseWheelUnit::Point,
        delta,
        phase: TouchPhase::Move,
        modifiers: Modifiers::NONE,
    }
}

impl TouchScroll {
    pub fn process(&mut self, raw: &mut egui::RawInput, eligible: impl Fn(Pos2) -> bool) -> bool {
        let now = Instant::now();
        let dt = now.duration_since(self.tick).as_secs_f32().clamp(0.008, 0.1);
        self.tick = now;
        self.process_with_dt(raw, dt, eligible)
    }

    fn process_with_dt(
        &mut self,
        raw: &mut egui::RawInput,
        dt: f32,
        eligible: impl Fn(Pos2) -> bool,
    ) -> bool {
        let events = std::mem::take(&mut raw.events);
        // On iOS, egui-winit can report the synthetic mouse press before the
        // native TouchStart in the same frame. Move touch starts ahead of the
        // pointer events so the pending-touch filter owns that press before it
        // can reach the viewport. Preserve order within both groups.
        let mut touch_starts = Vec::new();
        let mut remaining = Vec::with_capacity(events.len());
        for event in events {
            if matches!(&event, Event::Touch { phase: TouchPhase::Start, .. }) {
                touch_starts.push(event);
            } else {
                remaining.push(event);
            }
        }
        touch_starts.extend(remaining);
        let events = touch_starts;
        let mut out = Vec::with_capacity(events.len() + 2);
        let mut moved = Vec2::ZERO;

        for event in events {
            match &event {
                Event::Touch { id, phase, pos, .. } => {
                    if let Some(index) = self.suppressed_touches.iter().position(|other| other == id) {
                        match phase {
                            TouchPhase::End | TouchPhase::Cancel => {
                                self.suppressed_touches.swap_remove(index);
                                continue;
                            }
                            TouchPhase::Move => continue,
                            TouchPhase::Start => {
                                // Recover if an OS drops the previous finger's End.
                                self.suppressed_touches.swap_remove(index);
                            }
                        }
                    }

                    // A release may arrive as a separate native Touch event after
                    // the browser/OS already sent the synthetic pointer release.
                    if self.swallow_touch_id == Some(*id) {
                        match phase {
                            TouchPhase::End | TouchPhase::Cancel | TouchPhase::Move => {
                                if matches!(phase, TouchPhase::End | TouchPhase::Cancel) {
                                    self.swallow_touch_id = None;
                                }
                                continue;
                            }
                            TouchPhase::Start => {
                                // Some mobile event streams can drop the old End.
                                // A reused id starts a new gesture, not a continuation.
                                self.swallow_touch_id = None;
                            }
                        }
                    }

                    match phase {
                        TouchPhase::Start if self.id.is_none() && self.pointer_only && self.mode == Mode::Pending => {
                            // The synthesized pointer-down was received in an
                            // earlier frame. Attach the late native touch without
                            // resetting the original gesture or dropping its press.
                            self.id = Some(*id);
                            self.held.push(event);
                        }
                        TouchPhase::Start if self.id.is_none() && self.pointer_only && self.mode == Mode::Scrolling => {
                            // Pointer motion already established a panel scroll;
                            // consume the late native touch lifecycle too.
                            self.id = Some(*id);
                            self.swallow_touch_id = Some(*id);
                        }
                        TouchPhase::Start if self.id.is_none() && self.pointer_only && self.mode == Mode::Passing => {
                            self.id = Some(*id);
                            out.push(event);
                        }
                        TouchPhase::Start if self.id.is_none() => {
                            self.id = Some(*id);
                            self.start = *pos;
                            self.last = *pos;
                            self.held.clear();
                            self.velocity = Vec2::ZERO;
                            self.fling = false;
                            self.pointer_only = false;
                            self.mode = if eligible(*pos) { Mode::Pending } else { Mode::Passing };
                            if self.mode == Mode::Pending {
                                // Do not let a dock-panel touch reach the game until
                                // it is known to be a tap/drag or a vertical scroll.
                                self.held.push(event);
                            } else {
                                out.push(event);
                            }
                        }
                        TouchPhase::Start if self.id != Some(*id) => {
                            match self.mode {
                                Mode::Pending => {
                                    // Multi-touch started before scroll intent was clear:
                                    // replay the buffered first finger and pass the gesture.
                                    out.append(&mut self.held);
                                    self.mode = Mode::Passing;
                                    out.push(event);
                                }
                                Mode::Scrolling => {
                                    // The vertical scroll already owns this gesture.
                                    // Suppress the second finger through its End/Cancel too.
                                    self.suppressed_touches.push(*id);
                                }
                                Mode::Passing | Mode::Idle => out.push(event),
                            }
                        }
                        TouchPhase::Move if self.id == Some(*id) => {
                            match self.mode {
                                Mode::Pending => {
                                    let travel = *pos - self.start;
                                    if travel.length() > START_DISTANCE {
                                        if travel.y.abs() > travel.x.abs() {
                                            // This touch is now a panel scroll; consume the
                                            // buffered pointer/touch sequence as one gesture.
                                            self.mode = Mode::Scrolling;
                                            self.held.clear();
                                            moved += *pos - self.last;
                                            self.last = *pos;
                                        } else {
                                            // A horizontal drag is not a panel scroll. Replay
                                            // the held start/moves and pass this move unchanged.
                                            self.mode = Mode::Passing;
                                            self.held.push(event);
                                            out.append(&mut self.held);
                                        }
                                    } else {
                                        self.held.push(event);
                                    }
                                }
                                Mode::Scrolling => {
                                    moved += *pos - self.last;
                                    self.last = *pos;
                                }
                                Mode::Passing | Mode::Idle => out.push(event),
                            }
                        }
                        (TouchPhase::End | TouchPhase::Cancel) if self.id == Some(*id) => {
                            match self.mode {
                                Mode::Pending => {
                                    // A tap or a drag too short to classify remains a real
                                    // touch interaction. Replay its original event order.
                                    out.append(&mut self.held);
                                    out.push(event);
                                    self.finish(false);
                                }
                                Mode::Scrolling => {
                                    let fling = matches!(phase, TouchPhase::End)
                                        && self.velocity.length() > MIN_FLING;
                                    self.finish(fling);
                                }
                                Mode::Passing => {
                                    out.push(event);
                                    self.finish(false);
                                }
                                Mode::Idle => out.push(event),
                            }
                        }
                        _ => out.push(event),
                    }
                }
                Event::PointerMoved(pos) if self.mode == Mode::Pending && self.pointer_only => {
                    let travel = *pos - self.start;
                    if travel.length() > START_DISTANCE {
                        if travel.y.abs() > travel.x.abs() {
                            // A pointer-only vertical drag is a panel scroll.
                            // Never forward its held down/move events to gameplay.
                            self.mode = Mode::Scrolling;
                            self.held.clear();
                            moved += *pos - self.last;
                            self.last = *pos;
                        } else {
                            // A horizontal gesture remains a UI drag (e.g. a
                            // horizontally scrolling tab strip), not gameplay.
                            self.mode = Mode::Passing;
                            self.held.push(event);
                            out.append(&mut self.held);
                        }
                    } else {
                        self.held.push(event);
                    }
                }
                Event::PointerMoved(_) if self.mode == Mode::Pending => {
                    self.held.push(event);
                }
                Event::PointerMoved(_) if self.mode == Mode::Scrolling => {
                    // Synthetic pointer motion accompanies touch scrolling on
                    // iOS. Passing it through can look like game movement.
                }
                Event::PointerButton { pos, button: PointerButton::Primary, pressed: true, .. } => {
                    if self.mode == Mode::Pending {
                        self.held.push(event);
                    } else if self.mode == Mode::Idle && eligible(*pos) {
                        // iOS may send the synthesized mouse press in its own
                        // frame before TouchStart. Hold it until the gesture is
                        // classified so it cannot activate the 3D viewport.
                        self.mode = Mode::Pending;
                        self.id = None;
                        self.start = *pos;
                        self.last = *pos;
                        self.held.clear();
                        self.velocity = Vec2::ZERO;
                        self.fling = false;
                        self.pointer_only = true;
                        self.held.push(event);
                    } else if self.mode != Mode::Scrolling {
                        out.push(event);
                    }
                }
                Event::PointerButton { button: PointerButton::Primary, pressed: false, .. } => {
                    match self.mode {
                        Mode::Pending => {
                            // Preserve a tap, but swallow a native TouchEnd if
                            // iOS reports it after the synthesized pointer-up.
                            if self.pointer_only && self.id.is_some() {
                                self.swallow_touch_id = self.id;
                            }
                            out.append(&mut self.held);
                            out.push(event);
                            self.finish(false);
                        }
                        Mode::Scrolling => {
                            let fling = self.velocity.length() > MIN_FLING;
                            // Keep the UI pointer lifecycle balanced, but suppress
                            // this touch's delayed End/Cancel if it arrives afterward.
                            self.swallow_touch_id = self.id;
                            self.finish(fling);
                            out.push(event);
                        }
                        Mode::Passing => {
                            out.push(event);
                            self.finish(false);
                        }
                        Mode::Idle => out.push(event),
                    }
                }
                _ => out.push(event),
            }
        }

        let mut repaint = false;
        if moved != Vec2::ZERO {
            // ScrollArea determines wheel ownership using the current pointer
            // hover position. Keep the finger position on the UI layer so the
            // wheel is consumed by the panel, but never forward a pressed pointer
            // or the raw touch drag into the 3D viewport.
            out.push(Event::PointerMoved(self.last));
            out.push(wheel(moved));
            let mut instantaneous = moved / dt;
            let speed = instantaneous.length();
            if speed > MAX_SCROLL_SPEED {
                instantaneous *= MAX_SCROLL_SPEED / speed;
            }
            let alpha = 1.0 - (-VELOCITY_RESPONSE * dt).exp();
            self.velocity += (instantaneous - self.velocity) * alpha;
            repaint = true;
        } else if self.mode == Mode::Scrolling {
            // A stationary finger slows the fling estimate by elapsed time,
            // not by a fixed amount per rendered frame.
            self.velocity *= (-HOLD_VELOCITY_DECAY * dt).exp();
        }
        if self.fling && self.mode == Mode::Idle {
            let mut step = self.velocity * dt;
            // A delayed iOS frame must not emit one enormous wheel event and
            // jump several screens. Normal 60/120 Hz scrolling is unaffected.
            let step_len = step.length();
            if step_len > MAX_FLING_STEP {
                step *= MAX_FLING_STEP / step_len;
            }
            out.push(wheel(step));
            self.velocity *= (-FRICTION * dt).exp();
            if self.velocity.length() < STOP_SPEED {
                self.fling = false;
                self.velocity = Vec2::ZERO;
            }
            repaint = true;
        }
        raw.events = out;
        repaint
    }

    fn finish(&mut self, fling: bool) {
        self.mode = Mode::Idle;
        self.id = None;
        self.held.clear();
        self.pointer_only = false;
        self.fling = fling;
        if !fling {
            self.velocity = Vec2::ZERO;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{PointerButton, TouchDeviceId};

    fn touch(id: u64, phase: TouchPhase, x: f32, y: f32) -> Event {
        Event::Touch {
            device_id: TouchDeviceId(1),
            id: TouchId(id),
            phase,
            pos: Pos2::new(x, y),
            force: None,
        }
    }

    fn ptr_btn(pressed: bool, x: f32, y: f32) -> Event {
        Event::PointerButton {
            pos: Pos2::new(x, y),
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        }
    }

    #[test]
    fn ui_touch_drag_stays_out_of_viewport_after_crossing_into_view() {
        let mut guard = ViewportGestureGuard::default();
        let view = egui::Rect::from_min_max(Pos2::new(100.0, 0.0), Pos2::new(500.0, 400.0));
        let start = [touch(51, TouchPhase::Start, 40.0, 180.0)];
        let frame = guard.process(&start, view, true, |p| p.x >= 100.0);
        assert!(frame.ui_touch_ids.contains(&TouchId(51)));
        assert!(frame.ui_pointer_owned);

        let moved = [touch(51, TouchPhase::Move, 180.0, 180.0)];
        let frame = guard.process(&moved, view, true, |p| p.x >= 100.0);
        assert!(
            frame.ui_touch_ids.contains(&TouchId(51)),
            "moving a finger from a dock onto the 3D view must not transfer camera ownership"
        );

        let ended = [touch(51, TouchPhase::End, 180.0, 180.0)];
        let frame = guard.process(&ended, view, false, |p| p.x >= 100.0);
        assert!(frame.ui_touch_ids.contains(&TouchId(51)));
        let frame = guard.process(&[], view, false, |p| p.x >= 100.0);
        assert!(!frame.ui_pointer_owned);
        assert!(frame.ui_touch_ids.is_empty());
    }

    #[test]
    fn ui_pointer_drag_stays_blocked_until_release_frame_finishes() {
        let mut guard = ViewportGestureGuard::default();
        let view = egui::Rect::from_min_max(Pos2::new(100.0, 0.0), Pos2::new(500.0, 400.0));
        let press = [ptr_btn(true, 30.0, 170.0)];
        assert!(guard.process(&press, view, true, |p| p.x >= 100.0).ui_pointer_owned);

        let move_into_view = [Event::PointerMoved(Pos2::new(250.0, 170.0))];
        assert!(guard.process(&move_into_view, view, true, |p| p.x >= 100.0).ui_pointer_owned);

        let release = [ptr_btn(false, 250.0, 170.0)];
        assert!(guard.process(&release, view, false, |p| p.x >= 100.0).ui_pointer_owned);
        assert!(!guard.process(&[], view, false, |p| p.x >= 100.0).ui_pointer_owned);
    }

    #[test]
    fn viewport_origin_gesture_remains_eligible_for_camera() {
        let mut guard = ViewportGestureGuard::default();
        let view = egui::Rect::from_min_max(Pos2::new(100.0, 0.0), Pos2::new(500.0, 400.0));
        let start = [touch(52, TouchPhase::Start, 200.0, 180.0)];
        let frame = guard.process(&start, view, true, |p| p.x >= 100.0);
        assert!(!frame.ui_pointer_owned);
        assert!(frame.ui_touch_ids.is_empty());
        let moved = [touch(52, TouchPhase::Move, 260.0, 180.0)];
        let frame = guard.process(&moved, view, true, |p| p.x >= 100.0);
        assert!(!frame.ui_pointer_owned);
    }

    #[test]
    fn short_tap_passes_press_and_release() {
        let mut ts = TouchScroll::default();
        let mut raw = egui::RawInput {
            events: vec![touch(1, TouchPhase::Start, 50.0, 50.0), ptr_btn(true, 50.0, 50.0)],
            ..Default::default()
        };
        assert!(!ts.process_with_dt(&mut raw, 0.016, |_| true));
        assert!(raw.events.is_empty(), "pending touch events must not reach the game before the gesture is classified");

        let mut raw = egui::RawInput {
            events: vec![touch(1, TouchPhase::End, 52.0, 52.0), ptr_btn(false, 52.0, 52.0)],
            ..Default::default()
        };
        assert!(!ts.process_with_dt(&mut raw, 0.016, |_| true));
        let buttons: Vec<bool> = raw
            .events
            .iter()
            .filter_map(|e| match e {
                Event::PointerButton { pressed, .. } => Some(*pressed),
                _ => None,
            })
            .collect();
        assert_eq!(buttons, vec![true, false]);
        let phases: Vec<TouchPhase> = raw.events.iter().filter_map(|e| match e {
            Event::Touch { phase, .. } => Some(*phase),
            _ => None,
        }).collect();
        assert_eq!(phases, vec![TouchPhase::Start, TouchPhase::End]);
    }


    #[test]
    fn pointer_press_before_touch_start_is_buffered_before_viewport_can_drag() {
        let mut ts = TouchScroll::default();
        let mut raw = egui::RawInput {
            // Some iOS event batches put the synthesized mouse-down first.
            events: vec![
                ptr_btn(true, 50.0, 200.0),
                touch(31, TouchPhase::Start, 50.0, 200.0),
            ],
            ..Default::default()
        };
        ts.process_with_dt(&mut raw, 0.016, |_| true);
        assert!(
            raw.events.is_empty(),
            "the reordered touch start must claim the synthetic press before it reaches game input"
        );

        let mut raw = egui::RawInput {
            events: vec![
                egui::Event::PointerMoved(Pos2::new(50.0, 160.0)),
                touch(31, TouchPhase::Move, 50.0, 160.0),
            ],
            ..Default::default()
        };
        ts.process_with_dt(&mut raw, 0.016, |_| true);
        assert!(raw.events.iter().any(|e| matches!(e, Event::MouseWheel { .. })));
        assert!(!raw.events.iter().any(|e| matches!(
            e,
            Event::PointerButton { pressed: true, .. } | Event::Touch { .. }
        )), "a panel scroll must never forward the synthetic press or raw touch drag");
    }

    #[test]
    fn pointer_only_vertical_panel_drag_never_reaches_game_input() {
        let mut ts = TouchScroll::default();
        let mut raw = egui::RawInput {
            events: vec![ptr_btn(true, 50.0, 200.0)],
            ..Default::default()
        };
        ts.process_with_dt(&mut raw, 0.016, |_| true);
        assert!(
            raw.events.is_empty(),
            "an eligible panel mouse-down must be held even when TouchStart is missing"
        );

        let mut raw = egui::RawInput {
            events: vec![Event::PointerMoved(Pos2::new(50.0, 160.0))],
            ..Default::default()
        };
        assert!(ts.process_with_dt(&mut raw, 0.016, |_| true));
        assert!(
            raw.events.iter().any(|e| matches!(e, Event::MouseWheel { .. })),
            "a pointer-only vertical drag must scroll the panel"
        );
        assert!(
            !raw.events.iter().any(|e| matches!(e, Event::PointerButton { pressed: true, .. })),
            "the held pointer press must never reach gameplay"
        );

        let mut raw = egui::RawInput {
            events: vec![ptr_btn(false, 50.0, 160.0)],
            ..Default::default()
        };
        ts.process_with_dt(&mut raw, 0.016, |_| true);
        assert_eq!(
            raw.events.iter().filter(|e| matches!(e, Event::PointerButton { pressed: false, .. })).count(),
            1,
            "the UI still receives one release so it cannot get stuck pressed"
        );
        assert!(
            !raw.events.iter().any(|e| matches!(e, Event::PointerButton { pressed: true, .. }))
        );
    }

    #[test]
    fn pointer_first_press_can_attach_late_native_touch_start() {
        let mut ts = TouchScroll::default();
        let mut raw = egui::RawInput {
            events: vec![ptr_btn(true, 50.0, 200.0)],
            ..Default::default()
        };
        ts.process_with_dt(&mut raw, 0.016, |_| true);
        assert!(raw.events.is_empty());

        let mut raw = egui::RawInput {
            events: vec![touch(41, TouchPhase::Start, 50.0, 198.0)],
            ..Default::default()
        };
        ts.process_with_dt(&mut raw, 0.016, |_| true);
        assert!(
            raw.events.is_empty(),
            "a late TouchStart must join the pointer-first gesture rather than restarting it"
        );

        let mut raw = egui::RawInput {
            events: vec![touch(41, TouchPhase::Move, 50.0, 158.0)],
            ..Default::default()
        };
        assert!(ts.process_with_dt(&mut raw, 0.016, |_| true));
        assert!(raw.events.iter().any(|e| matches!(e, Event::MouseWheel { .. })));
        assert!(!raw.events.iter().any(|e| matches!(
            e,
            Event::Touch { .. } | Event::PointerButton { pressed: true, .. }
        )));
    }

    #[test]
    fn pointer_only_tap_still_reaches_the_panel_as_a_click() {
        let mut ts = TouchScroll::default();
        let mut raw = egui::RawInput {
            events: vec![ptr_btn(true, 50.0, 200.0)],
            ..Default::default()
        };
        ts.process_with_dt(&mut raw, 0.016, |_| true);
        assert!(raw.events.is_empty());

        let mut raw = egui::RawInput {
            events: vec![ptr_btn(false, 50.0, 200.0)],
            ..Default::default()
        };
        ts.process_with_dt(&mut raw, 0.016, |_| true);
        let buttons: Vec<bool> = raw.events.iter().filter_map(|e| match e {
            Event::PointerButton { button: PointerButton::Primary, pressed, .. } => Some(*pressed),
            _ => None,
        }).collect();
        assert_eq!(buttons, vec![true, false], "tap down/up must replay as one click");
    }

    #[test]
    fn velocity_filter_is_consistent_at_different_frame_rates() {
        let mut fast = TouchScroll::default();
        fast.mode = Mode::Scrolling;
        fast.id = Some(TouchId(81));
        fast.last = Pos2::ZERO;
        for y in [16.0, 32.0] {
            let mut raw = egui::RawInput {
                events: vec![touch(81, TouchPhase::Move, 0.0, y)],
                ..Default::default()
            };
            fast.process_with_dt(&mut raw, 0.016, |_| true);
        }

        let mut slow = TouchScroll::default();
        slow.mode = Mode::Scrolling;
        slow.id = Some(TouchId(82));
        slow.last = Pos2::ZERO;
        let mut raw = egui::RawInput {
            events: vec![touch(82, TouchPhase::Move, 0.0, 32.0)],
            ..Default::default()
        };
        slow.process_with_dt(&mut raw, 0.032, |_| true);

        assert!(
            (fast.velocity.y - slow.velocity.y).abs() < 0.1,
            "velocity should depend on elapsed time, not frame count: fast={} slow={}",
            fast.velocity.y,
            slow.velocity.y
        );
    }

    #[test]
    fn stationary_drag_decay_is_time_based() {
        let mut fast = TouchScroll::default();
        fast.mode = Mode::Scrolling;
        fast.id = Some(TouchId(83));
        fast.velocity = Vec2::new(900.0, -1200.0);
        for _ in 0..2 {
            let mut raw = egui::RawInput::default();
            fast.process_with_dt(&mut raw, 0.016, |_| true);
        }

        let mut slow = TouchScroll::default();
        slow.mode = Mode::Scrolling;
        slow.id = Some(TouchId(84));
        slow.velocity = Vec2::new(900.0, -1200.0);
        let mut raw = egui::RawInput::default();
        slow.process_with_dt(&mut raw, 0.032, |_| true);

        assert!((fast.velocity - slow.velocity).length() < 0.01);
    }

    #[test]
    fn fling_step_is_bounded_after_a_slow_frame() {
        let mut ts = TouchScroll::default();
        ts.fling = true;
        ts.velocity = Vec2::new(4_000.0, 0.0);
        let mut raw = egui::RawInput::default();
        assert!(ts.process_with_dt(&mut raw, 0.1, |_| true));
        let delta = raw.events.iter().find_map(|event| match event {
            Event::MouseWheel { delta, .. } => Some(*delta),
            _ => None,
        }).expect("a fling frame emits a wheel delta");
        assert!(delta.length() <= MAX_FLING_STEP + 1e-4);
    }

    #[test]
    fn vertical_drag_emits_wheel_and_fling_without_click() {
        let mut ts = TouchScroll::default();
        let mut raw = egui::RawInput {
            events: vec![touch(1, TouchPhase::Start, 50.0, 200.0), ptr_btn(true, 50.0, 200.0)],
            ..Default::default()
        };
        ts.process_with_dt(&mut raw, 0.016, |_| true);
        assert!(raw.events.is_empty(), "the initial touch and synthetic press must be buffered");

        let mut raw = egui::RawInput {
            events: vec![
                touch(1, TouchPhase::Move, 50.0, 160.0),
                egui::Event::PointerMoved(Pos2::new(50.0, 160.0)),
            ],
            ..Default::default()
        };
        assert!(ts.process_with_dt(&mut raw, 0.016, |_| true));
        assert!(raw.events.iter().any(|e| matches!(
            e,
            Event::MouseWheel { delta, .. } if delta.y < -30.0
        )));
        assert!(raw.events.iter().any(|e| matches!(
            e,
            Event::PointerMoved(pos) if *pos == Pos2::new(50.0, 160.0)
        )), "ScrollArea needs the finger's current hover position to claim the wheel");
        assert!(!raw.events.iter().any(|e| matches!(
            e,
            Event::Touch { .. } | Event::PointerButton { pressed: true, .. }
        )), "panel-scroll touch must not forward a pressed pointer or raw touch drag into the viewport");

        let mut raw = egui::RawInput {
            events: vec![touch(1, TouchPhase::End, 50.0, 160.0), ptr_btn(false, 50.0, 160.0)],
            ..Default::default()
        };
        assert!(ts.process_with_dt(&mut raw, 0.016, |_| true));
        assert!(!raw.events.iter().any(|e| matches!(
            e,
            Event::Touch { .. } | Event::PointerMoved(_)
        )), "ending a scroll must not send touch or pointer motion to gameplay");
        let releases = raw.events.iter().filter(|e| matches!(
            e,
            Event::PointerButton { pressed: false, .. }
        )).count();
        assert_eq!(releases, 1, "forward the release so the dock UI clears its pressed state");
        assert!(!raw.events.iter().any(|e| matches!(
            e,
            Event::PointerButton { pressed: true, .. }
        )));
        assert!(raw.events.iter().any(|e| matches!(e, Event::MouseWheel { .. })));
    }

    #[test]
    fn pointer_release_reaches_ui_before_touch_end_is_consumed() {
        let mut ts = TouchScroll::default();
        let mut raw = egui::RawInput {
            events: vec![touch(7, TouchPhase::Start, 80.0, 220.0), ptr_btn(true, 80.0, 220.0)],
            ..Default::default()
        };
        ts.process_with_dt(&mut raw, 0.016, |_| true);
        assert!(raw.events.is_empty());

        let mut raw = egui::RawInput {
            events: vec![touch(7, TouchPhase::Move, 80.0, 170.0)],
            ..Default::default()
        };
        assert!(ts.process_with_dt(&mut raw, 0.016, |_| true));
        assert!(!raw.events.iter().any(|e| matches!(e, Event::Touch { .. })));

        // Some iOS/browser input streams deliver pointerup before touchend.
        let mut raw = egui::RawInput {
            events: vec![ptr_btn(false, 80.0, 170.0)],
            ..Default::default()
        };
        ts.process_with_dt(&mut raw, 0.016, |_| true);
        assert!(raw.events.iter().any(|e| matches!(
            e,
            Event::PointerButton { pressed: false, .. }
        )), "the UI must receive pointer-up to avoid a stuck pressed state");

        let mut raw = egui::RawInput {
            events: vec![touch(7, TouchPhase::End, 80.0, 170.0)],
            ..Default::default()
        };
        ts.process_with_dt(&mut raw, 0.016, |_| true);
        assert!(!raw.events.iter().any(|e| matches!(e, Event::Touch { .. })));
    }

    #[test]
    fn reused_touch_id_starts_a_new_gesture_after_missing_end() {
        let mut ts = TouchScroll::default();
        let mut raw = egui::RawInput {
            events: vec![touch(9, TouchPhase::Start, 80.0, 220.0), ptr_btn(true, 80.0, 220.0)],
            ..Default::default()
        };
        ts.process_with_dt(&mut raw, 0.016, |_| true);

        let mut raw = egui::RawInput {
            events: vec![touch(9, TouchPhase::Move, 80.0, 170.0)],
            ..Default::default()
        };
        ts.process_with_dt(&mut raw, 0.016, |_| true);
        let mut raw = egui::RawInput {
            events: vec![ptr_btn(false, 80.0, 170.0)],
            ..Default::default()
        };
        ts.process_with_dt(&mut raw, 0.016, |_| true);

        // The pointer-up arrived, but the OS dropped TouchEnd. The same
        // TouchId may be reused by the next physical gesture.
        let mut raw = egui::RawInput {
            events: vec![touch(9, TouchPhase::Start, 260.0, 220.0)],
            ..Default::default()
        };
        ts.process_with_dt(&mut raw, 0.016, |_| true);

        let mut raw = egui::RawInput {
            events: vec![touch(9, TouchPhase::End, 260.0, 220.0), ptr_btn(false, 260.0, 220.0)],
            ..Default::default()
        };
        ts.process_with_dt(&mut raw, 0.016, |_| true);
        assert!(raw.events.iter().any(|e| matches!(e, Event::Touch { phase: TouchPhase::Start, .. })));
        assert!(raw.events.iter().any(|e| matches!(e, Event::Touch { phase: TouchPhase::End, .. })));
    }

    #[test]
    fn secondary_fingers_do_not_leak_into_game_input_during_panel_scroll() {
        let mut ts = TouchScroll::default();
        let mut raw = egui::RawInput {
            events: vec![touch(21, TouchPhase::Start, 80.0, 220.0), ptr_btn(true, 80.0, 220.0)],
            ..Default::default()
        };
        ts.process_with_dt(&mut raw, 0.016, |_| true);

        let mut raw = egui::RawInput {
            events: vec![touch(21, TouchPhase::Move, 80.0, 170.0)],
            ..Default::default()
        };
        ts.process_with_dt(&mut raw, 0.016, |_| true);

        let mut raw = egui::RawInput {
            events: vec![touch(22, TouchPhase::Start, 260.0, 220.0)],
            ..Default::default()
        };
        ts.process_with_dt(&mut raw, 0.016, |_| true);
        assert!(!raw.events.iter().any(|e| matches!(e, Event::Touch { .. })));

        let mut raw = egui::RawInput {
            events: vec![
                touch(22, TouchPhase::Move, 280.0, 210.0),
                touch(22, TouchPhase::End, 280.0, 210.0),
                touch(21, TouchPhase::End, 80.0, 170.0),
                ptr_btn(false, 80.0, 170.0),
            ],
            ..Default::default()
        };
        ts.process_with_dt(&mut raw, 0.016, |_| true);
        assert!(!raw.events.iter().any(|e| matches!(e, Event::Touch { .. })));
        assert!(raw.events.iter().any(|e| matches!(
            e,
            Event::PointerButton { pressed: false, .. }
        )));
        assert!(!raw.events.iter().any(|e| matches!(
            e,
            Event::PointerButton { pressed: true, .. }
        )));
    }

    #[test]
    fn cancel_forwards_the_later_synthetic_pointer_release() {
        let mut ts = TouchScroll::default();
        let mut raw = egui::RawInput {
            events: vec![touch(11, TouchPhase::Start, 80.0, 220.0), ptr_btn(true, 80.0, 220.0)],
            ..Default::default()
        };
        ts.process_with_dt(&mut raw, 0.016, |_| true);

        let mut raw = egui::RawInput {
            events: vec![touch(11, TouchPhase::Move, 80.0, 170.0)],
            ..Default::default()
        };
        ts.process_with_dt(&mut raw, 0.016, |_| true);

        let mut raw = egui::RawInput {
            events: vec![touch(11, TouchPhase::Cancel, 80.0, 170.0)],
            ..Default::default()
        };
        ts.process_with_dt(&mut raw, 0.016, |_| true);

        let mut raw = egui::RawInput {
            events: vec![ptr_btn(false, 80.0, 170.0)],
            ..Default::default()
        };
        ts.process_with_dt(&mut raw, 0.016, |_| true);
        assert!(raw.events.iter().any(|e| matches!(
            e,
            Event::PointerButton { pressed: false, .. }
        )), "the cancel path must not strand the editor's pointer button");

    }

    #[test]
    fn horizontal_drag_passes_through_without_scrolling() {
        let mut ts = TouchScroll::default();
        let mut raw = egui::RawInput {
            events: vec![touch(1, TouchPhase::Start, 50.0, 200.0), ptr_btn(true, 50.0, 200.0)],
            ..Default::default()
        };
        ts.process_with_dt(&mut raw, 0.016, |_| true);

        let mut raw = egui::RawInput {
            events: vec![touch(1, TouchPhase::Move, 80.0, 202.0)],
            ..Default::default()
        };
        assert!(!ts.process_with_dt(&mut raw, 0.016, |_| true));
        assert!(raw.events.iter().any(|e| matches!(e, Event::PointerButton { pressed: true, .. })));
        assert!(raw.events.iter().any(|e| matches!(e, Event::Touch { phase: TouchPhase::Start, .. })));
        assert!(raw.events.iter().any(|e| matches!(e, Event::Touch { phase: TouchPhase::Move, .. })));
        assert!(!raw.events.iter().any(|e| matches!(e, Event::MouseWheel { .. })));
    }

    #[test]
    fn ineligible_region_passes_immediately() {
        let mut ts = TouchScroll::default();
        let mut raw = egui::RawInput {
            events: vec![touch(1, TouchPhase::Start, 10.0, 10.0), ptr_btn(true, 10.0, 10.0)],
            ..Default::default()
        };
        assert!(!ts.process_with_dt(&mut raw, 0.016, |_| false));
        assert!(raw.events.iter().any(|e| matches!(e, Event::PointerButton { pressed: true, .. })));
    }
}
