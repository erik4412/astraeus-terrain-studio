//! Shared project file (F140, Free): `.astshare` = one file with a thumbnail and the whole project, to send to
//! someone and open back. Layout (little-endian):
//! `"ASTSHARE"` · u32 version (1) · u32 thumbnail length · thumbnail PNG · u64 project length · project bytes
//! (the `.astraeus` container, `project::encode_document`) · u32 CRC-32 (IEEE) of everything before it.
//! Opening checks the magic, version, lengths and CRC before decoding the project with the normal reader.

use astraeus_core::Document;

pub const MAGIC: &[u8; 8] = b"ASTSHARE";
pub const VERSION: u32 = 1;
/// Largest thumbnail kept in a share file.
pub const MAX_THUMBNAIL: usize = 4 << 20;

pub fn encode_share(doc: &Document, thumbnail_png: &[u8]) -> Result<Vec<u8>, String> {
    if thumbnail_png.len() > MAX_THUMBNAIL {
        return Err("thumbnail is larger than 4 MiB".into());
    }
    let project = crate::project::encode_document(doc);
    let mut out = Vec::with_capacity(28 + thumbnail_png.len() + project.len());
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&VERSION.to_le_bytes());
    out.extend_from_slice(&(thumbnail_png.len() as u32).to_le_bytes());
    out.extend_from_slice(thumbnail_png);
    out.extend_from_slice(&(project.len() as u64).to_le_bytes());
    out.extend_from_slice(&project);
    let crc = crc32fast::hash(&out);
    out.extend_from_slice(&crc.to_le_bytes());
    Ok(out)
}

/// The project and its thumbnail PNG.
pub fn decode_share(bytes: &[u8]) -> Result<(Document, Vec<u8>), String> {
    let bad = |m: &str| Err(format!("not a valid shared project: {m}"));
    if bytes.len() < 28 || &bytes[..8] != MAGIC {
        return bad("wrong file type");
    }
    let (body, tail) = bytes.split_at(bytes.len() - 4);
    if crc32fast::hash(body) != u32::from_le_bytes(tail.try_into().expect("4 bytes")) {
        return bad("the file is damaged (checksum)");
    }
    let u32_at = |o: usize| body.get(o..o + 4).map(|b| u32::from_le_bytes(b.try_into().expect("4 bytes")));
    if u32_at(8) != Some(VERSION) {
        return bad("made by a newer version");
    }
    let tl = u32_at(12).unwrap_or(u32::MAX) as usize;
    if tl > MAX_THUMBNAIL || 16 + tl + 8 > body.len() {
        return bad("thumbnail length");
    }
    let thumb = body[16..16 + tl].to_vec();
    let pl = u64::from_le_bytes(body[16 + tl..24 + tl].try_into().expect("8 bytes")) as usize;
    if 24 + tl + pl != body.len() {
        return bad("project length");
    }
    let (doc, _) = crate::project::decode_document(&body[24 + tl..]).map_err(|e| e.to_string())?;
    Ok((doc, thumb))
}

#[cfg(test)]
mod tests {
    use super::*;
    use astraeus_core::{Heightfield, TerrainSpec};

    #[test]
    fn shared_projects_round_trip_and_damage_is_refused() {
        let s = TerrainSpec::from_footprint(64.0, 32.0, 4.0).unwrap();
        let mut d = Document::from_base(&Heightfield::from_raw(s, (0..128).map(|k| k as f32 * 0.5).collect()).unwrap());
        d.notes = "for a friend".into();
        let bytes = encode_share(&d, b"\x89PNG fake").unwrap();
        let (e, thumb) = decode_share(&bytes).unwrap();
        assert_eq!((thumb.as_slice(), e.notes.as_str(), e.composite().heights()), (&b"\x89PNG fake"[..], "for a friend", d.composite().heights()));
        let mut bad = bytes.clone();
        bad[40] ^= 1;
        assert!(decode_share(&bad).unwrap_err().contains("checksum"));
        assert!(decode_share(b"ASTRAEUS........................").is_err());
    }
}
