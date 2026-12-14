# Link package (`.astlink`) and the Astraeus Link plugin

Free. Terrain only: heights, material ids and metadata. For water, splines, objects and plants use the
Worldforger package (`.wfgworld`, Pro).

## File

A Link package **is** a `.wfgworld` file (container 1, schema 1.2, `docs/wfgworld-schema.md` §1–§2) with:

| Part | Content |
|---|---|
| payloads | exactly `terrain.height` (f32 LE, relative to `world.origin[1]`) and `terrain.materials` (u8 index into `extra.palette`, Roblox `Enum.Material` names), in that order |
| `components`, `capabilities` | empty |
| `world` | as in a full package (origin, footprint, samples, spacing, elevation range) |
| `project` | `id`, `name`; `export_revision` = the project's last Worldforger export revision (at least 1), `revision_parent` = null |
| `report.native` | `["terrain.height", "terrain.materials"]`; `report.unsupported` says how many scene components were left out |

Heights are the composite (splines applied); materials are the resolved paint with lake shorelines baked, the
same bytes as the full package's `terrain.materials`. Exporting a Link package does not change the project (no
revision bump, no undo step). Any `.wfgworld` reader (Rust `wfg::read`, `tools/verify_package.py`, WorldForger)
reads it.

App: Export tab › **Astraeus Link package**, the Export dialog's **Link Package** tab, File › Export Link package…,
or the command palette. Free can export it within the Free limits (`limits.rs`: size, layers, splines); no new
limit was added. Writer: `astraeus_project::wfg::link_plan` / `write_link` (atomic, parsed back before rename).

## Markers (Pro)

Objects tab › **Markers** (K): click the terrain to place a spawn, town, checkpoint or landmark; edit name, kind and
position in the panel; Delete removes. Stored in the project (format 6). Exported in the Link package (and the
Worldforger package, where WorldForger keeps them as unknown optional components) as one component per marker:

```json
{ "id": "marker:<uuid>", "type": "marker.point", "version": 1, "required": false, "name": "Spawn 1",
  "params": { "uuid": "<uuid>", "kind": "spawn | town | checkpoint | landmark",
              "position": [x, y, z], "world_y": 12.0 } }
```

Bridges and tunnels (F7): Roads & Rivers › select a road or path point › **Bridge here** / **Tunnel here** adds a span
marker over the segment to the next point (width = the road width there, height 12 studs; edit both, the ends and the
name in Objects › Markers). Terrain is not changed. Exported as:

```json
{ "id": "marker:<uuid>", "type": "marker.span", "version": 1, "name": "Bridge 1",
  "params": { "uuid": "<uuid>", "kind": "bridge | tunnel", "position": [x, y, z], "end": [x, y, z],
              "width": 14, "height": 12, "spline": "<road uuid> | null", "world_y": 9.0 } }
```

The plugin makes a translucent `width × height × length` Part along start → end (bridge: the clearance below the line;
tunnel: the interior above it) with attributes `AstraeusSpanWidth`, `AstraeusSpanHeight`, `AstraeusSpline`.

`position[1]` is relative to `world.origin[1]`. A tiled export puts each marker in the tile that holds it (a span: by
its start). The plugin
creates one anchored, non-colliding, non-touching 4 × 1 × 4 Neon Part per marker in `Workspace/AstraeusMarkers`,
named after the marker, with attributes `AstraeusMarkerId` and `AstraeusMarkerKind`; a part with the same id is moved
and renamed instead of duplicated. Malformed markers are skipped. Free projects cannot export while they hold markers.

## Scatter placements (Pro)

Link tab › **Include plant and prop placements** (needs an enabled Plants layer). Every placement of every
enabled, valid vegetation layer at its HIGH tier — exactly what the Plants preview and WorldForger place, budgets
included — goes into one optional payload (at most 500 000 points):

| Field | Value |
|---|---|
| id / kind | `scatter.points` |
| dims | `[count, 1]` |
| record | 24 bytes LE: f32 x, f32 y (relative to `world.origin[1]`), f32 z, f32 yaw (degrees), f32 scale, u32 category |
| `extra.categories` | names `"<layer> / <species>"`; the category is a 0-based index into it |

A tiled export puts each point in the tile that holds it. In the plugin each category gets a row with
**Use selection**: select a Model or Part in the Explorer first. On import the plugin clones it per point into
`Workspace/AstraeusScatter/<category>` (Model: `PivotTo` + `ScaleTo`; Part: size × scale, bottom on the ground),
inside the same undo step. Categories without a model are skipped. Earlier placements in that category folder are
detached (undoable) so a reimport replaces them. The app never uploads or references assets for this.

## Custom materials (Pro)

Paint › Materials › **Custom materials** (F65): each slot has a name, a base Roblox material and a colour; terrain
stores the base material. Optional **Textures** (F67, Pro): colour, normal and roughness map as Roblox asset ids the
user uploaded (`123`, `rbxassetid://123` or an asset URL ending in the id). The app never uploads anything. When a
project has slots, both packages carry one component:

