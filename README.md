# Astraeus Terrain Studio — editor 0.5

Native Windows terrain editor for Roblox: multi-format heightmap import,
layered nondestructive sculpting, masks, editable splines (road, path, river, stream, ridge, valley, custom), water
(ocean, lakes, waterfalls), Roblox object placement, vegetation layers, Roblox material painting, procedural noise and
erosion, supporting meshes, and four
exports: Roblox heightmap + colormap files, a single-file Worldforger world
package (`.wfgworld`), a terrain-only Link package (`.astlink`) for the free Astraeus Link Studio plugin
(`astraeus-link-plugin/`, see `docs/link-package.md`), and a generated Luau fallback module.
Rust + wgpu + winit + egui (integrated through `eframe` 0.37, which shares one
wgpu device between the viewport and the UI).

Project records and test evidence are kept in a private Obsidian vault; see `docs/` for the public notes.

## Build (reproducible)

Requirements (as used for the recorded build):

- Windows 10/11 x64
- Visual Studio 2022 (Community or Build Tools) with **MSVC v143 x64/x86 build tools** (tested 14.44.35207)
  and the **Windows 11 SDK 10.0.26100**
- rustup; the toolchain is pinned to Rust **1.100.0** by `rust-toolchain.toml`

```powershell
winget install --id Rustlang.Rustup -e
cargo build --release --locked
```

Output: `target\release\astraeus-terrain-studio.exe` (the 0.5 build is copied to `dist\astraeus-terrain-studio-0.5.exe` and `dist\astraeus-terrain-studio.exe`).

```powershell
cargo test --workspace --release --locked
```

End-to-end demonstration in the real window (opens unfocused, ignores the
keyboard, drives the editor with synthetic pointer input for ~25–35 s). It
imports a 16-bit PNG through the import window, sculpts, cancels one import,
imports an 8-bit map as a layer, saves/reopens, then writes the standard
export, adds schema 1.2 content (stream, custom modifier, valley, a road with a linear point and a shoulder,
ocean mask, a lake with a shoreline, a waterfall, Roblox terrain settings, a Roblox-asset object, two vegetation
layers), writes a `.wfgworld` 1.2 package (parsed back, validated, and checked by `tools\verify_package.py`
without a console window), then edits the world (moves a road point, widens the river, deletes the ridge, adds a valley)
and writes `demo-r2.wfgworld`, checking that only the edited components' fingerprints changed, and a Luau module:

```powershell
.\target\release\astraeus-terrain-studio.exe --self-test C:\temp\astraeus-demo --samples 512
python -I tools\verify_export.py C:\temp\astraeus-demo
python -I tools\verify_package.py C:\temp\astraeus-demo\demo.wfgworld C:\temp\astraeus-demo\composite.f32
python -I tools\verify_package.py C:\temp\astraeus-demo\demo-r2.wfgworld
```

The Python tools (Python 3 + Pillow + NumPy) check the PNGs, colormap colours,
project container and package without any Astraeus code.
`tools\make_import_fixtures.py` regenerates the independent heightmap fixtures
in `tests\fixtures\heightmaps` (checked by `crates/astraeus-project/tests/independent_fixtures.rs`).

## Workspace

- **Top bar**: File / Edit / View / Terrain / Help menus, the **workflow tabs** (Shape, Paint, Roads & Rivers,
  Water, Plants, Objects, Export), Undo / Redo, **Roblox preview**, the **Export** button, and the project
  name with `*` for unsaved changes. Picking a tool by shortcut switches to its tab.
- **Tool column** (left, collapsible from View): the current tab's tools as labelled rows with their shortcut key,
  plus the tab's one-off actions (Generate: noise / erosion; Heightmaps; Import OBJ mesh). Water, Plants and Export
  have no tool: clicks in the view only navigate there.
- **3D view** with a floating toolbar for shading (Shaded, Elevation, Slope, Material), Wire, Contours, Grid,
  Water and a View menu (standard views, orthographic, contour interval).
- **Settings panel** (right, resizable, collapsible): the active tool's settings in a card, or the Water,
  Plants or Export settings; **Layers & Scene** below.
- **Status bar**: dimensions, cursor position/elevation, brush, background jobs with progress and Cancel,
  messages, fps/CPU. History and Performance open as windows from the View menu.
- A **welcome card** over an untouched start terrain offers New terrain, New from heightmap, Open and recent
  projects.
- Settings (Ctrl+,): navigation scheme, orbit around the cursor point, zoom speed/inversion, interface scale,
  autosave interval, undo memory budget. Settings, panel visibility and recent projects persist between sessions.

## Controls

