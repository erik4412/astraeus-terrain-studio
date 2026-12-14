//! Screenshot and timelapse recorder (F114, Pro): saves the 3D view only (never the UI or the screen) as PNG, with
//! the default, a transparent or a custom background. A timelapse writes a numbered image sequence into a folder,
//! one frame every few seconds while the terrain changes. MP4 is not written (it would need a video encoder).

use std::path::{Path, PathBuf};
use std::time::Instant;

use crate::app::EditorApp;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Background {
    Default,
    Transparent,
    Color([f32; 3]),
}

impl Background {
    /// Clear colour for the renderer (linear), or None for the normal one.
    pub fn clear(self) -> Option<[f64; 4]> {
        match self {
            Background::Default => None,
            Background::Transparent => Some([0.0; 4]),
            Background::Color(c) => Some([c[0] as f64, c[1] as f64, c[2] as f64, 1.0]),
        }
    }
}

pub struct Timelapse {
    pub dir: PathBuf,
    pub every_s: f32,
    pub frames: u32,
    last: Option<Instant>,
    last_state: u64,
}

impl Timelapse {
    pub fn new(dir: PathBuf, every_s: f32) -> Self {
        Self { dir, every_s: every_s.max(0.2), frames: 0, last: None, last_state: u64::MAX }
    }

    /// The next frame's path when one is due: the interval has passed and the terrain changed since the last frame.
    pub fn due(&mut self, state: u64, now: Instant) -> Option<PathBuf> {
        let waited = self.last.is_none_or(|t| now.duration_since(t).as_secs_f32() >= self.every_s);
        if !waited || state == self.last_state {
            return None;
        }
        self.last = Some(now);
        self.last_state = state;
        self.frames += 1;
        Some(self.dir.join(format!("frame_{:05}.png", self.frames)))
    }
}

pub struct Capture {
    pub background: Background,
    /// A screenshot to save on the next rendered frame.
    pub shot: Option<PathBuf>,
    pub timelapse: Option<Timelapse>,
    pub every_s: f32,
}

impl Default for Capture {
    fn default() -> Self {
        Self { background: Background::Default, shot: None, timelapse: None, every_s: 2.0 }
    }
}

impl Capture {
    /// Path to write this frame, if any (a pending screenshot first, then a due timelapse frame).
    pub fn due(&mut self, state: u64) -> Option<PathBuf> {
        // A recorded flythrough frame (F119) is set as `shot` for exactly this frame.
        self.shot.take().or_else(|| self.timelapse.as_mut().and_then(|t| t.due(state, Instant::now())))
    }
}

/// Encodes RGBA8 pixels (already sRGB) as PNG, on a background thread so recording never stalls the UI.
pub fn save_png_async(app: &mut EditorApp, path: PathBuf, size: [u32; 2], rgba: Vec<u8>) {
    let fly_frame = path.file_name().is_some_and(|f| f.to_string_lossy().starts_with("fly_"));
    if fly_frame {
        // Flythrough frames come every UI frame: encode in place so pending images never pile up in memory.
        if let Err(e) = write_png(&path, size, &rgba) {
            app.fly = None;
            app.notify(format!("Flythrough stopped: {e}"), true);
        }
        return;
    }
    let shot = app.capture.timelapse.is_none();
    std::thread::spawn(move || {
        if let Err(e) = write_png(&path, size, &rgba) {
            eprintln!("capture {}: {e}", path.display());
        }
    });
    if shot {
        app.notify("Screenshot saved.", false);
    }
}

/// A PNG thumbnail at most `max_w` wide (nearest-pixel downscale), for share files (F140). Empty on error.
pub fn thumbnail_png(size: [u32; 2], rgba: &[u8], max_w: u32) -> Vec<u8> {
    let k = (size[0] as f32 / max_w as f32).max(1.0);
    let (w, h) = (((size[0] as f32 / k) as u32).max(1), ((size[1] as f32 / k) as u32).max(1));
    let mut px = Vec::with_capacity((w * h * 4) as usize);
    for j in 0..h {
        for i in 0..w {
            let (x, y) = (((i as f32 + 0.5) * k) as u32, ((j as f32 + 0.5) * k) as u32);
            let o = ((y.min(size[1] - 1) * size[0] + x.min(size[0] - 1)) * 4) as usize;
            px.extend_from_slice(&rgba[o..o + 4]);
        }
    }
    encode_png([w, h], &px).unwrap_or_default()
}

/// PNG bytes of RGBA8 pixels.
pub fn encode_png(size: [u32; 2], rgba: &[u8]) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    let mut out = Vec::new();
    let mut enc = png::Encoder::new(&mut out, size[0], size[1]);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    enc.write_header()?.write_image_data(rgba)?;
    Ok(out)
}

