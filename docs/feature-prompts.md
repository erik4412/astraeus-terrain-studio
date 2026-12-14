# Astraeus Terrain Studio: Claude Code prompts for every suggested feature

How to use: paste the **Shared preamble** first, then ONE feature prompt (F-number). One feature per session keeps diffs small. Tags are suggestions: `[Free]` available to everyone, `[Pro]` behind the paywall (see the Free/Pro prompt), `[Plugin]` lives in the Roblox Studio plugin, `[Later]` needs a server or a lot of work.

Suggested order: F1-F3 (Roblox link) first, then F20-F26 (selections and masks, they help everything), then water (F40-F45), then materials (F60-F70), then the rest.

---

## Shared preamble (paste first, every time)

```
You are working in Astraeus Terrain Studio, a Rust workspace in this folder (crates: astraeus-core, astraeus-project, astraeus-render, astraeus-app). Before coding, read README.md, docs/ and the code you will touch. Reuse existing modules and patterns.

Rules:
- Smallest change that fully works. No new dependency unless it is clearly needed.
- Never lose or silently change user data. Project files stay backward compatible: if you change the format, bump its version and write a migration.
- If limits.rs / Free-Pro gating exists, put the feature flag or limit there. Free/Pro tag is given in the prompt.
- Add tests for new logic. cargo test and clippy must pass. Add a short entry to docs/ if the feature has a user-facing format.
- Keep the UI consistent with the existing panels, with undo support where the feature edits terrain.
- Out of scope unless stated: the installer, Creem/checkout, the website.
Report: what you changed, test results, and what you could not verify.
```

---

## A. Roblox integration

**F1 [Plugin][Free] Astraeus Link import plugin.** Create a new Luau Roblox Studio plugin in `astraeus-link-plugin/` that lets the user pick a Terrain Studio package file and writes it into the place with `Terrain:WriteVoxels`, in chunks so Studio does not freeze, inside one `ChangeHistoryService` undo step, with a progress bar and cancel. Follow the voxel and one-voxel-shift rules in `docs/wfgworld-schema.md`. Add the matching "Export Link package" command in the app (heightmap, material ids, metadata). State clearly what you could not test in real Studio.

**F2 [Plugin][Pro] Live sync.** Add a local HTTP server in the app (bind 127.0.0.1 only, random port, secret token, off by default, visible "Sync on" indicator). Track dirty tiles and a version counter. Extend the Link plugin to poll every ~1 s, download only changed tiles and apply them with `WriteVoxels`, with a "Pause sync" button and one undo step per update. Reject requests without the token. Never execute code received from the app.

**F3 [Plugin][Free] Roblox limit checker.** Before export, check size, voxel resolution, slope limits and file sizes against Roblox's terrain limits and show warnings with fixes. Block nothing, only warn.

**F4 [Pro] Tiled world export.** Export large maps as a grid of Roblox-sized tiles with matching edges, with a manifest and a naming scheme the Link plugin can import in order.

**F5 [Plugin][Pro] Spawn, town, checkpoint and landmark markers.** Add a marker tool (type, name, position) and export markers in the package. The Link plugin creates them as named Parts or Attributes in a `AstraeusMarkers` folder. Data only, no code execution.

**F6 [Plugin][Pro] Plant, rock and prop scatter placement file.** Scatter tool with density, slope and height rules and exclusion zones. Export placement points (position, rotation, scale, category). The Link plugin spawns models chosen by the user per category; the app never uploads assets.

**F7 [Pro] Bridge and tunnel markers.** Spline-based markers for bridges and tunnels, exported as marker data with start, end, width and height.

**F8 [Free] Path-finding check.** Given two points, show whether a walkable route exists under a user-set max slope, with the route drawn on the map.

---

## B. Sculpting and editing

**F10 [Free] Symmetry modes.** Mirror (X, Z, both) and radial (N segments) symmetry for all brushes, with a visible axis and a toggle.

