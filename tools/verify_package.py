"""Independent reader for Worldforger world packages (.wfgworld, container 1, schema 1.0 to 1.2).

Checks the header, manifest CRC-32, payload bounds / overlap / exact file end, payload CRC-32s and
terrain payload sizes. For schema 1.1 it also checks:
  * the optional `terrain.height_base` payload (same size as `terrain.height`, present iff splines exist),
  * every component's `fingerprint` (CRC-32, 8 lowercase hex, of the component's compact JSON with the
    `fingerprint` key removed and keys sorted - recomputed here with Python's json module),
  * every spline component's `params.spline` block against the schema (kind and component type pairing,
    uuid and `spline:<uuid>` id, point and spline limits, finite coordinates within 1e6, closed rivers,
    width/falloff/profile/mode/material values),
  * `project.revision_parent` (null for revision 1, otherwise export_revision - 1).
For schema 1.2 also: terrain axes <= 4096 each, unique payload and component ids, raster payloads
(`terrain.materials_base`, `water.bodies`, `mask.*`) at the terrain dims, `terrain.materials_base`
present iff `terrain.height_base` is, 1.2 spline fields (mode, tangent, depth, height, shoulder/bank,
edge material, display_name, ownership) and the minimum-version rule, `water.stream`, `water.level`
coverage, `water.lake` (index 1-254, values in `water.bodies`), `water.waterfall`,
`object.placement` (uuid id, YXZ `rotation_deg`, digit-string asset ids, file name only) and
`roblox.terrain_settings`. Unknown components with `required: true` fail the package.
With a second argument (little-endian f32 row-major composite, as written by the self-test) it also
compares the height payload bit for bit.

Usage: python -I tools/verify_package.py world.wfgworld [composite.f32]
"""
import json
import math
import re
import struct
import sys
import zlib

# kind -> (component type, 1.1-compatible version, version with 1.2 geometry)
SPLINE_TYPES = {
    "road": ("path.road", 2, 3),
    "path": ("path.trail", 1, 2),
    "river": ("water.river", 2, 3),
    "stream": ("water.stream", 1, 1),
    "ridge": ("terrain.ridge", 1, 2),
    "valley": ("terrain.valley", 1, 2),
    "custom": ("terrain.modifier", 1, 2),
}
KNOWN_TYPES = {"water.level": 1, "water.lake": 1, "water.waterfall": 1, "geometry.mesh": 1, "object.placement": 1,
               "terrain.material_rules": 1, "roblox.terrain_settings": 1, "vegetation.scatter": 1}
for _k, (_t, _v1, _v2) in SPLINE_TYPES.items():
    KNOWN_TYPES[_t] = _v2 + 1 if _k in ("road", "path") else _v2  # banked road/path (section 5.5a)
MAX_BANK_PCT = 30
ASSET_ID = re.compile(r"^[1-9][0-9]{0,15}$")
ROBLOX_MATERIALS = None  # taken from the package's own palette


def fail(msg):
    sys.exit("FAIL: " + msg)


def canonical(v):
    """Compact JSON with sorted keys, like serde_json (BTreeMap order, no whitespace, raw UTF-8)."""
    return json.dumps(v, sort_keys=True, separators=(",", ":"), ensure_ascii=False)


def fingerprint(component):
    c = {k: v for k, v in component.items() if k != "fingerprint"}
    return "%08x" % (zlib.crc32(canonical(c).encode("utf-8")) & 0xFFFFFFFF)


def finite(v, limit=1e6):
    return isinstance(v, (int, float)) and not isinstance(v, bool) and math.isfinite(v) and abs(v) <= limit