fn base64(data: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut s = String::with_capacity(data.len().div_ceil(3) * 4);
    for c in data.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        for k in 0..4 {
            s.push(if k <= c.len() { T[(n >> (18 - 6 * k) & 63) as usize] as char } else { '=' });
        }
    }
    s
}

/// Before/after slider export (F120): one self-contained HTML page with both PNGs embedded and a draggable divider.
pub fn before_after_html(title: &str, before_png: &[u8], after_png: &[u8], size: [u32; 2]) -> String {
    let esc: String = title.chars().map(|c| match c { '<' => "&lt;".into(), '>' => "&gt;".into(), '&' => "&amp;".into(), '"' => "&quot;".into(), c => c.to_string() }).collect();
    format!(
        r#"<!doctype html><html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1"><title>{esc}</title>
<style>body{{margin:0;background:#15161a;color:#e8e9ed;font:14px system-ui,sans-serif}}main{{max-width:{w}px;margin:24px auto;padding:0 16px}}
.ba{{position:relative;width:100%;aspect-ratio:{w}/{h};overflow:hidden;border-radius:8px;user-select:none}}
.ba img{{position:absolute;inset:0;width:100%;height:100%;display:block}}.ba .top{{clip-path:inset(0 calc(100% - var(--p,50%)) 0 0)}}
.ba .bar{{position:absolute;top:0;bottom:0;left:var(--p,50%);width:3px;margin-left:-1px;background:#fff}}
.lbl{{position:absolute;top:10px;padding:2px 8px;background:#000a;border-radius:4px}}input{{width:100%;margin-top:10px}}</style></head>
<body><main><h1 style="font-size:18px">{esc}</h1><div class="ba" id="ba"><img src="data:image/png;base64,{a}" alt="After"><img class="top" src="data:image/png;base64,{b}" alt="Before">
<div class="bar"></div><span class="lbl" style="left:10px">Before</span><span class="lbl" style="right:10px">After</span></div>
<input type="range" min="0" max="100" value="50" aria-label="Before / after divider" oninput="document.getElementById('ba').style.setProperty('--p',this.value+'%')">
<p style="color:#989ca6">Made with Astraeus Terrain Studio.</p></main></body></html>"#,
        w = size[0],
        h = size[1],
        a = base64(after_png),
        b = base64(before_png),
    )
}

pub fn write_png(path: &Path, size: [u32; 2], rgba: &[u8]) -> Result<(), Box<dyn std::error::Error>> {
    let mut enc = png::Encoder::new(std::io::BufWriter::new(std::fs::File::create(path)?), size[0], size[1]);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    enc.write_header()?.write_image_data(rgba)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timelapse_waits_for_the_interval_and_a_change() {
        let mut t = Timelapse::new(PathBuf::from("x"), 2.0);
        let t0 = Instant::now();
        assert_eq!(t.due(1, t0), Some(PathBuf::from("x").join("frame_00001.png")));
        assert_eq!(t.due(2, t0 + std::time::Duration::from_secs(1)), None, "too soon");
        assert_eq!(t.due(1, t0 + std::time::Duration::from_secs(3)), None, "unchanged terrain");
        assert!(t.due(2, t0 + std::time::Duration::from_secs(3)).is_some_and(|p| p.ends_with("frame_00002.png")));
        assert_eq!(Background::Transparent.clear(), Some([0.0; 4]));
        assert_eq!((base64(b"Man"), base64(b"Ma"), base64(b"M"), base64(b"")), ("TWFu".into(), "TWE=".into(), "TQ==".into(), String::new()));
        let png = encode_png([1, 1], &[1, 2, 3, 255]).unwrap();
        let thumb = thumbnail_png([1024, 512], &[9u8; 1024 * 512 * 4], 256);
        let r = png::Decoder::new(std::io::Cursor::new(&thumb)).read_info().unwrap();
        assert_eq!((r.info().width, r.info().height), (256, 128));
        let html = before_after_html("A <b>", &png, &png, [640, 360]);
        assert!(html.contains("A &lt;b&gt;") && html.matches("data:image/png;base64,").count() == 2 && html.contains("aspect-ratio:640/360"));
        let p = std::env::temp_dir().join("astraeus-capture-test.png");
        write_png(&p, [2, 1], &[255, 0, 0, 255, 0, 0, 0, 0]).unwrap();
        assert!(std::fs::metadata(&p).unwrap().len() > 0);
        let _ = std::fs::remove_file(p);
    }
}
