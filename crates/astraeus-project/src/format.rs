//! Project container version 1 (prototype 0.1): base heights only.
//! Still read for migration; new saves use version 2 (`project.rs`).
//!
//! Layout (all integers little-endian):
//! ```text
//! 16 bytes  magic "ASTRAEUS-PROJECT"
//! u32       container version (1)
//! u32       manifest length N (≤ 1 MiB)
//! N bytes   manifest, UTF-8 JSON (see `Manifest`)
//! u32       CRC-32 of the manifest bytes
//! M bytes   raster: f32 little-endian, row-major, M = manifest.raster.byte_length
//! ```
//! The raster checksum lives in the manifest. Trailing bytes are rejected.

use std::fmt;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use astraeus_core::{Heightfield, TerrainSpec};
use serde::{Deserialize, Serialize};

pub const MAGIC: &[u8; 16] = b"ASTRAEUS-PROJECT";
pub const CONTAINER_VERSION: u32 = 1;
const MAX_MANIFEST: usize = 1 << 20;

#[derive(Debug)]
pub enum ProjectError {
    Io(std::io::Error),
    Corrupt(String),
    UnsupportedVersion(u32),
    Invalid(astraeus_core::TerrainError),
    /// The edition (Free) does not include this export.
    Locked(astraeus_core::Locked),
}

impl fmt::Display for ProjectError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(e) => write!(f, "file error: {e}"),
            Self::Corrupt(m) => write!(f, "not a valid Astraeus project: {m}"),
            Self::UnsupportedVersion(v) => write!(f, "project format version {v} is newer than this build supports"),
            Self::Invalid(e) => write!(f, "project contains invalid terrain: {e}"),
            Self::Locked(l) => write!(f, "{l}"),
        }
    }
}
impl std::error::Error for ProjectError {}
impl From<std::io::Error> for ProjectError {
    fn from(e: std::io::Error) -> Self {
        Self::Io(e)
    }
}

#[derive(Serialize, Deserialize, Debug, PartialEq)]
struct Manifest {
    format: String,
    format_version: u32,
    generator: String,
    terrain: TerrainManifest,
}

#[derive(Serialize, Deserialize, Debug, PartialEq)]
struct TerrainManifest {
    columns: u32,
    rows: u32,
    spacing_studs: f32,
    origin_studs: [f32; 3],
    height_units: String,
    sample_convention: String,
    axes: Axes,
    raster: RasterInfo,
}

#[derive(Serialize, Deserialize, Debug, PartialEq)]
struct Axes {
    columns: String,
    rows: String,
    up: String,
}

#[derive(Serialize, Deserialize, Debug, PartialEq)]
struct RasterInfo {
    encoding: String,
    order: String,
    byte_length: u64,
    crc32: u32,
}

const FORMAT_NAME: &str = "astraeus-terrain-project";
const ENCODING: &str = "f32-le";
const ORDER: &str = "row-major; row 0 = min Z; column 0 = min X";
const CONVENTION: &str = "cell-centre";

pub fn encode_project(field: &Heightfield) -> Vec<u8> {
    let s = field.spec();
    let mut raster = Vec::with_capacity(field.heights().len() * 4);
    for h in field.heights() {
        raster.extend_from_slice(&h.to_le_bytes());
    }
    let manifest = Manifest {
        format: FORMAT_NAME.into(),
        format_version: CONTAINER_VERSION,
        generator: concat!("Astraeus Terrain Studio ", env!("CARGO_PKG_VERSION")).into(),
        terrain: TerrainManifest {
            columns: s.columns,
            rows: s.rows,
            spacing_studs: s.spacing,
            origin_studs: s.origin,
            height_units: "studs".into(),
            sample_convention: CONVENTION.into(),
            axes: Axes { columns: "+X".into(), rows: "+Z".into(), up: "+Y".into() },
            raster: RasterInfo {
                encoding: ENCODING.into(),
                order: ORDER.into(),
                byte_length: raster.len() as u64,
                crc32: crc32fast::hash(&raster),
            },
        },
    };
    let json = serde_json::to_vec_pretty(&manifest).expect("manifest serializes");
    let mut out = Vec::with_capacity(32 + json.len() + raster.len());
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&CONTAINER_VERSION.to_le_bytes());
    out.extend_from_slice(&(json.len() as u32).to_le_bytes());
    out.extend_from_slice(&json);
    out.extend_from_slice(&crc32fast::hash(&json).to_le_bytes());
    out.extend_from_slice(&raster);
    out
}