| Action | Input |
|---|---|
| Orbit | Middle drag (or Right drag in the "Right-drag orbit" scheme) · Alt+Left drag |
| Pan | Shift+Middle / Right drag · Alt+Shift+Left drag |
| Zoom at cursor | Wheel |
| Frame terrain / selection | F / Shift+F |
| Top / front / side view, ortho | T / H / J, O |
| Shading modes | Alt+1 … Alt+4 |
| Grid, wireframe, contours, Roblox preview | G, W, L, U |
| Tools | 1–9 sculpt tools, X rect select, B brush select, P protection, R road, V river, N path, E ridge, Y valley, C custom spline, M material, Q objects |
| Temporary smooth / invert | Shift / Ctrl at stroke start |
| Cancel current operation | Esc |
| Radius / strength | `[` `]` / `-` `=` |
| Undo / redo | Ctrl+Z / Ctrl+Shift+Z, Ctrl+Y |
| Command palette, shortcuts (customisable in F1) | Ctrl+P, F1 |

## Tools

| Tool | Operation | Units | Ctrl |
|---|---|---|---|
| Raise/Lower | Δ = rate·dt·w | studs/s | lower |
| Smooth | toward box mean, 1 − e^(−rate·dt·w) | passes/s | — |
| Flatten | toward target T, 1 − (1−p)^(dt·w) | % of gap/s | Ctrl+click samples T |
| Clay | build to plane mean + depth | studs/s, depth studs | dig |
| Scrape | shave to plane = mean | studs/s | fill |
| Terrace | toward continuous terrace profile | % of gap/s, step studs | — |
| Noise | rate·dt·w·fbm(x,z) | studs/s, feature studs | invert |
| Ramp | two clicks + Apply: linear ramp, capsule footprint | width/falloff studs | — |
| Stamp | click: intensity × stamp(rotated, scaled) | studs | subtract |

Every sculpt tool writes into the **active layer**; hidden or transparent
layers refuse edits. One stroke/click = one undo step. Edit weight =
falloff × selection (if any) × (1 − protection), so protected terrain is never
changed. Strokes are sampled by distance and time, so results are independent
of input rate.

## Layers, masks, splines, materials

- Composition per sample: `h = base; for each visible layer: h += opacity · mask · f(delta)`
  with f = identity (Add), max(d,0) (Raise only) or min(d,0) (Lower only); then
  enabled splines in order; clamp. Merge down and Bake are explicit commands.
- Masks: protection (painted or generated from height/slope), selection
  (rectangle with feather, brush, invert/all/none), per-layer masks.
  Generated masks combine by Replace / Add (max) / Subtract (min(old, 1−new)) / Intersect (min).
- Splines (`docs/wfgworld-schema.md` §4-§5, schema 1.2, is the contract): road and path grade the terrain to their
  elevation profile; river and stream carve a parabolic channel below the water surface and only lower terrain
  (never closed; streams are narrow rivers with a bank); ridge raises by Height; valley lowers by Depth; custom
  raises, lowers or flattens. Each point has a type (smooth, linear, corner) and a tangent (automatic, manual
  handles; 1.1 points stay "legacy" and keep their 1.1 geometry exactly); smooth manual handles stay collinear.
  Width, depth and height can vary per point; a shoulder (road, path) or bank (river, stream) widens the
  full-strength zone and takes its own edge material; falloff is smooth or linear; the spline material is applied
  where distance <= half-width (below painted overrides, above material rules). Click to place points (Enter or
  double-click finishes, Esc cancels), click the curve to insert, drag or type coordinates, rename, reverse,
  duplicate, snap to terrain, make downhill / correct downhill (minimum fall per point). Analysis: length, max and
  mean grade, drop, tightest bend, steep grade, tight bend, uphill water, self-crossing, points outside the terrain,
  voxel budget, and the component type/version it exports as. Splines stay editable (nondestructive) until baked
  into a layer.
- Water (Water section): ocean level with coverage "connected to the edge" (flood fill, inland pits stay dry) or
  the whole footprint; lakes defined by a seed and a surface (4-neighbour fill below the surface, optional sample
  limit, shoreline material baked into the export, optional colour); waterfalls (metadata); Roblox water/grass
  settings. The viewport water preview follows the §8.2 rule: water at W wherever W > terrain + 0.001.
- Objects: OBJ meshes and Roblox-asset objects (asset id digit string, kind, layer, tags, pivot, collide/shadow,
  placeholder size/colour); objects without a loaded mesh show their placeholder box.
- Materials: painted override → first matching rule (elevation, slope, mask) → default.
  Colormap export uses the Roblox colour key from the official docs.

## Heightmap import

File → New Project from Heightmap (Ctrl+Shift+O), Import Heightmap as Layer
(Ctrl+Shift+L), Replace Base Terrain. All three use one import window: source
info and statistics, 2D source preview, live 3D preview with labelled corners
and axes, resulting size/memory/Roblox footprint, warnings. Controls: channel,
rotation, flip X/Z, row order, normalized/absolute mapping, source/output
ranges, spacing, grid size, fit (stretch/crop/pad), resampling
(auto/nearest/bilinear/bicubic/area), no-data value/range and policy.
Nothing changes until you confirm; Cancel leaves the project untouched. Each
import is recorded in the project (file name, size, CRC-32, settings).

