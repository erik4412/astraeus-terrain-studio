"""Independent heightmap fixtures for the importer, written with Pillow / NumPy and a
hand-written OpenEXR encoder (no Astraeus code involved).

Every fixture is 64 x 48 with distinct corners and a known value at chosen pixels:
f(i, j) = 0.1 + 0.25 * i / 63 + 0.5 * j / 47 (row 0 = image top). Stored values per
format are listed in expected.json, which the Rust test
crates/astraeus-project/tests/independent_fixtures.rs checks against the decoders.

Usage: python -I tools/make_import_fixtures.py tests/fixtures/heightmaps
"""
import json
import struct
import sys
from pathlib import Path

import numpy as np
from PIL import Image

W, H = 64, 48
POINTS = [(0, 0), (W - 1, 0), (0, H - 1), (W - 1, H - 1), (32, 24), (10, 37)]

out = Path(sys.argv[1])
out.mkdir(parents=True, exist_ok=True)
j, i = np.mgrid[0:H, 0:W]
f = 0.1 + 0.25 * i / (W - 1) + 0.5 * j / (H - 1)
u8 = np.round(f * 255).astype(np.uint8)
u16 = np.round(f * 65535).astype(np.uint16)
f32 = (f * 1000 - 200).astype(np.float32)
i32 = np.round(f * 1e6 - 2e5).astype(np.int32)
expected = []


def add(name, arr, tol=0.0, raw=None, invalid=0, lossy=False):
    expected.append({
        "file": name,
        "width": W,
        "height": H,
        "tolerance": tol,
        "raw": raw,
        "invalid": invalid,
        "lossy": lossy,
        "points": [[x, y, float(arr[y, x])] for x, y in POINTS],
    })


Image.fromarray(u8, "L").save(out / "png_u8.png"); add("png_u8.png", u8)
Image.fromarray(u16).save(out / "png_u16.png"); add("png_u16.png", u16)
Image.fromarray(u16).save(out / "tiff_u16.tif"); add("tiff_u16.tif", u16)
Image.fromarray(f32, "F").save(out / "tiff_f32.tif"); add("tiff_f32.tif", f32)
Image.fromarray(i32, "I").save(out / "tiff_i32.tif"); add("tiff_i32.tif", i32)
nan = f32.copy(); nan[5, 7] = np.nan
Image.fromarray(nan, "F").save(out / "tiff_f32_nan.tif"); add("tiff_f32_nan.tif", nan, invalid=1)
Image.fromarray(u8, "L").save(out / "pgm_u8.pgm"); add("pgm_u8.pgm", u8)
Image.fromarray(u16).save(out / "pgm_u16.pgm"); add("pgm_u16.pgm", u16)
Image.fromarray(u8, "L").save(out / "bmp_u8.bmp"); add("bmp_u8.bmp", u8)
Image.fromarray(u8, "L").save(out / "jpeg_u8.jpg", quality=95); add("jpeg_u8.jpg", u8, tol=3.0, lossy=True)
# RGB PNG with the height in all three channels (grayscale content, RGB storage).
Image.fromarray(np.dstack([u8, u8, u8]), "RGB").save(out / "png_rgb_u8.png"); add("png_rgb_u8.png", u8)

# RAW variants.
(out / "raw_u16_le.r16").write_bytes(u16.astype("<u2").tobytes())
add("raw_u16_le.r16", u16, raw={"sample": "u16", "big_endian": False, "header_offset": 0, "bottom_up": False})
(out / "raw_u16_be_hdr128.raw").write_bytes(b"\xAB" * 128 + u16.astype(">u2").tobytes())
add("raw_u16_be_hdr128.raw", u16, raw={"sample": "u16", "big_endian": True, "header_offset": 128, "bottom_up": False})
(out / "raw_f32_le_bottomup.r32").write_bytes(f32[::-1].astype("<f4").tobytes())
add("raw_f32_le_bottomup.r32", f32, raw={"sample": "f32", "big_endian": False, "header_offset": 0, "bottom_up": True})
(out / "raw_truncated.r16").write_bytes(u16.astype("<u2").tobytes()[:-3])


def exr(path, data, half):
    """Single-channel 'Y' scanline OpenEXR, no compression."""
    def attr(name, typ, value):
        return name.encode() + b"\0" + typ.encode() + b"\0" + struct.pack("<i", len(value)) + value
    chlist = b"Y\0" + struct.pack("<iB3xii", 1 if half else 2, 0, 1, 1) + b"\0"
    box = struct.pack("<iiii", 0, 0, W - 1, H - 1)
    header = (b"\x76\x2f\x31\x01" + struct.pack("<I", 2)
              + attr("channels", "chlist", chlist)
              + attr("compression", "compression", b"\0")
              + attr("dataWindow", "box2i", box)
              + attr("displayWindow", "box2i", box)
              + attr("lineOrder", "lineOrder", b"\0")
              + attr("pixelAspectRatio", "float", struct.pack("<f", 1.0))
              + attr("screenWindowCenter", "v2f", struct.pack("<ff", 0, 0))
              + attr("screenWindowWidth", "float", struct.pack("<f", 1.0))
              + b"\0")
    rows = [(data[y].astype("<f2" if half else "<f4")).tobytes() for y in range(H)]
    start = len(header) + 8 * H
    offsets, blocks, pos = [], [], start
    for y, r in enumerate(rows):
        b = struct.pack("<ii", y, len(r)) + r
        offsets.append(pos); blocks.append(b); pos += len(b)
    path.write_bytes(header + b"".join(struct.pack("<Q", o) for o in offsets) + b"".join(blocks))


exr(out / "exr_f32.exr", f32, half=False); add("exr_f32.exr", f32)
h16 = f32.astype(np.float16)
exr(out / "exr_f16.exr", h16, half=True); add("exr_f16.exr", h16.astype(np.float32))

(out / "expected.json").write_text(json.dumps({"generator": "tools/make_import_fixtures.py (Pillow %s, NumPy %s)" % (Image.__version__, np.__version__), "fixtures": expected}, indent=1))
print("wrote", len(expected), "fixtures to", out)
