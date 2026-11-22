//! Viewport input state machine, independent of egui so it can be tested.
//!
//! Input ownership:
//! - Navigation (scheme-dependent orbit/pan buttons, Alt+left orbit,
//!   Alt+Shift+left pan, wheel zoom) never edits terrain.
//! - A primary action starts only from a left press over the viewport with no
//!   other button held and Alt released; presses over panels or dialogs never
//!   reach the viewport (`hovered` is false there).
//! - While a primary action runs, navigation input is ignored.
//! - Escape or loss of focus cancels the primary action; the left button must
//!   then be released before another can begin.

use crate::settings::NavScheme;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PointerFrame {
    pub pos: Option<[f32; 2]>,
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
    /// The primary button completed a double click this frame.
    pub double_click: bool,
    /// Pen pressure when available.
    pub pressure: Option<f32>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Action {
    Orbit([f32; 2]),
    Pan([f32; 2]),
    Zoom { factor: f32, at: [f32; 2] },
    /// Navigation drag started at `at` (used to pick an orbit pivot).
    NavStart { at: [f32; 2], orbit: bool },
    StrokeBegin { at: [f32; 2], shift: bool, ctrl: bool },
    StrokeMove { at: Option<[f32; 2]> },
    StrokeEnd,
    StrokeCancel,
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

pub struct Controller {
    mode: Mode,
    wait_primary_release: bool,
    pub scheme: NavScheme,
    pub zoom_speed: f32,
    pub invert_zoom: bool,
}

impl Default for Controller {
    fn default() -> Self {
        Self { mode: Mode::Idle, wait_primary_release: false, scheme: NavScheme::MiddleOrbit, zoom_speed: 1.0, invert_zoom: false }
    }
}

impl Controller {
    pub fn mode(&self) -> Mode {
        self.mode
    }

    /// `ctrl_click_samples`: Ctrl+click samples an elevation instead of starting an action.
    pub fn update(&mut self, f: &PointerFrame, ctrl_click_samples: bool) -> Vec<Action> {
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
                let (orbit_btn, pan_btn) = match self.scheme {
                    NavScheme::MiddleOrbit => (f.middle_pressed, f.secondary_pressed),
                    NavScheme::RightOrbit => (f.secondary_pressed, f.middle_pressed),
                };
                let nav = if orbit_btn {
                    Some(if f.shift { Mode::Pan } else { Mode::Orbit })
                } else if pan_btn {
                    Some(Mode::Pan)
                } else if f.primary_pressed && f.alt && !self.wait_primary_release {
                    Some(if f.shift { Mode::Pan } else { Mode::Orbit })
                } else {
                    None
                };
                if let Some(m) = nav {
                    self.mode = m;
                    out.push(Action::NavStart { at, orbit: m == Mode::Orbit });
                } else if f.primary_pressed && !self.wait_primary_release {
                    if f.middle_down || f.secondary_down {
                        // Another button is held: never edit.
                    } else if f.ctrl && ctrl_click_samples {
                        out.push(Action::SampleElevation { at });
                    } else {
                        self.mode = Mode::Sculpt;
                        out.push(Action::StrokeBegin { at, shift: f.shift, ctrl: f.ctrl });
                    }
                } else if f.scroll != 0.0 {
                    let s = if self.invert_zoom { -f.scroll } else { f.scroll };
                    out.push(Action::Zoom { factor: (-s * 0.0015 * self.zoom_speed).exp(), at });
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
    fn navigation_never_sculpts_in_either_scheme() {
        for scheme in [NavScheme::MiddleOrbit, NavScheme::RightOrbit] {
            let mut c = Controller { scheme, ..Default::default() };
            let mut all = vec![];
            all.extend(c.update(&PointerFrame { middle_pressed: true, middle_down: true, ..base() }, false));
            all.extend(c.update(&PointerFrame { middle_down: true, delta: [5.0, 0.0], ..base() }, false));
            all.extend(c.update(&PointerFrame { middle_down: true, primary_pressed: true, primary_down: true, ..base() }, false));
            all.extend(c.update(&PointerFrame { middle_down: true, primary_down: true, delta: [3.0, 1.0], ..base() }, false));
            all.extend(c.update(&PointerFrame { primary_down: true, ..base() }, false));
            all.extend(c.update(&base(), false));
            all.extend(c.update(&PointerFrame { alt: true, primary_pressed: true, primary_down: true, ..base() }, false));
            all.extend(c.update(&PointerFrame { primary_down: true, delta: [2.0, 2.0], ..base() }, false));
            all.extend(c.update(&base(), false));
            all.extend(c.update(&PointerFrame { secondary_pressed: true, secondary_down: true, ..base() }, false));
            all.extend(c.update(&PointerFrame { secondary_down: true, primary_pressed: true, primary_down: true, delta: [1.0, 0.0], ..base() }, false));
            all.extend(c.update(&base(), false));
            all.extend(c.update(&PointerFrame { scroll: 120.0, ..base() }, false));
            assert_eq!(strokes(&all), 0, "{scheme:?} {all:?}");
            assert!(all.iter().any(|a| matches!(a, Action::Orbit(_))));
            assert!(all.iter().any(|a| matches!(a, Action::Pan(_))));
            assert!(all.iter().any(|a| matches!(a, Action::Zoom { .. })));
        }
    }

    #[test]
    fn panels_never_start_edits() {
        let mut c = Controller::default();
        let a = c.update(&PointerFrame { hovered: false, primary_pressed: true, primary_down: true, ..base() }, false);
        assert!(a.is_empty());
        // Dragging from a panel into the viewport does not start an edit either.
        let a = c.update(&PointerFrame { primary_down: true, ..base() }, false);
        assert!(a.is_empty());
    }

    #[test]
    fn stroke_lifecycle_and_navigation_ignored_during_stroke() {
        let mut c = Controller::default();
        let a = c.update(&PointerFrame { primary_pressed: true, primary_down: true, ctrl: true, ..base() }, false);
        assert_eq!(a, vec![Action::StrokeBegin { at: [100.0, 100.0], shift: false, ctrl: true }]);
        let a = c.update(&PointerFrame { primary_down: true, middle_pressed: true, middle_down: true, scroll: 50.0, ..base() }, false);
        assert_eq!(a, vec![Action::StrokeMove { at: Some([100.0, 100.0]) }]);
        assert_eq!(c.update(&base(), false), vec![Action::StrokeEnd]);
    }

    #[test]
    fn escape_and_focus_loss_cancel() {
        let mut c = Controller::default();
        c.update(&PointerFrame { primary_pressed: true, primary_down: true, ..base() }, false);
        assert_eq!(c.update(&PointerFrame { primary_down: true, escape: true, ..base() }, false), vec![Action::StrokeCancel]);
        assert!(c.update(&PointerFrame { primary_down: true, primary_pressed: true, ..base() }, false).is_empty());
        c.update(&base(), false);
        c.update(&PointerFrame { primary_pressed: true, primary_down: true, ..base() }, false);
        assert_eq!(c.update(&PointerFrame { primary_down: true, focused: false, ..base() }, false), vec![Action::StrokeCancel]);
    }

    #[test]
    fn ctrl_click_samples() {
        let mut c = Controller::default();
        let a = c.update(&PointerFrame { primary_pressed: true, primary_down: true, ctrl: true, ..base() }, true);
        assert_eq!(a, vec![Action::SampleElevation { at: [100.0, 100.0] }]);
    }
}
