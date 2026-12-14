# Small user-facing file formats

Package formats (`.wfgworld`, `.astlink`, tile sets, markers, scatter) are in `wfgworld-schema.md` and
`link-package.md`. The project file is described in `crates/astraeus-project/src/project.rs` (format 6).

## Brush preset (`.astbrush`, F11)

UTF-8 JSON, at most 64 KiB:

```json
{ "format": "astraeus-brush-preset", "version": 1, "name": "Cliffs", "tool": "Terrace",
  "settings": { "radius": 40.0, "falloff": "Sphere", "terrace_step": 16.0, "terrace_riser": 0.08, "...": "..." } }
```

`tool` is one of `RaiseLower, Smooth, Flatten, Clay, Scrape, Terrace, Noise, Sharpen, Erode, Plateau`.
`settings` holds any `BrushSettings` fields (`crates/astraeus-core/src/brush.rs`); missing fields take their defaults,
and every value is clamped to the editor's limits on load. Control characters are removed from `name` (≤ 80
characters). Shape tab › sculpt tool › Preset: built-ins, **Save…**, **Load…**. Loading switches to the preset's tool.

## Material rules (`.astrules`, F60)

UTF-8 JSON, at most 256 KiB, at most 64 rules:

```json
{ "format": "astraeus-material-rules", "version": 1, "name": "Temperate", "default_material": "Grass",
  "rules": [ { "enabled": true, "material": "Rock", "min_elevation": -1000000, "max_elevation": 1000000,
               "min_slope_deg": 38, "max_slope_deg": 90, "mask": "Any", "min_water_dist": 0, "max_water_dist": 1000000 } ] }
```

Materials are Roblox `Enum.Material` names (the 22 terrain materials). `mask` is `Any`, `InsideSelection`,
`OutsideSelection`, `InsideProtection` or `OutsideProtection`. ±1e6 means no limit. Numbers are clamped on load
(elevations ±1e6, slopes 0–90°, water distance 0–1e6). Paint › Rules › Preset…, **Save…**, **Load…** (replaces the
rules and default material; undoable).

## Material preset (`.astmatset`, F69, Pro)

UTF-8 JSON, at most 64 KiB, at most 64 pairs and 64 colours:

```json
{ "format": "astraeus-material-preset", "version": 1, "name": "Autumn",
  "remap": [ ["Grass", "LeafyGrass"], ["Mud", "Ground"] ],
  "colors": { "LeafyGrass": [0.69, 0.44, 0.17], "Ground": [0.44, 0.32, 0.22] } }
```

`remap` swaps each `from` material for `to` in painted overrides, material rules and the default material (each sample
once, the first pair for a material wins, no chains). Splines, lake shorelines and plants keep their materials.
`colors` (0–1, clamped) are merged into the Roblox material colours. Colour keys must be terrain material names.
Paint › Materials › Preset: Autumn, Volcanic, Arctic, **Load…** (applies; undoable), **Save…** (writes a built-in to
edit and share).


## `.astprops` prop set (F102, Pro)

UTF-8 JSON, at most 4 MiB: `{ "format": "astraeus-prop-set", "version": 1, "name": "…", "layers": [ … ] }`.
`layers` holds 1–16 vegetation layers in the `vegetation.scatter` layer shape (`docs/wfgworld-schema.md` §10.1:
species with Roblox asset ids, rules, placement). On load every layer gets a fresh uuid, is normalised and must
pass §10.1 validation, otherwise the whole file is refused; masks a layer references are created empty. Asset ids
are data only: nothing is downloaded or uploaded.


## `.astshare` shared project (F140, Free)

One file to send a project to someone: little-endian `"ASTSHARE"` · u32 version 1 · u32 thumbnail length ·
thumbnail PNG (a clean capture of the 3D view, at most 512 px wide, at most 4 MiB) · u64 project length · the
`.astraeus` project bytes · u32 CRC-32 (IEEE) of everything before it. File › Open shared project… checks the magic,
version, lengths and checksum, then reads the project with the normal reader and opens it untitled (saving writes a
normal `.astraeus` file, never into the share file).
