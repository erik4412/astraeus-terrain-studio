# `.wfgworld` world package — shared contract (schema 1.1)

This document is the single source of truth for Astraeus Terrain Studio (Rust writer
and reader) and WorldForger (Luau reader, importer and spline editor). It covers the
container, coordinates, components, the spline model and its geometry, ownership,
and reimport. Version constants live in `crates/astraeus-project/src/wfg.rs`
(`SCHEMA_MAJOR`, `SCHEMA_MINOR`) and `WorldForger/src/WorldPackage.luau`
(`SCHEMA_MAJOR`, `SCHEMA_MINOR_MAX`). Change both, and this file, together.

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

**Limits, enforced by both readers:**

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

## 2. Coordinates (exact, unchanged since 1.0)

- **Axes:** studs; +Y up, +X = columns, +Z = rows, right-handed (Roblox world axes).
- **Origin:** `world.origin = [x, y, z]` is the world position of the min-X/min-Z
  footprint corner. `origin[1]` is the elevation datum.
- **Sample positions:** sample (i, j), zero-based, is at
  `x = origin.x + (i + 0.5)·spacing` and `z = origin.z + (j + 0.5)·spacing`
  (cell centres). Raster row 0 is min Z, column 0 is min X, row-major. Rasters are
  never mirrored or rotated.
- **Heights:** height values are relative to `origin.y`, so world Y = `origin.y + h`.
- **Spline points:** control points store absolute world `x`, `z` and an elevation
  `y` relative to `origin.y`. `world_y = origin.y + y` is also written for
  convenience. Readers use `y`.
- **Roblox voxels:** 4 studs. Importers write voxel column (c, r) covering world
  `[X0 + 4c, X0 + 4c + 4) × [Z0 + 4r, Z0 + 4r + 4)` with `X0 = origin.x`,
  `Z0 = origin.z`, and sample the heightfield bilinearly at the voxel column
  centre. With 4-stud spacing, column centre = sample centre, so there is no
  half-cell shift. Vertical occupancy is `clamp((surface − voxelBottom)/4, 0, 1)`.
- **Global voxel grid:** Roblox voxels sit on a global grid at multiples of 4 studs.
  Importers snap the import region to that grid, then sample the heightfield
  bilinearly at each voxel column centre. The import is sample-exact, with no
  resampling, when `origin.x` and `origin.z` (after any chosen offset) are multiples
  of 4 and spacing is 4. Terrain Studio's centred footprints satisfy this when
  columns and rows are even. Otherwise the import reports a sub-voxel shift warning.
- **Moving the import:** an importer may place the world at a user-chosen origin.
  It then adds the same offset `Δ = newOrigin − packageOrigin` to every terrain
  sample, spline point and object transform. Nothing is rotated or scaled.

## 3. Schema versions

- **1.0:** components `water.level`, `water.river` v1, `path.road` v1,
  `geometry.mesh` v1, `terrain.material_rules` v1. Splines carry
  `params.points[{x, z, elevation, world_y}]` and kind-specific widths.
- **1.1 (this document):**
  - All spline components use the common spline block (§4) at version 2 for
    `path.road` and `water.river`, and version 1 for the new types `path.trail`,
    `terrain.ridge`, `terrain.valley` and `terrain.modifier`.
  - New optional payload `terrain.height_base`: identical encoding and dimensions
    to `terrain.height`, the terrain before spline modifiers. It is written
    whenever the package has at least one spline.
  - Every component gains `fingerprint` (§6).
  - `project` gains `revision_parent` (the previous export revision or null).
- **Reading 1.0 packages:** 1.1 readers migrate them. A v1 road or river becomes a
  common spline block:
  - `uuid` = the component id without its `spline:` prefix
  - `closed = false`, `profile = "smooth"`, `material = null`
  - points take `y = elevation`
  - road `shoulder` → `falloff`; river `bank` → `falloff`
  - a missing fingerprint is computed by the reader as "unknown", and reimport
    then treats the component as changed remotely
- **Reading 1.1 packages with a 1.0 reader:** road and river v2 and the new types
  are unknown to it. They are `required: false`, so old readers preserve and
  report them and never misinterpret them. The extra payload is ignored by
  checksum-validating 1.0 readers, which accept unknown payload ids.

## 4. Spline components

