//! Decoders against fixtures written by Pillow / NumPy / a hand-written OpenEXR encoder
//! (tools/make_import_fixtures.py), so encoder and decoder bugs cannot cancel out.

use std::path::PathBuf;

use astraeus_project::decode::{self, RawParams, RawSample, SourceFormat};
use astraeus_project::import::{self, ImportSettings};
use serde_json::Value;

fn dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/heightmaps")
}

fn raw_params(v: &Value, w: u32, h: u32) -> Option<RawParams> {
    if v.is_null() {
        return None;
    }
    Some(RawParams {
        width: w,
        height: h,
        sample: match v["sample"].as_str().unwrap() {
            "u8" => RawSample::U8,
            "u16" => RawSample::U16,
            "u32" => RawSample::U32,
            _ => RawSample::F32,
        },
        big_endian: v["big_endian"].as_bool().unwrap(),
        header_offset: v["header_offset"].as_u64().unwrap(),
        bottom_up: v["bottom_up"].as_bool().unwrap(),
        nodata: None,
    })
}

#[test]
fn every_fixture_decodes_with_exact_values_and_orientation() {
    let spec: Value = serde_json::from_str(&std::fs::read_to_string(dir().join("expected.json")).unwrap()).unwrap();
    let mut seen = 0;
    for f in spec["fixtures"].as_array().unwrap() {
        let name = f["file"].as_str().unwrap();
        let (w, h) = (f["width"].as_u64().unwrap() as u32, f["height"].as_u64().unwrap() as u32);
        let raw = raw_params(&f["raw"], w, h);
        let img = decode::decode_file(&dir().join(name), raw.as_ref()).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!((img.width, img.height), (w, h), "{name}");
        assert_eq!(img.is_lossy(), f["lossy"].as_bool().unwrap(), "{name}: lossy flag");
        let tol = f["tolerance"].as_f64().unwrap();
        let c = &img.channels[0];
        for p in f["points"].as_array().unwrap() {
            let (x, y, want) = (p[0].as_u64().unwrap() as usize, p[1].as_u64().unwrap() as usize, p[2].as_f64().unwrap());
            let got = c.data.get(y * w as usize + x);
            // f32 fixtures are compared at f32 precision (expected.json stores them widened).
            assert!((got - want).abs() <= tol.max(want.abs() * 1e-7), "{name} ({x}, {y}): got {got}, want {want}");
        }
        let invalid = (0..(w * h) as usize).filter(|&k| !c.data.get(k).is_finite()).count();
        assert_eq!(invalid as u64, f["invalid"].as_u64().unwrap(), "{name}: non-finite samples");
        seen += 1;
    }
    assert_eq!(seen, 16);
}

#[test]
fn truncated_and_malformed_files_are_rejected() {
    let r = RawParams { width: 64, height: 48, sample: RawSample::U16, big_endian: false, header_offset: 0, bottom_up: false, nodata: None };
    assert!(decode::decode_file(&dir().join("raw_truncated.r16"), Some(&r)).is_err(), "RAW shorter than its layout");
    for (name, fmt) in [("png_u16.png", SourceFormat::Png), ("tiff_f32.tif", SourceFormat::Tiff), ("exr_f32.exr", SourceFormat::Exr), ("pgm_u16.pgm", SourceFormat::Pgm), ("bmp_u8.bmp", SourceFormat::Bmp)] {
        let b = std::fs::read(dir().join(name)).unwrap();
        let cut = &b[..b.len() * 2 / 3];
        assert!(decode::decode_bytes(cut, fmt, None, name).is_err(), "{name} cut to two thirds must not decode");
        let mut bad = b.clone();
        bad[0] ^= 0xFF;
        assert!(decode::decode_bytes(&bad, fmt, None, name).is_err(), "{name} with a broken signature must not decode");
    }
}

#[test]
fn import_keeps_orientation_and_16_bit_precision() {
    let img = decode::decode_file(&dir().join("png_u16.png"), None).unwrap();
    let mut s = ImportSettings::suggest(&img);
    s.source_min = 0.0;
    s.source_max = 65535.0;
    s.output_min = 0.0;
    s.output_max = 65535.0;
    let r = import::run(&img, &s, None, false).unwrap();
    let hf = &r.heights;
    // Row 0 of the image is min Z, column 0 is min X; every 16-bit level maps to itself.
    for (x, y) in [(0, 0), (63, 0), (0, 47), (63, 47), (32, 24)] {
        assert_eq!(hf.get(x, y) as f64, img.channels[0].data.get((y * 64 + x) as usize), "({x}, {y})");
    }
    s.flip_x = true;
    let r = import::run(&img, &s, None, false).unwrap();
    assert_eq!(r.heights.get(0, 0) as f64, img.channels[0].data.get(63), "flip X mirrors columns");
}