pub fn decode_project(bytes: &[u8]) -> Result<Heightfield, ProjectError> {
    let bad = |m: &str| ProjectError::Corrupt(m.to_owned());
    let mut cur = bytes;
    let mut take = |n: usize| -> Result<&[u8], ProjectError> {
        if cur.len() < n {
            return Err(bad("file is truncated"));
        }
        let (a, b) = cur.split_at(n);
        cur = b;
        Ok(a)
    };
    let u32_at = |b: &[u8]| u32::from_le_bytes(b.try_into().unwrap());
    if take(16)? != MAGIC {
        return Err(bad("missing Astraeus project header"));
    }
    let version = u32_at(take(4)?);
    if version != CONTAINER_VERSION {
        return Err(ProjectError::UnsupportedVersion(version));
    }
    let mlen = u32_at(take(4)?) as usize;
    if mlen > MAX_MANIFEST {
        return Err(bad("manifest length is implausible"));
    }
    let json = take(mlen)?;
    if crc32fast::hash(json) != u32_at(take(4)?) {
        return Err(bad("manifest checksum mismatch"));
    }
    let m: Manifest = serde_json::from_slice(json).map_err(|e| ProjectError::Corrupt(format!("manifest: {e}")))?;
    if m.format != FORMAT_NAME || m.format_version != CONTAINER_VERSION {
        return Err(bad("manifest format identifier mismatch"));
    }
    let t = &m.terrain;
    if t.height_units != "studs"
        || t.sample_convention != CONVENTION
        || t.raster.encoding != ENCODING
        || t.raster.order != ORDER
        || t.axes != (Axes { columns: "+X".into(), rows: "+Z".into(), up: "+Y".into() })
    {
        return Err(bad("unsupported units, axes, sample convention or raster encoding"));
    }
    let spec = TerrainSpec { columns: t.columns, rows: t.rows, spacing: t.spacing_studs, origin: t.origin_studs };
    // Validate dimensions before allocating anything sized by the file.
    spec.validate().map_err(ProjectError::Invalid)?;
    let expected = spec.sample_count() as u64 * 4;
    if t.raster.byte_length != expected {
        return Err(bad("raster length does not match dimensions"));
    }
    let raster = take(expected as usize)?;
    if !cur.is_empty() {
        return Err(bad("unexpected trailing data"));
    }
    if crc32fast::hash(raster) != t.raster.crc32 {
        return Err(bad("raster checksum mismatch"));
    }
    let heights = raster.chunks_exact(4).map(|c| f32::from_le_bytes(c.try_into().unwrap())).collect();
    Heightfield::from_raw(spec, heights).map_err(ProjectError::Invalid)
}

pub fn load_project(path: &Path) -> Result<Heightfield, ProjectError> {
    let len = fs::metadata(path)?.len();
    let cap = 32 + MAX_MANIFEST as u64
        + astraeus_core::heightfield::MAX_SAMPLES_PER_AXIS as u64 * astraeus_core::heightfield::MAX_SAMPLES_PER_AXIS as u64 * 4;
    if len > cap {
        return Err(ProjectError::Corrupt("file is larger than any valid project".into()));
    }
    decode_project(&fs::read(path)?)
}

/// Saves via a temporary sibling file that is written, flushed, re-read and
/// validated before it replaces `path`. On any failure the previous file at
/// `path` is untouched.
pub fn save_project(path: &Path, field: &Heightfield) -> Result<(), ProjectError> {
    let bytes = encode_project(field);
    save_bytes_atomically(path, &bytes, |b| decode_project(b).map(|_| ()))
}