def check_spline(c, palette, minor):
    sp = c.get("params", {}).get("spline")
    if not isinstance(sp, dict):
        fail("%s: missing params.spline" % c["id"])
    kind = sp.get("kind")
    settings = sp.get("settings") or {}
    bank = settings.get("bank_pct", 0) or 0
    if not (finite(bank, MAX_BANK_PCT) and bank >= 0):
        fail("%s: settings.bank_pct must be 0-%d" % (c["id"], MAX_BANK_PCT))
    banked = kind in ("road", "path") and bank > 0 and (settings.get("min_radius", 40) or 0) > 0
    if kind not in SPLINE_TYPES or SPLINE_TYPES[kind][0] != c["type"] or (minor < 2 and c["version"] != SPLINE_TYPES[kind][1]):
        fail("%s: kind %r does not match %s v%s" % (c["id"], kind, c["type"], c["version"]))
    # Banking (section 5.5a) is written one version above 1.2 geometry; nothing else may use that version.
    if (banked and c["version"] != SPLINE_TYPES[kind][2] + 1) or (not banked and c["version"] not in SPLINE_TYPES[kind][1:3]):
        fail("%s: %s v%s does not match its banking (bank_pct %r)" % (c["id"], c["type"], c["version"], bank))
    if c["id"] != "spline:" + str(sp["uuid"]) or not sp["uuid"] or len(sp["uuid"]) > 64:
        fail("%s: id does not match uuid %r" % (c["id"], sp.get("uuid")))
    if c["required"] is not False or c["import"] not in ("bake_into_terrain", "metadata_only"):
        fail("%s: required / import" % c["id"])
    pts = sp["points"]
    if len(pts) > 4096:
        fail("%s: %d points (limit 4096)" % (c["id"], len(pts)))
    for p in pts:
        for k in ("x", "z", "y"):
            if not finite(p[k]):
                fail("%s: bad %s %r" % (c["id"], k, p[k]))
        if "world_y" in p and not finite(p["world_y"]):
            fail("%s: bad world_y" % c["id"])
        if p.get("width") is not None and not (finite(p["width"], 4096) and p["width"] >= 0):
            fail("%s: bad point width" % c["id"])
        for h in ("handle_in", "handle_out"):
            if p.get(h) is not None and not all(finite(p[h][a]) for a in "xyz"):
                fail("%s: bad %s" % (c["id"], h))
        for k in ("depth", "height"):
            if p.get(k) is not None and not (finite(p[k], 1000) and p[k] >= 0):
                fail("%s: bad point %s" % (c["id"], k))
        if p.get("mode", "smooth") not in ("smooth", "linear", "corner") or p.get("tangent", "auto") not in ("auto", "manual"):
            fail("%s: bad point mode / tangent" % c["id"])
    if minor >= 2:
        edge = sp.get("bank" if kind in ("river", "stream") else "shoulder", 0) or 0
        if not (finite(edge, 4096) and edge >= 0):
            fail("%s: shoulder / bank" % c["id"])
        if sp.get("edge_material") is not None and sp["edge_material"] not in palette:
            fail("%s: edge_material" % c["id"])
        if sp.get("display_name") != c["name"] or len(c["name"]) > 80:
            fail("%s: display_name must equal the component name (<= 80 chars)" % c["id"])
        own = sp.get("ownership")
        if own is not None and own.get("owner") not in ("package", "local"):
            fail("%s: ownership" % c["id"])
        # Minimum-version rule (schema section 3): 1.2 geometry -> the bumped version.
        uses12 = (kind in ("road", "path", "river", "stream") and edge > 0) or any(
            p.get("mode", "smooth") != "smooth" or (p.get("tangent") == "manual" and (p.get("handle_in") is None or p.get("handle_out") is None))
            or p.get("depth") is not None or p.get("height") is not None for p in pts)
        if uses12 and not banked and c["version"] != SPLINE_TYPES[kind][2]:
            fail("%s: uses 1.2 geometry but is written at v%s" % (c["id"], c["version"]))
    if kind in ("river", "stream") and sp["closed"]:
        fail("%s: rivers and streams are never closed" % c["id"])
    if not isinstance(sp["closed"], bool) or not isinstance(sp["enabled"], bool):
        fail("%s: closed / enabled" % c["id"])
    if not (finite(sp["width"], 4096) and sp["width"] > 0 and finite(sp["falloff"], 4096) and sp["falloff"] >= 0):
        fail("%s: width / falloff" % c["id"])
    if not (finite(sp["depth"], 1000) and sp["depth"] >= 0 and finite(sp["height"], 1000) and sp["height"] >= 0):
        fail("%s: depth / height" % c["id"])
    if sp["profile"] not in ("smooth", "linear") or sp["curve"] != "catmull-rom":
        fail("%s: profile / curve" % c["id"])
    if sp["material"] is not None and sp["material"] not in palette:
        fail("%s: material %r is not a Roblox terrain material in the palette" % (c["id"], sp["material"]))
    st = sp["settings"]
    if st["mode"] not in ("raise", "lower", "flatten") or not finite(st["max_grade_pct"]) or not finite(st["min_radius"]):
        fail("%s: settings" % c["id"])
    if not isinstance(sp["metadata"], dict):
        fail("%s: metadata" % c["id"])
    return kind


