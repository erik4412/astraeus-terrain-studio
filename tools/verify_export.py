"""Independent check of Astraeus exports and project files (no Astraeus code is used).

Usage: python -I tools/verify_export.py <self-test dir>
Decodes PNGs with Pillow/NumPy, parses the .astraeus container (v4 or v5) by hand, and
checks dimensions, bit depth, orientation (fixture corners), every elevation,
colormap colours against Roblox's documented key, and container integrity.
"""
import json, struct, sys, zlib
from pathlib import Path
from PIL import Image
import numpy as np

KEY = {  # Roblox creator-docs terrain.md colormap key
    "Asphalt": (115, 123, 107), "Basalt": (30, 30, 37), "Brick": (138, 86, 62), "Cobblestone": (132, 123, 90),
    "Concrete": (127, 102, 63), "CrackedLava": (232, 156, 74), "Glacier": (101, 176, 234), "Grass": (106, 127, 63),
    "Ground": (102, 92, 59), "Ice": (129, 194, 224), "LeafyGrass": (115, 132, 74), "Limestone": (206, 173, 148),
    "Mud": (58, 46, 36), "Pavement": (148, 148, 140), "Rock": (102, 108, 111), "Salt": (198, 189, 181),
    "Sand": (143, 126, 95), "Sandstone": (137, 90, 71), "Slate": (63, 127, 107), "Snow": (195, 199, 218),
    "WoodPlanks": (139, 109, 79), "Water": (12, 84, 92),
}
d = Path(sys.argv[1])
ok = True
def check(name, cond, detail=""):
    global ok
    ok &= bool(cond)
    print(("PASS " if cond else "FAIL ") + name + (f" - {detail}" if detail else ""))

def ihdr(p):
    b = p.read_bytes()[16:29]
    return struct.unpack(">II", b[:8]) + (b[8], b[9])

# 1. Fixture: corners 10 / 40 / 80 / 160 studs over 0..200.
w, h, depth, ctype = ihdr(d / "fixture.png")
check("fixture heightmap IHDR: 16-bit grayscale", depth == 16 and ctype == 0, f"depth {depth}, type {ctype}")
px = np.array(Image.open(d / "fixture.png"), dtype=np.uint32)
check("fixture dimensions 64x48 (columns x rows)", (w, h) == (64, 48), f"{w}x{h}")
enc = lambda v: round(min(max(v / 200.0, 0), 1) * 65535)
for name, v, e in [("top-left (minX,minZ)", px[0, 0], 10), ("top-right (maxX,minZ)", px[0, -1], 40),
                   ("bottom-left (minX,maxZ)", px[-1, 0], 80), ("bottom-right (maxX,maxZ)", px[-1, -1], 160)]:
    check(f"fixture corner {name} = {e} studs", v == enc(e), f"pixel {v}, expected {enc(e)}")
meta = json.loads((d / "fixture.png.json").read_text())
check("metadata v2 states orientation, range and verification status",
      meta["format_version"] == 2 and "min Z" in meta["image"]["row_order"] and meta["elevation"]["max_height_studs"] == 200
      and "unverified" in meta["roblox"]["status"].lower())

# 2. Demo heightmap vs the editor's composite.
meta = json.loads((d / "demo.png.json").read_text())
w, h, depth, ctype = ihdr(d / "demo.png")
check("demo heightmap IHDR: 16-bit grayscale", depth == 16 and ctype == 0)
comp = np.fromfile(d / "composite.f32", dtype="<f4").reshape(h, w).astype(np.float64)
lo, hi = meta["elevation"]["min_height_studs"], meta["elevation"]["max_height_studs"]
px = np.array(Image.open(d / "demo.png"), dtype=np.uint32)
dec = lo + px / 65535.0 * (hi - lo)
err = np.abs(dec - np.clip(comp, lo, hi)).max()
step = (hi - lo) / 65535
check("every demo elevation decodes within half a quantization step", err <= step * 0.5 + 1e-6 * max(1, abs(hi)), f"max error {err:.6g}, step {step:.6g}")
check("reported clipping matches", meta["report"]["clipped_low"] == int((comp < lo).sum()) and meta["report"]["clipped_high"] == int((comp > hi).sum()))

# 3. Colormap: same size, RGB8, only documented key colours.
cw, ch, cdepth, cctype = ihdr(d / "demo_colormap.png")
check("colormap IHDR: 8-bit RGB, same size as heightmap", (cw, ch) == (w, h) and cdepth == 8 and cctype == 2, f"{cw}x{ch} depth {cdepth} type {cctype}")
cm = np.array(Image.open(d / "demo_colormap.png").convert("RGB")).reshape(-1, 3)
colours = {tuple(int(x) for x in c) for c in np.unique(cm, axis=0)}
rev = {v: k for k, v in KEY.items()}
check("colormap uses only Roblox key colours (hard edges)", colours <= set(KEY.values()), ", ".join(sorted(rev.get(c, str(c)) for c in colours)))
counts = {rev[c]: int((cm == np.array(c)).all(axis=1).sum()) for c in colours if c in rev}
reported = dict((k, v) for k, v in meta["report"]["materials"])
check("colormap material counts match the report", counts == reported, str(counts))
txt = (d / "demo_IMPORT.txt").read_text()
check("import instructions give Position, Size and caveats", "Position" in txt and "Size" in txt and "Not yet verified" in txt)

# 4. Project container v2 integrity.
raw = (d / "demo.astraeus").read_bytes()
pver = struct.unpack_from("<I", raw, 16)[0]
check("project magic and version 4 or 5", raw[:16] == b"ASTRAEUS-PROJECT" and pver in (4, 5), f"version {pver}")
mlen = struct.unpack_from("<I", raw, 20)[0]
man = raw[24:24 + mlen]
check("manifest CRC", zlib.crc32(man) == struct.unpack_from("<I", raw, 24 + mlen)[0])
m = json.loads(man)
blob = raw[28 + mlen:]
chunks = [("base", m["base"]), ("protect", m["protect"]), ("selection", m["selection"]), ("materials", m["material_paint"])]
chunks += [(f"layer {l['name']}", l["delta"]) for l in m["layers"]] + [(f"mask {l['name']}", l["mask"]) for l in m["layers"] if l["mask"]]
chunks += [(f"vegetation mask {k}", c) for k, c in m.get("veg_masks", {}).items()]
n = m["terrain"]["columns"] * m["terrain"]["rows"]
end = 0
good = True
for name, c in chunks:
    if c.get("constant") is not None:
        continue
    size = 1 if c["kind"] == "u8" else 4
    seg = blob[c["offset"]:c["offset"] + c["length"]]
    good &= c["length"] == n * size and len(seg) == c["length"] and zlib.crc32(seg) == c["crc32"]
    end = max(end, c["offset"] + c["length"])
check("every raster chunk has the right length and CRC", good, f"{len(chunks)} rasters")
check("blob ends exactly at the last chunk", end == len(blob))
check("project keeps editable content", len(m["layers"]) >= 2 and len(m["splines"]) >= 2 and len(m["material_rules"]) == 2 and (pver < 5 or (m.get("lakes") and m.get("meshes"))),
      f"{len(m['layers'])} layers, {len(m['splines'])} splines, {len(m['material_rules'])} rules")
print("ALL PASS" if ok else "FAILURES")
sys.exit(0 if ok else 1)