/// Writes `bytes` to a temporary sibling, verifies the on-disk copy with `check`, then renames over `path`.
pub fn save_bytes_atomically(
    path: &Path,
    bytes: &[u8],
    check: impl Fn(&[u8]) -> Result<(), ProjectError>,
) -> Result<(), ProjectError> {
    let tmp = temp_sibling(path);
    let result = (|| {
        let mut f = fs::File::create(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
        drop(f);
        let written = fs::read(&tmp)?;
        if written != bytes {
            return Err(ProjectError::Corrupt("written file differs from encoded data".into()));
        }
        check(&written)?;
        fs::rename(&tmp, path)?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}

pub(crate) fn temp_sibling(path: &Path) -> PathBuf {
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    path.with_file_name(format!(".{name}.{}.tmp", std::process::id()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use astraeus_core::heightfield::asymmetric_fixture;

    fn fixture() -> Heightfield {
        let mut spec = TerrainSpec::from_footprint(256.0, 192.0, 4.0).unwrap();
        spec.origin = [12.5, -3.25, 1000.0];
        let f = asymmetric_fixture(spec).unwrap();
        // Values that do not survive decimal or f16 rounding.
        let mut h = f.heights().to_vec();
        h[1] = 1.0 / 3.0;
        h[2] = f32::MIN_POSITIVE;
        h[3] = -0.0;
        h[4] = 123456.79;
        Heightfield::from_raw(spec, h).unwrap()
    }

    fn dir() -> PathBuf {
        let d = std::env::temp_dir().join(format!("astraeus-test-{}-{:?}", std::process::id(), std::thread::current().id()));
        fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn round_trip_is_bit_exact() {
        let f = fixture();
        let p = dir().join("rt.astraeus");
        save_project(&p, &f).unwrap();
        let g = load_project(&p).unwrap();
        assert_eq!(f.spec(), g.spec());
        let bits = |f: &Heightfield| f.heights().iter().map(|h| h.to_bits()).collect::<Vec<_>>();
        assert_eq!(bits(&f), bits(&g));
    }

    #[test]
    fn rejects_corruption() {
        let good = encode_project(&fixture());
        let manifest_end = 24 + u32::from_le_bytes(good[20..24].try_into().unwrap()) as usize;
        let mut cases: Vec<(&str, Vec<u8>)> = vec![
            ("empty", vec![]),
            ("truncated header", good[..10].to_vec()),
            ("truncated raster", good[..good.len() - 1].to_vec()),
            ("trailing", [good.clone(), vec![0]].concat()),
        ];
        let mut flip = |name: &'static str, at: usize| {
            let mut b = good.clone();
            b[at] ^= 0x40;
            cases.push((name, b));
        };
        flip("magic", 0);
        flip("version", 16);
        flip("manifest byte", 40);
        flip("manifest crc", manifest_end);
        flip("raster byte", good.len() - 7);
        for (name, b) in cases {
            assert!(decode_project(&b).is_err(), "{name} was accepted");
        }
        // Consistent manifest + crc that claims excessive dimensions is refused before allocation.
        let json = std::str::from_utf8(&good[24..manifest_end]).unwrap().replace("\"columns\": 64", "\"columns\": 4000000");
        let mut b = good[..20].to_vec();
        b.extend_from_slice(&(json.len() as u32).to_le_bytes());
        b.extend_from_slice(json.as_bytes());
        b.extend_from_slice(&crc32fast::hash(json.as_bytes()).to_le_bytes());
        assert!(matches!(decode_project(&b), Err(ProjectError::Invalid(_))));
        // NaN in the raster with a matching checksum is still rejected.
        let f = fixture();
        let mut raw = encode_project(&f);
        let off = raw.len() - f.heights().len() * 4;
        raw[off..off + 4].copy_from_slice(&f32::NAN.to_le_bytes());
        let crc = crc32fast::hash(&raw[off..]);
        let text = String::from_utf8(raw[24..manifest_end].to_vec()).unwrap();
        let old_crc = crc32fast::hash(&encode_project(&f)[off..]);
        let text = text.replace(&format!("\"crc32\": {old_crc}"), &format!("\"crc32\": {crc}"));
        let mut b = raw[..20].to_vec();
        b.extend_from_slice(&(text.len() as u32).to_le_bytes());
        b.extend_from_slice(text.as_bytes());
        b.extend_from_slice(&crc32fast::hash(text.as_bytes()).to_le_bytes());
        b.extend_from_slice(&raw[off..]);
        assert!(matches!(decode_project(&b), Err(ProjectError::Invalid(_))), "NaN raster accepted");
    }

    #[test]
    fn failed_save_keeps_previous_project() {
        let p = dir().join("keep.astraeus");
        let f = fixture();
        save_project(&p, &f).unwrap();
        let before = fs::read(&p).unwrap();
        // Corrupt replacement bytes fail validation and must not replace the file.
        let mut bad = encode_project(&f);
        let n = bad.len();
        bad[n - 1] ^= 1;
        assert!(save_bytes_atomically(&p, &bad, |b| decode_project(b).map(|_| ())).is_err());
        assert_eq!(fs::read(&p).unwrap(), before);
        assert!(!temp_sibling(&p).exists(), "temporary file cleaned up");
        // Unwritable destination (a directory) also fails without side effects.
        let d = dir().join("is-a-dir.astraeus");
        fs::create_dir_all(&d).unwrap();
        assert!(save_project(&d, &f).is_err());
        assert!(d.is_dir());
    }
}