data = open(sys.argv[1], "rb").read()
assert data[:8] == b"WFGWORLD", "magic"
version, header, mlen, mcrc, flags = struct.unpack_from("<IIQII", data, 8)
assert (version, header) == (1, 32), (version, header)
assert 32 + mlen <= len(data), "manifest truncated"
manifest_bytes = data[32:32 + mlen]
assert zlib.crc32(manifest_bytes) == mcrc, "manifest CRC"
m = json.loads(manifest_bytes)


def depth(v):
    """Nesting depth without recursion (readers reject deeper than 128, like serde_json)."""
    best, stack = 0, [(v, 1)]
    while stack:
        x, d = stack.pop()
        best = max(best, d)
        if isinstance(x, dict):
            stack.extend((y, d + 1) for y in x.values())
        elif isinstance(x, list):
            stack.extend((y, d + 1) for y in x)
    return best


if depth(m) > 128:
    fail("manifest JSON nests deeper than 128 levels")
assert m["format"] == "worldforger-world-package" and m["schema"][0] == 1, (m["format"], m["schema"])
minor = m["schema"][1]
assert minor in (0, 1, 2), "unsupported schema minor %s" % minor
w = m["world"]
cols, rows = w["samples"]
if not (2 <= cols <= 4096 and 2 <= rows <= 4096):
    fail("terrain %d x %d: each axis must be 2..4096" % (cols, rows))
pids = [p["id"] for p in m["payloads"]]
if len(set(pids)) != len(pids):
    fail("duplicate payload ids")
base, area = 32 + mlen, len(data) - 32 - mlen
ranges = []
for p in m["payloads"]:
    assert 0 <= p["offset"] and p["offset"] + p["length"] <= area, p["id"]
    blob = data[base + p["offset"]: base + p["offset"] + p["length"]]
    assert zlib.crc32(blob) == p["crc32"], "payload CRC " + p["id"]
    ranges.append((p["offset"], p["offset"] + p["length"]))
ranges.sort()
assert all(a[1] <= b[0] for a, b in zip(ranges, ranges[1:])), "overlap"
assert ranges[-1][1] == area, "trailing data"
pay = {p["id"]: p for p in m["payloads"]}
h, mat = pay["terrain.height"], pay["terrain.materials"]
assert h["length"] == cols * rows * 4 and mat["length"] == cols * rows, "terrain payload sizes"
heights = data[base + h["offset"]: base + h["offset"] + h["length"]]
mats = data[base + mat["offset"]: base + mat["offset"] + mat["length"]]
palette = mat["extra"]["palette"]
assert max(mats) < len(palette), "material index outside palette"
vals = struct.unpack("<%df" % (cols * rows), heights)
lo, hi = min(vals), max(vals)
assert abs(lo - w["elevation_range"][0]) < 1e-3 and abs(hi - w["elevation_range"][1]) < 1e-3, (lo, hi, w["elevation_range"])

