"""Independent reader for Worldforger world packages (.wfgworld, container 1, schema 1.0 and 1.1).

Checks the header, manifest CRC-32, payload bounds / overlap / exact file end, payload CRC-32s and
terrain payload sizes. For schema 1.1 it also checks:
  * the optional `terrain.height_base` payload (same size as `terrain.height`, present iff splines exist),
  * every component's `fingerprint` (CRC-32, 8 lowercase hex, of the component's compact JSON with the
    `fingerprint` key removed and keys sorted - recomputed here with Python's json module),
  * every spline component's `params.spline` block against the schema (kind and component type pairing,
    uuid and `spline:<uuid>` id, point and spline limits, finite coordinates within 1e6, closed rivers,
    width/falloff/profile/mode/material values),
  * `project.revision_parent` (null for revision 1, otherwise export_revision - 1).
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

SPLINE_TYPES = {
    "road": ("path.road", 2),
    "path": ("path.trail", 1),
    "river": ("water.river", 2),
    "ridge": ("terrain.ridge", 1),
    "valley": ("terrain.valley", 1),
    "custom": ("terrain.modifier", 1),
}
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


def check_spline(c, palette):
    sp = c.get("params", {}).get("spline")
    if not isinstance(sp, dict):
        fail("%s: missing params.spline" % c["id"])
    kind = sp.get("kind")
    if kind not in SPLINE_TYPES or SPLINE_TYPES[kind] != (c["type"], c["version"]):
        fail("%s: kind %r does not match %s v%s" % (c["id"], kind, c["type"], c["version"]))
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
    if kind == "river" and sp["closed"]:
        fail("%s: rivers are never closed" % c["id"])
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
assert m["format"] == "worldforger-world-package" and m["schema"][0] == 1, (m["format"], m["schema"])
minor = m["schema"][1]
assert minor in (0, 1), "unsupported schema minor %s" % minor
w = m["world"]
cols, rows = w["samples"]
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
    kinds = [check_spline(c, palette) for c in spl]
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
    rev, parent = m["project"]["export_revision"], m["project"].get("revision_parent", "missing")
    if parent == "missing" or parent != (rev - 1 if rev > 1 else None):
        fail("revision_parent %r for export_revision %r" % (parent, rev))

print("package OK: %d bytes, schema %d.%d, %d x %d samples at %s studs, origin %s, elevation %.3f..%.3f, %d payloads, %d components (%s)%s" % (
    len(data), m["schema"][0], minor, cols, rows, w["sample_spacing"], w["origin"], lo, hi, len(m["payloads"]), len(m["components"]),
    ", ".join(sorted({c["type"] for c in m["components"]})), base_note))
if minor >= 1:
    print("fingerprints recomputed for %d components; %d spline blocks valid (%s)" % (len(m["components"]), len(kinds), ", ".join(kinds)))
print("project %s revision %s (parent %s); report: %s" % (m["project"]["id"], m["project"]["export_revision"], m["project"].get("revision_parent"),
    {k: len(v) for k, v in m["report"].items()}))
if len(sys.argv) > 2:
    ref = open(sys.argv[2], "rb").read()
    assert ref == heights, "height payload differs from the reference composite"
    print("height payload is bit-identical to", sys.argv[2])
