//! Viewport input state machine, independent of egui so it can be tested.
//!
//! Rules:
//! - Middle drag orbits, Shift+middle or right drag pans, Alt+left orbits
//!   (Alt+Shift+left pans), the wheel zooms about the cursor.
//! - Only an unmodified (or Shift/Ctrl) left press that starts over the
//!   viewport while no other button is held begins a stroke.
//! - While a stroke is active, navigation input is ignored; while navigating,
//!   left presses never start a stroke.
//! - Escape or loss of window focus cancels an active stroke; the left button
//!   must then be released before another stroke can begin.

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PointerFrame {
    /// Pointer position in viewport points (None when outside the window).
    pub pos: Option<[f32; 2]>,
    /// Pointer is over the viewport and no other UI layer covers it.
    pub hovered: bool,
    pub primary_pressed: bool,
    pub primary_down: bool,
    pub middle_pressed: bool,
    pub middle_down: bool,
    pub secondary_pressed: bool,
    pub secondary_down: bool,
    pub delta: [f32; 2],
    pub scroll: f32,
    pub shift: bool,
    pub ctrl: bool,
    pub alt: bool,
    pub focused: bool,
    pub escape: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Action {
    Orbit([f32; 2]),
    Pan([f32; 2]),
    Zoom { factor: f32, at: [f32; 2] },
    StrokeBegin { at: [f32; 2], shift: bool, ctrl: bool },
    StrokeMove { at: Option<[f32; 2]> },
    StrokeEnd,
    StrokeCancel,
    /// Ctrl+click with Flatten: sample the elevation under the cursor.
    SampleElevation { at: [f32; 2] },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Mode {
    #[default]
    Idle,
    Orbit,
    Pan,
    Sculpt,
}

#[derive(Default)]
pub struct Controller {
    mode: Mode,
    /// After a cancel, ignore the left button until it is released.
    wait_primary_release: bool,
}

impl Controller {
    pub fn mode(&self) -> Mode {
        self.mode
    }

    pub fn update(&mut self, f: &PointerFrame, flatten_tool: bool) -> Vec<Action> {
        let mut out = Vec::new();
        if !f.primary_down {
            self.wait_primary_release = false;
        }
        if !f.focused {
            if self.mode == Mode::Sculpt {
                out.push(Action::StrokeCancel);
            }
            self.mode = Mode::Idle;
            return out;
        }
        match self.mode {
            Mode::Sculpt => {
                if f.escape {
                    out.push(Action::StrokeCancel);
                    self.mode = Mode::Idle;
                    self.wait_primary_release = true;
                } else if !f.primary_down {
                    out.push(Action::StrokeEnd);
                    self.mode = Mode::Idle;
                } else {
                    out.push(Action::StrokeMove { at: f.pos });
                }
            }
            Mode::Orbit | Mode::Pan => {
                if !(f.primary_down || f.middle_down || f.secondary_down) {
                    self.mode = Mode::Idle;
                } else if f.delta != [0.0, 0.0] {
                    out.push(if self.mode == Mode::Orbit { Action::Orbit(f.delta) } else { Action::Pan(f.delta) });
                }
            }
            Mode::Idle => {
                let (Some(at), true) = (f.pos, f.hovered) else { return out };
                if f.middle_pressed {
                    self.mode = if f.shift { Mode::Pan } else { Mode::Orbit };
                } else if f.secondary_pressed {
                    self.mode = Mode::Pan;
                } else if f.primary_pressed && !self.wait_primary_release {
                    if f.alt {
                        self.mode = if f.shift { Mode::Pan } else { Mode::Orbit };
                    } else if f.middle_down || f.secondary_down {
                        // Another button is held: never sculpt.
                    } else if f.ctrl && flatten_tool {
                        out.push(Action::SampleElevation { at });
                    } else {
                        self.mode = Mode::Sculpt;
                        out.push(Action::StrokeBegin { at, shift: f.shift, ctrl: f.ctrl });
                    }
                } else if f.scroll != 0.0 {
                    out.push(Action::Zoom { factor: (-f.scroll * 0.0015).exp(), at });
                }
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base() -> PointerFrame {
        PointerFrame { pos: Some([100.0, 100.0]), hovered: true, focused: true, ..Default::default() }
    }

    fn strokes(actions: &[Action]) -> usize {
        actions.iter().filter(|a| matches!(a, Action::StrokeBegin { .. })).count()
    }

    #[test]
    fn navigation_never_sculpts() {
        let mut c = Controller::default();
        let mut all = vec![];
        // Middle-drag orbit, then press left while middle is held.
        all.extend(c.update(&PointerFrame { middle_pressed: true, middle_down: true, ..base() }, false));
        all.extend(c.update(&PointerFrame { middle_down: true, delta: [5.0, 0.0], ..base() }, false));
        all.extend(c.update(&PointerFrame { middle_down: true, primary_pressed: true, primary_down: true, ..base() }, false));
        all.extend(c.update(&PointerFrame { middle_down: true, primary_down: true, delta: [3.0, 1.0], ..base() }, false));
        all.extend(c.update(&PointerFrame { primary_down: true, ..base() }, false));
        all.extend(c.update(&base(), false));
        // Alt+left orbit; right-drag pan; shift+middle pan.
        all.extend(c.update(&PointerFrame { alt: true, primary_pressed: true, primary_down: true, ..base() }, false));
        all.extend(c.update(&PointerFrame { primary_down: true, delta: [2.0, 2.0], ..base() }, false));
        all.extend(c.update(&base(), false));
        all.extend(c.update(&PointerFrame { secondary_pressed: true, secondary_down: true, ..base() }, false));
        all.extend(c.update(&PointerFrame { secondary_down: true, primary_pressed: true, primary_down: true, delta: [1.0, 0.0], ..base() }, false));
        all.extend(c.update(&base(), false));
        all.extend(c.update(&PointerFrame { scroll: 120.0, ..base() }, false));
        assert_eq!(strokes(&all), 0, "{all:?}");
        assert!(all.iter().any(|a| matches!(a, Action::Orbit(_))));
        assert!(all.iter().any(|a| matches!(a, Action::Pan(_))));
        assert!(all.iter().any(|a| matches!(a, Action::Zoom { .. })));
        // Left press while right is still held from before: no stroke.
        let mut c = Controller::default();
        let a = c.update(&PointerFrame { secondary_down: true, primary_pressed: true, primary_down: true, ..base() }, false);
        assert_eq!(strokes(&a), 0);
    }

    #[test]
    fn stroke_lifecycle_and_navigation_ignored_during_stroke() {
        let mut c = Controller::default();
        let a = c.update(&PointerFrame { primary_pressed: true, primary_down: true, ctrl: true, ..base() }, false);
        assert_eq!(a, vec![Action::StrokeBegin { at: [100.0, 100.0], shift: false, ctrl: true }]);
        let a = c.update(&PointerFrame { primary_down: true, middle_pressed: true, middle_down: true, scroll: 50.0, ..base() }, false);
        assert_eq!(a, vec![Action::StrokeMove { at: Some([100.0, 100.0]) }]);
        assert_eq!(c.mode(), Mode::Sculpt);
        let a = c.update(&base(), false);
        assert_eq!(a, vec![Action::StrokeEnd]);
    }

    #[test]
    fn press_outside_viewport_does_nothing() {
        let mut c = Controller::default();
        let a = c.update(&PointerFrame { hovered: false, primary_pressed: true, primary_down: true, ..base() }, false);
        assert!(a.is_empty());
    }

    #[test]
    fn escape_and_focus_loss_cancel() {
        let mut c = Controller::default();
        c.update(&PointerFrame { primary_pressed: true, primary_down: true, ..base() }, false);
        assert_eq!(c.update(&PointerFrame { primary_down: true, escape: true, ..base() }, false), vec![Action::StrokeCancel]);
        // Still holding the button: no new stroke, no end.
        assert!(c.update(&PointerFrame { primary_down: true, ..base() }, false).is_empty());
        assert!(c.update(&PointerFrame { primary_down: true, primary_pressed: true, ..base() }, false).is_empty());
        c.update(&base(), false);
        c.update(&PointerFrame { primary_pressed: true, primary_down: true, ..base() }, false);
        assert_eq!(c.update(&PointerFrame { primary_down: true, focused: false, ..base() }, false), vec![Action::StrokeCancel]);
        assert_eq!(c.mode(), Mode::Idle);
    }

    #[test]
    fn ctrl_click_samples_with_flatten() {
        let mut c = Controller::default();
        let a = c.update(&PointerFrame { primary_pressed: true, primary_down: true, ctrl: true, ..base() }, true);
        assert_eq!(a, vec![Action::SampleElevation { at: [100.0, 100.0] }]);
        assert_eq!(c.mode(), Mode::Idle);
    }
}
