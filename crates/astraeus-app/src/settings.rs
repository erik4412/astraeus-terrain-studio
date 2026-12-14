//! Persisted user preferences (eframe storage, `%APPDATA%\Astraeus Terrain Studio`).

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum NavScheme {
    /// Middle drag orbits, Shift+middle or right drag pans.
    MiddleOrbit,
    /// Right drag orbits, middle or Shift+right drag pans.
    RightOrbit,
}

impl NavScheme {
    pub fn label(self) -> &'static str {
        match self {
            NavScheme::MiddleOrbit => "Middle-drag orbit (Blender style)",
            NavScheme::RightOrbit => "Right-drag orbit",
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub nav: NavScheme,
    /// Orbit around the terrain point under the cursor instead of the view centre.
    pub orbit_around_cursor: bool,
    pub zoom_speed: f32,
    pub invert_zoom: bool,
    pub ui_scale: f32,
    pub autosave_minutes: f32,
    pub undo_budget_mb: u32,
    pub recent: Vec<String>,
    pub left_panel: bool,
    pub right_panel: bool,
    pub layers_panel: bool,
    /// Custom shortcuts (F115): command label → "Ctrl+Shift+K", empty = removed.
    pub shortcuts: std::collections::BTreeMap<String, String>,
    /// Light interface theme (F116); the 3D view keeps its own backdrop.
    pub light_theme: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            nav: NavScheme::MiddleOrbit,
            orbit_around_cursor: true,
            zoom_speed: 1.0,
            invert_zoom: false,
            ui_scale: 1.0,
            autosave_minutes: 3.0,
            undo_budget_mb: 768,
            recent: vec![],
            left_panel: true,
            right_panel: true,
            layers_panel: true,
            shortcuts: Default::default(),
            light_theme: false,
        }
    }
}

impl Settings {
    pub fn push_recent(&mut self, path: &str) {
        self.recent.retain(|p| !p.eq_ignore_ascii_case(path));
        self.recent.insert(0, path.to_owned());
        self.recent.truncate(10);
    }
    pub fn sanitized(mut self) -> Self {
        let d = Self::default();
        let fix = |v: f32, lo: f32, hi: f32, def: f32| if v.is_finite() { v.clamp(lo, hi) } else { def };
        self.zoom_speed = fix(self.zoom_speed, 0.1, 5.0, d.zoom_speed);
        self.ui_scale = fix(self.ui_scale, 0.75, 2.0, d.ui_scale);
        self.autosave_minutes = fix(self.autosave_minutes, 0.0, 60.0, d.autosave_minutes);
        self.undo_budget_mb = self.undo_budget_mb.clamp(64, 16_384);
        self.shortcuts.retain(|k, v| k.len() <= 80 && (v.is_empty() || crate::app::parse_shortcut(v).is_some()));
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::{parse_shortcut, shortcut_text};

    #[test]
    fn custom_shortcuts_round_trip_and_bad_ones_are_dropped() {
        for s in ["Ctrl+P", "Ctrl+Shift+K", "Alt+5", "F11", "Shift+Delete"] {
            assert_eq!(shortcut_text(&parse_shortcut(s).unwrap()), s);
        }
        assert!(parse_shortcut("Ctrl+NoSuchKey").is_none() && parse_shortcut("Ctrl+").is_none());
        let mut st = Settings::default();
        st.shortcuts.insert("Undo".into(), "Ctrl+U".into());
        st.shortcuts.insert("Redo".into(), "".into());
        st.shortcuts.insert("Bad".into(), "Hyper+Q".into());
        let st = st.sanitized();
        assert_eq!((st.shortcuts.len(), st.shortcuts.contains_key("Bad")), (2, false));
    }
}