kinds = []
base_note = ""
water_note = ""
for c in m["components"]:
    t, v = c.get("type"), c.get("version")
    if c.get("required", True) and not (t in KNOWN_TYPES and 1 <= v <= KNOWN_TYPES[t]):
        fail("unknown required component %s (%s v%s) blocks the import" % (c.get("id"), t, v))
if minor >= 1:
    comps = m["components"]
    for c in comps:
        fp = c.get("fingerprint")
        if not (isinstance(fp, str) and re.fullmatch(r"[0-9a-f]{8}", fp)):
            fail("%s: fingerprint %r is not 8 lowercase hex characters" % (c["id"], fp))
        if fp != fingerprint(c):
            fail("%s: fingerprint %s does not match the recomputed %s" % (c["id"], fp, fingerprint(c)))
    spl = [c for c in comps if c["id"].startswith("spline:")]
    if len(spl) > 2048:
        fail("%d splines (limit 2048)" % len(spl))
    ids = [c["id"] for c in comps]
    if len(set(ids)) != len(ids):
        fail("duplicate component ids")
    kinds = [check_spline(c, palette, minor) for c in spl]
    hb = pay.get("terrain.height_base")
    if spl and hb is None:
        fail("splines exist but terrain.height_base is missing")
    if not spl and hb is not None:
        fail("terrain.height_base without splines")
    if hb is not None:
        assert hb["length"] == cols * rows * 4 and hb["dims"] == h["dims"] and hb["kind"] == h["kind"] and hb["required"] is False, "height_base shape"
        hbv = struct.unpack("<%df" % (cols * rows), data[base + hb["offset"]: base + hb["offset"] + hb["length"]])
        diff = sum(1 for a, b in zip(vals, hbv) if a != b)
        if not any(c["params"]["spline"]["enabled"] for c in spl) and diff:
            fail("height_base differs from height with no enabled spline")
        base_note = "; height_base differs from height at %d samples" % diff
    mb = pay.get("terrain.materials_base")
    gen = m.get("generator", {})
    ours = gen.get("name") == "Astraeus Terrain Studio" and tuple(int(x) for x in str(gen.get("version", "0")).split(".")[:2]) >= (0, 5)
    if mb is not None and hb is None:
        fail("terrain.materials_base without terrain.height_base")
    if minor >= 2 and ours and mb is None and hb is not None:
        fail("terrain.materials_base must be written whenever terrain.height_base is (Terrain Studio 0.5+)")