```json
{ "id": "roblox:material_variants", "type": "roblox.material_variants", "version": 1, "name": "Custom materials",
  "params": { "colors": { "Grass": [0.1, 0.6, 0.2], "Rock": [0.5, 0.5, 0.5] },
              "slots": [ { "name": "Moss", "base": "Grass", "color": [0.1, 0.6, 0.2],
                           "color_map": "rbxassetid://123", "normal_map": null, "roughness_map": null } ] } }
```

`colors` = the Roblox material colours (`roblox.terrain_settings.material_colors`) with each slot's colour on its
base, later slots winning, as in the app's material view. A tiled export puts the component in every tile.
Writing it needs Pro, and Pro with texture sets when any slot has a map.

The plugin (data only) calls `Terrain:SetMaterialColor` for every entry in `colors`. For each slot with at least one
map, it creates or updates the `MaterialVariant` named after the slot with that base (`MaterialService:GetMaterialVariant`)
in `MaterialService`, sets `ColorMap` / `NormalMap` / `RoughnessMap` (a missing map clears the property; the
`…Content` properties are used if the string ones are refused), and calls `SetBaseMaterialOverride(base, name)`. The
override affects every use of that material in the place, parts included. Slots without textures only set the colour.
Names are cleaned (control characters, `/`, `\`; at most 80 characters); asset ids must match `^rbxassetid://%d+$`; at
most 32 slots and 64 colours are used. Everything happens inside the import's undo step.

## Tiled export (Pro)

Link tab › **Split into tiles** (16–4096 samples per tile, default 1024 = 4096 studs at 4 studs). The samples are
split into `ceil(n / tile)` near-equal runs per axis, so tiles partition the terrain exactly: no overlap, no gap,
edge samples bit-identical to the single-file export, every tile origin on the voxel grid when the full origin is.
Files, written into one folder:

- `<stem>_x<col>_z<row>.astlink`: a complete Link package per tile (own origin, footprint, samples, elevation
  range; `project.tile = [col, row]`).
- `<stem>.tiles.json`: `{format: "astraeus-link-tiles", version: 1, project, world (the whole terrain),
  tile_samples, grid: [cols, rows], tiles: [{file, index, samples, origin}]}`.

The plugin's file picker takes several files: select every tile. They must share a project id; they are imported
in file-name order in one undo step with one progress bar. Known limit: tiles carry no apron, so the occupancy fit
at a seam column uses the tile's own edge instead of the neighbour tile (sub-stud difference on slopes).

## Plugin (`astraeus-link-plugin/`)

`build.ps1` builds `AstraeusLink.rbxmx` (`-Install` copies it to `%LOCALAPPDATA%\Roblox\Plugins`).
Toolbar **Astraeus Link › Import terrain** opens a window: Choose file… (`.astlink` or `.wfgworld`), a summary,
Import terrain, a progress bar and Cancel.

- **Reader** (`LinkPackage.luau`): checks magic, container version, header size, manifest CRC and nesting depth
  (≤ 128, before `JSONDecode`), format and schema major 1, samples 2…4096 per axis, spacing, origin, footprint,
  payload bounds/overlap/exact end of file, dims and lengths, both payload CRCs, finite heights, material ids
  inside the palette. Unknown material names become Grass. Components are counted and not imported. Nothing is
  executed from the file.
- **Voxels** (`Voxels.luau`, pure, same rules as WorldForger `AstraeusTerrain`): region snapped to the global
  4-stud grid (`x0 = floor(origin.x / 4) · 4`, columns = `ceil((origin.x + footprint − x0) / 4)`); each voxel
  column is sampled bilinearly (§2.1) at its centre, material = nearest sample; solid occupancy from the voxel
  centre with the neighbour-aware fit (`AstraeusWater.solidOccupancy`), neighbours from a one-column apron.
  Vertical range `floorY = floor((oy + lo − 8) / 4) · 4` to `topY = ceil((oy + hi + 4) / 4) · 4`.
  **No one-voxel shift** is applied: the −Y/−Z shift of §2.2 belongs to Studio's heightmap importer, and the
  plugin writes voxels itself from `world.origin`. Off-grid packages (spacing ≠ 4 or origin x/z not a multiple of
  4) are snapped and resampled, and the window says so.
- **Importer** (`Importer.luau`): one `ChangeHistoryService` recording ("Import Astraeus Link terrain"); chunks of
  ≤ 32 × 32 columns and ≤ 262 144 voxels per `Terrain:WriteVoxels`; yields after ~1/30 s of work. Existing terrain
  inside the footprint between `floorY` and `topY` is replaced (air above the new surface); terrain below
  `floorY` and outside the footprint is kept. Cancel or an error cancels the recording, which reverts the chunks
  already written; Ctrl+Z undoes a finished import in one step. Water is not written.
- **Spec** (`spec/Spec.luau`, `build.ps1 -Spec` → `AstraeusLinkSpec.rbxmx`): parser, plan, sampling, occupancy,
  chunk arrays and rejections on packages built in memory; writes nothing. `print(require(<AstraeusLinkSpec>)())`.
