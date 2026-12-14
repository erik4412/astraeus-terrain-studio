# Community library — design and file format (F141, design only)

Status: **design document only**. No server, client code or network access exists. This describes what a later
community library would store and how Terrain Studio would read it, so the formats can be agreed before anything
is built. Everything here follows the programme rules: network features off by default, local first, never sending
project data anywhere without an explicit action by the user.

## Goals

- Let creators share reusable building blocks: terrains, prop sets, material rule sets, material presets, brush
  presets and stamps.
- Keep every item **data only**. Nothing in the library is ever executed by Terrain Studio or the Roblox plugins.
- Work fully offline: a library is a folder of files (or a single `.astpack` archive) that can be shared by any
  means (a drive, a website, a Discord upload). A hosted catalogue, if ever built, only lists and serves the same files.
- Make licences and authorship visible and machine-readable for every item.

## Non-goals (for now)

- Accounts, ratings, comments, payment, automatic updates.
- Uploading from inside the app. (A later version may add an explicit "Publish…" that the user starts.)

## Item types (all already exist as share files)

| Type | File | Defined in |
|---|---|---|
| Project (terrain) | `.astshare` | `docs/formats.md` (F140) |
| Prop set (plant/prop layers) | `.astprops` | `docs/formats.md` (F102) |
| Material rules | `.astrules` | `docs/formats.md` (F60) |
| Material preset | `.astmatset` | `docs/formats.md` (F69) |
| Brush preset | `.astbrush` | `docs/formats.md` (F11) |
| Height stamp | 16-bit PNG + `.json` sidecar | existing stamp library (F12) |

## Pack format: `.astpack`

A pack bundles items with one manifest. It is an uncompressed container so it can be read without new
dependencies, in the same style as `.astshare`:

```
"ASTPACK1"            8 bytes magic
u32 version            1
u32 manifest length    ≤ 1 MiB
manifest JSON          UTF-8 (below)
u32 entry count        ≤ 1024
entries                for each: u32 name length, name (UTF-8, ≤ 200 bytes, no '/' '\' '..'), u64 length, bytes
u32 CRC-32             IEEE CRC of everything before it
```

Total size limit: 512 MiB. Entry names must be unique and must match a `files[].name` in the manifest.

### Manifest

```json
{
  "format": "astraeus-pack",
  "version": 1,
  "id": "8-4-4-4-12 hex uuid, stable across new versions of the pack",
  "name": "Alpine starter kit",
  "description": "≤ 2000 characters, plain text",
  "author": { "name": "≤ 80 chars", "url": "https://… or null" },
  "licence": { "spdx": "CC-BY-4.0", "text": "optional full text or null", "attribution": "how to credit, or null" },
  "pack_version": "1.2.0",
  "created": "2026-11-27",
  "min_app_version": "0.8.0",
  "tags": ["alpine", "snow"],
  "files": [
    {
      "name": "alpine-valley.astshare",
      "type": "project",
      "title": "Alpine valley",
      "sha256": "64 hex",
      "bytes": 3743196,
      "edition": "free",
      "elevation_sources": [{ "name": "Copernicus DEM GLO-30", "licence": "Copernicus licence, attribution required" }]
    }
  ]
}
```

- `type` is one of `project`, `prop_set`, `material_rules`, `material_preset`, `brush_preset`, `stamp`.
- `edition` says whether opening the item needs Pro features (for example a prop set uses custom materials).
- `elevation_sources` repeats the F128 licence notes of any imported elevation data inside a project, so a library
  can show them before download.
- Unknown keys are kept and ignored; a newer `version` is refused with a clear message.

## Reading a pack (Terrain Studio)

1. Check magic, version, lengths, entry names and the CRC; refuse the whole pack on any error.
2. Show the manifest: name, author, licence (with attribution text), each item and its thumbnail (from `.astshare`).
3. The user picks items to import. Each item goes through its existing checked loader (`share::decode_share`,
   `PropSet::from_json`, rule-set and preset loaders), which already validate every value and refuse bad files.
4. Verify each item's `sha256` before loading it.
5. Nothing is installed silently: projects open untitled, prop sets and rules are added as undoable edits, stamps
   and presets are copied into the user's library folder only when the user confirms.

## Safety

- No scripts, plugins or executable content are allowed in packs; the loaders only accept the listed data formats.
- Roblox asset ids inside prop sets and material presets are data only; Terrain Studio never downloads or uploads
  assets, and the Roblox plugins only reference ids the user has rights to use.
- Size limits on every field and file guard against hostile or broken packs.
- A hosted catalogue, if built, would serve files over HTTPS, list the sha256 of each pack, and never receive
  project data unless the user explicitly chooses to publish.

## Open questions for the owner

- Whether a hosted catalogue should exist at all, who moderates it, and on which domain.
- Which licences to allow or recommend (for example CC-BY-4.0 and CC0 only).
- Whether Pro-only items may be shared with Free users (they would open, but Pro features stay locked).
