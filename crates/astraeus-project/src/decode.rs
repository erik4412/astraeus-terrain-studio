//! Heightmap source decoders. Every decoder keeps the source's native sample
//! precision: integers up to 16 bits and 32-bit floats are held as `f32`
//! (exact), 32-bit integers and 64-bit floats as `f64` (exact). No 8-bit
//! intermediate is ever used.
//!
//! Supported variants (each covered by tests):
//! - PNG: grayscale 1/2/4/8/16-bit, gray+alpha, RGB, RGBA (8/16-bit), palette (expanded to RGB).
//! - TIFF: gray / gray+alpha / RGB / RGBA with unsigned 8/16/32-bit, signed 8/16/32-bit,
//!   and 32/64-bit float samples; GeoTIFF ModelPixelScale, ModelTiepoint and GDAL_NODATA tags.
//! - OpenEXR: first valid layer, any channels, half or float samples.
//! - RAW: user-described unsigned 8/16/32-bit or float 32-bit samples, either byte order, header offset.
//! - PGM: P2 (ASCII) and P5 (binary), maxval up to 65535.
//! - BMP: 8-bit grayscale/palette, 24/32-bit colour (via `image`).
//! - JPEG: baseline/progressive 8-bit (via `image`); always flagged lossy.

use std::fmt;
use std::io::Cursor;
use std::path::Path;

pub const MAX_DIM: u32 = 16_384;
/// Source pixels × channels × bytes held in memory.
pub const MAX_DECODED_BYTES: u64 = 1_536 << 20;
pub const MAX_FILE_BYTES: u64 = 2 << 30;

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum SourceFormat {
    Png,
    Tiff,
    Exr,
    Raw,
    Pgm,
    Bmp,
    Jpeg,
}