| Spline type | Component type | Version |
|---|---|---|
| road | `path.road` | 2 |
| path | `path.trail` | 1 |
| river | `water.river` | 2 |
| ridge | `terrain.ridge` | 1 |
| valley | `terrain.valley` | 1 |
| custom | `terrain.modifier` | 1 |

Component envelope fields: `id` = `"spline:" + uuid`, `type`, `version`,
`required: false`, `name`, `transform: null`, `params`, `payloads: []`,
`assets: []`, `dependencies: ["terrain.height"]`,
`import: "bake_into_terrain" | "metadata_only"`, `ownership: "package"`, `status`,
`fingerprint`.

`params.spline` (common block):

```json
{
  "uuid": "8-4-4-4-12 hex, stable across exports and edits",
  "kind": "road|path|river|ridge|valley|custom",
  "closed": false,
  "enabled": true,
  "curve": "catmull-rom",
  "points": [ { "x": 0, "z": 0, "y": 12.5, "world_y": 12.5,
                "width": null, "handle_in": null, "handle_out": null } ],
  "width": 16,
  "falloff": 12,
  "depth": 0,
  "height": 0,
  "profile": "smooth|linear",
  "material": "Asphalt or null (Roblox Enum.Material name)",
  "seed": 0,
  "settings": { "max_grade_pct": 12, "min_radius": 40, "mode": "raise|lower|flatten" },
  "metadata": {}
}
```

- **Per-point fields:**
  - `width` (optional) overrides `width` at that point and is linearly interpolated
    along the curve.
  - `handle_in` and `handle_out` are optional `{x, y, z}` offsets from the point.
  - Unknown keys in `metadata` and `settings` are preserved verbatim.
- **Type meaning** (y = the profile elevation interpolated along the curve, d =
  horizontal distance to the centreline, hw = width/2 at that point):

| Type | Effect |
|---|---|
| road, path | Grade to the profile: `h' = h + (y − h)·w` |
| river | Points run upstream → downstream and y is the water surface. Bed `target = y − depth·(1 − (d/hw)²)` for d ≤ hw; `target = y` on the banks. `h' = h + min(0, target − h)·w`, so rivers only carve. |
| ridge | `h' = h + height·w`, so it only raises |
| valley | `h' = h − depth·w`, so it only lowers |
| custom | `settings.mode`: `raise` gives `h + height·w`; `lower` gives `h − depth·w`; `flatten` grades to y like a road |

  Points of ridge, valley and custom splines keep `y` as reference elevation only,
  except for flatten.
- **Weight w(d):** 1 for d ≤ hw. Beyond the half-width, with `t = (d − hw)/max(falloff, 0.001)`:
  `smooth` gives `1 − smoothstep(t)`, and `linear` gives `max(0, 1 − t)`.
  Influence radius = `max width/2 + falloff`.
- **Material:** when set, samples with d ≤ hw take this material (the river bed for
  rivers). Materials not present in Roblox are reported and ignored.
- **Closed:** allowed for road, path, ridge, valley and custom, never for river.
  Closed curves wrap the Catmull-Rom neighbours.
- **Several splines:** they apply in package order, after the layer composite, and
  each reads the result of the previous one.

## 5. Spline geometry (both implementations must match)

1. **Segments:** segment k runs from P[k] to P[k+1], plus a closing segment when the
   curve is closed.
   - If P[k] has `handle_out` and P[k+1] has `handle_in`, the segment is a cubic
     Bézier (P[k], P[k] + handle_out, P[k+1] + handle_in, P[k+1]) in x and z.
   - Otherwise it is uniform Catmull-Rom in x and z, with end neighbours clamped
     (open) or wrapped (closed).
2. **Sampling:** each segment has `n = clamp(ceil(chord/2), 1, 4000)` steps, where
   chord is the horizontal distance P[k] → P[k+1], at t = k/n. The first point is
   emitted once.
3. **Elevation and width:** y and width are linear in t between the control points,
   so they never overshoot.
4. **Terrain effect:** each terrain sample takes the nearest point on the sampled
   polyline (segment projection). Its y and width are interpolated along that
   segment, and the effect is applied once per spline.
