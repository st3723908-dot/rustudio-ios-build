use egui::{Event, Modifiers, MouseWheelUnit, PointerButton, Pos2, TouchId, TouchPhase, Vec2};
use rustudio_core::time::Instant;

const START_DISTANCE: f32 = 10.0;
const MIN_FLING: f32 = 240.0;
const STOP_SPEED: f32 = 40.0;
const FRICTION: f32 = 3.2;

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
    /// True only on frames where this filter emitted a wheel event owned by a panel.
    panel_scroll_active: bool,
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
            panel_scroll_active: false,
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
    /// Whether the current frame's input was converted into a panel scroll wheel event.
    pub fn panel_scroll_active(&self) -> bool {
        self.panel_scroll_active
    }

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
        let mut emitted_panel_wheel = false;
        self.panel_scroll_active = false;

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
                        TouchPhase::Start if self.id.is_none() => {
                            self.id = Some(*id);
                            self.start = *pos;
                            self.last = *pos;
                            self.held.clear();
                            self.velocity = Vec2::ZERO;
                            self.fling = false;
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
                Event::PointerMoved(_) if self.mode == Mode::Pending => {
                    self.held.push(event);
                }
                Event::PointerMoved(_) if self.mode == Mode::Scrolling => {
                    // Synthetic pointer motion accompanies touch scrolling on
                    // iOS. Passing it through can look like game movement.
                }
                Event::PointerButton { button: PointerButton::Primary, pressed: true, .. } => {
                    if self.mode == Mode::Pending {
                        self.held.push(event);
                    } else if self.mode != Mode::Scrolling {
                        out.push(event);
                    }
                }
                Event::PointerButton { button: PointerButton::Primary, pressed: false, .. } => {
                    match self.mode {
                        Mode::Pending => {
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
            emitted_panel_wheel = true;
            self.velocity = self.velocity * 0.5 + (moved / dt) * 0.5;
            repaint = true;
        } else if self.mode == Mode::Scrolling {
            self.velocity *= 0.6;
        }
        if self.fling && self.mode == Mode::Idle {
            out.push(wheel(self.velocity * dt));
            emitted_panel_wheel = true;
            self.velocity *= (-FRICTION * dt).exp();
            if self.velocity.length() < STOP_SPEED {
                self.fling = false;
                self.velocity = Vec2::ZERO;
            }
            repaint = true;
        }
        self.panel_scroll_active = emitted_panel_wheel;
        raw.events = out;
        repaint
    }

    fn finish(&mut self, fling: bool) {
        self.mode = Mode::Idle;
        self.id = None;
        self.held.clear();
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
        assert!(ts.panel_scroll_active(), "panel scroll must claim the viewport input for this frame");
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
        assert!(ts.panel_scroll_active(), "fling wheel frames must also own viewport input");
        for _ in 0..120 {
            let mut idle = egui::RawInput::default();
            ts.process_with_dt(&mut idle, 0.1, |_| true);
            if !ts.panel_scroll_active() { break; }
        }
        assert!(!ts.panel_scroll_active(), "scroll ownership must release after fling inertia ends");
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
