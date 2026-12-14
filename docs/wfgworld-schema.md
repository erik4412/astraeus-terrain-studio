# `.wfgworld` world package — shared contract (schema 1.2)

This document is the single source of truth for Astraeus Terrain Studio (Rust writer
and reader) and WorldForger (Luau reader, importer, spline editor and vegetation
builder). It covers the container, coordinates, components, the spline model and its
geometry, water, objects, vegetation, ownership and reimport. Version constants live
in `crates/astraeus-project/src/wfg.rs` (`SCHEMA_MAJOR`, `SCHEMA_MINOR`) and
`WorldForger/src/WorldPackage.luau` (`SCHEMA_MAJOR`, `SCHEMA_MINOR_MAX`). Change both,
and this file, together. Schema 1.2 sets `SCHEMA_MINOR = 2` / `SCHEMA_MINOR_MAX = 2`.

Wave-2 file ownership and module boundaries: `docs/wave2-module-boundaries.md` (Rust)
and `WorldForger/docs/ASTRAEUS_MODULES.md` (Luau).

## 1. Container (unchanged since 1.0)

```text
offset 0   8 bytes  magic "WFGWORLD"
       8   u32 LE   container version (1)
      12   u32 LE   header size (32)
      16   u64 LE   manifest length N (≤ 16 MiB)
      24   u32 LE   CRC-32 (IEEE) of the manifest bytes
      28   u32 LE   flags (0)
      32   N bytes  manifest, UTF-8 JSON
  32 + N   payload area; payload offsets are relative to this point
```

Payloads may not overlap or extend past the file, and the file ends exactly at the
last payload. Every payload has a CRC-32.

**Limits, enforced by both readers.** A reader rejects a component that breaks a
per-component limit (decision `invalid`, reported, preserved) and rejects the whole
package when a package-wide limit is broken.

| Limit | Value |
|---|---|
| File | ≤ 1 GiB (Rust); ≤ 256 MiB (Luau) |
| Manifest | ≤ 16 MiB |
| Payloads | ≤ 256 |
| Components | ≤ 100 000 |
| Terrain | ≤ 4096 × 4096 samples |
| Spline points | ≤ 4096 per spline |
| Splines | ≤ 2048 per package |
| Coordinates | finite, \|v\| ≤ 1 000 000 studs |
| **1.2:** Lakes (`water.lake`) | ≤ 254 per package (index 1–254) |
| **1.2:** Waterfalls (`water.waterfall`) | ≤ 1024 per package |
| **1.2:** Objects (`object.placement` + `geometry.mesh`) | ≤ 20 000 per package |
| **1.2:** Vegetation layers (`vegetation.scatter`) | ≤ 64 per package |
| **1.2:** Species | ≤ 32 per layer |
| **1.2:** Manual vegetation instances | ≤ 10 000 per layer |
| **1.2:** Locked cells | ≤ 4096 per layer |
| **1.2:** Vegetation budget | ≤ 200 000 per layer; ≤ 500 000 summed over the package |
| **1.2:** Density | 0–1000 instances per 1000 stud² |
| **1.2:** Mask payloads (`mask.*`, `water.bodies`) | ≤ 32; dims must equal `world.samples` |
| **1.2:** Masks referenced per layer | ≤ 8; distance rules ≤ 16; spline uuids per rule ≤ 64 |
| **1.2:** Strings | names ≤ 80 chars (control characters replaced by spaces); ids, uuids, layer names ≤ 64; tags ≤ 16 × 64 chars; `source_file` ≤ 255 chars, file name only |
| **1.2:** Roblox asset id | string matching `^[1-9][0-9]{0,15}$` |
| **1.2:** `metadata` | ≤ 64 KiB of JSON per component |

**Rulings (lead, QA baseline 2026-11-23; clarifications, both readers):**

- The terrain limit is **per axis**: `world.samples[0] ≤ 4096` and `world.samples[1] ≤ 4096`
  (and ≥ 2). A package breaking it is rejected before any payload is allocated.
- **Duplicate component ids** or **duplicate payload ids** reject the package (malformed):
  ids are the reimport keys (§6).
- A raster payload whose dims are not `world.samples` (`terrain.*`, `water.bodies`, `mask.*`)
  rejects the package (malformed).
- An **id/uuid mismatch** (`spline:` + `params.spline.uuid`, `lake:` + `params.uuid`,
  `object:` + `params.uuid`) rejects the package.
- Every other per-component fault (too many points, a coordinate beyond ±1 000 000, a lake index
  outside 1–254, a closed river or stream, a bad asset id, a path in `file_name`, an unknown point
  `mode`/`tangent`) marks that component `invalid`: reported, preserved, not imported.
- Names longer than 80 characters are cut to 80 and control characters become spaces; this is
  not an error.

### 1.1 Manifest structure (clarification)

The manifest is one JSON object with these top-level keys (unknown keys are ignored by readers):

| Key | Content |
|---|---|
| `format` | `"worldforger-world-package"` |
| `schema` | `[major, minor]`, e.g. `[1, 2]` |
| `project` | `{id (32 hex), name, export_revision (≥ 1), revision_parent (previous revision or null), exported_unix}` |
| `generator` | `{name, version}` of the writer |
| `world` | `{units: "studs", origin: [x, y, z], footprint: [w, l], samples: [columns, rows], sample_spacing, sample_convention, axes, elevation_range: [lo, hi]}` (§2) |
| `roblox` | informational Roblox notes (voxel size, heightmap pixel size) |
| `payloads` | array of payload entries (below) |
| `capabilities` | array of `{type, version, count, required}`: one entry per component type present, `version` = highest version of that type in the package |
| `components` | array of component objects (§4, §7–§11), kept as raw JSON by readers so unknown types survive |
| `report` | writer's export summary `{native, converted, baked, reference_only, missing_assets, unsupported, warnings}` (arrays of strings, informational) |

Payload entry: `{id, kind, encoding, dims: [columns, rows], offset, length, crc32, required, extra}`.
`offset` is relative to the payload area (§1 header), `crc32` is the IEEE CRC-32 of the bytes.

| Payload id | Kind | Encoding | Required | Written when |
|---|---|---|---|---|
| `terrain.height` | `terrain.heightfield` | f32 LE row-major, relative to `origin.y` | yes | always |
| `terrain.materials` | `terrain.materials` | u8 row-major, index into `extra.palette` (Roblox `Enum.Material` names) | yes | always |
| `terrain.height_base` | `terrain.heightfield` | as `terrain.height`; terrain before spline modifiers | no | the package has a spline (1.1+) |
| `terrain.materials_base` | `terrain.materials` | as `terrain.materials` (own `extra.palette`); materials before spline materials (shorelines baked) | no | whenever `terrain.height_base` is (1.2) |
| `water.bodies` | `water.bodies` | u8 row-major: 0 none, 1–254 lake index, 255 ocean | no | a lake exists or ocean coverage is `"mask"` (§8) |
| `mask.<id>` | `mask.u8` | u8 row-major, value/255 | no | referenced by a vegetation layer (§10) |

Readers use `terrain.materials_base` (falling back to `terrain.materials`) together with
`terrain.height_base` for live or editable spline imports; a WorldForger bake then paints the
spline materials on top.

## 2. Coordinates (exact, unchanged since 1.0; re-confirmed for 1.2)

- **Axes:** studs; +Y up, +X = columns, +Z = rows, right-handed (Roblox world axes).
- **Origin:** `world.origin = [x, y, z]` is the world position of the min-X/min-Z
  footprint corner. `origin[1]` is the elevation datum.
- **Sample positions:** sample (i, j), zero-based, is at
  `x = origin.x + (i + 0.5)·spacing` and `z = origin.z + (j + 0.5)·spacing`
  (cell centres). Raster row 0 is min Z, column 0 is min X, row-major. Rasters are
  never mirrored or rotated. Every 1.2 raster payload (`water.bodies`, `mask.*`) uses
  the same grid.
- **Heights:** height values are relative to `origin.y`, so world Y = `origin.y + h`.
- **Spline points:** control points store absolute world `x`, `z` and an elevation
  `y` relative to `origin.y`. `world_y = origin.y + y` is also written for
  convenience. Readers use `y`.