**F11 [Free] Brush presets and library.** Save, name, load and share brush settings as files (rocky, dunes, cliffs). Include a few built-in presets.

**F12 [Pro] Stamp library.** Built-in stamps (mountain, mesa, crater, volcano) with scale, rotation and blend mode, plus the ability to add the user's own stamps from a heightmap.

**F13 [Free] Terraces and cliffs tool.** Terrace brush with step count, step height and sharpness, plus a cliff-angle mode.

**F14 [Free] Smart smoothing.** Smoothing that preserves ridges and sharp features while smoothing slopes, with strength and feature-threshold controls.

**F15 [Free] Mask from slope, height or curvature.** Generate a mask from a range of slope, height or curvature, with feathering, and let any brush use it.

**F16 [Free] Undo history panel.** A panel listing edits with named snapshots; clicking one jumps to that state. Keep memory bounded.

**F17 [Free] Pen pressure and tablet support.** Map pen pressure to brush strength or size, with a toggle and a curve.

**F18 [Free] Lift and drag (grab) brush.** Pull terrain like clay with falloff, then let it settle.

**F19 [Free] Pinch and ridge tool.** Sharpen ridgelines and valley lines along a stroke.

---

## C. Selection and masks

**F20 [Free] Lasso, polygon and ellipse selections.** Selection tools with add, subtract and intersect modes.

**F21 [Free] Magic select.** Select all terrain above or below a height, or steeper than a slope, with tolerance.

**F22 [Free] Mask painter.** Paint a mask with feathering and invert; masks limit every edit.

**F23 [Free] Mask from image.** Load a grayscale PNG as a mask, resized to the terrain.

**F24 [Free] Named masks.** Save masks as named layers, reuse them, combine with add, subtract and multiply.

**F25 [Pro] Selection transform.** Scale, rotate and move a selected region with blending at the border.

**F26 [Free] Select by material.** Select every sample painted with a chosen material.

---

## D. Shaping tools

**F30 [Free] Slope brush.** Paint a target angle (for example 35 degrees) so ramps and cliffs are exact.

**F31 [Free] Level to height.** Flatten to a stud height with soft edges and a numeric field.

**F32 [Free] Plateau tool.** Raise a flat mesa with controllable cliff wall steepness and edge noise.

**F33 [Pro] Crater and impact tool.** Crater with rim height, ejecta falloff and optional central peak.

**F34 [Pro] Dune brush.** Wind-shaped sand ridges with direction, wavelength and asymmetry.

**F35 [Free] Rock and boulder brush.** Rough, blocky detail for cliffs with scale and roughness.

**F36 [Pro] Cut and fill.** Compare to a reference level and show volume added and removed, with a heat overlay.

**F37 [Pro] Warp tool.** Distort a selection with a noise field to break up repetition, with strength and scale.

**F38 [Pro] Heightmap blend tool.** Merge a second heightmap into the terrain with a mask and blend mode.

---

## E. Water and coast

**F40 [Pro] Water level and sea.** Set sea level, show water in the 3D view, and export it as part of the package. Use the existing water module where it exists.

**F41 [Pro] Coastline tool.** Draw a shoreline curve; generate beach slope, shallows and optional cliffs along it.

**F42 [Pro] River carver with meanders.** Click source and mouth; carve a river along the lowest path with adjustable meander, width and depth.

**F43 [Pro] Waterfall detector.** Mark sudden river drops and list them with positions.

**F44 [Free] Lake filler.** Click inside a basin to fill it to a chosen level, with the level shown on a slider.

**F45 [Pro] Tide preview.** Slider that shows how sea level changes the coast, without editing the terrain.

---

## F. Generation and erosion

**F50 [Free] Terrain presets.** One-click presets (Alpine, Tropical, Desert, Fjords and the 22 Worldforger environments) that set generation parameters.

**F51 [Pro] Erosion brush.** Paint erosion only where wanted, with iteration and strength.

