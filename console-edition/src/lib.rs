//! Platform-neutral controller input contract for LarpStudio Console Edition.
//!
//! Xbox GDK and PlayStation SDK adapters must translate their native input
//! reports into these semantic types. The shared UI never branches on vendor
//! button names.

use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Action {
    NavigateUp,
    NavigateDown,
    NavigateLeft,
    NavigateRight,
    Confirm,
    Back,
    Context,
    Secondary,
    OpenQuickPanel,
    OpenMenu,
    ToggleExplorer,
    ToggleProperties,
    ToggleOutput,
    ToggleToolbox,
    ToggleVault,
    ToggleAssistant,
    FocusScriptEditor,
    FocusViewport,
    CameraOrbit,
    CameraPan,
    CameraZoomIn,
    CameraZoomOut,
    Undo,
    Redo,
    Save,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SemanticButton {
    South,
    East,
    West,
    North,
    View,
    Menu,
    LeftShoulder,
    RightShoulder,
    LeftTrigger,
    RightTrigger,
    LeftStick,
    RightStick,
    DpadUp,
    DpadDown,
    DpadLeft,
    DpadRight,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Stick {
    pub x: f32,
    pub y: f32,
}

impl Stick {
    pub const CENTER: Self = Self { x: 0.0, y: 0.0 };

    pub fn with_deadzone(self, deadzone: f32) -> Self {
        let deadzone = deadzone.clamp(0.0, 0.95);
        let magnitude = (self.x * self.x + self.y * self.y).sqrt();
        if !magnitude.is_finite() || magnitude <= deadzone {
            return Self::CENTER;
        }
        let scaled = ((magnitude - deadzone) / (1.0 - deadzone)).clamp(0.0, 1.0);
        let factor = scaled / magnitude;
        Self {
            x: (self.x * factor).clamp(-1.0, 1.0),
            y: (self.y * factor).clamp(-1.0, 1.0),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ControllerState {
    pub left_stick: Stick,
    pub right_stick: Stick,
    pub south: bool,
    pub east: bool,
    pub west: bool,
    pub north: bool,
    pub view: bool,
    pub menu: bool,
    pub left_shoulder: bool,
    pub right_shoulder: bool,
    pub left_trigger: f32,
    pub right_trigger: f32,
    pub dpad_up: bool,
    pub dpad_down: bool,
    pub dpad_left: bool,
    pub dpad_right: bool,
}

impl Default for ControllerState {
    fn default() -> Self {
        Self {
            left_stick: Stick::CENTER,
            right_stick: Stick::CENTER,
            south: false,
            east: false,
            west: false,
            north: false,
            view: false,
            menu: false,
            left_shoulder: false,
            right_shoulder: false,
            left_trigger: 0.0,
            right_trigger: 0.0,
            dpad_up: false,
            dpad_down: false,
            dpad_left: false,
            dpad_right: false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct InputConfig {
    pub stick_deadzone: f32,
    pub trigger_threshold: f32,
    pub navigation_threshold: f32,
}

impl Default for InputConfig {
    fn default() -> Self {
        Self {
            stick_deadzone: 0.18,
            trigger_threshold: 0.55,
            navigation_threshold: 0.62,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NavigationRepeat {
    initial_delay: Duration,
    repeat_interval: Duration,
    held_for: Duration,
    next_repeat: Duration,
    active: Option<Action>,
}

impl Default for NavigationRepeat {
    fn default() -> Self {
        Self {
            initial_delay: Duration::from_millis(360),
            repeat_interval: Duration::from_millis(105),
            held_for: Duration::ZERO,
            next_repeat: Duration::ZERO,
            active: None,
        }
    }
}

impl NavigationRepeat {
    pub fn update(&mut self, action: Option<Action>, delta: Duration) -> bool {
        if !matches!(
            action,
            Some(Action::NavigateUp | Action::NavigateDown | Action::NavigateLeft | Action::NavigateRight)
        ) {
            self.active = None;
            self.held_for = Duration::ZERO;
            self.next_repeat = Duration::ZERO;
            return false;
        }

        if self.active != action {
            self.active = action;
            self.held_for = Duration::ZERO;
            self.next_repeat = self.initial_delay;
            return true;
        }

        self.held_for += delta;
        if self.held_for >= self.next_repeat {
            self.next_repeat += self.repeat_interval;
            true
        } else {
            false
        }
    }
}

pub fn map_controller(state: ControllerState, config: InputConfig) -> Vec<Action> {
    let mut actions = Vec::with_capacity(12);
    let left = state.left_stick.with_deadzone(config.stick_deadzone);
    let threshold = config.navigation_threshold.clamp(0.1, 0.99);

    if state.dpad_up || left.y < -threshold {
        actions.push(Action::NavigateUp);
    } else if state.dpad_down || left.y > threshold {
        actions.push(Action::NavigateDown);
    }
    if state.dpad_left || left.x < -threshold {
        actions.push(Action::NavigateLeft);
    } else if state.dpad_right || left.x > threshold {
        actions.push(Action::NavigateRight);
    }

    if state.south { actions.push(Action::Confirm); }
    if state.east { actions.push(Action::Back); }
    if state.west { actions.push(Action::Context); }
    if state.north { actions.push(Action::Secondary); }
    if state.view { actions.push(Action::OpenQuickPanel); }
    if state.menu { actions.push(Action::OpenMenu); }
    if state.left_shoulder { actions.push(Action::Undo); }
    if state.right_shoulder { actions.push(Action::Redo); }
    if state.left_trigger >= config.trigger_threshold { actions.push(Action::CameraZoomOut); }
    if state.right_trigger >= config.trigger_threshold { actions.push(Action::CameraZoomIn); }

    let right = state.right_stick.with_deadzone(config.stick_deadzone);
    if right.x.abs() > 0.02 || right.y.abs() > 0.02 {
        actions.push(Action::CameraOrbit);
    }
    actions
}

/// Platform adapter contract. Native Xbox / PlayStation implementations are
/// intentionally kept out of this crate until the corresponding SDK access
/// is authorized.
pub trait ControllerAdapter {
    type Error;

    fn poll(&mut self) -> Result<ControllerState, Self::Error>;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn neutral_controller_produces_no_actions() {
        assert!(map_controller(ControllerState::default(), InputConfig::default()).is_empty());
    }

    #[test]
    fn confirm_and_back_are_semantic_not_vendor_specific() {
        let state = ControllerState { south: true, east: true, ..Default::default() };
        let actions = map_controller(state, InputConfig::default());
        assert!(actions.contains(&Action::Confirm));
        assert!(actions.contains(&Action::Back));
    }

    #[test]
    fn left_stick_navigation_uses_deadzone_and_threshold() {
        let state = ControllerState {
            left_stick: Stick { x: 0.0, y: -0.9 },
            ..Default::default()
        };
        let actions = map_controller(state, InputConfig::default());
        assert!(actions.contains(&Action::NavigateUp));
        let small = ControllerState {
            left_stick: Stick { x: 0.0, y: -0.1 },
            ..Default::default()
        };
        assert!(!map_controller(small, InputConfig::default()).contains(&Action::NavigateUp));
    }

    #[test]
    fn deadzone_scales_and_rejects_invalid_axes() {
        assert_eq!(Stick { x: 0.1, y: 0.0 }.with_deadzone(0.18), Stick::CENTER);
        assert_eq!(Stick { x: f32::NAN, y: 0.0 }.with_deadzone(0.18), Stick::CENTER);
        let output = Stick { x: 1.0, y: 0.0 }.with_deadzone(0.18);
        assert!((output.x - 1.0).abs() < 0.001);
    }

    #[test]
    fn navigation_repeat_fires_immediately_then_after_delay() {
        let mut repeat = NavigationRepeat::default();
        let up = Some(Action::NavigateUp);
        assert!(repeat.update(up, Duration::ZERO));
        assert!(!repeat.update(up, Duration::from_millis(200)));
        assert!(repeat.update(up, Duration::from_millis(170)));
        assert!(!repeat.update(None, Duration::from_millis(10)));
    }

    #[test]
    fn trigger_threshold_is_configurable() {
        let state = ControllerState { right_trigger: 0.8, ..Default::default() };
        assert!(map_controller(state, InputConfig::default()).contains(&Action::CameraZoomIn));
    }
}
