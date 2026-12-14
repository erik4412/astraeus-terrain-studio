You are working in Astraeus Terrain Studio, a Rust workspace in this folder (crates: astraeus-core, astraeus-project, astraeus-render, astraeus-app). Your job is to implement the feature list below, one feature at a time, in the order given. Before coding anything, read README.md, docs/ (especially docs/wfgworld-schema.md) and the code you will touch. Reuse existing modules and patterns.

HOW TO WORK
1. Keep a progress file at docs/PROGRESS.md: one line per feature (ID, status todo/done/skipped, one-line note). Read it at the start of every session and resume from the first "todo". Update it after each feature.
2. Do ONE feature at a time. After each: cargo test and clippy pass, the progress file is updated, then start the next. If a feature is blocked, unclear or needs a decision from the owner, mark it "skipped" with the reason and continue; do not guess.
3. Do not start a new phase if tests are failing. Stop and report instead.
4. After each phase, write a short summary in docs/PROGRESS.md: what was added, what is not verified.

RULES (apply to every feature)
- Smallest change that fully works. No new dependency unless clearly needed; name it in the progress note.
- Never lose or silently change user data. Project files stay backward compatible: if you change the format, bump its version and write a migration with a test.
- Free/Pro: if limits.rs or Free/Pro gating exists, put each feature's flag or limit there, using the tag on the feature ([Free] everyone, [Pro] behind the paywall). If it does not exist, create limits.rs with a plain Edition enum and flags, defaulting to Pro until the licence work lands. Locked Pro features stay visible with a lock badge and open an upgrade dialog on click only.
- Add tests for new logic. Keep the UI consistent with existing panels, with undo for anything that edits terrain.
- Roblox plugin parts (Luau) apply DATA only; never execute code received from the app. You cannot test in real Roblox Studio: list what is untested.
- Network features are off by default, local only, token protected, and never send project data anywhere.
- Out of scope: the installer, Creem and checkout, the website, the key-signing server, and live sync (deliberately excluded).

TAGS: [Free] [Pro] [Plugin]=lives in the Roblox Studio plugin [Later]=needs a server or a lot of work, do last.

PHASE 1 - Roblox link (no live sync)
F1 [Plugin][Free] Astraeus Link import plugin: new Luau plugin in astraeus-link-plugin/ that lets the user pick a Link package file and writes it with Terrain:WriteVoxels in chunks, in one ChangeHistoryService undo step, with progress and cancel. Follow docs/wfgworld-schema.md (voxel size, one-voxel shift). Add "Export Link package" in the app (heightmap, material ids, metadata).
F3 [Free] Roblox limit checker: before export, warn about size, voxel resolution, slope limits and file size; warn only, never block.
F4 [Pro] Tiled world export: grid of Roblox-sized tiles with matching edges, a manifest and a naming scheme the plugin imports in order.
F5 [Plugin][Pro] Markers (spawn, town, checkpoint, landmark): marker tool plus export; plugin creates them as named Parts or Attributes in an AstraeusMarkers folder.
F6 [Plugin][Pro] Scatter placement export: points (position, rotation, scale, category); plugin spawns models the user picks per category. The app never uploads assets.
F7 [Pro] Bridge and tunnel markers on splines, exported as marker data.
F8 [Free] Path-finding check: show whether a route exists between two points under a max slope, drawn on the map.

PHASE 2 - Selections, masks and core editing
F20 [Free] Lasso, polygon, ellipse selections with add/subtract/intersect.
F21 [Free] Magic select by height or slope with tolerance.
F22 [Free] Mask painter with feathering and invert; masks limit every edit.
F23 [Free] Mask from a grayscale PNG.
F24 [Free] Named masks, combine with add/subtract/multiply.
F25 [Pro] Selection transform: scale, rotate, move with border blending.
F26 [Free] Select by material.
F15 [Free] Mask from slope, height or curvature with feathering.
F10 [Free] Symmetry: mirror (X, Z, both) and radial, with visible axis.
F11 [Free] Brush presets: save, load, share as files, with a few built in.
F12 [Pro] Stamp library: built-in mountain, mesa, crater, volcano stamps plus user stamps from a heightmap.
F13 [Free] Terraces and cliffs tool (step count, height, sharpness; cliff-angle mode).
F14 [Free] Smart smoothing that preserves ridges.
F16 [Free] Undo history panel with named snapshots; bound memory.
F17 [Free] Pen pressure and tablet support with a curve.
F18 [Free] Lift and drag (grab) brush.
F19 [Free] Pinch and ridge tool.

PHASE 3 - Shaping tools
F30 [Free] Slope brush (target angle). F31 [Free] Level to height with numeric field. F32 [Free] Plateau tool. F33 [Pro] Crater and impact tool. F34 [Pro] Dune brush with wind direction. F35 [Free] Rock and boulder brush. F36 [Pro] Cut and fill volume with heat overlay. F37 [Pro] Warp tool (noise distortion of a selection). F38 [Pro] Heightmap blend tool with mask and blend mode.