**F52 [Pro] Sediment and flow maps.** Produce and display sediment and flow maps from erosion; allow using them as masks.

**F53 [Pro] Seed gallery.** Generate 9 variations from different seeds in a grid, click to open one.

**F54 [Free] Tileable noise.** Option to make generated noise tile seamlessly at the edges.

**F55 [Pro] Randomise with locks.** A randomise button that changes unlocked parameters only, with a lock icon per parameter.

---

## G. Painting and materials

**F60 [Free] Auto-material rules.** Rules from slope, height and water distance (for example grass flat, rock steep, snow high), editable, ordered and saved as presets. Extend the existing ordered rules.

**F61 [Pro] Biome painting.** Paint a biome (forest, desert, snow, swamp); each biome applies its own material and plant rules.

**F62 [Free] Season palettes.** Spring, summer, autumn and winter material and colour sets that can be swapped with one click, matching Worldforger's seasons.

**F63 [Free] Roblox voxel preview.** Preview how the terrain looks at Roblox's 4-stud voxel resolution, toggled on and off.

**F64 [Free] Material blend softness.** A slider for how soft material boundaries are.

**F65 [Pro] Custom material slots.** The user defines "Mossy Rock" or "Red Desert": a name, a base Roblox material and a colour. They appear in the painter and auto rules like any material. Warn when two custom slots share the same base material (they would look identical in Roblox).

**F66 [Pro] Per-material colour tint.** A tint per Roblox material for the whole map, with a live approximate preview, exported in the package.

**F67 [Pro] Material texture sets.** Optional colour, normal and roughness texture references for a material (as Roblox asset ids the user supplies). The app never uploads. Show thumbnails.

**F68 [Plugin][Pro] Material mapping export and apply.** Export the custom-material mapping (custom name to base material plus variant or colour). The Link plugin applies it as data only, with no generated Luau executed.

**F69 [Pro] Material presets.** Presets such as Autumn, Volcanic, Arctic that remap several materials at once and can be saved and shared.

**F70 [Free] Material mixer with noise.** Blend two materials using a noise pattern with scale and contrast.

**F71 [Free] Height gradient editor.** Texture-by-height gradient with draggable stops.

**F72 [Pro] Snow line and tree line.** Set an altitude and softness; snow and forest stop at those lines.

**F73 [Free] Wetness and mud near water.** Automatic wet material within a distance of water.

**F74 [Pro] Stylise filter.** Low-poly, terraced or smooth look applied as a preview or baked into the terrain.

---

## H. Roads, paths and building areas

**F80 [Pro] Road tool upgrades.** Automatic flattening along the road, banking on curves, and warnings when grade or bend is too steep. Extend the existing road splines.

**F81 [Free] Path painter.** Paint a footpath that flattens a strip and applies a material, with width and softness.

**F82 [Free] Building pad tool.** Click to create a flat plot of a chosen size and shape, with blended edges.

**F83 [Pro] Terrace generator for hillside towns.** Generate stepped terraces on a slope with width and rise.

**F84 [Free] Slope map for gameplay.** Overlay with colours for walkable, hard and blocked slopes using thresholds.

---

## I. Analysis and checks

**F90 [Free] Slope, height and curvature overlays.** Toggleable overlays with a legend.

**F91 [Pro] Line-of-sight tool.** Click a point and show what a player 5 studs tall could see from it.

**F92 [Free] Elevation profile.** Draw a line and show the height cross-section with distance and slope.

**F93 [Free] Terrain statistics panel.** Area, water percent, highest and lowest point, average slope.

**F94 [Pro] Performance estimate.** Estimate how heavy the terrain is in Roblox (voxel count, memory) with warnings.

**F95 [Pro] Auto-fix.** Detect and repair spikes, pits and ugly edges, with a preview and an Accept button.

---

## J. Plants, props and detail

**F100 [Pro] Scatter tool (editor side).** The in-app scatter preview used by F6: category, density, slope and height rules, seed, preview points in the 3D view.