| Format | Variants decoded and tested |
|---|---|
| PNG | 8-bit, 16-bit gray; RGB/RGBA (channel or luminance) |
| TIFF / GeoTIFF | u16/u32, i16/i32, f32/f64 gray, u8 RGB; GeoTIFF pixel scale and GDAL no-data tags (tiepoint is read but untested) |
| OpenEXR | half and float, scanline (via the `exr` crate) |
| RAW / R16 / R32 | u8/u16/u32/f32, either byte order, header offset, top-down or bottom-up; length checked first |
| PGM | P5 8- and 16-bit, P2 ASCII |
| BMP, JPEG | 8-bit; JPEG always shows a lossy warning |

Terrain is capped at 4096 samples per axis — 16,384 × 16,384 studs at 4 studs, Roblox's largest heightmap import
(4096 × 4096 px) and the `.wfgworld` limit. Larger sources are resampled (the window shows the resulting spacing).
The 3D view draws at most 2048 points per side; above that it shows every second sample, while editing, picking
and exports use every sample. New terrain offers square presets from 512 to 16,384 studs.

The standard export's dialog and `_IMPORT.txt` list the exact Size and Position to type into Studio
(Terrain Editor › Create › Import, Snap to Voxels off).

## Exports

The export window has three targets:

- **Standard files** — Roblox heightmap + colormap PNGs, metadata, import notes.
- **Worldforger package** (`.wfgworld`) — one file: header, CRC-checked JSON
  manifest (schema 1.2, reads 1.0–1.2: project ID, export revision, world dimensions, axes,
  origin, payload table, capabilities, typed components with stable IDs,
  compatibility report) and payloads (f32 heights, u8 materials; with splines `terrain.height_base` and
  `terrain.materials_base`, the terrain and materials before splines; `water.bodies` for lakes and the ocean
  mask; `mask.*` for vegetation). Written atomically and read back before replacing the target; refused while
  the readiness preview lists blocking errors. Components: `water.level` (ocean, coverage), `water.lake`,
  `water.waterfall`, splines (road, path, river, stream, ridge, valley, custom: baked into `terrain.height`
  and kept as editable metadata with a stable id, ownership and a per-component fingerprint; written at
  their 1.1 version unless they use 1.2 geometry), `object.placement` (asset id or placeholder),
  `roblox.terrain_settings`, `vegetation.scatter`, material rules. The export window shows, per component,
  what WorldForger does with it (native / converted / metadata only / unsupported).
- **Generated Luau** — a module with chunked base64 data and one decoder
  (`describe()`, `decode()`, `apply({ confirm = true })`). For small worlds;
  Studio rejects `Script.Source` assignments of 200,000 characters or more, so
  larger modules must be pasted into the script editor, and large worlds should
  use the package.

The World Forger plugin reader (`WorldPackage.luau`, `PackageImport.luau`) lives
in the World Forger repository.

## Files

- `.astraeus` container v5: manifest (layers, splines, rules, objects, water
  level and coverage, lakes, waterfalls, Roblox settings, vegetation, project ID, export revision,
  import provenance) + CRC-checked raster chunks (constants stored compactly). v1-v4 files are read and
  migrated (old Road / River splines keep their numeric id as identity; v4 points stay 1.1 legacy points;
  v4 objects take uuid = id). Saves are validated before replacing
  the previous file; autosave checkpoints go to `%LOCALAPPDATA%\Astraeus Terrain Studio\autosave`.
- Export: `<name>.png` (16-bit gray), `<name>_colormap.png` (RGB, exact key colours),
  `<name>.png.json` (metadata v2), `<name>_IMPORT.txt` (Studio steps, region
  Position/Size, caveats, and the TEST-007 note: Studio's heightmap importer placed the terrain about one voxel
  low in Y and Z, measured once and unverified, so request Position Y + 4 and Z + 4).
- Meshes: Wavefront OBJ (v/f), references stored by path; missing files are reported.

## Crates

| Crate | Responsibility |
|---|---|
| `astraeus-core` | Tiled copy-on-write rasters, document/layers/masks, brushes, strokes, splines, materials, noise, erosion, stamps, operations (AI-ready specs), entitlements, snapshot history |
| `astraeus-project` | Project format v1–v5, heightmap decoders and import pipeline, Roblox export, Worldforger package, generated Luau, OBJ loader |
| `astraeus-render` | wgpu renderer (height/material/mask textures, inspection modes, overlays, water, meshes, reversed-Z), camera, picking |
| `astraeus-app` | Window, workspace, tools, commands, jobs, autosave, dialogs, self-test |

## License

MIT, see `LICENSE`.