impl SourceFormat {
    pub fn label(self) -> &'static str {
        match self {
            SourceFormat::Png => "PNG",
            SourceFormat::Tiff => "TIFF",
            SourceFormat::Exr => "OpenEXR",
            SourceFormat::Raw => "RAW",
            SourceFormat::Pgm => "PGM",
            SourceFormat::Bmp => "BMP",
            SourceFormat::Jpeg => "JPEG",
        }
    }
    pub fn lossy(self) -> bool {
        self == SourceFormat::Jpeg
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum SampleType {
    U8,
    U16,
    U32,
    I8,
    I16,
    I32,
    F16,
    F32,
    F64,
}

impl SampleType {
    pub fn label(self) -> &'static str {
        match self {
            SampleType::U8 => "unsigned 8-bit",
            SampleType::U16 => "unsigned 16-bit",
            SampleType::U32 => "unsigned 32-bit",
            SampleType::I8 => "signed 8-bit",
            SampleType::I16 => "signed 16-bit",
            SampleType::I32 => "signed 32-bit",
            SampleType::F16 => "half float (16-bit)",
            SampleType::F32 => "float 32-bit",
            SampleType::F64 => "float 64-bit",
        }
    }
    pub fn bits(self) -> u8 {
        match self {
            SampleType::U8 | SampleType::I8 => 8,
            SampleType::U16 | SampleType::I16 | SampleType::F16 => 16,
            SampleType::U32 | SampleType::I32 | SampleType::F32 => 32,
            SampleType::F64 => 64,
        }
    }
    pub fn is_float(self) -> bool {
        matches!(self, SampleType::F16 | SampleType::F32 | SampleType::F64)
    }
    /// Full numeric range of an integer type (None for floats).
    pub fn integer_range(self) -> Option<(f64, f64)> {
        Some(match self {
            SampleType::U8 => (0.0, 255.0),
            SampleType::U16 => (0.0, 65535.0),
            SampleType::U32 => (0.0, u32::MAX as f64),
            SampleType::I8 => (-128.0, 127.0),
            SampleType::I16 => (-32768.0, 32767.0),
            SampleType::I32 => (i32::MIN as f64, i32::MAX as f64),
            _ => return None,
        })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Samples {
    F32(Vec<f32>),
    F64(Vec<f64>),
}

impl Samples {
    #[inline]
    pub fn get(&self, i: usize) -> f64 {
        match self {
            Samples::F32(v) => v[i] as f64,
            Samples::F64(v) => v[i],
        }
    }
    pub fn len(&self) -> usize {
        match self {
            Samples::F32(v) => v.len(),
            Samples::F64(v) => v.len(),
        }
    }
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Channel {
    pub name: String,
    pub data: Samples,
}

#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct GeoInfo {
    pub pixel_scale: Option<[f64; 3]>,
    pub tiepoint: Option<[f64; 6]>,
    pub nodata_text: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SourceImage {
    pub format: SourceFormat,
    pub file_name: String,
    pub file_bytes: u64,
    pub file_crc32: u32,
    pub width: u32,
    pub height: u32,
    pub sample_type: SampleType,
    /// Channels in file order (e.g. "Y", or "R", "G", "B", "A").
    pub channels: Vec<Channel>,
    pub nodata: Option<f64>,
    pub geo: Option<GeoInfo>,
    pub notes: Vec<String>,
}

impl SourceImage {
    pub fn pixel_count(&self) -> usize {
        self.width as usize * self.height as usize
    }
    pub fn channel(&self, name: &str) -> Option<&Channel> {
        self.channels.iter().find(|c| c.name.eq_ignore_ascii_case(name))
    }
    pub fn is_lossy(&self) -> bool {
        self.format.lossy()
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum DecodeError {
    Io(String),
    Unsupported(String),
    Malformed(String),
    TooLarge(String),
}

impl fmt::Display for DecodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            DecodeError::Io(m) => write!(f, "cannot read file: {m}"),
            DecodeError::Unsupported(m) => write!(f, "unsupported variant: {m}"),
            DecodeError::Malformed(m) => write!(f, "malformed or truncated file: {m}"),
            DecodeError::TooLarge(m) => write!(f, "too large: {m}"),
        }
    }
}

impl std::error::Error for DecodeError {}

/// RAW sample layouts the importer accepts.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum RawSample {
    U8,
    U16,
    U32,
    F32,
}

impl RawSample {
    pub const ALL: [RawSample; 4] = [RawSample::U8, RawSample::U16, RawSample::U32, RawSample::F32];
    pub fn bytes(self) -> usize {
        match self {
            RawSample::U8 => 1,
            RawSample::U16 => 2,
            RawSample::U32 | RawSample::F32 => 4,
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            RawSample::U8 => "unsigned 8-bit",
            RawSample::U16 => "unsigned 16-bit",
            RawSample::U32 => "unsigned 32-bit",
            RawSample::F32 => "float 32-bit",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct RawParams {
    pub width: u32,
    pub height: u32,
    pub sample: RawSample,
    pub big_endian: bool,
    pub header_offset: u64,
    /// The first stored row is the bottom (max Z) row instead of the top.
    pub bottom_up: bool,
    pub nodata: Option<f64>,
}

impl RawParams {
    pub fn expected_len(&self) -> Option<u64> {
        (self.width as u64).checked_mul(self.height as u64)?.checked_mul(self.sample.bytes() as u64)?.checked_add(self.header_offset)
    }

    /// Best guess for a file of `len` bytes from its extension: square, R16 = u16, R32 = f32.
    pub fn guess(path: &Path, len: u64) -> RawParams {
        let ext = path.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
        let sample = match ext.as_str() {
            "r32" => RawSample::F32,
            "r8" => RawSample::U8,
            _ => RawSample::U16,
        };
        let n = len / sample.bytes() as u64;
        let side = (n as f64).sqrt().round() as u64;
        let side = if side * side == n { side as u32 } else { 0 };
        RawParams { width: side, height: side, sample, big_endian: false, header_offset: 0, bottom_up: false, nodata: None }
    }
}

/// Identifies the format from magic bytes, falling back to the extension (RAW).
pub fn detect(path: &Path, head: &[u8]) -> Option<SourceFormat> {
    if head.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Some(SourceFormat::Png);
    }
    if head.starts_with(b"II*\0") || head.starts_with(b"MM\0*") || head.starts_with(b"II+\0") || head.starts_with(b"MM\0+") {
        return Some(SourceFormat::Tiff);
    }
    if head.starts_with(&[0x76, 0x2f, 0x31, 0x01]) {
        return Some(SourceFormat::Exr);
    }
    if head.starts_with(b"P5") || head.starts_with(b"P2") {
        return Some(SourceFormat::Pgm);
    }
    if head.starts_with(b"BM") {
        return Some(SourceFormat::Bmp);
    }
    if head.starts_with(&[0xFF, 0xD8, 0xFF]) {
        return Some(SourceFormat::Jpeg);
    }
    let ext = path.extension()?.to_string_lossy().to_ascii_lowercase();
    matches!(ext.as_str(), "raw" | "r16" | "r32" | "r8" | "bin").then_some(SourceFormat::Raw)
}

fn check_dims(w: u32, h: u32, channels: usize, bytes_per: u64) -> Result<(), DecodeError> {
    if w == 0 || h == 0 {
        return Err(DecodeError::Malformed("zero width or height".into()));
    }
    if w > MAX_DIM || h > MAX_DIM {
        return Err(DecodeError::TooLarge(format!("{w} × {h} exceeds the {MAX_DIM} × {MAX_DIM} pixel limit")));
    }
    let bytes = w as u64 * h as u64 * channels as u64 * bytes_per;
    if bytes > MAX_DECODED_BYTES {
        return Err(DecodeError::TooLarge(format!("decoding would need {} MB (limit {} MB)", bytes >> 20, MAX_DECODED_BYTES >> 20)));
    }
    Ok(())
}

fn names(n: usize) -> Vec<String> {
    let v: &[&str] = match n {
        1 => &["Gray"],
        2 => &["Gray", "A"],
        3 => &["R", "G", "B"],
        4 => &["R", "G", "B", "A"],
        _ => &[],
    };
    if v.is_empty() { (0..n).map(|k| format!("C{k}")).collect() } else { v.iter().map(|s| s.to_string()).collect() }
}

/// Splits interleaved samples into channels.
fn deinterleave_f32(values: impl Iterator<Item = f32>, n: usize, px: usize) -> Vec<Channel> {
    let mut chans: Vec<Vec<f32>> = (0..n).map(|_| Vec::with_capacity(px)).collect();
    for (k, v) in values.enumerate() {
        chans[k % n].push(v);
    }
    names(n).into_iter().zip(chans).map(|(name, d)| Channel { name, data: Samples::F32(d) }).collect()
}

fn deinterleave_f64(values: impl Iterator<Item = f64>, n: usize, px: usize) -> Vec<Channel> {
    let mut chans: Vec<Vec<f64>> = (0..n).map(|_| Vec::with_capacity(px)).collect();
    for (k, v) in values.enumerate() {
        chans[k % n].push(v);
    }
    names(n).into_iter().zip(chans).map(|(name, d)| Channel { name, data: Samples::F64(d) }).collect()
}

pub fn decode_file(path: &Path, raw: Option<&RawParams>) -> Result<SourceImage, DecodeError> {
    let len = std::fs::metadata(path).map_err(|e| DecodeError::Io(e.to_string()))?.len();
    if len > MAX_FILE_BYTES {
        return Err(DecodeError::TooLarge(format!("file is {} MB (limit {} MB)", len >> 20, MAX_FILE_BYTES >> 20)));
    }
    if let (Some(r), Some(SourceFormat::Raw) | None) = (raw, detect(path, &[])) {
        // Validate the RAW length before reading the whole file.
        let exp = r.expected_len().ok_or_else(|| DecodeError::TooLarge("dimensions overflow".into()))?;
        if len < exp {
            return Err(DecodeError::Malformed(format!("RAW file has {len} bytes; {}×{} {} samples at offset {} need {exp}", r.width, r.height, r.sample.label(), r.header_offset)));
        }
    }
    let bytes = std::fs::read(path).map_err(|e| DecodeError::Io(e.to_string()))?;
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let format = detect(path, &bytes[..bytes.len().min(16)]).or(raw.map(|_| SourceFormat::Raw)).ok_or_else(|| DecodeError::Unsupported("unknown file type".into()))?;
    decode_bytes(&bytes, format, raw, &name)
}

pub fn decode_bytes(bytes: &[u8], format: SourceFormat, raw: Option<&RawParams>, name: &str) -> Result<SourceImage, DecodeError> {
    let mut img = match format {
        SourceFormat::Png => decode_png(bytes)?,
        SourceFormat::Tiff => decode_tiff(bytes)?,
        SourceFormat::Exr => decode_exr(bytes)?,
        SourceFormat::Pgm => decode_pgm(bytes)?,
        SourceFormat::Raw => decode_raw(bytes, raw.ok_or_else(|| DecodeError::Unsupported("RAW needs width, height and sample type".into()))?)?,
        SourceFormat::Bmp | SourceFormat::Jpeg => decode_with_image(bytes, format)?,
    };
    img.format = format;
    img.file_name = name.to_owned();
    img.file_bytes = bytes.len() as u64;
    img.file_crc32 = crc32fast::hash(bytes);
    if format.lossy() {
        img.notes.push("JPEG is lossy: compression artefacts change elevations. Use PNG 16-bit, TIFF or EXR for terrain.".into());
    }
    Ok(img)
}

fn blank(w: u32, h: u32, t: SampleType, channels: Vec<Channel>) -> SourceImage {
    SourceImage {
        format: SourceFormat::Png,
        file_name: String::new(),
        file_bytes: 0,
        file_crc32: 0,
        width: w,
        height: h,
        sample_type: t,
        channels,
        nodata: None,
        geo: None,
        notes: vec![],
    }
}

fn decode_png(bytes: &[u8]) -> Result<SourceImage, DecodeError> {
    let mut dec = png::Decoder::new(Cursor::new(bytes));
    dec.set_transformations(png::Transformations::EXPAND);
    dec.set_ignore_text_chunk(true);
    let mut rd = dec.read_info().map_err(|e| DecodeError::Malformed(e.to_string()))?;
    let (w, h) = (rd.info().width, rd.info().height);
    let (ct, depth) = rd.output_color_type();
    let n = ct.samples();
    let sixteen = depth == png::BitDepth::Sixteen;
    check_dims(w, h, n, 4)?;
    let mut buf = vec![0u8; rd.output_buffer_size().ok_or_else(|| DecodeError::TooLarge("PNG buffer".into()))?];
    let info = rd.next_frame(&mut buf).map_err(|e| DecodeError::Malformed(e.to_string()))?;
    let px = (w * h) as usize;
    let line = info.line_size;
    let mut vals = Vec::with_capacity(px * n);
    for row in 0..h as usize {
        let r = &buf[row * line..row * line + w as usize * n * if sixteen { 2 } else { 1 }];
        if sixteen {
            vals.extend(r.chunks_exact(2).map(|b| u16::from_be_bytes([b[0], b[1]]) as f32));
        } else {
            vals.extend(r.iter().map(|b| *b as f32));
        }
    }
    let t = if sixteen { SampleType::U16 } else { SampleType::U8 };
    let mut img = blank(w, h, t, deinterleave_f32(vals.into_iter(), n, px));
    if !matches!(ct, png::ColorType::Grayscale | png::ColorType::GrayscaleAlpha) {
        img.notes.push("Colour PNG: choose a channel or luminance.".into());
    }
    Ok(img)
}

fn tag_f64s(v: tiff::decoder::ifd::Value) -> Vec<f64> {
    use tiff::decoder::ifd::Value as V;
    match v {
        V::List(l) => l.into_iter().flat_map(tag_f64s).collect(),
        V::Double(d) => vec![d],
        V::Float(f) => vec![f as f64],
        V::Unsigned(u) => vec![u as f64],
        V::Short(u) => vec![u as f64],
        V::Signed(i) => vec![i as f64],
        _ => vec![],
    }
}

fn decode_tiff(bytes: &[u8]) -> Result<SourceImage, DecodeError> {
    use tiff::decoder::{Decoder, DecodingResult, Limits};
    use tiff::tags::Tag;
    let mut limits = Limits::default();
    limits.decoding_buffer_size = MAX_DECODED_BYTES as usize;
    let mut d = Decoder::new(Cursor::new(bytes)).map_err(|e| DecodeError::Malformed(e.to_string()))?.with_limits(limits);
    let (w, h) = d.dimensions().map_err(|e| DecodeError::Malformed(e.to_string()))?;
    let ct = d.colortype().map_err(|e| DecodeError::Unsupported(e.to_string()))?;
    let n = match ct {
        tiff::ColorType::Gray(_) => 1,
        tiff::ColorType::GrayA(_) => 2,
        tiff::ColorType::RGB(_) => 3,
        tiff::ColorType::RGBA(_) => 4,
        other => return Err(DecodeError::Unsupported(format!("TIFF colour type {other:?}"))),
    };
    check_dims(w, h, n, 8)?;
    let mut geo = GeoInfo::default();
    if let Ok(Some(v)) = d.find_tag(Tag::Unknown(33550)) {
        let s = tag_f64s(v);
        if s.len() >= 3 {
            geo.pixel_scale = Some([s[0], s[1], s[2]]);
        }
    }
    if let Ok(Some(v)) = d.find_tag(Tag::Unknown(33922)) {
        let s = tag_f64s(v);
        if s.len() >= 6 {
            geo.tiepoint = Some([s[0], s[1], s[2], s[3], s[4], s[5]]);
        }
    }
    let mut nodata = None;
    if let Ok(Some(tiff::decoder::ifd::Value::Ascii(s))) = d.find_tag(Tag::Unknown(42113)) {
        let t = s.trim_matches(char::from(0)).trim().to_string();
        nodata = t.parse::<f64>().ok();
        geo.nodata_text = Some(t);
    }
    let res = d.read_image().map_err(|e| DecodeError::Malformed(e.to_string()))?;
    let px = (w * h) as usize;
    let (t, chans) = match res {
        DecodingResult::U8(v) => (SampleType::U8, deinterleave_f32(v.into_iter().map(|x| x as f32), n, px)),
        DecodingResult::U16(v) => (SampleType::U16, deinterleave_f32(v.into_iter().map(|x| x as f32), n, px)),
        DecodingResult::U32(v) => (SampleType::U32, deinterleave_f64(v.into_iter().map(|x| x as f64), n, px)),
        DecodingResult::I8(v) => (SampleType::I8, deinterleave_f32(v.into_iter().map(|x| x as f32), n, px)),
        DecodingResult::I16(v) => (SampleType::I16, deinterleave_f32(v.into_iter().map(|x| x as f32), n, px)),
        DecodingResult::I32(v) => (SampleType::I32, deinterleave_f64(v.into_iter().map(|x| x as f64), n, px)),
        DecodingResult::F16(v) => (SampleType::F16, deinterleave_f32(v.into_iter().map(|x| x.to_f32()), n, px)),
        DecodingResult::F32(v) => (SampleType::F32, deinterleave_f32(v.into_iter(), n, px)),
        DecodingResult::F64(v) => (SampleType::F64, deinterleave_f64(v.into_iter(), n, px)),
        other => return Err(DecodeError::Unsupported(format!("TIFF sample format {:?}", std::mem::discriminant(&other)))),
    };
    if chans.iter().any(|c| c.data.len() != px) {
        return Err(DecodeError::Malformed("TIFF sample count does not match dimensions".into()));
    }
    let mut img = blank(w, h, t, chans);
    if geo != GeoInfo::default() {
        img.notes.push("GeoTIFF metadata found; it is recorded but not required for import.".into());
        img.geo = Some(geo);
    }
    img.nodata = nodata;
    Ok(img)
}

fn decode_exr(bytes: &[u8]) -> Result<SourceImage, DecodeError> {
    use exr::prelude::*;
    let image = read()
        .no_deep_data()
        .largest_resolution_level()
        .all_channels()
        .first_valid_layer()
        .all_attributes()
        .from_buffered(Cursor::new(bytes))
        .map_err(|e| DecodeError::Malformed(e.to_string()))?;
    let layer = image.layer_data;
    let (w, h) = (layer.size.width() as u32, layer.size.height() as u32);
    let list = &layer.channel_data.list;
    check_dims(w, h, list.len(), 4)?;
    let px = (w * h) as usize;
    let mut any_half = false;
    let mut chans = Vec::new();
    for c in list.iter() {
        let data = match &c.sample_data {
            FlatSamples::F16(v) => {
                any_half = true;
                Samples::F32(v.iter().map(|x| x.to_f32()).collect())
            }
            FlatSamples::F32(v) => Samples::F32(v.clone()),
            FlatSamples::U32(v) => Samples::F64(v.iter().map(|x| *x as f64).collect()),
        };
        if data.len() != px {
            return Err(DecodeError::Unsupported(format!("EXR channel {} is subsampled", c.name)));
        }
        chans.push(Channel { name: c.name.to_string(), data });
    }
    if chans.is_empty() {
        return Err(DecodeError::Malformed("EXR has no channels".into()));
    }
    let all_f32 = list.iter().all(|c| matches!(c.sample_data, FlatSamples::F32(_)));
    let t = if any_half && !all_f32 { crate::decode::SampleType::F16 } else if all_f32 { crate::decode::SampleType::F32 } else { crate::decode::SampleType::U32 };
    Ok(blank(w, h, t, chans))
}

fn decode_raw(bytes: &[u8], r: &RawParams) -> Result<SourceImage, DecodeError> {
    check_dims(r.width, r.height, 1, 4)?;
    let exp = r.expected_len().ok_or_else(|| DecodeError::TooLarge("dimensions overflow".into()))?;
    if (bytes.len() as u64) < exp {
        return Err(DecodeError::Malformed(format!("RAW data has {} bytes; {} needed", bytes.len(), exp)));
    }
    let data = &bytes[r.header_offset as usize..exp as usize];
    let (w, h) = (r.width as usize, r.height as usize);
    let sb = r.sample.bytes();
    let mut out_f32 = Vec::new();
    let mut out_f64 = Vec::new();
    for row in 0..h {
        let src_row = if r.bottom_up { h - 1 - row } else { row };
        let line = &data[src_row * w * sb..(src_row + 1) * w * sb];
        for b in line.chunks_exact(sb) {
            match (r.sample, r.big_endian) {
                (RawSample::U8, _) => out_f32.push(b[0] as f32),
                (RawSample::U16, false) => out_f32.push(u16::from_le_bytes([b[0], b[1]]) as f32),
                (RawSample::U16, true) => out_f32.push(u16::from_be_bytes([b[0], b[1]]) as f32),
                (RawSample::U32, false) => out_f64.push(u32::from_le_bytes(b.try_into().unwrap()) as f64),
                (RawSample::U32, true) => out_f64.push(u32::from_be_bytes(b.try_into().unwrap()) as f64),
                (RawSample::F32, false) => out_f32.push(f32::from_le_bytes(b.try_into().unwrap())),
                (RawSample::F32, true) => out_f32.push(f32::from_be_bytes(b.try_into().unwrap())),
            }
        }
    }
    let (t, data) = match r.sample {
        RawSample::U8 => (SampleType::U8, Samples::F32(out_f32)),
        RawSample::U16 => (SampleType::U16, Samples::F32(out_f32)),
        RawSample::U32 => (SampleType::U32, Samples::F64(out_f64)),
        RawSample::F32 => (SampleType::F32, Samples::F32(out_f32)),
    };
    let mut img = blank(r.width, r.height, t, vec![Channel { name: "Gray".into(), data }]);
    img.nodata = r.nodata;
    if (bytes.len() as u64) > exp {
        img.notes.push(format!("{} trailing bytes after the raster were ignored", bytes.len() as u64 - exp));
    }
    Ok(img)
}

fn decode_pgm(bytes: &[u8]) -> Result<SourceImage, DecodeError> {
    // Header: magic, width, height, maxval, separated by whitespace with # comments.
    let mut pos = 2usize;
    let mut fields = Vec::new();
    while fields.len() < 3 {
        while pos < bytes.len() && (bytes[pos].is_ascii_whitespace() || bytes[pos] == b'#') {
            if bytes[pos] == b'#' {
                while pos < bytes.len() && bytes[pos] != b'\n' {
                    pos += 1;
                }
            } else {
                pos += 1;
            }
        }
        let start = pos;
        while pos < bytes.len() && bytes[pos].is_ascii_digit() {
            pos += 1;
        }
        if start == pos {
            return Err(DecodeError::Malformed("PGM header is incomplete".into()));
        }
        fields.push(std::str::from_utf8(&bytes[start..pos]).unwrap().parse::<u64>().map_err(|_| DecodeError::Malformed("PGM header number".into()))?);
    }
    let (w, h, maxval) = (fields[0], fields[1], fields[2]);
    if w > MAX_DIM as u64 || h > MAX_DIM as u64 {
        return Err(DecodeError::TooLarge(format!("{w} × {h}")));
    }
    let (w, h) = (w as u32, h as u32);
    check_dims(w, h, 1, 4)?;
    if maxval == 0 || maxval > 65535 {
        return Err(DecodeError::Malformed(format!("PGM maxval {maxval} out of range")));
    }
    let px = (w * h) as usize;
    let mut vals = Vec::with_capacity(px);
    if &bytes[..2] == b"P5" {
        pos += 1; // single whitespace after maxval
        let bps = if maxval > 255 { 2 } else { 1 };
        let need = px * bps;
        if bytes.len() < pos + need {
            return Err(DecodeError::Malformed(format!("PGM raster needs {need} bytes, {} present", bytes.len().saturating_sub(pos))));
        }
        let r = &bytes[pos..pos + need];
        if bps == 2 {
            vals.extend(r.chunks_exact(2).map(|b| u16::from_be_bytes([b[0], b[1]]) as f32));
        } else {
            vals.extend(r.iter().map(|b| *b as f32));
        }
    } else {
        let text = std::str::from_utf8(&bytes[pos..]).map_err(|_| DecodeError::Malformed("PGM text".into()))?;
        for t in text.split_ascii_whitespace().take(px) {
            vals.push(t.parse::<u32>().map_err(|_| DecodeError::Malformed("PGM sample".into()))? as f32);
        }
        if vals.len() != px {
            return Err(DecodeError::Malformed(format!("PGM has {} of {px} samples", vals.len())));
        }
    }
    if vals.iter().any(|v| *v > maxval as f32) {
        return Err(DecodeError::Malformed("PGM sample exceeds maxval".into()));
    }
    let t = if maxval > 255 { SampleType::U16 } else { SampleType::U8 };
    let mut img = blank(w, h, t, vec![Channel { name: "Gray".into(), data: Samples::F32(vals) }]);
    img.notes.push(format!("PGM maxval {maxval}"));
    Ok(img)
}

fn decode_with_image(bytes: &[u8], format: SourceFormat) -> Result<SourceImage, DecodeError> {
    let fmt = if format == SourceFormat::Bmp { image::ImageFormat::Bmp } else { image::ImageFormat::Jpeg };
    let mut reader = image::ImageReader::with_format(Cursor::new(bytes), fmt);
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MAX_DIM);
    limits.max_image_height = Some(MAX_DIM);
    limits.max_alloc = Some(MAX_DECODED_BYTES);
    reader.limits(limits);
    let img = reader.decode().map_err(|e| match e {
        image::ImageError::Limits(l) => DecodeError::TooLarge(l.to_string()),
        image::ImageError::Unsupported(u) => DecodeError::Unsupported(u.to_string()),
        other => DecodeError::Malformed(other.to_string()),
    })?;
    let (w, h) = (img.width(), img.height());
    let px = (w * h) as usize;
    use image::DynamicImage as D;
    let (n, t, vals): (usize, SampleType, Vec<f32>) = match img {
        D::ImageLuma8(b) => (1, SampleType::U8, b.into_raw().into_iter().map(|x| x as f32).collect()),
        D::ImageLumaA8(b) => (2, SampleType::U8, b.into_raw().into_iter().map(|x| x as f32).collect()),
        D::ImageRgb8(b) => (3, SampleType::U8, b.into_raw().into_iter().map(|x| x as f32).collect()),
        D::ImageRgba8(b) => (4, SampleType::U8, b.into_raw().into_iter().map(|x| x as f32).collect()),
        D::ImageLuma16(b) => (1, SampleType::U16, b.into_raw().into_iter().map(|x| x as f32).collect()),
        D::ImageRgb16(b) => (3, SampleType::U16, b.into_raw().into_iter().map(|x| x as f32).collect()),
        D::ImageRgba16(b) => (4, SampleType::U16, b.into_raw().into_iter().map(|x| x as f32).collect()),
        other => return Err(DecodeError::Unsupported(format!("{} pixel layout {:?}", format.label(), other.color()))),
    };
    let img = blank(w, h, t, deinterleave_f32(vals.into_iter(), n, px));
    Ok(img)
}

/// Decodes a colour image (PNG, JPEG or BMP) to RGBA8 (F125). At most 16384 × 16384 pixels.
pub fn decode_rgba(bytes: &[u8]) -> Result<(u32, u32, Vec<u8>), String> {
    if bytes.starts_with(b"\x89PNG") {
        let mut dec = png::Decoder::new(std::io::Cursor::new(bytes));
        dec.set_transformations(png::Transformations::normalize_to_color8());
        let mut r = dec.read_info().map_err(|e| e.to_string())?;
        let (w, h) = (r.info().width, r.info().height);
        if w > 16384 || h > 16384 {
            return Err(format!("{w} × {h} pixels is too large"));
        }
        let mut buf = vec![0; r.output_buffer_size().ok_or("image too large")?];
        let info = r.next_frame(&mut buf).map_err(|e| e.to_string())?;
        let px = &buf[..info.buffer_size()];
        let rgba: Vec<u8> = match info.color_type {
            png::ColorType::Rgba => px.to_vec(),
            png::ColorType::Rgb => px.chunks(3).flat_map(|c| [c[0], c[1], c[2], 255]).collect(),
            png::ColorType::GrayscaleAlpha => px.chunks(2).flat_map(|c| [c[0], c[0], c[0], c[1]]).collect(),
            png::ColorType::Grayscale => px.iter().flat_map(|&g| [g, g, g, 255]).collect(),
            png::ColorType::Indexed => return Err("indexed PNG was not expanded".into()),
        };
        return Ok((w, h, rgba));
    }
    let img = image::load_from_memory(bytes).map_err(|e| format!("not a PNG, JPEG or BMP image: {e}"))?;
    let rgba = img.to_rgba8();
    let (w, h) = rgba.dimensions();
    if w > 16384 || h > 16384 {
        return Err(format!("{w} × {h} pixels is too large"));
    }
    Ok((w, h, rgba.into_raw()))
}

/// Nearest-pixel resample of RGBA8 to `cols × rows` (F125: one pixel per terrain sample, image covering the footprint).
pub fn resample_rgba(w: u32, h: u32, px: &[u8], cols: u32, rows: u32) -> Vec<u8> {
    let mut out = Vec::with_capacity(cols as usize * rows as usize * 4);
    for j in 0..rows {
        let sy = ((j as f64 + 0.5) * h as f64 / rows as f64) as usize;
        for i in 0..cols {
            let sx = ((i as f64 + 0.5) * w as f64 / cols as f64) as usize;
            let k = (sy.min(h as usize - 1) * w as usize + sx.min(w as usize - 1)) * 4;
            out.extend_from_slice(&px[k..k + 4]);
        }
    }
    out
}

#[cfg(test)]
mod rgba_tests {
    use super::*;

    #[test]
    fn colour_images_decode_and_resample() {
        let mut png_bytes = Vec::new();
        {
            let mut enc = png::Encoder::new(&mut png_bytes, 2, 1);
            enc.set_color(png::ColorType::Rgb);
            enc.set_depth(png::BitDepth::Eight);
            enc.write_header().unwrap().write_image_data(&[255, 0, 0, 0, 0, 255]).unwrap();
        }
        let (w, h, px) = decode_rgba(&png_bytes).unwrap();
        assert_eq!((w, h, px.clone()), (2, 1, vec![255, 0, 0, 255, 0, 0, 255, 255]));
        let r = resample_rgba(w, h, &px, 4, 2);
        assert_eq!(r.len(), 4 * 2 * 4);
        assert_eq!((&r[0..4], &r[12..16]), (&[255u8, 0, 0, 255][..], &[0u8, 0, 255, 255][..]), "left red, right blue");
        assert!(decode_rgba(b"not an image").is_err());
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// Asymmetric fixture in "elevation units": row 0 / column 0 is the top-left of the image.
    /// Corners: top-left 10, top-right 40, bottom-left 80, bottom-right 160; centre (32, 24) = 99.5.
    pub fn fixture_value(i: u32, j: u32, w: u32, h: u32) -> f64 {
        if i == w / 2 && j == h / 2 {
            return 99.5;
        }
        let (u, v) = (i as f64 / (w - 1) as f64, j as f64 / (h - 1) as f64);
        10.0 * (1.0 - u) * (1.0 - v) + 40.0 * u * (1.0 - v) + 80.0 * (1.0 - u) * v + 160.0 * u * v
    }

    pub const W: u32 = 64;
    pub const H: u32 = 48;

    fn corners(img: &SourceImage, ch: &str) -> [f64; 5] {
        let c = img.channel(ch).unwrap();
        let (w, h) = (img.width as usize, img.height as usize);
        [c.data.get(0), c.data.get(w - 1), c.data.get((h - 1) * w), c.data.get(h * w - 1), c.data.get((h / 2) * w + w / 2)]
    }

    fn png_bytes(depth: png::BitDepth, ct: png::ColorType, data: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        {
            let mut e = png::Encoder::new(&mut out, W, H);
            e.set_color(ct);
            e.set_depth(depth);
            let mut wr = e.write_header().unwrap();
            wr.write_image_data(data).unwrap();
        }
        out
    }

    #[test]
    fn png_16_bit_keeps_every_level() {
        let mut d = Vec::new();
        for j in 0..H {
            for i in 0..W {
                let v = (fixture_value(i, j, W, H) * 256.0).round() as u16 + if (i, j) == (1, 0) { 1 } else { 0 };
                d.extend_from_slice(&v.to_be_bytes());
            }
        }
        let img = decode_bytes(&png_bytes(png::BitDepth::Sixteen, png::ColorType::Grayscale, &d), SourceFormat::Png, None, "t.png").unwrap();
        assert_eq!(img.sample_type, SampleType::U16);
        assert_eq!(corners(&img, "Gray"), [2560.0, 10240.0, 20480.0, 40960.0, 25472.0]);
        let c = img.channel("Gray").unwrap();
        assert_eq!(c.data.get(1) - (fixture_value(1, 0, W, H) * 256.0).round(), 1.0, "one 16-bit level survives");
    }

    #[test]
    fn png_rgba_8_bit_channels() {
        let mut d = Vec::new();
        for j in 0..H {
            for i in 0..W {
                let v = fixture_value(i, j, W, H).round() as u8;
                d.extend_from_slice(&[v, 255 - v, 7, if i == 0 { 0 } else { 255 }]);
            }
        }
        let img = decode_bytes(&png_bytes(png::BitDepth::Eight, png::ColorType::Rgba, &d), SourceFormat::Png, None, "t.png").unwrap();
        assert_eq!(img.channels.len(), 4);
        assert_eq!(corners(&img, "R")[0], 10.0);
        assert_eq!(corners(&img, "G")[0], 245.0);
        assert_eq!(img.channel("A").unwrap().data.get(0), 0.0);
    }

    pub fn tiff_bytes_f32(geo: bool) -> Vec<u8> {
        use tiff::encoder::{TiffEncoder, colortype};
        let data: Vec<f32> = (0..H).flat_map(|j| (0..W).map(move |i| fixture_value(i, j, W, H) as f32 + 0.123_456)).collect();
        let mut out = Cursor::new(Vec::new());
        {
            let mut enc = TiffEncoder::new(&mut out).unwrap();
            let mut im = enc.new_image::<colortype::Gray32Float>(W, H).unwrap();
            if geo {
                im.encoder().write_tag(tiff::tags::Tag::Unknown(33550), &[2.0f64, 2.0, 0.0][..]).unwrap();
                im.encoder().write_tag(tiff::tags::Tag::Unknown(42113), "-9999").unwrap();
            }
            im.write_data(&data).unwrap();
        }
        out.into_inner()
    }

    #[test]
    fn tiff_float_and_integer_variants() {
        let img = decode_bytes(&tiff_bytes_f32(true), SourceFormat::Tiff, None, "t.tif").unwrap();
        assert_eq!(img.sample_type, SampleType::F32);
        let c = corners(&img, "Gray");
        assert_eq!(c[0], (10.0f32 + 0.123_456) as f64, "float precision kept");
        assert_eq!(img.nodata, Some(-9999.0));
        assert_eq!(img.geo.as_ref().unwrap().pixel_scale, Some([2.0, 2.0, 0.0]));
        use tiff::encoder::{TiffEncoder, colortype};
        let mut out = Cursor::new(Vec::new());
        {
            let mut enc = TiffEncoder::new(&mut out).unwrap();
            let data: Vec<u16> = (0..H).flat_map(|j| (0..W).map(move |i| (fixture_value(i, j, W, H) * 256.0).round() as u16)).collect();
            enc.write_image::<colortype::Gray16>(W, H, &data).unwrap();
            let data: Vec<i16> = (0..H).flat_map(|j| (0..W).map(move |i| fixture_value(i, j, W, H).round() as i16 - 100)).collect();
            enc.write_image::<colortype::GrayI16>(W, H, &data).unwrap();
        }
        let img = decode_bytes(&out.into_inner(), SourceFormat::Tiff, None, "t.tif").unwrap();
        assert_eq!(img.sample_type, SampleType::U16);
        assert_eq!(corners(&img, "Gray")[3], 40960.0);
    }

    #[test]
    fn tiff_signed_32_bit_and_double_variants() {
        use tiff::encoder::{TiffEncoder, colortype};
        let enc = |f: &dyn Fn(&mut TiffEncoder<&mut Cursor<Vec<u8>>>)| {
            let mut out = Cursor::new(Vec::new());
            {
                let mut e = TiffEncoder::new(&mut out).unwrap();
                f(&mut e);
            }
            out.into_inner()
        };
        let v = |i: u32, j: u32| fixture_value(i, j, W, H);
        let i16s = enc(&|e| e.write_image::<colortype::GrayI16>(W, H, &(0..H).flat_map(|j| (0..W).map(move |i| v(i, j).round() as i16 - 100)).collect::<Vec<_>>()).unwrap());
        let img = decode_bytes(&i16s, SourceFormat::Tiff, None, "t").unwrap();
        assert_eq!((img.sample_type, corners(&img, "Gray")[0]), (SampleType::I16, -90.0));
        let u32s = enc(&|e| e.write_image::<colortype::Gray32>(W, H, &(0..H).flat_map(|j| (0..W).map(move |i| (v(i, j) * 1_000_000.0).round() as u32 + 7)).collect::<Vec<_>>()).unwrap());
        let img = decode_bytes(&u32s, SourceFormat::Tiff, None, "t").unwrap();
        assert_eq!((img.sample_type, corners(&img, "Gray")[3]), (SampleType::U32, 160_000_007.0), "u32 kept exactly");
        let i32s = enc(&|e| e.write_image::<colortype::GrayI32>(W, H, &(0..H).flat_map(|j| (0..W).map(move |i| -(v(i, j) * 1000.0).round() as i32)).collect::<Vec<_>>()).unwrap());
        let img = decode_bytes(&i32s, SourceFormat::Tiff, None, "t").unwrap();
        assert_eq!((img.sample_type, corners(&img, "Gray")[1]), (SampleType::I32, -40_000.0));
        let f64s = enc(&|e| e.write_image::<colortype::Gray64Float>(W, H, &(0..H).flat_map(|j| (0..W).map(move |i| v(i, j) + 1e-9)).collect::<Vec<_>>()).unwrap());
        let img = decode_bytes(&f64s, SourceFormat::Tiff, None, "t").unwrap();
        assert_eq!((img.sample_type, corners(&img, "Gray")[2]), (SampleType::F64, 80.0 + 1e-9));
        let u8s = enc(&|e| e.write_image::<colortype::RGB8>(W, H, &(0..H).flat_map(|j| (0..W).flat_map(move |i| [v(i, j).round() as u8, 1, 2])).collect::<Vec<_>>()).unwrap());
        let img = decode_bytes(&u8s, SourceFormat::Tiff, None, "t").unwrap();
        assert_eq!((img.sample_type, img.channels.len(), corners(&img, "R")[3]), (SampleType::U8, 3, 160.0));
    }

    #[test]
    fn exr_half_and_float() {
        use exr::prelude::*;
        let make = |half: bool| -> Vec<u8> {
            let samples = if half {
                FlatSamples::F16((0..H).flat_map(|j| (0..W).map(move |i| f16::from_f32(fixture_value(i, j, W, H) as f32))).collect())
            } else {
                FlatSamples::F32((0..H).flat_map(|j| (0..W).map(move |i| fixture_value(i, j, W, H) as f32 + 0.25)).collect())
            };
            let ch = AnyChannels::sort(smallvec::smallvec![AnyChannel::new("Y", samples)]);
            let layer = Layer::new((W as usize, H as usize), LayerAttributes::named("height"), Encoding::FAST_LOSSLESS, ch);
            let mut out = Cursor::new(Vec::new());
            Image::from_layer(layer).write().to_buffered(&mut out).unwrap();
            out.into_inner()
        };
        let img = decode_bytes(&make(false), SourceFormat::Exr, None, "t.exr").unwrap();
        assert_eq!(img.sample_type, crate::decode::SampleType::F32);
        assert_eq!(corners(&img, "Y")[4], 99.75);
        let img = decode_bytes(&make(true), SourceFormat::Exr, None, "t.exr").unwrap();
        assert_eq!(img.sample_type, crate::decode::SampleType::F16);
        assert_eq!(corners(&img, "Y")[3], 160.0);
    }

    #[test]
    fn raw_byte_order_offset_and_truncation() {
        let mut le = vec![0xAB; 7];
        let mut be = vec![0xAB; 7];
        for j in 0..H {
            for i in 0..W {
                let v = (fixture_value(i, j, W, H) * 256.0).round() as u16;
                le.extend_from_slice(&v.to_le_bytes());
                be.extend_from_slice(&v.to_be_bytes());
            }
        }
        let p = RawParams { width: W, height: H, sample: RawSample::U16, big_endian: false, header_offset: 7, bottom_up: false, nodata: None };
        let a = decode_bytes(&le, SourceFormat::Raw, Some(&p), "t.r16").unwrap();
        let b = decode_bytes(&be, SourceFormat::Raw, Some(&RawParams { big_endian: true, ..p }), "t.r16").unwrap();
        assert_eq!(a.channels[0], b.channels[0]);
        assert_eq!(corners(&a, "Gray"), [2560.0, 10240.0, 20480.0, 40960.0, 25472.0]);
        let flipped = decode_bytes(&le, SourceFormat::Raw, Some(&RawParams { bottom_up: true, ..p }), "t.r16").unwrap();
        assert_eq!(corners(&flipped, "Gray")[0], 20480.0, "bottom-up row order");
        assert!(matches!(decode_bytes(&le[..le.len() - 1], SourceFormat::Raw, Some(&p), "t"), Err(DecodeError::Malformed(_))));
        let huge = RawParams { width: 100_000, height: 100_000, ..p };
        assert!(matches!(decode_bytes(&le, SourceFormat::Raw, Some(&huge), "t"), Err(DecodeError::TooLarge(_))));
        // R32 float.
        let mut f = Vec::new();
        for j in 0..H {
            for i in 0..W {
                f.extend_from_slice(&(fixture_value(i, j, W, H) as f32 - 0.5).to_le_bytes());
            }
        }
        let img = decode_bytes(&f, SourceFormat::Raw, Some(&RawParams { sample: RawSample::F32, header_offset: 0, ..p }), "t.r32").unwrap();
        assert_eq!(corners(&img, "Gray")[4], 99.0);
    }

    #[test]
    fn pgm_ascii_and_16_bit_binary() {
        let mut b = format!("P5\n# comment\n{W} {H}\n65535\n").into_bytes();
        for j in 0..H {
            for i in 0..W {
                b.extend_from_slice(&((fixture_value(i, j, W, H) * 256.0).round() as u16).to_be_bytes());
            }
        }
        let img = decode_bytes(&b, SourceFormat::Pgm, None, "t.pgm").unwrap();
        assert_eq!(img.sample_type, SampleType::U16);
        assert_eq!(corners(&img, "Gray")[2], 20480.0);
        assert!(decode_bytes(&b[..b.len() - 2], SourceFormat::Pgm, None, "t").is_err(), "truncated");
        let mut a = format!("P2 {W} {H} 255\n");
        for j in 0..H {
            for i in 0..W {
                a += &format!("{} ", fixture_value(i, j, W, H).round() as u8);
            }
        }
        let img = decode_bytes(a.as_bytes(), SourceFormat::Pgm, None, "t.pgm").unwrap();
        assert_eq!(corners(&img, "Gray")[1], 40.0);
    }

    #[test]
    fn bmp_and_jpeg() {
        let gray: Vec<u8> = (0..H).flat_map(|j| (0..W).map(move |i| fixture_value(i, j, W, H).round() as u8)).collect();
        let buf = image::GrayImage::from_raw(W, H, gray).unwrap();
        let mut bmp = Cursor::new(Vec::new());
        image::DynamicImage::ImageLuma8(buf.clone()).to_rgb8().write_to(&mut bmp, image::ImageFormat::Bmp).unwrap();
        let img = decode_bytes(bmp.get_ref(), SourceFormat::Bmp, None, "t.bmp").unwrap();
        assert_eq!(corners(&img, "R")[..4], [10.0, 40.0, 80.0, 160.0]);
        let mut jpg = Cursor::new(Vec::new());
        image::DynamicImage::ImageLuma8(buf).write_to(&mut jpg, image::ImageFormat::Jpeg).unwrap();
        let img = decode_bytes(jpg.get_ref(), SourceFormat::Jpeg, None, "t.jpg").unwrap();
        assert!(img.is_lossy() && img.notes.iter().any(|n| n.contains("lossy")));
        let c = corners(&img, "Gray");
        assert!((c[3] - 160.0).abs() < 12.0, "JPEG approximates ({})", c[3]);
    }

    #[test]
    fn malformed_files_are_rejected() {
        for (fmt, bytes) in [
            (SourceFormat::Png, b"\x89PNG\r\n\x1a\nGARBAGE".to_vec()),
            (SourceFormat::Tiff, b"II*\0\xff\xff\xff\xff".to_vec()),
            (SourceFormat::Exr, vec![0x76, 0x2f, 0x31, 0x01, 2, 0, 0, 0]),
            (SourceFormat::Pgm, b"P5 64".to_vec()),
            (SourceFormat::Bmp, b"BM\0\0".to_vec()),
            (SourceFormat::Jpeg, vec![0xFF, 0xD8, 0xFF, 0x00]),
        ] {
            assert!(decode_bytes(&bytes, fmt, None, "bad").is_err(), "{fmt:?} accepted garbage");
        }
        let mut t = tiff_bytes_f32(false);
        t.truncate(t.len() / 2);
        assert!(decode_bytes(&t, SourceFormat::Tiff, None, "t").is_err(), "truncated TIFF");
    }
}
