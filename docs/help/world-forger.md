# World Forger — user guide

World Forger is a Roblox Studio plugin that generates terrain, paints it, places plants and props, connects
environments, and imports worlds made in Astraeus Terrain Studio. Generation is deterministic: the same seed and
settings always give the same landscape.

---

## Installing and opening

1. Install the plugin and restart Roblox Studio (Studio loads plugin changes only after a restart).
2. Click **World Forger** on the plugin toolbar to open its window.
3. You must be signed in to Studio and be a member of the World Forger Roblox group. If not, an **Access** screen
   explains what is missing; fix it, then close and reopen the plugin.

The window has a sidebar of pages when it is wide (660 px and up) and two rows of tabs when narrow.
**Search** beside the page title finds any setting or section.

The main button at the bottom changes with the page: **Generate map** on most pages, **Connect environments** on
Connect. While a job runs, **Pause** and **Stop** appear, with progress stages beside the bar.

---

## Quick start

1. **World** page: pick an environment from the gallery (search by name or browse by family: Green, Mountains, Coast,
   Cold…).
2. Set **Map width**, **Peak height** and the **seed** (or **Shuffle seed**).
3. **Area** page: choose where the map goes (centre X / Z, or **Center on selected part / model**,
   **Center ahead of camera**, **Pick area** in the viewport). **Frame generation area** shows it.
4. Press **Generate map**.
5. **Plants** page: add your tree and bush models, then place plants.

Everything a job writes is one Studio Undo step.

---

## Pages

### Home

- **Project dashboard**: environment and season, seed and size, position, last job, validation, checkpoints, model
  library and generated plant counts. Click a card to jump to its page.
- **Needs attention**: things to fix, and a recovery card if Studio closed during a job (restore that job's settings
  or remove its plants).
- **Import a world**: opens the Import page.
- **Favorites**, **Recent tools** and **All tools**.
- **Validation center**: **Run checks** and **Check area** list errors, warnings and notes about your settings.

### World

- **Choose your environment**: searchable gallery of environments such as Forest, Alpine, Islands, Tundra, Wetlands,
  Plains, Tropical Coast, Volcanic, Birch Woodland, Glacial Valley, Ice Shelf, Alpine Lakes, Mangrove Coast and more.
  **Reset shape & materials to environment defaults** returns to the preset.
- **Shape & scale**: map width, peak height (height above sea level), hill width, map elevation (moves the whole map
  and sea level), **Scale hills with map size**, seed.
- **Generation engine**: **Classic** (curated shapes, the default) or **Advanced**. Advanced builds terrain from
  large regions (plains, hills, mountains, plateaus, basins) blended without seams, and neighbouring Advanced areas
  match exactly at their shared edge. Advanced-only settings: Landmass scale, Mountain influence, Valley breadth,
  Regional variation, Region blending.
- **Advanced shape › Surface character**: **Fine detail**, **Weathering** (rounded peaks, filled valley floors,
  erosion gullies) and **Cliff strength** (sharper plateau steps).
- **More land & water options**: **Generate water**, **Edge falloff** (lowers terrain toward the map edge) and its
  width.
- **My saved settings**: save up to 20 named setups, including seed and position.
- **Season**: Spring, Summer, Autumn, Winter rewrite the surface settings. **Apply season colors** is a separate,
  undoable action that recolours terrain for the whole place.
- **Checkpoints**: named restore points (stored in `ServerStorage/World Forger Checkpoints`). Each successful
  generation also adds an automatic one (10 kept; up to 30 manual). Because generation is deterministic, restoring a
  checkpoint and generating with **Replace terrain in area** rebuilds that terrain.
- **Copy and paste settings**: share settings as text (`WFSET:`). Text from a newer version is refused with a
  message.

### Paint

- **Recommended paints**: a palette that matches your environment. Start here, then adjust each surface.
- **Land surfaces** and **Shore & underwater**: pick a Roblox material and tint for each surface.
- **Where paints appear**: rules for each surface. **Transition softness** blends material bands (0 = hard edges).

### Plants

- **Your tree & bush models**: select models in Explorer, then **Add selected models as** Trees, Bushes or
  Landmarks. **Open model library in Explorer** shows them.
