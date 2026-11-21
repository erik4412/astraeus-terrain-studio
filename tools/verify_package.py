"""Independent reader for Worldforger world packages (.wfgworld, container 1, schema 1.x).

Checks the header, manifest CRC-32, payload bounds / overlap / exact file end, payload
CRC-32s and terrain payload sizes. With a second argument (little-endian f32 row-major
composite, as written by the self-test) it also compares the height payload bit for bit.

Usage: python -I tools/verify_package.py world.wfgworld [composite.f32]
"""
import json
import struct
import sys
import zlib

data = open(sys.argv[1], "rb").read()
assert data[:8] == b"WFGWORLD", "magic"
version, header, mlen, mcrc, flags = struct.unpack_from("<IIQII", data, 8)
assert (version, header) == (1, 32), (version, header)
assert 32 + mlen <= len(data), "manifest truncated"
manifest_bytes = data[32:32 + mlen]
assert zlib.crc32(manifest_bytes) == mcrc, "manifest CRC"
m = json.loads(manifest_bytes)
assert m["format"] == "worldforger-world-package" and m["schema"][0] == 1, (m["format"], m["schema"])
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
print("package OK: %d bytes, %d x %d samples at %s studs, origin %s, elevation %.3f..%.3f, %d payloads, %d components (%s)" % (
    len(data), cols, rows, w["sample_spacing"], w["origin"], lo, hi, len(m["payloads"]), len(m["components"]),
    ", ".join(sorted({c["type"] for c in m["components"]}))))
print("project %s revision %s; report: %s" % (m["project"]["id"], m["project"]["export_revision"],
    {k: len(v) for k, v in m["report"].items()}))
if len(sys.argv) > 2:
    ref = open(sys.argv[2], "rb").read()
    assert ref == heights, "height payload differs from the reference composite"
    print("height payload is bit-identical to", sys.argv[2])