5. **Edge rules (architect decisions, 2026-11-22):**
   - A closed curve needs at least 3 points; with fewer it is treated as open.
   - Rivers are always written with `closed: false`.
   - Tight-bend checks apply to road and path only.
   - Self-intersection marks both crossing segments. An implementation may skip the
     check above 4000 polyline segments, but must say so in its message.
   - The voxel-budget estimate is implementation-defined. It is a warning only and
     both sides flag above 64 M; it never changes geometry.
   - Editor protection masks (Terrain Studio) scale a spline's change by
     `(1 − protection)`. They are editor-only and never exported.
   - Legacy 1.0 splines keep their numeric id as the uuid (for example `"8"`), so
     `spline:8` maps to the same record before and after migration.
6. **Diagnostics:**

| Check | Rule |
|---|---|
| Grade | \|Δy\|/run·100 above `settings.max_grade_pct` (roads and paths; default 12) |
| River uphill | Δy > 0.001 between successive samples |
| Tight bend | Circumradius of samples k−4, k, k+4 below `settings.min_radius` (default 40) |
| Self-intersection | Non-adjacent polyline segments cross in XZ |
| Outside terrain | A control point lies outside the footprint |
| Voxel budget | Affected voxel columns × vertical layers above 64 M |

## 6. Fingerprints, ownership and reimport

- **Fingerprint:** `fingerprint` = CRC-32 (hex, 8 chars) of the writer's canonical
  JSON of the component, with the `fingerprint` field removed and keys sorted.
  Only the writer computes it. Importers compare fingerprints only with
  fingerprints from the same writer, never with their own encoding.
- **WorldForger ownership record:** `ServerStorage/Astraeus Imports/<project-id>`,
  a Folder.
  - Attributes: `ProjectId`, `ProjectName`, `Schema`, `LastRevision`,
    `ImportedAt` (ISO), `Origin` (Vector3, as placed), `PackageOrigin`,
    `Footprint`, `RegionMin`, `RegionMax`, `Options` (JSON).
  - `Components`: StringValue, JSON array of `{id, type, version, decision,
    fingerprint, localHash, status}`.
  - `Preserved`: StringValue, raw unknown optional components.
  - `Report`: StringValue, the compatibility report.
  - `Splines` Folder: one Folder per spline.
    - Attributes: `Uuid`, `Kind`, `Enabled`, `SourceFingerprint`, `LocalBaseline`,
      `Baked`, `BakedHash`.
    - `Data` StringValue: the common spline block as JSON (the source of truth).
    - `BakeSnapshot` StringValue: pre-bake heights of the affected region, used to
      undo-free re-bakes.
  - Older records under `ServerStorage/World Forger Imports/<id>` (written before
    1.1) are read, and migrated the first time they are rewritten.
- **Local edit detection:** `LocalBaseline` = the importer's own hash of the `Data`
  JSON at import time. A different current hash means "changed locally".
- **Reimport classification** (stored fingerprint F₀, new package fingerprint F₁,
  local change L):

| Case | Classification |
|---|---|
| Not in record | new |
| F₁ = F₀ and not L | unchanged |
| F₁ ≠ F₀ and not L | updated remotely |
| F₁ = F₀ and L | changed locally |
| F₁ ≠ F₀ and L | changed on both sides |
| In record, not in package | removed from package |
| Type or version not supported | unsupported |

  Conflicts (changed locally, changed on both sides, removed from package) are
  never resolved silently. The user picks preserve, replace, duplicate or skip.
  The default is preserve.
- **No accumulation:** terrain is imported from `terrain.height_base` when the user
  keeps splines live or editable; otherwise from `terrain.height`, which is already
  baked. A WorldForger bake first restores `BakeSnapshot` (if the spline was baked
  before), then applies the spline. Reimporting terrain rewrites the region, so
  earlier bakes inside it are discarded and the record's `Baked` flags are reset.

## 7. Other components (1.1)

| Component | Behaviour |
|---|---|
| `water.level` v1 | Unchanged: `params.surface_elevation`, relative to origin.y |
| `geometry.mesh` v1 | Unchanged. The transform position is world studs, rotation is degrees in YXZ order, scale is a multiplier. `assets[].roblox_asset_id` is optional, and local paths are never written: file name only. |
| `terrain.material_rules` v1 | Unchanged. Already baked into `terrain.materials`, and preserved as editable metadata. |
| Unknown optional components | Preserved verbatim and reported. |
| Unknown required components | Block the import with a clear message. |