- **Roblox voxels:** 4 studs. Importers write voxel column (c, r) covering world
  `[X0 + 4c, X0 + 4c + 4) × [Z0 + 4r, Z0 + 4r + 4)` with `X0 = origin.x`,
  `Z0 = origin.z`, and sample the heightfield bilinearly (§2.1) at the voxel column
  centre. With 4-stud spacing, column centre = sample centre, so there is no
  half-cell shift. Solid occupancy is measured from the voxel **centre**, because
  Roblox's mesher puts a solid voxel's surface at `centre + 4·occupancy` toward an
  empty neighbour (measured 2026-11-26; `Terrain:FillBlock` behaves the same). The
  old `clamp((surface − voxelBottom)/4, 0, 1)` rendered every surface 2 studs high.
  Importers use the least-squares fit of the voxel's vertical crossing and its
  horizontal crossings toward lower neighbour columns (WorldForger
  `AstraeusWater.solidOccupancy`). Liquid occupancy stays `clamp((W − voxelBottom)/4, 0, 1)`.
- **Global voxel grid:** Roblox voxels sit on a global grid at multiples of 4 studs.
  Importers snap the import region to that grid, then sample the heightfield
  bilinearly at each voxel column centre. The import is sample-exact, with no
  resampling, when `origin.x` and `origin.z` (after any chosen offset) are multiples
  of 4 and spacing is 4. Terrain Studio's centred footprints satisfy this when
  columns and rows are even. Otherwise the import reports a sub-voxel shift warning.
- **Moving the import:** an importer may place the world at a user-chosen origin.
  It then adds the same offset `Δ = newOrigin − packageOrigin` to every terrain
  sample, spline point, object transform and vegetation placement. Nothing is
  rotated or scaled. All rule evaluation (vegetation, water) happens in package
  coordinates; Δ is added only when instances or voxels are written.

### 2.1 Bilinear sampling and gradient (exact operation order)

Used for terrain heights at arbitrary (x, z) by the importer, the water rules and
vegetation. All arithmetic in f64 (Rust) / doubles (Luau), no fused multiply-add, in
exactly this order:

```text
u  = (x − ox)/spacing − 0.5 ;  v = (z − oz)/spacing − 0.5
u  = clamp(u, 0, cols − 1)   ;  v = clamp(v, 0, rows − 1)
i0 = min(floor(u), cols − 2) ;  j0 = min(floor(v), rows − 2)
fx = u − i0                  ;  fz = v − j0
a  = h00 + (h10 − h00)·fx    ;  b  = h01 + (h11 − h01)·fx       -- hIJ = h(i0+I, j0+J), f32 widened
h  = a + (b − a)·fz
gx = ((h10 − h00) + ((h11 − h01) − (h10 − h00))·fz) / spacing
gz = (b − a) / spacing
g2 = gx·gx + gz·gz                                               -- slope² as tan²
```

Nearest-sample lookup (materials, masks, `water.bodies`):
`i = clamp(floor((x − ox)/spacing), 0, cols − 1)`, same for j.

### 2.2 TEST-007 offset — resolved (architect, 2026-11-23)

TEST-007 imported a PNG through Studio's **Terrain Editor heightmap importer**, not
through WorldForger. The fit was the identity orientation (RMS 0.29 stud, scale
1.002), X registration was exact (extent −514..514, symmetric), and Z and Y were both
shifted by about one voxel (Z extent −390..382, ramp edges −133.75/125.75 → centre −4;
Y intercept −3.6 with the first occupied voxel at y = −4). The requested region
(min −512, 0, −384) was already 4-aligned, so our snapping cannot have caused it.

**Rule:** the one-voxel −Y/−Z shift is a property of Roblox's heightmap importer and
is not part of this contract. §2 stands unchanged. WorldForger never uses the
Studio importer; it writes voxels itself from `world.origin`, so the shift does not
apply. The standard-file export (`<name>_IMPORT.txt`) states the measured
importer shift as "measured once (TEST-007), unverified" and suggests requesting
Position Y + 4 and Z + 4 to compensate.

**QA (TEST-007b and TEST-020):** `wfg_fixtures` gains an `asym` package: 40 × 24
samples at 4 studs, origin (−80, 10, −48), base height 8; corner 3 × 3 blocks at
4 / 12 / 20 / 28 studs (min-X/min-Z, max-X/min-Z, min-X/max-Z, max-X/max-Z); a
one-sample marker pillar of height 40 at sample (2, 5) and a 2 × 1 marker of height 24
at samples (35–36, 20); quadrant materials Grass / Sand / Rock / Snow in the same
corner order. TEST-020: import via WorldForger at the package origin and at the
chosen origin (+100, 0, −60); raycast every sample centre (surface within ±0.5 stud),
`ReadVoxels` the marker columns (only columns c = 2, r = 5 and c = 35–36, r = 20 are
tall), and check corner materials. TEST-007b: import the same terrain as PNG through
the Studio importer, read back the applied selection region, and record the shift.

## 3. Schema versions

- **1.0:** components `water.level`, `water.river` v1, `path.road` v1,
  `geometry.mesh` v1, `terrain.material_rules` v1. Splines carry
  `params.points[{x, z, elevation, world_y}]` and kind-specific widths.
- **1.1:**
  - All spline components use the common spline block (§4) at version 2 for
    `path.road` and `water.river`, and version 1 for the new types `path.trail`,
    `terrain.ridge`, `terrain.valley` and `terrain.modifier`.
  - New optional payload `terrain.height_base`: identical encoding and dimensions
    to `terrain.height`, the terrain before spline modifiers. It is written
    whenever the package has at least one spline.
  - Every component gains `fingerprint` (§6).
  - `project` gains `revision_parent` (the previous export revision or null).
- **1.2 (this document):**
  - Spline block gains per-point `mode`, `tangent`, `depth`, `height`; block-level
    `shoulder`/`bank` edge widths and edge materials, `display_name`, `ownership`
    (§4, §5). New spline type `water.stream` v1.
  - **Minimum-version rule:** a writer emits a spline at its 1.1 version
    (`path.road` 2, `water.river` 2, `path.trail` 1, `terrain.*` 1) unless it uses a
    geometry-affecting 1.2 field — any point with `mode ≠ "smooth"`, `tangent =
    "manual"` without both facing handles, per-point `depth`/`height`, or
    `shoulder`/`bank` > 0 — in which case it is emitted at the next version
    (`path.road` 3, `water.river` 3, `path.trail` 2, `terrain.ridge`/`valley`/`modifier` 2).
    1.1 readers therefore import every spline they can draw correctly and preserve
    (never misdraw) the rest. `display_name` and `ownership` are informational and
    allowed at the old version.
  - Water: `water.level` v1 gains optional coverage by mask; new `water.lake` v1,
    `water.waterfall` v1, payload `water.bodies` (§8).
  - New `object.placement` v1 (§9). `geometry.mesh` v1 is still read and migrated.
  - New `vegetation.scatter` v1 and payloads `mask.<id>` (§10).
  - New `roblox.terrain_settings` v1: water appearance and grass decoration (§11).
  - New optional payload `terrain.materials_base` (§1.1), written whenever `terrain.height_base` is.
  - All new components are `required: false`.
  - *Clarification (Terrain Studio writer):* a spline is also bumped when its 1.2 polyline differs
    from what a 1.1 reader draws from the same points (e.g. `tangent = "manual"` with both
    handles next to an automatic point, which 1.1 draws as Catmull-Rom). Readers are unaffected.
  - *Addendum (F80, 2026-11-27):* road and path banking, `settings.bank_pct` (§5.5a). A
    banked road or path is written at `path.road` 4 / `path.trail` 3 whatever else it uses,
    so readers without banking (WorldForger 1.20, Terrain Studio before F80) preserve it
    instead of drawing it flat. The manifest schema stays 1.2; nothing else changes.
  - *Clarification:* `tangent` is written for every 1.2 point; points that are still 1.1 data
    (from older projects or packages) are written **without** `tangent`, because "absent" is
    the legacy rule of §5.1 and writing `"auto"` would change their geometry.
- **Reading 1.0 packages:** readers migrate them. A v1 road or river becomes a
  common spline block:
  - `uuid` = the component id without its `spline:` prefix
  - `closed = false`, `profile = "smooth"`, `material = null`
  - points take `y = elevation`
  - road `shoulder` → `falloff`; river `bank` → `falloff` (1.2 `shoulder`/`bank` = 0)
  - a missing fingerprint is computed by the reader as "unknown", and reimport
    then treats the component as changed remotely