if minor >= 2:
    for p in m["payloads"]:
        if p["id"] in ("terrain.materials_base", "water.bodies") or p["id"].startswith("mask."):
            if p["dims"] != [cols, rows] or p["length"] != cols * rows:
                fail("%s: raster dims %s do not match the terrain" % (p["id"], p["dims"]))
    comps = m["components"]
    def blob(pid):
        e = pay[pid]
        return data[base + e["offset"]: base + e["offset"] + e["length"]]
    bodies = blob("water.bodies") if "water.bodies" in pay else None
    if sum(1 for c in comps if c["type"] == "vegetation.scatter") > 64:
        fail("more than 64 vegetation layers")
    if sum(1 for c in comps if c["type"] in ("object.placement", "geometry.mesh")) > 20000:
        fail("more than 20000 objects")
    lakes = [c for c in comps if c["type"] == "water.lake"]
    if len(lakes) > 254:
        fail("more than 254 lakes")
    seen = set()
    for c in lakes:
        q = c["params"]
        if c["id"] != "lake:" + q["uuid"] or not (1 <= q["index"] <= 254) or q["index"] in seen or not finite(q["surface_elevation"]):
            fail("%s: lake id / index / surface" % c["id"])
        seen.add(q["index"])
        if bodies is None or q["index"] not in bodies:
            fail("%s: lake index %d has no samples in water.bodies" % (c["id"], q["index"]))
        sh = q["shoreline"]
        if not (0 <= sh["width"] <= 64 and 0 <= sh["above"] <= 64):
            fail("%s: shoreline" % c["id"])
    if bodies is not None:
        stray = set(bodies) - seen - {0, 255}
        if stray:
            fail("water.bodies holds lake indices without a component: %s" % sorted(stray))
    for c in comps:
        if c["type"] == "water.level":
            cov = c["params"].get("coverage", "footprint")
            if cov not in ("footprint", "mask") or (cov == "mask" and bodies is None):
                fail("water.level coverage %r" % cov)
            water_note = "; ocean %s, %d lake(s), %d ocean samples" % (cov, len(lakes), bodies.count(255) if bodies else 0)
        elif c["type"] == "water.waterfall":
            if c["import"] != "metadata_only" or not all(finite(x) for x in c["params"]["position"]):
                fail("%s: waterfall" % c["id"])
        elif c["type"] == "object.placement":
            q, t = c["params"], c["transform"]
            if c["id"] != "object:" + q["uuid"] or len(q["layer"]) > 64 or len(q.get("tags", [])) > 16:
                fail("%s: object id / layer / tags" % c["id"])
            if "rotation_deg" not in t or not all(finite(x) for k in ("position", "rotation_deg", "scale") for x in t[k]):
                fail("%s: transform (position, rotation_deg YXZ, scale)" % c["id"])
            for a in c["assets"]:
                if a.get("roblox_asset_id") is not None and not ASSET_ID.match(a["roblox_asset_id"]):
                    fail("%s: asset id %r" % (c["id"], a["roblox_asset_id"]))
                fn = a.get("file_name")
                if fn is not None and (len(fn) > 255 or re.search(r"[/\\:]", fn) or fn.startswith("..")):
                    fail("%s: file_name must be a file name only" % c["id"])
            if (c["status"] == "native") != any(a.get("roblox_asset_id") for a in c["assets"]):
                fail("%s: status native iff an asset id exists" % c["id"])
        elif c["type"] == "vegetation.scatter":
            if c["params"].get("cell_size") != 64:
                fail("%s: cell_size %r; must be 64 (section 10.1)" % (c["id"], c["params"].get("cell_size")))
        elif c["type"] == "roblox.terrain_settings":
            q = c["params"]
            if not (len(q["water"]["color"]) == 3 and isinstance(q["grass"]["decoration"], bool)):
                fail("roblox.terrain_settings shape")
    rev, parent = m["project"]["export_revision"], m["project"].get("revision_parent", "missing")
    if parent == "missing" or parent != (rev - 1 if rev > 1 else None):
        fail("revision_parent %r for export_revision %r" % (parent, rev))

print("package OK: %d bytes, schema %d.%d, %d x %d samples at %s studs, origin %s, elevation %.3f..%.3f, %d payloads, %d components (%s)%s" % (
    len(data), m["schema"][0], minor, cols, rows, w["sample_spacing"], w["origin"], lo, hi, len(m["payloads"]), len(m["components"]),
    ", ".join(sorted({c["type"] for c in m["components"]})), base_note + water_note))
if minor >= 1:
    print("fingerprints recomputed for %d components; %d spline blocks valid (%s)" % (len(m["components"]), len(kinds), ", ".join(kinds)))
print("project %s revision %s (parent %s); report: %s" % (m["project"]["id"], m["project"]["export_revision"], m["project"].get("revision_parent"),
    {k: len(v) for k, v in m["report"].items()}))
if len(sys.argv) > 2:
    ref = open(sys.argv[2], "rb").read()
    assert ref == heights, "height payload differs from the reference composite"
    print("height payload is bit-identical to", sys.argv[2])
