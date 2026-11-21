# Astraeus Terrain Studio — prototype 0.1

Native Windows heightmap sculptor for Roblox terrain. Rust + wgpu + winit + egui
(egui/winit/wgpu integrated through `eframe` 0.37, which shares one wgpu device
between the 3D viewport and the UI).

Project records, decisions, test evidence and limitations live in the Obsidian
vault `C:\Users\Erik\Desktop\Astraeus` (Implementation Log, Engineering/Work log).

## Build (reproducible)

Requirements (as used for the recorded build on 2026-11-21):

- Windows 10/11 x64
- Visual Studio 2022 (Community or Build Tools) with **MSVC v143 x64/x86 build tools**
  (`Microsoft.VisualStudio.Component.VC.Tools.x86.x64`, tested 14.44.35207) and the
  **Windows 11 SDK 10.0.26100** (`Microsoft.VisualStudio.Component.Windows11SDK.26100`)
- rustup; the toolchain is pinned to Rust **1.100.0** by `rust-toolchain.toml` and installs automatically

```powershell
winget install --id Rustlang.Rustup -e
cargo build --release --locked
```

Output: `target\release\astraeus-terrain-studio.exe` (a copy of the reviewed build is in `dist\`).
`--locked` uses the committed `Cargo.lock` exactly.

Tests:

```powershell
cargo test --workspace --release --locked
```

In-app acceptance run (opens the real window, drives it with synthetic input for
~14 s, writes `report.json`, a saved project and exports, then closes):

```powershell
.\target\release\astraeus-terrain-studio.exe --self-test C:\temp\astraeus-selftest --samples 256
python -I tools\verify_export.py C:\temp\astraeus-selftest
```

`verify_export.py` (Python 3 + Pillow + NumPy) decodes the PNGs and parses the
project file without using any Astraeus code.

Opening a project: `astraeus-terrain-studio.exe path\to\terrain.astraeus`, or **Open** (Ctrl+O).

## Controls

| Action | Input |
|---|---|
| Orbit | Middle drag · Alt+Left drag |
| Pan | Shift+Middle drag · Right drag · Alt+Shift+Left drag |
| Zoom (about the cursor) | Wheel |
| Frame terrain / Top view / Ortho toggle | F / T / O |
| Grid / Wireframe / Elevation colours | G / W / E |
| Sculpt | Left drag |
| Temporary Smooth | Hold Shift when starting a stroke |
| Invert Raise/Lower | Hold Ctrl when starting a stroke |
| Sample flatten elevation | Ctrl+click (Flatten tool) |
| Cancel the active stroke | Esc (also on window focus loss) |
| Tools | 1 Raise/Lower · 2 Smooth · 3 Flatten |
| Radius / strength | `[` `]` / `-` `=` (×1.15 per press) or type values in Properties |
| Undo / Redo | Ctrl+Z / Ctrl+Shift+Z or Ctrl+Y |
| New / Open / Save / Save As / Export | Ctrl+N / Ctrl+O / Ctrl+S / Ctrl+Shift+S / Ctrl+E |

Navigation input is never interpreted as sculpting: strokes start only from a left
press over the viewport with no other mouse button held and Alt released; while a
stroke runs, navigation is ignored.

## Units and conventions

- Studs. +Y up, columns along +X, rows along +Z. Cell-centre samples: sample (i, j) sits at
  `origin + ((i + 0.5)·spacing, (j + 0.5)·spacing)`; footprint = samples × spacing.
- Brush strength: Raise/Lower in **studs per second** at the centre; Smooth in
  **relaxation passes per second**; Flatten in **% of the remaining gap removed per second**.
  Falloff scales strength by distance (Smooth, Linear, Sphere, Constant).
- Strokes are sampled by distance (dab every 10 % of the radius) and time (at least every
  1/120 s while held); each dab applies the elapsed time, so results do not depend on input
  event rate. One stroke = one undo entry.

## Crates

| Crate | Responsibility |
|---|---|
| `astraeus-core` | Float32 heightfield, validation, brushes, strokes (sampling, capture, cancel), history, dirty rects. No GPU/UI. |
| `astraeus-project` | `.astraeus` container (versioned manifest + f32 LE raster + CRC-32, atomic save), 16-bit PNG export + JSON sidecar |
| `astraeus-render` | wgpu terrain renderer (height texture + implicit grid, partial uploads, MSAA offscreen target), orbit camera, CPU picking |
| `astraeus-app` | Window, egui workspace, input state machine, commands, background file jobs, self-test |

## File formats

`.astraeus` (container v1): `"ASTRAEUS-PROJECT"` · u32 version · u32 manifest length · JSON
manifest · u32 manifest CRC-32 · raw little-endian f32 raster (length and CRC-32 in the
manifest). Dimensions are validated before allocation; truncation, trailing bytes, checksum
mismatch, non-finite heights and unknown conventions are rejected. Saves write a temporary
sibling, re-read and validate it, then rename over the destination.

Heightmap export: 16-bit grayscale PNG, `value = round(clamp((h − min)/(max − min), 0, 1)·65535)`,
image row 0 = min-Z edge, column 0 = min-X edge, plus `<name>.png.json` with dimensions,
spacing, origin, axes, sample convention, elevation range, clipping and quantization.
**Roblox import compatibility is unverified** until tested in Studio.

## Known limitations (prototype)

See the vault's Implementation Log for the authoritative list. Highlights: one contiguous
raster up to 2048 samples per axis (prototype guard, not an edition limit); count-based undo
cap (200 entries); no material painting, colormap, Roblox preview, layers or splines yet;
Roblox import not tested; brush strength is not pressure-sensitive.