PHASE 4 - Water, generation, erosion
F40 [Pro] Water level and sea, shown in 3D and exported (use the existing water module). F41 [Pro] Coastline tool (beach slope, shallows, cliffs). F42 [Pro] River carver with meanders (source to mouth, width, depth). F43 [Pro] Waterfall detector. F44 [Free] Lake filler (click a basin, set the level). F45 [Pro] Tide preview slider, no terrain edit.
F50 [Free] Terrain presets (Alpine, Tropical, Desert, Fjords and the 22 Worldforger environments). F51 [Pro] Erosion brush. F52 [Pro] Sediment and flow maps usable as masks. F53 [Pro] Seed gallery: 9 variations in a grid. F54 [Free] Tileable noise option. F55 [Pro] Randomise with per-parameter locks.

PHASE 5 - Materials and painting
F60 [Free] Auto-material rules from slope, height and water distance, ordered, saved as presets (extend the existing ordered rules). F61 [Pro] Biome painting (each biome sets materials and plant rules). F62 [Free] Season palettes (spring, summer, autumn, winter) swappable in one click. F63 [Free] Roblox 4-stud voxel preview toggle. F64 [Free] Material blend softness slider.
F65 [Pro] Custom material slots: name, base Roblox material, colour; usable in the painter and rules; warn when two slots share a base material.
F66 [Pro] Per-material colour tint with approximate live preview, exported in the package.
F67 [Pro] Material texture sets: optional colour, normal, roughness texture references as Roblox asset ids supplied by the user; never upload.
F68 [Plugin][Pro] Export the custom-material mapping; plugin applies it as data only.
F69 [Pro] Material presets (Autumn, Volcanic, Arctic) that remap several materials, shareable.
F70 [Free] Material mixer with noise. F71 [Free] Height gradient editor with draggable stops. F72 [Pro] Snow line and tree line. F73 [Free] Wetness and mud near water. F74 [Pro] Stylise filter (low-poly, terraced, smooth).

PHASE 6 - Roads, analysis, plants
F80 [Pro] Road upgrades: auto-flatten, banking, steep grade and bend warnings (extend existing splines). F81 [Free] Path painter. F82 [Free] Building pad tool. F83 [Pro] Terrace generator for hillside towns. F84 [Free] Gameplay slope map (walkable, hard, blocked).
F90 [Free] Slope, height, curvature overlays with a legend. F91 [Pro] Line-of-sight tool. F92 [Free] Elevation profile along a drawn line. F93 [Free] Terrain statistics panel. F94 [Pro] Performance estimate for Roblox. F95 [Pro] Auto-fix for spikes, pits and edges with preview and Accept.
F100 [Pro] Scatter tool editor side (category, density, slope and height rules, seed, 3D preview) feeding F6. F101 [Pro] Automatic clearings along paths, roads and pads. F102 [Pro] Custom prop sets as shareable files.

PHASE 7 - Workflow and quality of life
F110 [Free] Project templates (island, arena, obby, open world). F111 [Free] Auto-save and crash recovery (never overwrite the project file silently). F112 [Free] Before/after compare view. F113 [Free] Measurement tool in studs. F114 [Pro] Screenshot and timelapse recorder (transparent or custom background; MP4 or image sequence). F115 [Free] Custom shortcuts and a Ctrl+P command palette. F116 [Free] Dark and light themes and UI scale. F117 [Free] Camera bookmarks. F118 [Free] Sun and lighting preview. F119 [Pro] Camera path editor for flythroughs (used by F114). F120 [Pro] Before/after slider export. F121 [Free] Heightmap resize and resample. F122 [Pro] Crop and stitch maps. F123 [Pro] Batch export. F124 [Free] Project notes and tags. F125 [Pro] Reference image overlay. F126 [Later][Pro] Macro recorder. F127 [Free] Update notice at start-up, only if the user allows it. F128 [Pro] More importers (Gaea or World Machine heightmaps, Blender OBJ); list the licence of any elevation source. F129 [Pro] Export for Unity, Unreal, Godot and OBJ.

PHASE 8 - Sharing, business and AI (do last)
F140 [Free] Share a project as one file with a thumbnail and import it back. F141 [Later] Community library: write a design document and file format only, no server. F160 [Free] Pro badges and the upgrade dialog. F161 [Free] Opt-in anonymous usage statistics (off by default, explains what is sent, no project data). F162 [Pro] Education licence type, without changing verification logic.
F150 [Later] Text-to-terrain: a prompt becomes generation PARAMETERS (never a heightmap); bring-your-own API key; validate every parameter before applying. F151 [Later] Sketch-to-terrain with the existing generators. F152 [Later] Terrain critique: plain analysis first, AI optional. F153 [Later] Optional local model for F150.

FINAL REPORT (after each phase and at the end): features done, skipped (with reasons), tests run and results, new dependencies, format changes and migrations, and everything not verified (especially the Roblox plugin parts, which cannot be tested without real Roblox Studio).
