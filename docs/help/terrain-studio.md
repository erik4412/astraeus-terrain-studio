# Astraeus Terrain Studio — user guide

Astraeus Terrain Studio is a Windows terrain editor for Roblox. You shape terrain, paint Roblox materials, lay out
roads and rivers, add water, plants, objects and markers, then send the result to Roblox Studio.

Features marked **Pro** are in the Pro edition only. In Free, clicking one shows a short "Pro only" notice in the
status bar. See [Free and Pro](#free-and-pro) at the end.

---

## Getting started

1. Start the app. Over the untouched start terrain a **welcome card** offers **New terrain**, **New from heightmap**,
   **Open** and your recent projects.
2. **New terrain** lets you pick a size (square presets from 512 to 16,384 studs) and a starting template:
   - **Flat** — an empty base.
   - **Island** — a dome that falls below sea level at the edges, with island materials and sea level.
   - **Arena** — a round floor with a 40-stud wall.
   - **Obby course** — start and finish plateaus with stepping pads over shallow water.
   - **Open world** — forest-style rolling terrain on an editable noise layer.
3. Shape, paint and decorate using the **workflow tabs** along the top.
4. Save with **Ctrl+S** (`.astraeus` file). Export from the **Export** tab.

A typical session: Shape → Paint → Roads & Rivers → Water → Plants → Objects → Export.

---

## The workspace

| Area | What it holds |
|---|---|
| **Top bar** | File / Edit / View / Terrain / Help menus, the workflow tabs, Undo / Redo, **Roblox preview**, the **Export** button, and the project name (a `*` means unsaved changes). |
| **Tool column** (left) | The current tab's tools, each with its shortcut key, plus the tab's one-off actions (for example Generate, Heightmaps, Import OBJ mesh). |
| **3D view** | The terrain. A floating toolbar switches shading and overlays. |
| **Settings panel** (right) | The active tool's settings, or the Water, Plants or Export settings. **Layers & Scene** sits below. |
| **Status bar** | Terrain size, cursor position and elevation, brush, background jobs (with progress and Cancel), messages, fps. |

The tool column, settings panel and layers panel can be hidden from the **View** menu. **History** and
**Performance** open as windows from the View menu.

Picking a tool by its shortcut switches to that tool's tab automatically.

### Workflow tabs

| Tab | Purpose |
|---|---|
| **Shape** | Sculpt, select and protect terrain; generate noise and erosion; import heightmaps. |
| **Paint** | Paint Roblox materials, set material rules, biomes, custom materials. |
| **Roads & Rivers** | Roads, paths, rivers, streams, ridges, valleys and custom splines; route and sight tools. |
| **Water** | Ocean, lakes and waterfalls; Roblox water settings. |
| **Plants** | Vegetation layers and species. |
| **Objects** | Roblox objects, supporting meshes and gameplay markers. |
| **Export** | Export to Roblox and other engines; statistics, checks and critique. |

---

## Moving around the 3D view

| Action | Input |
|---|---|
| Orbit | Middle drag (or Right drag in the "Right-drag orbit" scheme) · Alt+Left drag |
| Pan | Shift+Middle drag / Right drag · Alt+Shift+Left drag |
| Zoom at the cursor | Mouse wheel |
| Frame terrain / frame selection | F / Shift+F |
| Top / front / side view | T / H / J |
| Orthographic on/off | O |

### View toolbar

- **Shading**: Shaded, Elevation, Slope, Material, Curvature (hollows blue, ridges orange) and **Gameplay**
  (walkable green, hard amber, blocked red; limits editable in the legend; **Count** shows the share of each).
  Shortcuts Alt+1 … Alt+6. A legend under the toolbar explains the colours.
- **Wire** (W), **Contours** (L), **Grid** (G), **Water**, and a **View** menu with standard views, orthographic and
  contour interval.
- **Roblox preview** (U): shows the terrain at Roblox resolution (4-stud cells). It is an approximation.

### View menu extras

- **Sun**: direction and height sliders with Morning / Noon / Evening presets. Preview only; Roblox lighting is not
  changed.
- **Camera bookmarks**: save the current view, click to jump back. Saved in the project.
- **Before / after**: **Take before snapshot**, then toggle **Before** on the toolbar to compare old heights with now.
- **Reference image** (**Pro**): lay a PNG, JPEG or BMP over the whole terrain with an opacity slider. View only.
- **Capture** (**Pro**): **Screenshot…** saves the 3D view as PNG (normal, transparent or solid background);
  **Start/Stop timelapse** writes a numbered image every few seconds while you work.
- **Flythrough** (**Pro**): add camera keys, set a duration, **Play**, or **Record frames…** (30 fps image sequence).
- **Export before/after slider…** (**Pro**): writes one HTML page with a draggable divider between the before
  snapshot and the current terrain.

---

## Shape tab

Every sculpt tool writes into the **active layer**. Hidden or transparent layers refuse edits. One stroke or click
is one undo step.

### Brush controls

| Action | Input |
|---|---|
| Radius smaller / larger | `[` / `]` |
| Strength lower / higher | `-` / `=` |
| Temporary smooth | Hold Shift at the start of a stroke |
| Invert (for example lower instead of raise) | Hold Ctrl at the start of a stroke |
| Cancel current operation | Esc |

Brush settings also include:

- **Symmetry**: Off, Mirror X, Mirror Z, Mirror X+Z, or Radial (2–16 copies). Blue lines show the axes.
- **Presets**: Rocky detail, Rolling hills, Dunes, Cliffs, Scree slopes, Soft blend. **Save…** / **Load…** share
  brushes as `.astbrush` files.
- **Pen pressure** with an adjustable pressure curve.

### Sculpt tools

| Tool | Key | What it does | Ctrl |
|---|---|---|---|
| Raise / Lower | 1 | Raises the ground under the brush (studs per second). | Lower |
| Smooth | 2 | Evens out bumps. **Preserve features** keeps ridges and cliff edges while smoothing small bumps. | — |
| Flatten | 3 | Pulls the ground toward a target height. **Level selection to N studs** flattens a whole selection at once. | Ctrl+click picks the target height |
| Clay | 4 | Builds up toward a plane, like adding clay. | Dig |
| Scrape | 5 | Shaves high spots down to a plane. | Fill |
| Terrace | 6 | Shapes steps. Set step height or **Step count**; **Cliff mode** steps only steep slopes. | — |
| Noise | 7 | Adds natural bumps. | Invert |
| Ramp | 8 | Two clicks + **Apply**: a straight ramp between the points. | — |
| Stamp | 9 | Click to place a shape (Dome, Mesa, Crater, Ridge, or a PNG). **Pro**: Mountain and Volcano stamps, blend modes, and a saved stamp library. | Subtract |
| Sharpen | S | Sharpens edges and ridges. | — |
| Erode | D | Thermal erosion under the brush: loose material slides downhill. | — |
| Plateau | A | Raises to a level but never cuts. | Carve down |
| Grab / Lift | F3 | Drag to pull terrain with the cursor. Ctrl+drag lifts or lowers. Esc restores. | Lift |
| Pinch / Ridge | F4 | Pulls terrain toward the centre for sharper ridges and creases. | Raise a sharp ridge |
| Slope | F5 | Forces a set slope angle, falling downhill from where the stroke starts. | Rising slope |
| Crater (**Pro**) | F6 | Click places a bowl with a rim and scattered ejecta. | — |
| Dunes (**Pro**) | F7 | Wind-shaped ripples with set crest spacing and wind direction. | Erode |
| Rocks | F8 | Scatters rounded boulders. | Press pits |
| Water erosion (**Pro**) | F9 | Droplet erosion under the brush carves gullies. | — |
| Building pad | F12 | Click places a flat, rotatable rectangle at ground height with soft edges. | Use the Flatten height |

### Selecting and protecting

How much an edit changes a spot = brush falloff × selection (if there is one) × (1 − protection). Protected ground
never changes — that includes material painting.

- **Shape select** (X): Rectangle, Ellipse, Lasso, Polygon (click corners; Enter or click the first corner to close)
  and **Magic** (click a spot to select similar height or slope, connected or everywhere).
  Shift adds, Ctrl subtracts, Shift+Ctrl intersects.
- **Brush select** (B): paint a selection.
- **Protection mask** (P): paint areas that must not change.
- **Generate from terrain**: build a selection or protection from height, slope or curvature, combined by Replace,
  Add, Subtract, Intersect or Multiply.
- **Material + Select**: select every spot showing a given material.
- **Load … from image**: use a black-and-white image as the selection or protection.
- **Saved masks**: name and keep selections; combine them later or use them as protection.
- **Transform selection** (**Pro**): move, rotate, scale or lift the selected terrain; Copy or Move.
- **Warp selection** (**Pro**): noise distortion inside the selection.

### Generate and whole-terrain tools

- **Generate › Procedural noise**: fills a regenerable noise layer. Options include **Tileable** (opposite edges
  match). **Pro**: a **Seed gallery** of 9 thumbnails, and **Randomise** with per-setting locks.
- **Generate › Environment preset**: 22 World Forger environments plus Desert. Adds a noise layer, ordered material
  rules (rock on cliffs, snow line, shore…), a default material and a sea level where it fits.
- **Terrain › Thermal erosion** (Free: up to 30 iterations per pass) and **Hydraulic erosion** (**Pro**).
- **Flow map / Sediment map** (**Pro**): saved as masks you can select with.
- **Sketch to terrain**: turn the current selection into Mountains or Valleys with height, spread and roughness.
- **Stylise** (**Pro**): Low-poly, Terraced or Smooth look, with strength.
- **Terrace generator** (**Pro**): turns slopes into flat farm-style steps.
- **Auto-fix spikes, pits and edges** (**Pro**): **Find and preview** marks fixes in red; **Accept** or **Discard**.
- **Cut & fill** (**Pro**): compares now against a reference and shows volumes with a red/blue heat overlay.

### Layers

Layers are nondestructive. Each visible layer adds its changes on top of the base, scaled by its opacity and mask.
Blend modes: Add, Raise only, Lower only. Splines are applied after all layers.

- **Terrain › Add layer**, **Merge layer down**, **Bake all layers into base**.
- Each layer can have its own painted mask.
- Free projects can have 3 layers.

### Heightmap import

**File › New Project from Heightmap** (Ctrl+Shift+O), **Import Heightmap as Layer** (Ctrl+Shift+L) or
**Replace Base Terrain** open one import window with a 2D and live 3D preview, statistics and warnings.
Nothing changes until you confirm.

Controls: channel, rotation, flip, row order, normalised or absolute height mapping, source and output ranges,
sample spacing, grid size, fit (stretch / crop / pad), resampling, and no-data handling.
When importing as a layer you can choose Add or Set; **Pro** adds Raise to, Lower to, Average, and
"only inside the current selection".

Supported formats: PNG (8/16-bit, RGB), TIFF / GeoTIFF, OpenEXR, RAW / R16 / R32, PGM, BMP, JPEG (with a lossy
warning). Heightmaps from Gaea and World Machine import directly.

The terrain is capped at 4096 samples per side (16,384 studs at 4 studs per sample). Larger sources are resampled.

---

## Paint tab

The material shown at each spot is chosen in this order:

1. Material you painted by hand
2. Spline materials (roads, rivers…)
3. Snow line (**Pro**)
4. The first matching **rule**
5. The **height gradient**, if you set one
6. The default material

### Tools and options

- **Paint material** (M): paint any Roblox material. Protection and selection limit it.
- **Paint biome** (F10, **Pro**): Forest, Meadow, Alpine, Wetland, Desert. Painting a biome adds its material rules
  and plant layers for that region. **Remove biome** undoes all of it.
- **Rules**: each rule matches height, slope and distance to water. Rules can **Mix** in a second material as noisy
  patches. Built-in rule sets: Temperate, Alpine, Desert, Tropical, Wetland, Volcanic, Arctic.
  Share them as `.astrules` files.
- **+ Wet shore**: adds mud and damp ground bands along water.
- **Height gradient**: click the bar to add material stops by height; drag to move; right-click to remove.
- **Snow line** and **Tree line** (**Pro**): snow above a ragged height; plant layers stop at the tree line.
- **Seasons**: Spring, Summer, Autumn, Winter set the Roblox material colours in one click.
- **Blend softness**: how soft the material edges look in the view (view only).
- **Custom materials** (**Pro**, up to 32): a name, a base Roblox material and a colour. With **Textures** (**Pro**)
  you can add colour, normal and roughness maps as Roblox asset ids you uploaded yourself.
  The app never uploads anything.
- **Material presets** (**Pro**): Autumn, Volcanic, Arctic, or shared `.astmatset` files.

---

## Roads & Rivers tab

Splines stay editable until you bake them into a layer.

| Kind | Key | Effect on terrain |
|---|---|---|
| Road | R | Grades the ground to the road's height profile. |
| Path | N | Like a road, narrower. |
| River | V | Carves a channel below the water surface. Only lowers terrain. |
| Stream | 0 | A narrow river with a bank. |
| Ridge | E | Raises by its Height. |
| Valley | Y | Lowers by its Depth. |
| Custom | C | Raises, lowers or flattens. |

### Editing a spline

- Click to place points. **Enter** or double-click finishes; **Esc** cancels.
- Click the curve to insert a point. Drag points, or type exact coordinates.
- Each point can be **smooth**, **linear** or **corner**, with automatic or manual handles.
- Width, depth and height can vary per point. Roads and paths can have a **shoulder**, rivers and streams a
  **bank**, each with its own edge material. Falloff can be smooth or linear.
- Commands: rename, reverse, duplicate, snap to terrain, **Make downhill** / **Correct downhill** (water must flow
  down).
- **Pro** road tools: **Auto-flatten** fits the road to the land within the max grade; **Banking** tilts curves.
- **Pro** river tool: **Add meanders**.
- **Bridge here** / **Tunnel here** (**Pro**) on a road or path point adds a bridge or tunnel marker.

The analysis panel shows length, grade, drop, tightest bend and warnings: steep grade, tight bend, uphill water,
self-crossing, points off the terrain, and the voxel budget.

Free projects can have 1 spline.

### Analysis tools

- **Route check** (F2): click A, then B. Shows a walkable route (green) under a slope limit, or says there is none.
- **Line of sight** (Z, **Pro**): click the viewer, then the target. Green until blocked, red after.
- **Measure / profile** (`;`): click A, then B. Distance, height difference, average slope, and an elevation chart.
- **Path painter** (F11): drag a freehand path; it is flattened and painted (default Ground) when you release.

---

## Water tab

- **Ocean**: sea level, covering either "connected to the edge" (inland pits stay dry) or the whole footprint.
  **Pro**: **Shape coastline** into beaches or sea cliffs; **Tide preview** slider (view only).
- **Lakes**: set a seed point and surface level, or **Click a basin to fill it** to the brim. Optional shoreline
  material and colour.
- **Waterfalls**: listed as data. **Detect waterfalls** (**Pro**) finds steep drops along rivers.
- **Roblox settings**: Roblox water and grass settings, and per-material colours.

The view shows water wherever the water surface is above the terrain.

---

## Plants tab

Vegetation is organised in **layers**. Each layer has species (clump or hero), density, spacing, height and slope
rules, masks and a seed. The 3D view shows a live preview. Plants are placed the same way here, in the export and
in World Forger, so what you see is what you get.

- **Automatic clearings** (**Pro**): keeps plants off roads, paths, building pads and painted paths.
- **Prop sets** (**Pro**): save and load plant layers as `.astprops` files.

---

## Objects tab

- **Objects** (Q): place Roblox-asset objects (by asset id) or OBJ meshes. Set layer, tags, pivot, collision and
  shadows. Objects without a loaded mesh show a placeholder box.
- **Markers** (K, **Pro**): click to place a spawn, town, checkpoint or landmark. Edit name, kind and position in the
  panel. Bridges and tunnels from the Roads tab are edited here too.

---

## Export tab

### Getting your terrain into Roblox

| Route | Best for | What it carries |
|---|---|---|
| **Astraeus Link package** (`.astlink`) — Free | Terrain only, with the free **Astraeus Link** Studio plugin. | Heights and materials. **Pro** adds markers, plant/prop placements, custom materials and tiled export. |
| **Worldforger package** (`.wfgworld`) — **Pro** | Everything, with the **World Forger** plugin (or the standalone **Astraeus Importer**). | Terrain, materials, water, splines (still editable in Studio), objects, plants, Roblox settings. Can be re-imported as you keep editing. |
| **Standard files** — Free | Studio's own Terrain Editor import. | Heightmap PNG + colormap PNG + an `_IMPORT.txt` with the exact Size and Position to type. |
| **Generated Luau** | Very small worlds. | A module with `describe()`, `decode()`, `apply({ confirm = true })`. |

#### Link package step by step

1. Export tab › **Astraeus Link package** (or File › Export Link package…).
2. In Roblox Studio, open the **Astraeus Link** plugin and choose the `.astlink` file.
3. The import runs in chunks with a progress bar and Cancel, and is one Undo step.

**Split into tiles** (**Pro**) writes one `.astlink` per tile plus a `.tiles.json`. Select every tile file in the
plugin's file picker; they import together in one Undo step.

With **Include plant and prop placements** (**Pro**), the plugin lists one row per plant category: select a Model or
Part in Explorer and press **Use selection**. The plugin clones it at every placement.

#### Standard files step by step

1. Export tab › **Standard files**.
2. In Studio: Terrain Editor › **Create › Import**, turn **Snap to Voxels** off.
3. Choose the heightmap and colormap, and type the **Size** and **Position** from `_IMPORT.txt`.

### Before you export

- **Roblox checks** (top of the Export dialog): size vs Roblox's import limit, spacing, grid alignment, very steep
  ground, spikes and pits, voxel count. Warnings only.
- **Readiness preview** (Worldforger package): shows per component what World Forger will do with it, and blocks the
  export if something is wrong.
- **Terrain statistics**: area, elevation, slopes, walkable share, top materials, counts.
- **Roblox performance estimate** (**Pro**): voxels, instances and plant triangles rated Light / Moderate / Heavy,
  with tips.
- **Terrain critique**: plain-language review — walkability, flatness, spikes, material variety, sea coverage,
  road grades, missing spawn.

### This terrain

- **Resample to N studs**: change the sample spacing, keeping the footprint.
- **Crop to selection** and **Stitch project…** (**Pro**): cut down, or join another project on one side.
- **Import OBJ terrain…** (**Pro**): a Blender OBJ's top surface becomes a height layer.
- **Notes and tags**, including the source and licence of imported elevation data.

### Other exports (**Pro**)

- **Batch export**: many projects at once to heightmaps + `.astlink`.
- **Other engines**: Unity (16-bit RAW), Unreal Engine and Godot (16-bit PNG), each with an info file of import
  settings; or an OBJ mesh.

---

## Files

| Extension | What it is |
|---|---|
| `.astraeus` | Your project. |
| `.astshare` | A project bundled with a thumbnail, for sharing (File › Share project… / Open shared project…). Opens untitled. |
| `.astlink` | Link package for the Astraeus Link plugin. |
| `.wfgworld` | Worldforger world package. |
| `.astbrush` | Brush preset. |
| `.astrules` | Material rule set. |
| `.astmatset` | Material preset. |
| `.astprops` | Plant / prop set. |

Saves are checked before they replace your previous file. **Autosave** checkpoints go to
`%LOCALAPPDATA%\Astraeus Terrain Studio\autosave`; after a crash the app offers to recover them at start-up.

---

## Undo, history and settings

- **Undo** Ctrl+Z, **Redo** Ctrl+Shift+Z or Ctrl+Y.
- **History window** (View menu): click a step to jump to it; take named **Snapshots** (session only).
- **User guide**: Help › User guide or Shift+F1 — this guide, the World Forger guide and an overview.
- **Command palette**: Ctrl+P — find any command by name.
- **Keyboard shortcuts**: F1 — every command, with **Change** to rebind and **Reset**.
- **Preferences** (Ctrl+,): navigation scheme, orbit around the cursor, zoom speed and direction, interface scale,
  Dark / Light theme, autosave interval, undo memory budget.

---

## Keyboard reference

| Keys | Action |
|---|---|
| 1–9 | Raise/Lower, Smooth, Flatten, Clay, Scrape, Terrace, Noise, Ramp, Stamp |
| S, D, A | Sharpen, Erode, Plateau |
| F3–F9, F12 | Grab, Pinch, Slope, Crater, Dunes, Rocks, Water erosion, Building pad |
| X, B, P | Shape select, Brush select, Protection |
| R, N, V, 0, E, Y, C | Road, Path, River, Stream, Ridge, Valley, Custom spline |
| F2, Z, `;`, F11 | Route check, Line of sight, Measure, Path painter |
| M, F10 | Paint material, Paint biome |
| Q, K | Objects, Markers |
| `[` `]` / `-` `=` | Brush radius / strength |
| F, Shift+F | Frame terrain / selection |
| T, H, J, O | Top, front, side, orthographic |
| G, W, L, U | Grid, wireframe, contours, Roblox preview |
| Alt+1 … Alt+6 | Shading modes |
| Ctrl+S, Ctrl+Z, Ctrl+Shift+Z / Ctrl+Y | Save, Undo, Redo |
| Ctrl+Shift+O, Ctrl+Shift+L | New from heightmap, Import heightmap as layer |
| Ctrl+P, F1, Shift+F1, Ctrl+, | Command palette, Shortcuts, User guide, Preferences |
| Esc | Cancel the current operation |

---

## Free and Pro

| | Free | Pro |
|---|---|---|
| Terrain size | up to 512 × 512 samples | up to 4096 × 4096 samples |
| Layers | 3 | no Free limit |
| Splines | 1 | no Free limit |
| Thermal erosion | 30 iterations per pass | 2000 |
| Hydraulic and water erosion | — | ✓ |
| Worldforger package | — | ✓ |
| Link package | terrain | + tiles, markers, plant placements, custom materials |
| Pro tools | — | everything marked **Pro** above |

A project over the Free limits still opens and saves unchanged; it just cannot grow or export in Free.
