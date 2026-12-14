//! Gameplay markers (Pro). Data only: they never change terrain.
//!
//! * Point markers (F5): spawn, town, checkpoint, landmark → `marker.point` v1.
//! * Span markers (F7): bridge and tunnel between two points of a road or path, with width and height →
//!   `marker.span` v1.
//!
//! The Astraeus Link plugin creates one named, anchored, non-colliding Part per marker in
//! `Workspace/AstraeusMarkers` (docs/link-package.md).

use serde::{Deserialize, Serialize};

use crate::heightfield::MAX_ABS_COORD;

/// Markers a project may hold.
pub const MAX_MARKERS: usize = 4096;
/// Default clearance (bridge) or interior height (tunnel), studs.
pub const DEFAULT_SPAN_HEIGHT: f32 = 12.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MarkerKind {
    Spawn,
    Town,
    Checkpoint,
    Landmark,
    Bridge,
    Tunnel,
}

impl MarkerKind {
    /// Kinds placed by clicking (one position).
    pub const POINTS: [MarkerKind; 4] = [MarkerKind::Spawn, MarkerKind::Town, MarkerKind::Checkpoint, MarkerKind::Landmark];

    pub fn label(self) -> &'static str {
        match self {
            MarkerKind::Spawn => "Spawn",
            MarkerKind::Town => "Town",
            MarkerKind::Checkpoint => "Checkpoint",
            MarkerKind::Landmark => "Landmark",
            MarkerKind::Bridge => "Bridge",
            MarkerKind::Tunnel => "Tunnel",
        }
    }

    /// Spans (bridge, tunnel) have an end point, width and height.
    pub fn is_span(self) -> bool {
        matches!(self, MarkerKind::Bridge | MarkerKind::Tunnel)
    }

    /// Display colour (sRGB) in the editor and for the Studio part.
    pub fn color(self) -> [u8; 3] {
        match self {
            MarkerKind::Spawn => [60, 200, 90],
            MarkerKind::Town => [230, 170, 50],
            MarkerKind::Checkpoint => [70, 150, 240],
            MarkerKind::Landmark => [200, 80, 200],
            MarkerKind::Bridge => [160, 120, 80],
            MarkerKind::Tunnel => [110, 110, 120],
        }
    }
}

/// The extent of a bridge or tunnel: from the marker's `position` to `end`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Span {
    /// World x, elevation relative to the datum, world z.
    pub end: [f32; 3],
    pub width: f32,
    /// Bridge: clearance under the deck; tunnel: interior height.
    pub height: f32,
    /// uuid of the road or path spline it was placed on, if any.
    #[serde(default)]
    pub spline: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Marker {
    pub id: u64,
    /// Stable identity across edits and exports (`marker:<uuid>`).
    pub uuid: String,
    pub kind: MarkerKind,
    pub name: String,
    /// World x, elevation relative to the datum (`origin.y`), world z. A span's start.
    pub position: [f32; 3],
    /// Bridges and tunnels only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub span: Option<Span>,
}

fn coord_ok(v: &[f32]) -> bool {
    v.iter().all(|v| v.is_finite() && v.abs() <= MAX_ABS_COORD)
}

impl Marker {
    pub fn new(id: u64, kind: MarkerKind, name: impl Into<String>, position: [f32; 3]) -> Self {
        Self { id, uuid: crate::spline::new_uuid(), kind, name: name.into(), position, span: None }
    }

    pub fn validate(&self) -> Result<(), String> {
        if self.uuid.is_empty() || self.uuid.len() > 64 {
            return Err("identity must be 1 to 64 characters".into());
        }
        if self.name.trim().is_empty() || self.name.chars().count() > 80 {
            return Err("name must be 1 to 80 characters".into());
        }
        if !coord_ok(&self.position) {
            return Err("position must be finite and within ±1,000,000 studs".into());
        }
        match (&self.span, self.kind.is_span()) {
            (None, false) => Ok(()),
            (Some(s), true) => {
                if !coord_ok(&s.end) {
                    return Err("end must be finite and within ±1,000,000 studs".into());
                }
                if !(s.width.is_finite() && s.width > 0.0 && s.width <= 2048.0 && s.height.is_finite() && s.height > 0.0 && s.height <= 2048.0) {
                    return Err("width and height must be 0 to 2048 studs".into());
                }
                if s.spline.as_ref().is_some_and(|u| u.is_empty() || u.len() > 64) {
                    return Err("spline reference must be 1 to 64 characters".into());
                }
                let d = (s.end[0] - self.position[0]).hypot(s.end[2] - self.position[2]);
                if d < 1.0 { Err("a span must be at least 1 stud long".into()) } else { Ok(()) }
            }
            (None, true) => Err("bridges and tunnels need an end point, width and height".into()),
            (Some(_), false) => Err("only bridges and tunnels have a span".into()),
        }
    }
}

/// "Spawn 3": the first unused "<Kind> n" name.
pub fn next_name(markers: &[Marker], kind: MarkerKind) -> String {
    (1..).map(|n| format!("{} {n}", kind.label())).find(|n| !markers.iter().any(|m| &m.name == n)).expect("unbounded")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn markers_validate_and_name_themselves() {
        let mut m = Marker::new(1, MarkerKind::Spawn, "Spawn 1", [0.0, 10.0, 0.0]);
        assert_eq!(m.validate(), Ok(()));
        assert_eq!(next_name(std::slice::from_ref(&m), MarkerKind::Spawn), "Spawn 2");
        assert_eq!(next_name(&[m.clone()], MarkerKind::Town), "Town 1");
        m.position[1] = f32::NAN;
        assert!(m.validate().is_err());
        m.position[1] = 0.0;
        m.name = " ".into();
        assert!(m.validate().is_err());
        assert_eq!(serde_json::to_value(MarkerKind::Checkpoint).unwrap(), "checkpoint");
    }

    #[test]
    fn spans_need_their_extent_and_points_must_not_have_one() {
        let span = Span { end: [40.0, 10.0, 0.0], width: 16.0, height: DEFAULT_SPAN_HEIGHT, spline: Some("road-1".into()) };
        let mut b = Marker::new(1, MarkerKind::Bridge, "Bridge 1", [0.0, 10.0, 0.0]);
        assert!(b.validate().is_err(), "a bridge without a span");
        b.span = Some(span.clone());
        assert_eq!(b.validate(), Ok(()));
        b.span.as_mut().unwrap().end = [0.5, 10.0, 0.0];
        assert!(b.validate().is_err(), "too short");
        let mut p = Marker::new(2, MarkerKind::Town, "Town 1", [0.0; 3]);
        p.span = Some(span);
        assert!(p.validate().is_err(), "a point marker with a span");
        assert!(!serde_json::to_string(&Marker::new(3, MarkerKind::Spawn, "S", [0.0; 3])).unwrap().contains("span"), "point markers save as before");
    }
}
