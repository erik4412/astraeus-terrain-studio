//! Placed objects (schema 1.2 §9): `MeshObject` is a supporting mesh and a Roblox object
//! placement at once. Exported as `object.placement` v1 with a stable uuid (§9.2: objects
//! from project files before format 5 take `uuid = id`, so `mesh:<id>` and `object:<id>` map
//! to the same record), a layer, tags, a YXZ-degree transform, a Roblox asset id (digit
//! string) and a placeholder used when the asset is missing.

use serde::{Deserialize, Serialize};

use crate::heightfield::MAX_ABS_COORD;

pub const MAX_OBJECTS: usize = 20_000;
pub const DEFAULT_LAYER: &str = "default";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AssetKind {
    #[default]
    Mesh,
    Model,
    Package,
}

impl AssetKind {
    pub const ALL: [AssetKind; 3] = [AssetKind::Mesh, AssetKind::Model, AssetKind::Package];
    pub fn slug(self) -> &'static str {
        match self {
            AssetKind::Mesh => "mesh",
            AssetKind::Model => "model",
            AssetKind::Package => "package",
        }
    }
    pub fn from_slug(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|k| k.slug() == s)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Pivot {
    #[default]
    Origin,
    Bottom,
}

fn d_layer() -> String {
    DEFAULT_LAYER.into()
}
fn d_true() -> bool {
    true
}
fn d_ph_size() -> [f32; 3] {
    [4.0, 4.0, 4.0]
}
fn d_ph_color() -> [f32; 3] {
    [1.0, 0.6, 0.2]
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MeshObject {
    pub id: u64,
    pub name: String,
    /// Path to the source OBJ file, as chosen by the user (empty for a Roblox-asset-only object).
    /// Only the file name is exported.
    pub path: String,
    pub position: [f32; 3],
    /// Degrees, applied in YXZ order.
    pub rotation_deg: [f32; 3],
    pub scale: [f32; 3],
    pub visible: bool,
    /// Stable identity (`object:<uuid>`). Empty in pre-format-5 files; see [`MeshObject::migrate`].
    #[serde(default)]
    pub uuid: String,
    /// Roblox asset id as a digit string (`^[1-9][0-9]{0,15}$`).
    #[serde(default)]
    pub roblox_asset_id: Option<String>,
    #[serde(default)]
    pub asset_kind: AssetKind,
    #[serde(default = "d_layer")]
    pub layer: String,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub pivot: Pivot,
    #[serde(default = "d_true")]
    pub anchored: bool,
    #[serde(default = "d_true")]
    pub can_collide: bool,
    #[serde(default = "d_true")]
    pub cast_shadow: bool,
    #[serde(default = "d_ph_size")]
    pub placeholder_size: [f32; 3],
    #[serde(default = "d_ph_color")]
    pub placeholder_color: [f32; 3],
}

/// Whether `s` is a valid Roblox asset id string (§1).
pub fn valid_asset_id(s: &str) -> bool {
    let b = s.as_bytes();
    !b.is_empty() && b.len() <= 16 && b[0] != b'0' && b.iter().all(u8::is_ascii_digit)
}

/// Names: at most 80 characters, control characters replaced by spaces (§1).
pub fn clean_name(s: &str) -> String {
    s.chars().map(|c| if c.is_control() { ' ' } else { c }).take(80).collect()
}

impl MeshObject {
    pub fn new(id: u64, name: impl Into<String>, path: impl Into<String>, position: [f32; 3]) -> Self {
        Self {
            id,
            name: name.into(),
            path: path.into(),
            position,
            rotation_deg: [0.0; 3],
            scale: [1.0; 3],
            visible: true,
            uuid: crate::spline::new_uuid(),
            roblox_asset_id: None,
            asset_kind: AssetKind::Mesh,
            layer: d_layer(),
            tags: vec![],
            pivot: Pivot::Origin,
            anchored: true,
            can_collide: true,
            cast_shadow: true,
            placeholder_size: d_ph_size(),
            placeholder_color: d_ph_color(),
        }
    }

    /// §9.2 migration of objects saved before format 5: `uuid = id`.
    pub fn migrate(&mut self) {
        if self.uuid.is_empty() {
            self.uuid = self.id.to_string();
        }
        if self.layer.is_empty() {
            self.layer = d_layer();
        }
    }

    /// The exported source file name (never a path), if any.
    pub fn file_name(&self) -> Option<String> {
        std::path::Path::new(&self.path).file_name().map(|n| n.to_string_lossy().chars().take(255).collect())
    }

    pub fn validate(&self) -> Result<(), String> {
        let ok = |v: f32| v.is_finite() && v.abs() <= MAX_ABS_COORD;
        if self.uuid.is_empty() || self.uuid.len() > 64 {
            return Err("object identity must be 1–64 characters".into());
        }
        if self.name.chars().count() > 80 || self.layer.is_empty() || self.layer.chars().count() > 64 {
            return Err("names are at most 80 characters and layers 1–64".into());
        }
        if self.tags.len() > 16 || self.tags.iter().any(|t| t.chars().count() > 64) {
            return Err("at most 16 tags of up to 64 characters".into());
        }
        if !self.position.iter().chain(&self.rotation_deg).all(|v| ok(*v)) {
            return Err("position and rotation must be finite and within ±1,000,000".into());
        }
        if !self.scale.iter().chain(&self.placeholder_size).all(|v| v.is_finite() && *v > 0.0 && *v <= 4096.0) {
            return Err("scale and placeholder size must be 0–4096 and positive".into());
        }
        if self.placeholder_color.iter().any(|c| !(0.0..=1.0).contains(c)) {
            return Err("placeholder colour components must be 0–1".into());
        }
        if self.roblox_asset_id.as_deref().is_some_and(|a| !valid_asset_id(a)) {
            return Err("Roblox asset ids are digit strings (1–16 digits, no leading zero)".into());
        }
        Ok(())
    }
}

/// FNV-1a 32 (§10.2 `strHash`).
pub fn str_hash(s: &str) -> u32 {
    let mut h: u32 = 0x811C_9DC5;
    for b in s.bytes() {
        h = (h ^ b as u32).wrapping_mul(0x0100_0193);
    }
    h
}

/// WorldForger's object local hash text (§6): pivot position, YXZ degrees and scale.
pub fn local_hash(position: [f32; 3], rotation_deg: [f32; 3], scale: [f32; 3]) -> String {
    let [px, py, pz] = position.map(f64::from);
    let [rx, ry, rz] = rotation_deg.map(f64::from);
    let [sx, sy, sz] = scale.map(f64::from);
    format!("{:08x}", str_hash(&format!("{px:.3},{py:.3},{pz:.3}|{rx:.3},{ry:.3},{rz:.3}|{sx:.4},{sy:.4},{sz:.4}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn asset_ids_names_and_hashes() {
        assert!(valid_asset_id("1") && valid_asset_id("1234567890123456"));
        assert!(!valid_asset_id("") && !valid_asset_id("0123") && !valid_asset_id("12345678901234567") && !valid_asset_id("12a") && !valid_asset_id("-5"));
        assert_eq!(clean_name("a\tb\nc"), "a b c");
        assert_eq!(clean_name(&"x".repeat(100)).len(), 80);
        assert_eq!(str_hash(""), 0x811C9DC5);
        assert_eq!(str_hash("a"), 0xE40C292C);
        assert_eq!(str_hash("00000000-0000-4000-8000-000000000001"), 0xCF703DA2);
        assert_eq!(local_hash([1.0, 2.0, 3.0], [0.0, 45.0, 0.0], [1.0; 3]), format!("{:08x}", str_hash("1.000,2.000,3.000|0.000,45.000,0.000|1.0000,1.0000,1.0000")));
    }

    #[test]
    fn v4_objects_migrate_and_validate() {
        let old = r#"{"id":7,"name":"Rock","path":"C:/m/rock.obj","position":[1,2,3],"rotation_deg":[0,45,0],"scale":[1,1,1],"visible":true}"#;
        let mut o: MeshObject = serde_json::from_str(old).unwrap();
        assert_eq!((o.uuid.as_str(), o.layer.as_str(), o.anchored, o.placeholder_size), ("", "default", true, [4.0; 3]));
        o.migrate();
        assert_eq!(o.uuid, "7");
        o.validate().unwrap();
        assert_eq!(o.file_name().as_deref(), Some("rock.obj"));
        o.roblox_asset_id = Some("0".into());
        assert!(o.validate().is_err());
        o.roblox_asset_id = Some("987654321".into());
        o.scale = [0.0, 1.0, 1.0];
        assert!(o.validate().is_err());
        let back: MeshObject = serde_json::from_str(&serde_json::to_string(&MeshObject::new(1, "n", "", [0.0; 3])).unwrap()).unwrap();
        assert_eq!(back.layer, "default");
    }
}