- **Natural distribution**: tree and bush density (per 10,000 square studs), spacing, natural groups,
  **Natural clearings** (open glades; bushes favour their rims).
- **Landmarks**: large models placed first; trees and bushes keep clear of them. Count and spacing.
- **Where plants can grow**: steepest slope, shore setback, keep clear of buildings and other parts.
- **Allowed ground paints**: which materials each category may grow on.
- **Size & ground contact**: size range, root depth, sink roots along the slope.
- **Tree lean**: trees can stay upright while bushes follow the ground.
- **Individual model rules**: override size, slope, density and paints for one model.
- **Apply to the current area**: place trees & bushes on existing terrain (including your own sculpting), replace
  previous plants, or **Remove generated plants in this area**. These change only plants World Forger placed.
- **Natural props**: scatter props with their own density.

### Area

- **Generation area**: centre X / Z, centre on a selected part or model, centre ahead of the camera, pick in the
  viewport, frame the area. Only terrain inside the bounds is written; parts and models are left alone.
- **Workflow**: **Replace terrain in area**, place plants after generating, show the finished map automatically.
- The river section is a work in progress and is covered.

### Connect

- **Connect two environments**: choose area A and area B (pick in the viewport, or use the current map settings),
  set style strength, then **Preview connection bounds** and **Connect environments**. More strength means taller
  bridges or passes, deeper valleys, or larger islands.
- **Plants in the connection**: place trees and bushes after connecting, or on an existing connection.

### Splines

Edit road, path, river, ridge, valley and custom splines — imported from Terrain Studio or made in Studio.

- **New spline**: click points in the viewport to create one.
- **Selected spline / Selected points**: select, drag, insert and delete points; type exact values. Width, falloff,
  depth, height, profile and material.
- **Commands**: reverse, duplicate, make downhill, snap to terrain, **Bake** into terrain, **Unbake**.
- **Warnings**: steep grades, uphill rivers, tight bends, self-crossing, points off the terrain, unsupported
  materials, voxel budget.

Every edit and bake supports Studio Undo. Baking restores the previous snapshot first, so repeated bakes never stack.

### Import

Imports a `.wfgworld` package from Astraeus Terrain Studio. Press **Choose world file...**. The preview shows the
project, revision, size, position, estimated voxels, materials, water, splines, objects, missing assets, warnings,
and what will be created, updated, kept, skipped or removed.

Options:

- Import everything, or only terrain, materials, water, splines or objects
- At the package's position, or a position you choose
- A new import, or an update of an existing one
- Keep your local edits, or replace them
- Keep splines editable, or import the final baked terrain
- **Dry run**

Nothing changes until you press **Import**. An import is one Undo step; a failed or cancelled import is rolled back.

**Reimporting.** When you export a new revision from Terrain Studio and import it again, each part is matched and
marked new, unchanged, updated remotely, changed locally, changed on both sides, removed, or unsupported. A conflict
is never overwritten silently: you choose to keep yours, replace, duplicate or skip.

Each import keeps a record in `ServerStorage/Astraeus Imports/<project id>`.

The same importer is also available as a separate plugin, **Astraeus Importer**, for places that don't use World
Forger.

### Preview

A live 48 × 48 map preview with statistics and bounds. Options: refresh automatically when settings change, or
**Refresh preview now**; **Reduce motion**.

### Settings

- **Generation pace**: Fast, Balanced or Responsive. Same terrain; changes how responsive Studio stays during a job.
- **Expanded Terrain**: use custom terrain paints (Roblox allows up to 62 per place); shows slots in use.
- **Interface**: light or dark mode.
- **About**.

### History

**Undo / redo timeline** for World Forger actions.

### Sculpt

Work in progress and currently unavailable.

---

## If something goes wrong

- **A job failed after writing**: choose to undo the partial result or keep it.
- **Studio closed during a job**: on the next start, Home offers to restore that job's settings or remove its
  plants. Only folders owned by World Forger and tagged with that job are touched.
- **Nothing generated where expected**: check the Area page bounds (**Frame generation area**) and run
  **Check area** in the Validation center.
- **Plants don't spawn in a category**: check **Allowed ground paints** — a category with no paints selected never
  spawns.
- **Settings or archives disappeared**: checkpoints and import records live in ServerStorage; save the place to keep
  them.
