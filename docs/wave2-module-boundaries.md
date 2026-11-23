# Wave 2: Rust module boundaries and file ownership (schema 1.2)

Contract: `docs/wfgworld-schema.md` (1.2). Luau side: `WorldForger/docs/ASTRAEUS_MODULES.md`.
Two Terrain Studio agents work in parallel. Each owns files outright; shared files are
edited only inside a marked block, and each block is the single hook where the two
agents' code meets.

Marked block format (Rust): `// [wave2:A] begin <purpose>` … `// [wave2:A] end`
(agent B uses `[wave2:B]`). Never edit inside the other agent's block. Keep blocks
small: a `mod` line, a field, a call.

## Agent A — splines, water, objects, export validation

Owns (create or edit freely):

| File | Content |
|---|---|
| `crates/astraeus-core/src/spline.rs` | point `mode`/`tangent`, per-point depth/height, shoulder/bank + edge material, stream kind, §5.1 segment rules, `polyline_f32` (§5.4), min-version rule helper `component_version()` |
| `crates/astraeus-core/src/water.rs` (new) | lakes (index raster), ocean flood-fill mask, shoreline material bake, waterfall markers, `column_surface()` (§8.2) |
| `crates/astraeus-core/src/objects.rs` (new) | object placement model (uuid, layer, asset id, placeholder); `MeshObject` migration |
| `crates/astraeus-project/src/wfg.rs` | schema 1.2 writer/reader, `SCHEMA_MINOR = 2`, generic extra payloads, limits (§1), `water.*`, `object.placement`, `roblox.terrain_settings`, `geometry.mesh` migration, export validation report |
| `crates/astraeus-project/examples/spline_golden.rs`, `wfg_fixtures.rs` | new spline cases; `asym` fixture (§2.2) |
| `crates/astraeus-project/src/export.rs` | `_IMPORT.txt` TEST-007 note (§2.2) |
| `crates/astraeus-render/src/water.rs` (new) | water surface preview (lakes, ocean, rivers per §8.2) |
| `crates/astraeus-app/src/spline_ui.rs`, `water_ui.rs` (new), `objects_ui.rs` (new) | UI |
| `tools/verify_package.py` | 1.2 checks |

## Agent B — vegetation core and GPU preview

Owns:

| File | Content |
|---|---|
| `crates/astraeus-core/src/vegetation/mod.rs` (new) | `VegetationLayer`, `Species`, rules, validation, limits |
| `crates/astraeus-core/src/vegetation/hash.rs` (new) | §10.2 exactly (`mul32` via `wrapping_mul`, `fmix`, `mix`, `str_hash`, `u01`) with the anchor-vector test |
| `crates/astraeus-core/src/vegetation/place.rs` (new) | §10.3–§10.8 placement, f64 only, no `mul_add`, no trig, `x*x` not `powi` |
| `crates/astraeus-core/src/vegetation/sample.rs` (new) | §2.1 bilinear/gradient/nearest over the exported rasters |
| `crates/astraeus-project/src/wfg_vegetation.rs` (new) | `vegetation.scatter` components and `mask.*` payloads |
| `crates/astraeus-project/examples/vegetation_golden.rs` (new) | §12 golden JSON |
| `crates/astraeus-render/src/vegetation.rs` (new) | instanced preview (per-cell instance buffers, tier switch, Roblox-grass preview on Grass material when `decoration` is on) |
| `crates/astraeus-app/src/vegetation_ui.rs` (new) | layer list, species, rules, mask painting, tier preview, budget display |

## Hook points (the only places A and B meet)

| Shared file | Owner of the file | B's block |
|---|---|---|
| `astraeus-core/src/lib.rs` | A | `pub mod vegetation;` |
| `astraeus-core/src/document.rs` | A | `pub vegetation: Vec<VegetationLayer>,` with `#[serde(default)]`, and `pub veg_masks: BTreeMap<String, TiledRaster<u8>>` |
| `astraeus-project/src/lib.rs` | A | `pub mod wfg_vegetation;` |
| `astraeus-project/src/wfg.rs` `plan()` | A | one call: `let (veg_comps, veg_payloads) = crate::wfg_vegetation::export_components(doc, &ctx);` then push both |
| `astraeus-project/src/wfg.rs` reader | A | `crate::wfg_vegetation::read_components(&package)` called from `read` consumers only |
| `astraeus-render/src/lib.rs` | A | `pub mod vegetation;` + one `self.vegetation.draw(&mut pass, …)` call in `render()` |
| `astraeus-app/src/main.rs`, `app.rs`, `panels.rs`, `viewport.rs` | A | `mod vegetation_ui;`, one panel registration, one viewport draw call |

Interfaces A provides (by its first commit, stubs allowed):

```rust
// wfg.rs
pub struct ExtraPayload { pub id: String, pub kind: String, pub encoding: String,
                          pub dims: [u32; 2], pub bytes: Vec<u8>, pub extra: Value }
pub struct ExportCtx<'a> { pub spec: TerrainSpec, pub heights: &'a [f32], pub materials: &'a [u8],
                           pub bodies: Option<&'a [u8]>, pub splines: &'a [Spline],
                           pub project_id: &'a str, pub revision: u64 }
// PackagePlan gains `extra: Vec<ExtraPayload>`, laid out after terrain.height_base, in order.
// spline.rs
impl Spline { pub fn polyline_f32(&self) -> Vec<SampleF32>; }   // §5.4; SampleF32 { x, z, y, w, depth, height: f32 }
// water.rs
pub fn column_surface(spec: &TerrainSpec, bodies: Option<&[u8]>, ocean: Option<(f32, bool)>,
                      lakes: &[Lake], rivers: &[&Spline], x: f64, z: f64) -> Option<f64>;  // §8.2, relative to origin.y
```

Interfaces B provides:

```rust
// wfg_vegetation.rs
pub fn export_components(doc: &Document, ctx: &ExportCtx) -> (Vec<Component>, Vec<ExtraPayload>);
pub fn read_components(p: &Package) -> Vec<Result<VegetationLayer, String>>;
// vegetation/place.rs
pub fn place_layer(ctx: &PlaceCtx, layers: &[VegetationLayer], index: usize, tier: f64)
    -> BTreeMap<(u32, u32), Vec<Placement>>;   // key (cx, cz)
```

B depends on A only through `ExportCtx`, `ExtraPayload`, `polyline_f32` and
`column_surface`. Until A lands them, B tests `place_layer` with its own `PlaceCtx`
built from plain arrays, and calls `column_surface` through a function pointer in
`PlaceCtx` so no stub is needed.

## Version and release

A bumps `SCHEMA_MINOR` to 2 and the workspace version to 0.5.0. `README.md` and the
vault are updated by the lead at integration, not by A or B.
