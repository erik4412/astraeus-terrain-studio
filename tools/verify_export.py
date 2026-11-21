"""Independent check of Astraeus exports and project files (does not use the Rust code).

Usage: python -I tools/verify_export.py <self-test dir>
Decodes the PNGs with Pillow, parses the .astraeus container by hand, and checks
dimensions, bit depth, orientation (fixture corners) and every elevation.
"""
import json, struct, sys, zlib
from pathlib import Path
from PIL import Image
import numpy as np

d = Path(sys.argv[1])
ok = True
def check(name, cond, detail=""):
    global ok
    ok &= bool(cond)
    print(("PASS " if cond else "FAIL ") + name + (f" — {detail}" if detail else ""))

def load_png(p):
    im = Image.open(p)
    return im, np.array(im, dtype=np.uint32)

# 1. Fixture: known corners 10 / 40 / 80 / 160 studs, range 0..200.
im, px = load_png(d / "fixture.png")
meta = json.loads((d / "fixture.png.json").read_text())
ihdr = (d / "fixture.png").read_bytes()[16:29]
check("fixture PNG IHDR: bit depth 16, colour type 0 (grayscale)", ihdr[8] == 16 and ihdr[9] == 0, f"depth {ihdr[8]}, colour type {ihdr[9]}")
rep = json.loads((d / "report.json").read_text())["terrain"]
check(f"fixture dimensions {rep['columns']}x{rep['rows']} (width=columns, height=rows)", im.size == (rep["columns"], rep["rows"]), str(im.size))
enc = lambda h: round(min(max((h - 0.0) / 200.0, 0), 1) * 65535)
corners = {"top-left (minX,minZ)": (px[0, 0], 10), "top-right (maxX,minZ)": (px[0, -1], 40),
           "bottom-left (minX,maxZ)": (px[-1, 0], 80), "bottom-right (maxX,maxZ)": (px[-1, -1], 160)}
for k, (v, h) in corners.items():
    check(f"fixture corner {k} = {h} studs", v == enc(h), f"pixel {v}, expected {enc(h)}")
check("sidecar states row/column order and range", meta["elevation"]["min_height_studs"] == 0 and meta["elevation"]["max_height_studs"] == 200
      and "min Z" in meta["image"]["row_order"] and meta["roblox"]["status"].startswith("UNVERIFIED"))

# 2. Parse the project container independently.
raw = (d / "sculpted.astraeus").read_bytes()
assert raw[:16] == b"ASTRAEUS-PROJECT"
ver, mlen = struct.unpack_from("<II", raw, 16)
man = raw[24:24 + mlen]
check("manifest CRC", zlib.crc32(man) == struct.unpack_from("<I", raw, 24 + mlen)[0])
m = json.loads(man)["terrain"]
r = raw[28 + mlen:]
check("raster CRC and length", zlib.crc32(r) == m["raster"]["crc32"] and len(r) == m["columns"] * m["rows"] * 4)
h = np.frombuffer(r, dtype="<f4").reshape(m["rows"], m["columns"]).astype(np.float64)
check("heights finite", np.isfinite(h).all())

# 3. Sculpted export matches the project heights within half a quantization step.
im, px = load_png(d / "sculpted.png")
meta = json.loads((d / "sculpted.png.json").read_text())
lo, hi = meta["elevation"]["min_height_studs"], meta["elevation"]["max_height_studs"]
check("sculpted PNG dimensions match raster", im.size == (m["columns"], m["rows"]), str(im.size))
decoded = lo + px / 65535.0 * (hi - lo)
err = np.abs(decoded - np.clip(h, lo, hi)).max()
step = (hi - lo) / 65535
check("every sculpted elevation decodes within half a step", err <= step * 0.5 + 1e-6 * max(1, abs(hi)), f"max error {err:.6g} studs, step {step:.6g}")
check("reported clipping matches", meta["report"]["clipped_low"] == int((h < lo).sum()) and meta["report"]["clipped_high"] == int((h > hi).sum()))
print("ALL PASS" if ok else "FAILURES")
sys.exit(0 if ok else 1)
