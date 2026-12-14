# Help

Documentation for the Astraeus tools, written for the website and the in-app Help tab.

| Guide | For |
|---|---|
| [Astraeus Terrain Studio](terrain-studio.md) | The Windows terrain editor: shaping, painting, roads and rivers, water, plants, objects, export. |
| [World Forger](world-forger.md) | The Roblox Studio plugin: generating terrain, plants, connections, and importing Terrain Studio worlds. |

## How the tools fit together

```
Astraeus Terrain Studio  ──.astlink──▶  Astraeus Link plugin (free, terrain)
        │
        ├──.wfgworld──▶  World Forger plugin / Astraeus Importer (Pro, everything, re-importable)
        │
        └──heightmap + colormap PNG──▶  Studio Terrain Editor › Import
```

- **Just the terrain?** Export a Link package and import it with the free Astraeus Link plugin.
- **Water, roads, plants and objects too, and you'll keep editing?** Export a Worldforger package and import it on
  World Forger's **Import** page. Re-import later; your Studio edits are kept unless you choose otherwise.
- **No plugin?** Export standard files and use Studio's Terrain Editor import with the Size and Position from
  `_IMPORT.txt`.
- **Generating directly in Studio?** Use World Forger on its own.