**F101 [Pro] Clearings and paths for plants.** Plants are removed automatically along paths, roads and building pads.

**F102 [Pro] Custom prop sets.** The user defines prop sets (name, categories, rules) saved and shared as files.

---

## K. Workflow and quality of life

**F110 [Free] Project templates.** Templates (island, arena, obby, open world) that start a new project with sensible size and settings.

**F111 [Free] Auto-save and crash recovery.** Periodic auto-save to a recovery file and a recovery prompt after a crash. Never overwrite the user's project file silently.

**F112 [Free] Compare view.** A split or slider view of before and after.

**F113 [Free] Measurement tool.** Click two points and show the distance and height difference in studs.

**F114 [Pro] Screenshot and timelapse recorder.** Capture screenshots (custom or transparent background) and a recorded camera orbit or flythrough to MP4 or image sequence. Use the existing renderer; no new heavy dependency without need.

**F115 [Free] Custom keyboard shortcuts and a command palette.** Rebind shortcuts and a Ctrl+P palette that runs any command.

**F116 [Free] Themes and UI scale.** Dark and light themes and a UI scale setting.

**F117 [Free] Camera bookmarks.** Save and recall camera positions with names.

**F118 [Free] Sun and lighting preview.** Time-of-day sun direction with shadows on the terrain.

**F119 [Pro] Orbit and flythrough recorder.** A camera path editor with keyframes, speed and loop, usable by F114.

**F120 [Pro] Before and after export.** Export a slider-style before/after image or short video.

**F121 [Free] Heightmap resize and resample.** Resample to another size with a quality choice, without losing detail where possible.

**F122 [Pro] Crop and stitch maps.** Crop a map and join two maps at an edge with blending.

**F123 [Pro] Batch export.** Export several sizes or formats in one action.

**F124 [Free] Project notes and tags.** Notes and tags stored in the project file.

**F125 [Pro] Reference image overlay.** Place an image over the map with opacity, scale and position to trace.

**F126 [Later][Pro] Macro recorder.** Record a sequence of tool actions and replay it, saved as a file.

**F127 [Free] In-app update notice.** Check for a newer version at start-up, only if the user allows it, and link to the download.

**F128 [Pro] Import more sources.** Add importers for Gaea or World Machine heightmaps and Blender OBJ meshes. Real-world elevation sources only if they are legally free to use; list their licences.

**F129 [Pro] Export extra formats.** Unity, Unreal and Godot heightmaps and OBJ meshes.

---

## L. Collaboration and community

**F140 [Free] Share a project as one file.** Package a project with a thumbnail into a single shareable file and import it back.

**F141 [Later] Community library.** Browse and download stamps, presets and starter maps. This needs a server: first write a design document and the file format, not the server.

---

## M. AI and automation (all [Later])

**F150 Text-to-terrain.** Take a text prompt and return generation parameters, not a heightmap. The AI provider is chosen by the user and the key is theirs (bring your own key). Validate every parameter before applying it.

**F151 Sketch-to-terrain.** The user draws a rough height sketch; the app turns it into terrain with the existing generators.

**F152 Terrain critique.** Highlight areas that look unrealistic (flat plateaus, tight spikes, repeating patterns) using plain analysis first, and AI only as an optional extra.

**F153 Local model option.** Support a small local model as an alternative to a cloud key for F150, behind a setting.

---

## N. Business and licensing

**F160 [Free] Pro badges and paywall.** Lock icons and upgrade dialog for Pro features (see the Free/Pro prompt).

**F161 [Free] Opt-in usage statistics.** Off by default, explains what is sent, sends only anonymous counts of tool usage, no project data.

**F162 [Pro] Education licence.** Support a licence type with a different key label and seat count, without changing verification logic.

---

Total: 104 feature prompts (some merged where earlier ideas overlapped: scatter, water, materials and the recorder each have an editor-side and a plugin-side prompt).