- **Reading 1.1 packages with a 1.2 reader:** every point without `mode`/`tangent`
  is read as `mode = "smooth"` and `tangent` absent (the legacy rule in §5.1 then
  reproduces 1.1 geometry exactly); missing `shoulder`, `bank`, per-point
  `depth`/`height` are 0 / absent; `display_name` = component `name`; `ownership` =
  `{owner: "package", project_id: manifest project id, source_revision:
  project.export_revision}`.
- **Reading 1.2 packages with a 1.1 reader:** 1.1 WorldForger warns ("newer than this
  plugin") and continues; new types and bumped versions are `unsupported_optional`
  and preserved. One known degradation: a 1.1 reader ignores `water.level`
  `params.coverage = "mask"` and fills the whole footprint. Rust 0.4 rejects
  schema 1.2 (it only ever reads its own exports).

## 4. Spline components

| Spline type | Component type | Version (1.1-compatible / with 1.2 geometry) |
|---|---|---|
| road | `path.road` | 2 / 3 (4 when banked, §5.5a) |
| path | `path.trail` | 1 / 2 (3 when banked, §5.5a) |
| river | `water.river` | 2 / 3 |
| **stream** | **`water.stream`** | **1** (new in 1.2) |
| ridge | `terrain.ridge` | 1 / 2 |
| valley | `terrain.valley` | 1 / 2 |
| custom | `terrain.modifier` | 1 / 2 |

**Stream decision:** `water.stream` is its own component type, because a 1.1 reader
preserves an unknown type but would reject an unknown `kind` inside `water.river` v2
as an invalid spline. Stream geometry is identical to river (carve-only bed, flows
along point order, never closed); only defaults differ (width 6, depth 1.5, falloff 4,
bank 2) and diagnostics treat it like a river.

Component envelope fields: `id` = `"spline:" + uuid`, `type`, `version`,
`required: false`, `name`, `transform: null`, `params`, `payloads: []`,
`assets: []`, `dependencies: ["terrain.height"]`,
`import: "bake_into_terrain" | "metadata_only"`, `ownership: "package"`, `status`,
`fingerprint`.

`params.spline` (common block, 1.2 fields marked ★):

```json
{
  "uuid": "8-4-4-4-12 hex, stable across exports and edits",
  "kind": "road|path|river|stream|ridge|valley|custom",
  "display_name": "★ equals the component name, ≤ 80 chars",
  "closed": false,
  "enabled": true,
  "curve": "catmull-rom",
  "points": [ { "x": 0, "z": 0, "y": 12.5, "world_y": 12.5,
                "width": null, "depth": null, "height": null,
                "mode": "smooth|linear|corner",
                "tangent": "auto|manual",
                "handle_in": null, "handle_out": null } ],
  "width": 16,
  "falloff": 12,
  "shoulder": 0,
  "bank": 0,
  "depth": 0,
  "height": 0,
  "profile": "smooth|linear",
  "material": "Asphalt or null (Roblox Enum.Material name)",
  "edge_material": "★ Ground or null: shoulder (road/path) or bank (river/stream) material",
  "seed": 0,
  "settings": { "max_grade_pct": 12, "min_radius": 40, "mode": "raise|lower|flatten", "bank_pct": 0 },
  "ownership": { "owner": "package|local", "project_id": "32 hex or \"local\"", "source_revision": 3 },
  "metadata": {}
}
```

- **Per-point fields:**
  - `width`, ★`depth`, ★`height` (optional) override the block value at that point
    and are linearly interpolated along the curve exactly like width (§5.3).
    Limits: width 0–4096, depth and height 0–1000.
  - `handle_in` and `handle_out` are optional `{x, y, z}` offsets from the point
    (JSON arrays `[x, y, z]` are also accepted). Only x and z affect geometry.
  - ★`mode`: `smooth` (default), `linear`, `corner`. ★`tangent`: `auto` or `manual`;
    writers always write it in 1.2; absent means legacy (§5.1).
  - Unknown keys in `metadata` and `settings` are preserved verbatim.
- ★**Edge width** `e` = `shoulder` for road and path, `bank` for river and stream, 0
  for the other kinds (0–4096 studs; the other field is written as 0 and ignored).
- ★**Direction:** point order is the spline's direction. Rivers and streams flow from
  the first point to the last (y should not increase; the uphill diagnostic checks
  this). For other kinds direction only defines left (+normal = (−dz, dx), i.e. to
  the left when walking from first to last point, seen from above with +Y up) and
  right, used by `along_spline` vegetation sides. `reverse` flips it.
- ★**Ownership:** `owner = "package"` for splines exported by Terrain Studio
  (`project_id` = manifest project id, `source_revision` = the export revision that
  wrote it); `owner = "local"` for splines created in WorldForger (`project_id =
  "local"`, `source_revision = null`). Ownership is informational; the reimport
  decision still comes from §6. *Clarification:* `source_revision` is the export revision that
  last changed the spline's content (Terrain Studio keeps it per spline), so an unchanged spline
  keeps its fingerprint across exports.
- **Type meaning** (y = profile elevation interpolated along the curve, d =
  horizontal distance to the centreline, hw = width/2 at that point, e = edge width,
  dp = depth at that point, ht = height at that point):

| Type | Effect |
|---|---|
| road, path | Grade to the profile: `h' = h + (y − h)·w` |
| river, stream | Points run upstream → downstream and y is the water surface. Bed `target = y − dp·(1 − (d/hw)²)` for d ≤ hw; `target = y` beyond (banks). `h' = h + min(0, target − h)·w`, so they only carve. |
| ridge | `h' = h + ht·w`, so it only raises |
| valley | `h' = h − dp·w`, so it only lowers |
| custom | `settings.mode`: `raise` gives `h + ht·w`; `lower` gives `h − dp·w`; `flatten` grades to y like a road |

  Points of ridge, valley and custom splines keep `y` as reference elevation only,
  except for flatten.
- **Weight w(d)** (★ changed only by e; e = 0 is exactly 1.1): 1 for d ≤ hw + e.
  Beyond, with `t = (d − hw − e)/max(falloff, 0.001)`: `smooth` gives
  `1 − smoothstep(t)`, and `linear` gives `max(0, 1 − t)`.
  Influence radius = `max(width_i)/2 + e + falloff` over the block width and all point
  widths.
- **Material:** when set, samples with d ≤ hw take `material` (the river bed for
  rivers). ★Samples with hw < d ≤ hw + e take `edge_material` when set. Materials not
  present in Roblox are reported and ignored.
- **Closed:** allowed for road, path, ridge, valley and custom, never for river or
  stream. Closed curves wrap the neighbours.
- **Several splines:** they apply in package order, after the layer composite, and
  each reads the result of the previous one.

## 5. Spline geometry (both implementations must match)

### 5.1 Segments and point modes

Segment k runs from A = P[k] to B = P[k+1], plus a closing segment when the curve is
closed. Neighbours P[k−1], P[k+2] are clamped (open) or wrapped (closed), as in 1.1.

**Facing control** of A towards B (`out`) and of B towards A (`in`) is one of
`AUTO`, `EXPLICIT(v)` (v = x/z offset), or `LEGACY(v)`:

| Point | Facing control |
|---|---|
| `mode = linear` | `EXPLICIT(0)` (handles ignored) |
| `tangent = manual` | `EXPLICIT(handle or 0 if missing)` |
| `mode = corner`, tangent auto | `EXPLICIT(0)` |
| `mode = smooth`, tangent auto | `AUTO` |
| `mode = smooth`, tangent absent (1.1 data) | `LEGACY(handle)` if that handle exists, else `AUTO` |

**Segment construction**, first matching row:

| out(A), in(B) | Segment |
|---|---|
| A and B both `mode = linear` | straight line: `x = ax + (bx − ax)·t`, same for z |
| both `EXPLICIT`/`LEGACY` | cubic Bézier (A, A + out, B + in, B) in x/z |
| both `AUTO`, or one `AUTO` and one `LEGACY` | uniform Catmull-Rom (exactly the 1.1 formula below) |
| one `EXPLICIT`, other `AUTO` | cubic Bézier, the `AUTO` side replaced by its Catmull-Rom control: out(A) = (B − P[k−1])/6, in(B) = −(P[k+2] − A)/6 |

So 1.1 data reproduces 1.1 geometry bit for bit (Bézier only when both facing
handles exist), `linear` points give straight segments, and `corner` gives a sharp
tangent break.

`smooth` versus `corner` with manual tangents is an **editor** constraint only:
moving a handle of a `smooth` point keeps the opposite handle collinear (opposite
direction, its own length); `corner` handles move independently. Geometry uses the
handles exactly as written.

Formulas (f64, this operation order; `u = 1 − t`):

```text
Bézier:      k0 = u·u·u; k1 = 3·u·u·t; k2 = 3·u·t·t; k3 = t·t·t
             x = k0·ax + k1·c1x + k2·c2x + k3·bx        (c1 = A + out, c2 = B + in)
Catmull-Rom: x = 0.5·(2·p1 + (−p0 + p2)·t + (2·p0 − 5·p1 + 4·p2 − p3)·t·t
                     + (−p0 + 3·p1 − 3·p2 + p3)·t·t·t)   (p0..p3 = P[k−1], A, B, P[k+2])
```

### 5.2 Sampling

Each segment has `n = clamp(ceil(chord/2), 1, 4000)` steps, where chord is the
horizontal distance A → B, at t = s/n for s = 1..n. The first point is emitted once;
the last step emits B exactly.

### 5.3 Elevation, width, depth, height

y, width, depth and height are linear in t between the control points
(`v = va + (vb − va)·t`), so they never overshoot. A missing per-point value uses the
block value.

### 5.4 f32 polyline (for consumers that need bit-exact positions)

Terrain Studio stores control points and polyline samples as f32. Any rule that is
evaluated identically on both sides from a polyline (water columns §8, vegetation
§10) uses the **f32 polyline**: round every input (point x, z, y, widths, depths,
heights, handles) to f32, compute in f64 in the §5.1 order, round each output sample
field to f32. Luau rounds with `buffer.writef32`/`buffer.readf32`. Terrain bake
geometry keeps the 1.1 tolerance (1e-3 stud) and does not need this.

### 5.5 Terrain effect

Each terrain sample takes the nearest point on the sampled polyline (segment
projection, `t = clamp(((p − a)·(b − a))/|b − a|², 0, 1)`; the first segment with a
strictly smaller distance wins ties). Its y, width, depth and height are interpolated
along that segment, and the effect is applied once per spline.

### 5.5a Banking (road and path, addendum F80)

`settings.bank_pct` (number, 0–30, absent or 0 = off) tilts the road surface on curves,
outer edge up. It applies only to `road` and `path` (not `custom` in flatten mode) and
only when `settings.min_radius > 0`.

1. **Slope per polyline sample** (§5.2 polyline, 0-based index k, n samples): for
   4 ≤ k < n − 4 take A = sample k−4, B = sample k, C = sample k+4 (x, z only) and
   `area2 = (B.x − A.x)(C.z − A.z) − (B.z − A.z)(C.x − A.x)`. If `|area2| < 1e-6` the
   slope is 0; otherwise `κ = 2·area2 / (|AB|·|BC|·|CA|)` (signed curvature, positive =
   turning left) and `slope_k = sign(κ) · bank_pct/100 · min(1, min_radius·|κ|)`.
   Samples within 4 of either end have slope 0. So bends at or tighter than
   `min_radius` get the full cross-slope and gentler bends proportionally less.
2. **Lateral offset:** with the §5.5 nearest segment a→b and projection t, the slope is
   `slope_a + (slope_b − slope_a)·t` and the signed offset is `l = +d` if
   `(b.x − a.x)(p.z − a.z) − (b.z − a.z)(p.x − a.x) > 0` (sample on the left, the §4
   +normal side), `−d` if < 0, else 0.
3. **Effect:** the road/path formula uses `y' = y − slope · clamp(l, −(hw + e), hw + e)`
   in place of y: the surface tilts across the full-strength zone (inside of the bend
   lower) and stays level beyond it into the falloff. Materials are unchanged.

Terrain bake geometry keeps the 1e-3 stud tolerance (§5.4). Golden check: a
counter-clockwise arc of radius 60 through 7 points at 30° steps (y 10, width 16,
falloff 8, min_radius 100, bank 10 %) has slope 0.1 on every sample from k = 10 to
n − 11; terrain at 6 studs inside the apex is ≈ 0.6 studs below the profile.

### 5.6 Edge rules (architect decisions)

- A closed curve needs at least 3 points; with fewer it is treated as open.
- Rivers and streams are always written with `closed: false`.
- Tight-bend checks apply to road and path only.
- Self-intersection marks both crossing segments. An implementation may skip the
  check above 4000 polyline segments, but must say so in its message.
- The voxel-budget estimate is implementation-defined. It is a warning only and
  both sides flag above 64 M; it never changes geometry.
- Editor protection masks (Terrain Studio) scale a spline's change by
  `(1 − protection)`. They are editor-only and never exported.
- Legacy 1.0 splines keep their numeric id as the uuid (for example `"8"`), so
  `spline:8` maps to the same record before and after migration.
- ★A `linear` point next to a curved segment straightens only its own facing side.

### 5.7 Diagnostics

| Check | Rule |
|---|---|
| Grade | \|Δy\|/run·100 above `settings.max_grade_pct` (roads and paths; default 12) |
| River uphill | Δy > 0.001 between successive samples (rivers and streams) |
| Tight bend | Circumradius of samples k−4, k, k+4 below `settings.min_radius` (default 40) |
| Banking | `settings.bank_pct` outside 0–30 makes the spline invalid (§5.5a) |
| Self-intersection | Non-adjacent polyline segments cross in XZ |
| Outside terrain | A control point lies outside the footprint |
| Voxel budget | Affected voxel columns × vertical layers above 64 M |

## 6. Fingerprints, ownership and reimport

- **Fingerprint:** `fingerprint` = CRC-32 (hex, 8 chars) of the writer's canonical
  JSON of the component, with the `fingerprint` field removed and keys sorted.
  Only the writer computes it. Importers compare fingerprints only with
  fingerprints from the same writer, never with their own encoding.
- **Local hash** (WorldForger's own, never compared with a fingerprint): FNV-1a 32
  (§10.2 `strHash`) of a canonical text, as 8 lowercase hex characters. *Ruling:* local hashes
  are opaque strings compared only for equality; their length is not part of the contract
  (a 16-hex spline hash and an 8-hex object hash are both fine).
  - Spline: `AstraeusSplines.hash` of the `Data` JSON (unchanged).
  - Object: text `string.format("%.3f,%.3f,%.3f|%.3f,%.3f,%.3f|%.4f,%.4f,%.4f", px, py, pz, rxDeg, ryDeg, rzDeg, sx, sy, sz)` of the
    instance pivot (YXZ degrees from `ToEulerAnglesYXZ`) and the `Scale` attribute.
  - Vegetation cell: §10.9.

### 6.1 Ownership record v2

`ServerStorage/Astraeus Imports/<project-id>` (Folder). v1 records (WorldForger
1.18–1.19) have no `RecordVersion` attribute; records under
`ServerStorage/World Forger Imports/<id>` are older still. Both are read and migrated
to v2 the first time they are rewritten (§6.2).

- **Attributes:** `RecordVersion` = 2, `ProjectId`, `ProjectName`, `Schema`,
  `LastRevision`, `ImportedAt` (ISO), `Origin` (Vector3, as placed),
  `PackageOrigin`, `Footprint`, `RegionMin`, `RegionMax`, `Options` (JSON, below),
  `BakedRevision` (export revision of the terrain last written, or nil),
  `Tier` (`LOW|MEDIUM|HIGH|CUSTOM`), `TierFactor` (number).
- **`Options`** JSON: `{scope, mode, preserveLocal, keepSplines, origin: [x,y,z] | null,
  useBase, water: {ocean, lakes, rivers, appearance}, objects: {placeholders},
  vegetation: {generate, tier, factor}, dryRun}`.
- **Children:**
  - `Components` StringValue: JSON array of `{id, type, version, decision,
    fingerprint, localHash, status, name}` (unchanged shape; `name` added).
  - `Preserved` StringValue: raw unknown optional components (unchanged).
  - `Report` StringValue: the compatibility report (unchanged).
  - `Splines` Folder (unchanged): one Folder per spline with attributes `Uuid`,
    `Kind`, `Enabled`, `SourceFingerprint`, `LocalBaseline`, `Baked`, `BakedHash`,
    `OriginY`, ★`BakedRevision`; children `Data` and `BakeSnapshot`.
  - ★`Objects` StringValue: JSON array of `{id, uuid, layer, assetId, assetStatus:
    "loaded|placeholder|failed", baseline}` (baseline = object local hash at import).
  - ★`Water` StringValue: JSON `{bodies: [{id, kind, index, surface, fingerprint}],
    appearance: {applied: bool, previous: {WaterColor: [r,g,b], WaterTransparency,
    WaterReflectance, WaterWaveSize, WaterWaveSpeed, Decoration, GrassLength} | null}}`.
  - ★`Vegetation` Folder: one Folder per layer, Name = layer uuid, attributes `Uuid`,
    `LayerName`, `SourceFingerprint`, `Tier`, `TierFactor`, `Budget`, `Generated`
    (instance count), `Enabled`; children `Rules` StringValue (the component's
    `params` JSON as imported) and `Cells` StringValue (JSON map
    `{ [cellId] = {pfp, ifp, n, state, missing} }`, §10.9).
- **Workspace content:** `Workspace/Astraeus World/<project-id>/` holds
  `Objects/<layer>/…` and `Vegetation/<layer-uuid>/<cell-id>/…`. Instances are found
  by `ComponentId` attribute (objects) or by folder name (cells), never by display
  name. The v1 location `Workspace/Astraeus/<project name>/Objects` is read and moved
  on migration.

### 6.2 Record migration v1 → v2 (idempotent)

1. Locate: current root first, then legacy root; when only legacy exists, create the
   current record and move children across.
2. Set `RecordVersion = 2`; add `name` to `Components` entries from the package when
   known; add missing `Objects`, `Water`, `Vegetation` children (empty).
3. Move `Workspace/Astraeus/<name>/Objects` children to
   `Workspace/Astraeus World/<project-id>/Objects/default`; build `Objects` entries
   with `baseline` = current local hash (so existing edits count as the new baseline
   only if the v1 record had no `localHash`; otherwise keep the v1 `localHash`).
4. Convert `Options` keys (missing keys take their defaults). Never delete unknown
   attributes or children.
5. All of this inside the import's single ChangeHistory recording.

### 6.3 Reimport classification (unchanged for components)

Stored fingerprint F₀, new package fingerprint F₁, local change L:

| Case | Classification |
|---|---|
| Not in record | new |
| F₁ = F₀ and not L | unchanged |
| F₁ ≠ F₀ and not L | updated remotely |
| F₁ = F₀ and L | changed locally |
| F₁ ≠ F₀ and L | changed on both sides |
| In record, not in package | removed from package |
| Type or version not supported | unsupported |

Conflicts (changed locally, changed on both sides, removed from package) are never
resolved silently. The user picks preserve, replace, duplicate or skip. The default
is preserve. Vegetation cells have their own classification (§10.9).

- **No accumulation:** terrain is imported from `terrain.height_base` when the user
  keeps splines live or editable; otherwise from `terrain.height`, which is already
  baked. A WorldForger bake first restores `BakeSnapshot` (if the spline was baked
  before), then applies the spline. Reimporting terrain rewrites the region, so
  earlier bakes inside it are discarded and the record's `Baked` flags are reset.

## 7. Other components

| Component | Behaviour |
|---|---|
| `water.level` v1 | §8. 1.2 adds optional `params.coverage`. |
| `geometry.mesh` v1 | Still read; migrated to `object.placement` (§9.3). Terrain Studio 1.2 writes `object.placement` instead. |
| `terrain.material_rules` v1 | Unchanged. Already baked into `terrain.materials`, and preserved as editable metadata. |
| Unknown optional components | Preserved verbatim and reported. |
| Unknown required components | Block the import with a clear message. |

## 8. Water (1.2)

### 8.1 Representation

- **Ocean:** `water.level` v1, `params.surface_elevation` (relative to origin.y),
  ★optional `params.coverage`: `"footprint"` (default, 1.1 behaviour: every column
  of the footprint) or `"mask"` (only columns whose `water.bodies` value is 255).
  Terrain Studio writes `"mask"` with the ocean mask = flood fill from the footprint
  edge over samples with h < surface (4-neighbour), so inland pits below sea level
  stay dry.
- *Clarification (Terrain Studio):* a lake is authored as a seed point and a surface; its
  samples are the 4-connected samples with h < surface reachable from the seed (optionally
  limited to a sample rectangle). `bounds` is the filled rectangle. New and migrated projects
  default to ocean coverage `"mask"`.
- **Lakes:** decision — one shared **index raster** plus one component per lake,
  because a raster is exact and O(1) per column in both apps, polygons need
  point-in-polygon edge rules, and one u8 raster costs less than a mask per lake.
  - Payload `water.bodies`: kind `water.bodies`, encoding `u8 row-major`, dims =
    `world.samples`. 0 = no body, 1–254 = lake index, 255 = ocean.
    `required: false`. Written when any lake exists or ocean coverage is `"mask"`.
  - `water.lake` v1: `id = "lake:" + uuid`, `params = {uuid, index (1–254),
    surface_elevation (relative to origin.y), kind: "lake|pond|reservoir|custom",
    bounds: [i0, j0, i1, j1] (inclusive sample rect), shoreline: {material | null,
    width (studs, 0–64), above (studs, 0–64)}, appearance: {color: [r,g,b]} | null,
    metadata}`, `payloads: ["water.bodies"]`, `import: "create"`.
    Several lakes at different elevations are allowed; one sample belongs to at most
    one body (Terrain Studio: the later lake wins when painting).
- **Rivers and streams:** water is derived from the spline, never stored as a raster
  (it stays editable). Fill applies to `water.river` and `water.stream` with
  `params.spline.metadata.fill_water != false` (default true).
- **Shoreline materials:** baked by Terrain Studio into `terrain.materials` (samples
  that are dry, within `shoreline.width` studs of the body (Chebyshev over samples)
  and at most `shoreline.above` studs above its surface). The rule stays in the lake
  component as editable metadata. WorldForger does not recompute it.
- **Waterfalls:** `water.waterfall` v1, metadata only: `params = {uuid, position:
  [x, y, z] (world x/z, y relative), top, bottom (relative elevations), width,
  spline: uuid | null, metadata}`, `import: "metadata_only"`, status `reference_only`.
  WorldForger lists them in the preview and the record; it creates nothing.

### 8.2 Voxel-fill rule (Terrain Studio preview and WorldForger import must match)

Per voxel column (c, r) with centre (x, z) in package coordinates, terrain surface
`S` (world Y, bilinear §2.1, or the post-bake surface when splines are baked in
WorldForger), compute the column water surface `W` (world Y) as the **maximum** of:

1. Ocean: `oy + surface_elevation` if coverage is `"footprint"`, or `"mask"` and the
   nearest-sample `water.bodies` value is 255.
2. Lake: `oy + lake.surface_elevation` if the nearest-sample value equals its index.
3. River/stream: for each enabled filling spline, on its f32 polyline (§5.4), nearest
   point (§5.5) with distance d and interpolated half-width hw and y: if `d ≤ hw`,
   candidate `oy + y`.

No candidate → no water. If `W ≤ S + 0.001` → no water (dry column). Otherwise for
each voxel with bottom `vy` in the column:

```text
solid  = clamp((S − vy)/4, 0, 1);  if solid < 0.002 then solid = 0
liquid = if solid >= 1 then 0 else clamp((W − vy)/4, 0, 1)
```

WorldForger writes `SolidMaterial`, `SolidOccupancy` and `LiquidOccupancy` in one
`Terrain:WriteVoxelChannels` call per chunk (documented: a water-only voxel is
`SolidMaterial = Air, LiquidOccupancy = x`; liquid is 0 where solid occupancy is 1;
region ≤ 4 194 304 voxels). If `WriteVoxelChannels` fails at runtime, the importer
falls back to the 1.1 `WriteVoxels` path (water only in voxels with solid = 0) and
reports "shoreline approximated". Terrain Studio's Roblox preview draws water in
every column where `W > S + 0.001`, at height W, using the same three sources.

### 8.3 When water is written

- Import, scope all or water: ocean and lakes over the import region; river/stream
  water for each filling spline over the terrain that was written (height or base).
- Splines kept live: river water is written when the spline is baked
  (`AstraeusTerrain.bake` with `fillWater`) and removed by restore.
- Reimport rewrites water in the region together with terrain; there is no
  separate water accumulation.

### 8.4 Unsupported or converted

| Feature | Roblox result |
|---|---|
| Per-lake `appearance.color` | Not supported (Roblox water appearance is global). Reported; the first body's colour is offered as the global colour only if `roblox.terrain_settings` has none. |
| Flow direction, foam, rapids, waterfalls | Not representable in terrain water. Reported, metadata only. |
| Water above the terrain top / outside the footprint | Clipped to the import region. Reported. |
| Lake index without component, or component without raster | Lake skipped, reported. |

## 9. Objects (1.2)

### 9.1 `object.placement` v1

Envelope: `id = "object:" + uuid`, `type = "object.placement"`, `version = 1`,
`required: false`, `name`, `transform = {position: [x, y, z] (world studs),
rotation_deg: [rx, ry, rz] (degrees, applied in YXZ order), scale: [sx, sy, sz]}`.
*Ruling:* `transform.rotation_deg` is the canonical rotation field for both `object.placement`
and `geometry.mesh` v1; readers accept a legacy `transform.rotation` only as a fallback.
Further envelope fields:
`assets: [{kind: "mesh|model|package", roblox_asset_id: "123…" | null,
file_name: "rock.obj" | null}]`, `import: "create"`, `ownership: "package"`,
`status: "native" | "missing_asset"`.

`params`:

```json
{ "uuid": "…", "layer": "default", "tags": ["rock"],
  "pivot": "origin|bottom", "anchored": true, "can_collide": true, "cast_shadow": true,
  "placeholder": { "size": [4, 4, 4], "color": [1.0, 0.6, 0.2] },
  "metadata": {} }
```

- `file_name` is informational only (never a path; readers never open it).
- **Placement:** `CFrame.new(position + Δ) * CFrame.fromEulerAnglesYXZ(rad(rx),
  rad(ry), rad(rz))`. `pivot = "bottom"`: the instance's bounding box bottom centre is
  placed at the position (otherwise the asset pivot).
- **Asset kinds:** `mesh` → `AssetService:CreateMeshPartAsync`; `model`/`package` →
  `InsertService:LoadAsset` (first child). Scale: MeshPart `Size *= scale`; Model
  `ScaleTo(scale.Y)` when the scale is uniform, else reported "non-uniform scale on a
  model approximated by Y".
- **Placeholder rule:** no asset id, or loading fails → anchored Part, `Size =
  placeholder.size · scale`, Color = placeholder colour, Transparency 0.5,
  Material SmoothPlastic, CanCollide false, CanQuery true, Name `<name> (placeholder)`,
  attribute `AssetStatus = "missing" | "failed"`. Reported as missing asset.
- **Layers:** `layer` (≤ 64 chars) → `Workspace/Astraeus World/<project-id>/Objects/<layer>`.
- **Instance attributes:** `ComponentId`, `AssetStatus`, `Scale` (Vector3). Nothing
  else.
- **Conflict detection:** the record stores `baseline` = object local hash (§6) at
  import; a different current hash = changed locally.

### 9.2 Terrain Studio

`MeshObject` gains a stable `uuid` (migration: `uuid = id.to_string()`, so
`mesh:<id>` and `object:<id>` map to the same record), `roblox_asset_id`, `layer`.

### 9.3 Migration of `geometry.mesh` v1

`uuid` = component id without `mesh:`; record id stays `mesh:<id>` (so v1 records
match); `layer = "default"`; asset kind `mesh`; placeholder size 4³.

## 10. Vegetation (1.2): `vegetation.scatter` v1

One component per layer. It carries **rules**, not instances; WorldForger generates
instances deterministically. Everything in §10.2–§10.8 must produce identical
placements in Rust (f64, u32) and Luau (doubles, `bit32`).

### 10.1 Component

Envelope: `id = "vegetation:" + uuid`, `type = "vegetation.scatter"`, `version = 1`,
`required: false`, `transform: null`, `payloads` = referenced `mask.*` ids,
`dependencies: ["terrain.height", "terrain.materials"]`,
`import: "generate" | "metadata_only"`, `status: "converted"`.

```json
{
  "uuid": "…", "name": "Pine forest", "enabled": true, "seed": 1234,
  "cell_size": 64, "priority": 0, "category": "hero|clump",
  "species": [ { "name": "Pine A", "weight": 3, "category": null,
                 "roblox_asset_id": "123", "far_asset_id": null, "source_file": "pine.fbx",
                 "scale": [0.8, 1.2], "placeholder_size": [2, 8, 2], "color": [1, 1, 1] } ],
  "placement": {
    "method": "uniform|poisson|clusters|patches|along_spline|riverbank|shoreline|material|mask|painted|manual",
    "density": 4.0, "min_spacing": 6, "jitter": 0.8,
    "clusters": { "radius": 12, "size": 6 },
    "patches": { "size": 64, "coverage": 0.5, "softness": 0.2 },
    "along_spline": { "kinds": ["road"], "splines": null, "offset": [2, 8], "sides": "both|left|right" },
    "shoreline": { "band": 12, "max_above": 4 }
  },
  "transform": { "yaw": [0, 360], "lean_deg": [0, 6], "sink": 0.2 },
  "color": { "variation": 0.1 },
  "rules": {
    "elevation": [null, null],
    "slope_deg": [0, 35], "slope_tan": [0, 0.7002075382097097],
    "materials": { "allow": ["Grass", "LeafyGrass"], "deny": [] },
    "underwater": false,
    "masks": { "require": [ { "payload": "mask.forest", "threshold": 0.5 } ],
               "exclude": [], "density": null },
    "distance": [ { "target": "road", "splines": null, "measure": "edge", "min": 3, "max": null, "fade": 4 } ],
    "avoid_layers": [ { "layer": "uuid", "distance": 4 } ]
  },
  "tiers": { "LOW": 0.25, "MEDIUM": 0.5, "HIGH": 1.0 },
  "budget": 20000,
  "export": { "cast_shadow": "auto" },
  "locked_cells": ["c1_2"],
  "manual_instances": [ { "cell": "c1_2", "x": 10, "z": 20, "species": 1, "yaw": 90, "scale": 1, "lean_deg": 0, "lean_dir": 0 } ]
}
```

Field rules: `seed` integer 0–4294967295; `cell_size` must be 64 (other values →
invalid in v1); `priority` integer −1000..1000; `weight` 0 < w ≤ 1000;
`density` 0–1000 per 1000 stud² at tier factor 1; `min_spacing` 0–32;
`jitter` 0–1; `clusters.radius` 1–32, `clusters.size` 1–64; `patches.size` 8–1024,
`coverage` and `softness` 0–1; `offset` [min, max] 0–64; scale 0.05–20;
`yaw` within 0–360; `lean_deg` 0–45; `color.variation` 0–1; `sink` 0–4;
`slope_tan` is written by the writer as `tan(slope_deg·π/180)` and is the only slope
value readers use (no trig in readers); a `null` bound means unbounded; distance
`min`/`max` 0–4096, `fade` 0–256; `avoid_layers[].distance` 0–32; `budget` 0–200 000;
species `category: null` inherits the layer's.

**Methods → generator + implied rules** (implied rules are added to `rules`):

| Method | Generator | Implied |
|---|---|---|
| uniform | uniform | — |
| poisson | poisson | — |
| clusters | clusters | — |
| patches | poisson | patch-noise density (§10.6) |
| material | poisson | `materials.allow` must be non-empty |
| mask | poisson | `masks.require` must be non-empty |
| painted | poisson | `masks.density` must be set |
| shoreline | poisson | shoreline rule (§10.5 step 6) |
| along_spline | along_spline | — |
| riverbank | along_spline | `kinds = ["river", "stream"]`, default offset `[0, bank + 4]` |
| manual | none | only `manual_instances` |

**Masks:** payload `mask.<id>` (id ≤ 48 chars, `[a-z0-9_-]`), kind `mask.u8`,
encoding `u8 row-major`, dims = `world.samples`, value/255, nearest-sample lookup.
Several layers may reference one mask.

### 10.2 Integer hash (exact; Rust u32 wrapping ops, Luau as below)

```text
mul32(a, b) = (lo·b + ((hi·b) mod 65536)·65536) mod 4294967296
              where lo = a mod 65536, hi = floor(a / 65536)          -- every term < 2^49: exact in doubles
fmix(x):  x = x XOR (x >> 16); x = mul32(x, 0x7FEB352D)
          x = x XOR (x >> 15); x = mul32(x, 0x846CA68B)
          x = x XOR (x >> 16)                                        -- "lowbias32"
mix(h, v) = fmix(h XOR fmix(v XOR 0x9E3779B9))
strHash(s) = FNV-1a 32 over the UTF-8 bytes: h = 0x811C9DC5; per byte: h = mul32(h XOR byte, 0x01000193)
u01(h)    = h / 4294967296                                           -- [0, 1)
u32(i)    = i mod 4294967296  (two's complement for negative integers)
```

Luau: XOR = `bit32.bxor`, `>>` = `bit32.rshift`, `mod` = `%` on non-negative
integers. Rust: `u32::wrapping_mul`, `^`, `>>`. Anchor vectors (both test suites
assert these):

| Input | Output |
|---|---|
| mul32(FFFFFFFF, FFFFFFFF) | 00000001 |
| mul32(12345678, 9ABCDEF0) | 242D2080 |
| fmix(00000000) / fmix(00000001) / fmix(DEADBEEF) | 00000000 / 688990C0 / E628C683 |
| mix(0, 0) / mix(1, 2) / mix(41535452, 1234) | AE6F80F1 / 230069CE / 73400963 |
| strHash("") / strHash("a") | 811C9DC5 / E40C292C |
| strHash("00000000-0000-4000-8000-000000000001") | CF703DA2 |
| layerSeed(seed 1234, that uuid) | 5DC8B360 |
| cellSeed(that layer, cx 3, cz −1) | CA9409BD |

Seeds and streams:

```text
layerSeed     = mix(mix(0x41535452, seed), strHash(uuid))
cellSeed      = mix(mix(layerSeed, u32(cx)), u32(cz))
cand(k)       = mix(cellSeed, k)                     -- k = candidate index in the cell
r(k, s)       = mix(cand(k), s)                      -- s = stream id
streams:  1 X · 2 Z · 3 KEEP · 4 PRIORITY · 5 SPECIES · 6 SCALE · 7 YAW · 8 LEAN_DIR · 9 LEAN · 10 COLOR · 11 SIDE · 12 OFFSET · 13 ALONG
```

### 10.3 Cells

Cell size C = 64 studs, anchored at the package origin: cell (cx, cz) covers
`[ox + 64·cx, ox + 64·(cx+1)) × [oz + 64·cz, oz + 64·(cz+1))`; cx = 0 ..
`ceil(footprintX/64) − 1`. Cell id `"c<cx>_<cz>"` (decimal, e.g. `c3_12`). A
placement belongs to the cell that generated it; candidates outside their own cell
or outside the footprint (`ox ≤ x < ox + W`, same for z) are dropped. Cell index for
ordering: `cz·cellCols + cx`.

### 10.4 Candidate generation (per cell, at tier factor 1)

`N = density · 64·64 / 1000` (expected count). If N = 0 → no candidates.

- **uniform:** M = ceil(N) candidates, k = 0..M−1:
  `x = cx0 + u01(r(k,1))·64`, `z = cz0 + u01(r(k,2))·64`. Acceptance `a = N/M`.
- **poisson** (jittered grid): `g = ceil(sqrt(N))`, `p = 64/g`, k = 0..g²−1,
  `sx = k mod g`, `sz = floor(k/g)`:
  `x = cx0 + (sx + 0.5 + (u01(r(k,1)) − 0.5)·jitter)·p`, same for z with sz and
  stream 2. `a = N/g²`. g ≤ 64.
- **clusters:** `K = max(1, ceil(N / size))`, `M = ceil(N)`. Centre q (0..K−1):
  `hq = mix(mix(cellSeed, 0x7FFFFFFF), q)`, `qx = cx0 + u01(mix(hq,1))·64`,
  `qz = cz0 + u01(mix(hq,2))·64`. Candidate k uses centre `q = k mod K`:
  `dx = (2·u01(r(k,1)) − 1)·R`, `dz = (2·u01(r(k,2)) − 1)·R`; dropped if
  `dx·dx + dz·dz > R·R`; `x = qx + dx`, `z = qz + dz`. `a = N/M`.
- **along_spline** (generated per layer, then bucketed into cells): target splines =
  enabled splines whose kind is in `kinds` and, if `splines` is set, whose uuid is in
  it, sorted by uuid (byte order). For each, its f32 polyline; cumulative length
  `L` (f64 sum of `sqrt(dx·dx + dz·dz)` per segment). `band = max(1, (off1 − off0)·sides)`
  (sides = 2 for both, else 1), `sp = 1000/(density·band)`. Candidate m = 0, 1, …
  while `s < L` (≤ 1 000 000 per layer): `hm = mix(mix(layerSeed, strHash(uuid)), m)`,
  `s = (m + u01(mix(hm,13)))·sp`. Locate the first segment with cumulative end ≥ s,
  `t = (s − start)/len`, point `p = a + (b − a)·t`, half-width `hw` interpolated,
  left normal `n = (−ez, ex)/len`. Side: both → left if `u01(mix(hm,11)) < 0.5`;
  `off = hw + off0 + u01(mix(hm,12))·(off1 − off0)`; position `p ± n·off` (+ left).
  `a = 1`. Its streams use `hm` in place of `cand(k)` (`r(k, s) = mix(hm, s)`). It is
  bucketed into the cell containing it, with `k = splineIndex·1 000 000 + m`
  (splineIndex 0-based in the sorted order), so (cellIndex, k) identifies every
  candidate of every generator.
- **manual:** none generated.

### 10.5 Evaluation order (per candidate; first failure drops it)

1. Inside its cell and the footprint (§10.3). Cells in `locked_cells` generate no
   rule candidates.
2. Sample `h`, `g2` (§2.1, `terrain.height`) and material (nearest sample).
3. Elevation: `elevation[0] ≤ h ≤ elevation[1]` (null = open).
4. Slope: `slope_tan[0]² ≤ g2 ≤ slope_tan[1]²`.
5. Materials: in `allow` (if non-empty) and not in `deny`.
6. Water: `Wc` = the column water surface of §8.2 (relative elevation) at the
   candidate. Unless `underwater`, drop if `Wc` exists and `h < Wc`. Shoreline rule:
   keep only if not underwater and some sample within Chebyshev radius
   `ceil(band/spacing)` of the candidate's nearest sample has a body (or is in a
   river channel) with surface `Ws` and `0 ≤ h − Ws ≤ max_above`.
7. Masks: every `require` mask ≥ threshold; no `exclude` mask ≥ threshold.
8. Density multiplier `m` = product of: painted density (`value/255`), patch noise
   (§10.6), and each distance rule's factor. Distance rule: over target splines
   (as in along_spline), `dist` = min over splines of `d − hw` (`measure = edge`) or
   `d` (`centre`) on the f32 polyline. Factor: if `min` set and `dist < min` → 0;
   else if `min` set and `fade > 0` → `min(1, (dist − min)/fade)`; then with `max`:
   `dist > max` → 0, else if `fade > 0` → × `min(1, (max − dist)/fade)`. Drop if
   `m = 0`.
9. **Eligible** = passed 1–8. Cross-layer avoidance: drop if any eligible-and-spaced
   (step 10) candidate of a layer listed in `avoid_layers` lies within `distance`
   (squared compare). Only layers that sort earlier (priority ascending, then uuid)
   may be avoided; others are ignored with a warning.
10. Min spacing (pairwise, not greedy): each eligible candidate has priority
    `pr = r(k,4)`. Drop c if any other eligible candidate c′ of the same layer in the
    3 × 3 neighbouring cells (or the along-spline set) is closer than `min_spacing`
    (squared compare) and `(pr′, cellIndex′, k′) < (pr, cellIndex, k)`
    lexicographically. Along-spline candidates use the same test over the 3 × 3 cells
    they were bucketed into.
11. Tier and density: keep if `u01(r(k,3)) < a · tierFactor · m`.

Because steps 1–10 do not depend on the tier, every lower tier is a subset of every
higher tier.

### 10.6 Patch noise

`P = patches.size`. `gx = (x − ox)/P`, `ix = floor(gx)`, `fx = gx − ix`, same for z.
Lattice value `L(ix, iz) = u01(mix(mix(mix(layerSeed, 0x50415443), u32(ix)), u32(iz)))`.
`s(t) = t·t·(3 − 2·t)`; `n0 = L00 + (L10 − L00)·s(fx)`; `n1 = L01 + (L11 − L01)·s(fx)`;
`n = n0 + (n1 − n0)·s(fz)`; factor `clamp((n − (1 − coverage))/max(softness, 1e-6), 0, 1)`.

### 10.7 Attributes of a kept candidate

- Species: `total = Σ weight`; `u = u01(r(k,5))·total`; first i (1-based) with
  `u < cumulative_i` (cumulative summed in order); if none, the last.
- Scale: species `scale [lo, hi]`: `lo + u01(r(k,6))·(hi − lo)`.
- Yaw: `y0 + u01(r(k,7))·(y1 − y0)` degrees. Lean direction `u01(r(k,8))·360`
  degrees; lean `l0 + u01(r(k,9))·(l1 − l0)` degrees.
- Shade: `1 − variation·u01(r(k,10))` (multiplies the species colour).
- Position Y (relative): `h − sink·scale`.
- Placement record: `{cell, k, x, y, z, species, scale, yaw, leanDir, lean, shade,
  keep = r(k,3)}` (x, z package coordinates).

### 10.8 Tiers and budget

- Tier factor: `LOW 0.25`, `MEDIUM 0.5`, `HIGH 1.0` unless the layer's `tiers`
  overrides (each 0–1); `CUSTOM` uses the user's factor (0–1) unchanged.
- Budget (per layer, global across its cells): if kept count > `budget`, sort by
  `(keep, cellIndex, k)` ascending and keep the first `budget`. Manual instances are not counted. WorldForger may also apply a
  place-wide cap (`VegetationBuilder.MAX_INSTANCES`): layers are filled in sort order
  and a layer that would exceed it gets the remaining count as its budget. Both are
  reported.
- Layers sort by priority ascending, then uuid; `enabled = false` layers generate
  nothing but are recorded.

### 10.9 Roblox instances and cell records

- Hierarchy: `Workspace/Astraeus World/<project-id>/Vegetation/<layer-uuid>/<cell-id>`
  (Folders), instances directly inside the cell folder. Templates are loaded once per
  asset id into `ServerStorage/Astraeus Imports/<project-id>/VegetationAssets/<asset-id>`
  and cloned.
- Every generated BasePart: `Anchored = true`, `CanCollide = false`,
  `CanTouch = false`, `CanQuery = false`, `CastShadow = false` for category `clump`
  (true for `hero` unless `export.cast_shadow` says otherwise), `Locked = false`.
  No per-instance attributes, tags or scripts; scripts inside a loaded asset are
  removed and reported. Name = species name. MeshPart `RenderFidelity = Automatic`.
- Pivot: `CFrame.new(x + Δx, oy + y + Δy, z + Δz) * CFrame.Angles(0, rad(yaw), 0) *
  CFrame.Angles(rad(lean)·cos(rad(leanDir)), 0, rad(lean)·sin(rad(leanDir)))`, then
  scale (MeshPart Size, Model ScaleTo). Instance transforms are not compared
  bit-exact; placements are.
- `far_asset_id` is not used in Roblox (no per-instance LOD switch); it is kept in
  the record and reported "far variant not used". Missing or failed assets use a
  placeholder Part of `placeholder_size · scale`, colour dark green, Transparency 0.2,
  and mark the cell `missing`.
- Cell record (`Cells` map entry): `pfp` = strHash of the placements text
  (`"%d:%.2f,%.2f,%.2f,%d,%.3f,%.1f;"` of k, x, y, z, species, scale, yaw per
  placement in generation order); `ifp` = strHash of the instances read back right
  after generation (`"%s:%.2f,%.2f,%.2f;"` of Name and pivot position, sorted);
  `n` = count; `state` = `generated | locked | modified`; `missing` = placeholder count.
- **Cell classification on reimport or regeneration** (new expected pfp′ from the new
  package, current ifp″ read from the place):

| Case | Class | Default action |
|---|---|---|
| state = locked | locked | skip |
| cell not in record, pfp′ has placements | new | generate |
| ifp″ ≠ ifp (moved, deleted, added) | modified locally | preserve (user may replace) |
| pfp′ = pfp and ifp″ = ifp | unchanged | none |
| pfp′ ≠ pfp and ifp″ = ifp | needs regeneration | regenerate |
| layer removed from package, or pfp′ empty | removed | delete if not modified, else ask |
| missing > 0 and assets now available | missing assets | regenerate |

## 11. `roblox.terrain_settings` v1 (global Roblox settings)

```json
{ "water": { "color": [0.05, 0.33, 0.36], "transparency": 0.3, "reflectance": 1,
             "wave_size": 0.15, "wave_speed": 10 },
  "grass": { "decoration": true, "length": 0.7 },
  "material_colors": { "Grass": [0.42, 0.5, 0.25] } }
```

- Maps to `Terrain.WaterColor`, `WaterTransparency` (0–1), `WaterReflectance`
  (0–1), `WaterWaveSize` (0–1), `WaterWaveSpeed` (0–100), `Decoration`,
  `GrassLength` (0.1–1) and `Terrain:SetMaterialColor`. Out-of-range values are
  clamped and reported. Applied only when the import option `water.appearance` is on;
  the previous values are stored in the record (`Water.appearance.previous`) and
  restored by undo.
- **Native grass (verified in Roblox docs 2026-11-23):** animated grass renders only
  on the `Grass` terrain material and only when the global `Terrain.Decoration` is on;
  `GrassLength` is global. There is no per-region density or height. Therefore
  grass coverage is controlled **only by material**: Terrain Studio material
  rules put `Grass` where native grass is wanted and `LeafyGrass`, `Ground` or `Mud`
  elsewhere, and its Roblox preview shows grass blades only on `Grass` when
  `decoration` is on. Whether MaterialVariants based on Grass keep blades is not
  documented: do not rely on it (QA item). Vegetation layers never emulate grass with
  instances unless the user creates a clump layer explicitly.

## 12. Golden vectors

- **Splines:** `cargo run -p astraeus-project --example spline_golden -- <dir>` →
  `tools/golden_to_luau.py` (WorldForger) → `tests/fixtures/spline_golden.luau`.
  1.2 adds cases: linear/corner/manual points, mixed EXPLICIT/AUTO segments, a stream,
  shoulder/bank with edge material, per-point depth/height, and the f32 polyline.
- **Vegetation:** `cargo run -p astraeus-project --example vegetation_golden -- <dir>`
  writes `vegetation_golden.json`: the §10.2 anchor vectors, one 64 × 48 grid at
  4 studs with origin (−100, 0, −60) (heights, materials, `water.bodies` with one lake
  and ocean, one density mask, one require mask), one road, one river, and layers
  covering every generator and rule (uniform, poisson with spacing, clusters,
  patches, along_spline both sides, riverbank, shoreline, material, mask, painted,
  manual with a locked cell, avoid_layers, budget) at LOW, MEDIUM, HIGH and CUSTOM 0.3.
  Output per layer and tier: the full placement list. `tools/vegetation_golden_to_luau.py`
  (WorldForger) converts it to `tests/fixtures/vegetation_golden.luau`;
  `tests/AstraeusVegetation.spec.luau` requires identical placement sets, exact
  integers (cell, k, species, keep) and |Δ| ≤ 1e-9 for doubles, and checks the tier
  subset property.
- **Water:** `vegetation_golden.json` also carries the §8.2 column surface W for every
  cell of the grid (or null), compared exactly.
