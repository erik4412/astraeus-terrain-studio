"""Independent QA fixtures for .wfgworld packages (container 1, schema 1.1), written from
docs/wfgworld-schema.md only. No Astraeus (Rust) or WorldForger (Luau) code is imported or called;
the spline geometry (schema section 5) is re-implemented here with NumPy so the expected heights are
an independent oracle for both implementations.

Writes into tests/fixtures/packages/qa/:
  qa-e2e-r1.wfgworld, qa-e2e-r2.wfgworld      end-to-end worlds (revision 1 and 2 of one project)
  qa-neg-*.wfgworld                           negative / edge fixtures, one defect each
  expectations.json                           expected outcome per fixture, check points, bounds

Usage: python -I tools/qa_make_packages.py [out_dir] [--large]
  --large also writes qa-neg-manifest-15mib-string.wfgworld (not committed: ~15 MiB).
Self-check: python -I tools/qa_make_packages.py --self-check
"""
import json
import math
import struct
import sys
import zlib
from pathlib import Path

import numpy as np

# ------------------------------------------------------------------ world definition
COLS, ROWS, SPACING = 128, 96, 4.0
ORIGIN = [-200.0, 20.0, -100.0]  # multiples of 4 in X/Z, non-zero, off-centre; origin.y is the datum
FOOT = [COLS * SPACING, ROWS * SPACING]
PROJECT_ID = "9a5e0c1d2b3f4a5b8c7d6e5f4a3b2c1d"
PALETTE = ["Grass", "Rock", "Snow", "Ground", "Asphalt", "Cobblestone", "Mud", "Sand"]  # deliberately not the writer's order
WATER = 30.0  # relative to origin.y
PEAK = (-152.0, -52.0)  # world x, z: 48 studs in from the min-X / min-Z corner
UUID = {
    "road": "11111111-1111-4111-8111-111111111111",
    "path": "22222222-2222-4222-8222-222222222222",
    "river": "33333333-3333-4333-8333-333333333333",
    "ridge": "44444444-4444-4444-8444-444444444444",
    "valley": "55555555-5555-4555-8555-555555555555",
    "custom": "66666666-6666-4666-8666-666666666666",
}
TYPES = {"road": ("path.road", 2), "path": ("path.trail", 1), "river": ("water.river", 2),
         "ridge": ("terrain.ridge", 1), "valley": ("terrain.valley", 1), "custom": ("terrain.modifier", 1)}

I, J = np.meshgrid(np.arange(COLS), np.arange(ROWS))  # shape (ROWS, COLS): row j = Z, column i = X
XW = ORIGIN[0] + (I + 0.5) * SPACING
ZW = ORIGIN[2] + (J + 0.5) * SPACING


def base_height_at(x, z):
    """Relative height before splines: slope along +Z, gentle +X tilt, tall peak near min-X/min-Z."""
    xl, zl = x - ORIGIN[0], z - ORIGIN[2]
    return 10.0 + 0.25 * zl + 0.02 * xl + 120.0 * np.exp(-((x - PEAK[0]) ** 2 + (z - PEAK[1]) ** 2) / (2 * 20.0 ** 2))


def base_materials():
    m = np.zeros((ROWS, COLS), np.uint8)  # Grass
    zl, xl = ZW - ORIGIN[2], XW - ORIGIN[0]
    m[zl >= 256] = PALETTE.index("Ground")
    m[xl >= 448] = PALETTE.index("Rock")
    m[(XW - PEAK[0]) ** 2 + (ZW - PEAK[1]) ** 2 <= 24.0 ** 2] = PALETTE.index("Snow")
    m[zl < 24] = PALETTE.index("Sand")  # shore band along min Z
    return m


# ------------------------------------------------------------------ spline geometry (schema 5.1-5.5), independent port
def catmull(p0, p1, p2, p3, t):
    return 0.5 * (2 * p1 + (-p0 + p2) * t + (2 * p0 - 5 * p1 + 4 * p2 - p3) * t * t + (-p0 + 3 * p1 - 3 * p2 + p3) * t * t * t)


def handle(p, key):
    h = p.get(key)
    if h is None:
        return None
    return (h[0], h[2]) if isinstance(h, list) else (h["x"], h["z"])


def facing(p, key):
    """5.1 facing control of point p on side key ('handle_out' / 'handle_in'): ('AUTO'|'EXPLICIT'|'LEGACY', (dx, dz))."""
    mode, tangent, h = p.get("mode", "smooth"), p.get("tangent"), handle(p, key)
    if mode == "linear":
        return "EXPLICIT", (0.0, 0.0)
    if tangent == "manual":
        return "EXPLICIT", h or (0.0, 0.0)
    if mode == "corner":
        return "EXPLICIT", (0.0, 0.0)
    if tangent is None and h is not None:  # 1.1 data
        return "LEGACY", h
    return "AUTO", None


def sample_spline(sp):
    """Polyline rows (x, z, y, width, depth, height) per 5.1-5.3. 1.1 data takes the legacy rule (identical to 1.1)."""
    pts = sp["points"]
    n = len(pts)
    closed = sp["closed"] and n >= 3 and sp["kind"] not in ("river", "stream")
    segs = n if closed else n - 1
    P = lambda k: pts[k % n] if closed else pts[min(max(k, 0), n - 1)]
    val = lambda p, key: p[key] if p.get(key) is not None else sp[key]
    out = []
    for k in range(segs):
        A, B = P(k), P(k + 1)
        chord = math.hypot(B["x"] - A["x"], B["z"] - A["z"])
        steps = min(max(math.ceil(chord / 2), 1), 4000)
        (fa, va), (fb, vb) = facing(A, "handle_out"), facing(B, "handle_in")
        if A.get("mode") == "linear" and B.get("mode") == "linear":
            seg = "line"
        elif fa != "AUTO" and fb != "AUTO":
            seg = "bezier"
        elif fa == "EXPLICIT" or fb == "EXPLICIT":  # one EXPLICIT, other AUTO: Catmull-Rom control on the AUTO side
            P0, P3 = P(k - 1), P(k + 2)
            if fa == "AUTO":
                va = ((B["x"] - P0["x"]) / 6, (B["z"] - P0["z"]) / 6)
            if fb == "AUTO":
                vb = (-(P3["x"] - A["x"]) / 6, -(P3["z"] - A["z"]) / 6)
            seg = "bezier"
        else:
            seg = "catmull"
        for s in range(0 if k == 0 else 1, steps + 1):
            t = s / steps
            u = 1 - t
            if seg == "line":
                x, z = A["x"] + (B["x"] - A["x"]) * t, A["z"] + (B["z"] - A["z"]) * t
            elif seg == "bezier":
                c1, c2 = (A["x"] + va[0], A["z"] + va[1]), (B["x"] + vb[0], B["z"] + vb[1])
                k0, k1, k2, k3 = u * u * u, 3 * u * u * t, 3 * u * t * t, t * t * t
                x = k0 * A["x"] + k1 * c1[0] + k2 * c2[0] + k3 * B["x"]
                z = k0 * A["z"] + k1 * c1[1] + k2 * c2[1] + k3 * B["z"]
            else:
                q0, q3 = P(k - 1), P(k + 2)
                x, z = catmull(q0["x"], A["x"], B["x"], q3["x"], t), catmull(q0["z"], A["z"], B["z"], q3["z"], t)
            if s == steps:
                x, z = B["x"], B["z"]  # 5.2: the last step emits B exactly
            lin = lambda key: val(A, key) + (val(B, key) - val(A, key)) * t
            out.append((x, z, A["y"] + (B["y"] - A["y"]) * t, lin("width"), lin("depth"), lin("height")))
    return np.array(out)


def nearest(poly, x, z):
    """Per sample: distance and the interpolated (y, width, depth, height) at the nearest polyline point (5.5)."""
    best_d = np.full(x.shape, np.inf)
    best = [np.zeros(x.shape) for _ in range(4)]
    for r0, r1 in zip(poly[:-1], poly[1:]):
        dx, dz = r1[0] - r0[0], r1[1] - r0[1]
        L2 = dx * dx + dz * dz
        t = np.zeros(x.shape) if L2 == 0 else np.clip(((x - r0[0]) * dx + (z - r0[1]) * dz) / L2, 0, 1)
        d = np.hypot(x - (r0[0] + t * dx), z - (r0[1] + t * dz))
        better = d < best_d  # strictly smaller: the first segment wins ties
        best_d = np.where(better, d, best_d)
        for f in range(4):
            best[f] = np.where(better, r0[2 + f] + (r1[2 + f] - r0[2 + f]) * t, best[f])
    return best_d, best


def weight(d, hw, falloff, profile, e=0.0):
    t = (d - hw - e) / max(falloff, 0.001)
    if profile == "smooth":
        tc = np.clip(t, 0, 1)
        w = 1 - tc * tc * (3 - 2 * tc)
    else:
        w = np.maximum(0, 1 - t)
    return np.where(d <= hw + e, 1.0, w)


def edge_width(sp):
    return sp.get("shoulder", 0) if sp["kind"] in ("road", "path") else sp.get("bank", 0) if sp["kind"] in ("river", "stream") else 0.0


def apply_spline(h, mats, sp):
    if not sp["enabled"]:
        return h, mats
    d, (y, wid, dp, ht) = nearest(sample_spline(sp), XW, ZW)
    hw, e = wid / 2, edge_width(sp)
    w = weight(d, hw, sp["falloff"], sp["profile"], e)
    k = sp["kind"]
    mode = sp["settings"]["mode"]
    if k in ("road", "path") or (k == "custom" and mode == "flatten"):
        h = h + (y - h) * w
    elif k in ("river", "stream"):
        target = np.where(d <= hw, y - dp * (1 - (d / np.maximum(hw, 1e-9)) ** 2), y)
        h = h + np.minimum(0, target - h) * w
    elif k == "ridge" or (k == "custom" and mode == "raise"):
        h = h + ht * w
    elif k == "valley" or (k == "custom" and mode == "lower"):
        h = h - dp * w
    if sp.get("edge_material") is not None and e > 0:
        mats = np.where((d > hw) & (d <= hw + e), np.uint8(PALETTE.index(sp["edge_material"])), mats)
    if sp["material"] is not None:
        mats = np.where(d <= hw, np.uint8(PALETTE.index(sp["material"])), mats)
    return h, mats


# ------------------------------------------------------------------ package writer
def crc(b):
    return zlib.crc32(b) & 0xFFFFFFFF


def canonical(v):
    return json.dumps(v, sort_keys=True, separators=(",", ":"), ensure_ascii=False)


def with_fingerprint(c):
    c = {k: v for k, v in c.items() if k != "fingerprint"}
    c["fingerprint"] = "%08x" % crc(canonical(c).encode("utf-8"))
    return c


def point(x, z, y, **kw):
    p = {"x": float(x), "z": float(z), "y": float(y), "world_y": float(y + ORIGIN[1]), "width": None, "handle_in": None, "handle_out": None}
    p.update(kw)
    return p


def spline(kind, name, pts, width, falloff, depth=0.0, height=0.0, material=None, profile="smooth", mode="raise", closed=False):
    return {"uuid": UUID[kind], "kind": kind, "closed": closed, "enabled": True, "curve": "catmull-rom", "points": pts,
            "width": float(width), "falloff": float(falloff), "depth": float(depth), "height": float(height), "profile": profile,
            "material": material, "seed": 0, "settings": {"max_grade_pct": 12.0, "min_radius": 40.0, "mode": mode},
            "metadata": {"qa": name}, "_name": name}


def spline_component(sp):
    sp = dict(sp)
    name = sp.pop("_name")
    ctype, ver = TYPES[sp["kind"]]
    return {"id": "spline:" + sp["uuid"], "type": ctype, "version": ver, "required": False, "name": name, "transform": None,
            "params": {"spline": sp}, "payloads": [], "assets": [], "dependencies": ["terrain.height"],
            "import": "bake_into_terrain", "ownership": "package", "status": "baked"}


def mesh_component(cid, name, pos, rot, scale, asset_id, file_name="qa_marker.obj"):
    return {"id": cid, "type": "geometry.mesh", "version": 1, "required": False, "name": name,
            "transform": {"position": [float(v) for v in pos], "rotation_deg": [float(v) for v in rot], "scale": [float(v) for v in scale]},
            "params": {"rotation_order": "YXZ", "units": "studs", "visible": True}, "payloads": [],
            "assets": [{"kind": "mesh/obj", "file_name": file_name, "file_crc32": None, "roblox_asset_id": asset_id}],
            "dependencies": [], "import": "create", "ownership": "package", "status": "native" if asset_id else "missing_asset"}


def water_component():
    return {"id": "water:level", "type": "water.level", "version": 1, "required": False, "name": "Water level", "transform": None,
            "params": {"surface_elevation": WATER, "world_y": WATER + ORIGIN[1], "fill": "air below the surface becomes water", "region": "terrain footprint"},
            "payloads": [], "assets": [], "dependencies": ["terrain.height"], "import": "create", "ownership": "package", "status": "native"}


def build(heights, base, mats, components, revision, extra_payloads=(), schema=(1, 1)):
    """Returns (manifest dict, payload bytes list in order)."""
    blobs = [("terrain.height", "terrain.heightfield", heights.astype("<f4").tobytes(), True, {}),
             ("terrain.materials", "terrain.materials", mats.astype(np.uint8).tobytes(), True, {"palette": PALETTE})]
    if base is not None:
        blobs.append(("terrain.height_base", "terrain.heightfield", base.astype("<f4").tobytes(), False, {}))
    blobs += list(extra_payloads)
    payloads, off = [], 0
    for pid, kind, data, req, extra in blobs:
        payloads.append({"id": pid, "kind": kind, "encoding": {"terrain.heightfield": "f32-le row-major", "terrain.materials": "u8 row-major palette index"}.get(kind, "u8 row-major"),
                         "dims": [COLS, ROWS], "offset": off, "length": len(data), "crc32": crc(data), "required": req, "extra": extra})
        off += len(data)
    comps = [with_fingerprint(c) for c in components]
    caps = {}
    for c in comps:
        k = (c["type"], c["version"])
        caps[k] = caps.get(k, 0) + 1
    h32 = heights.astype(np.float32)
    manifest = {
        "format": "worldforger-world-package", "schema": list(schema),
        "project": {"id": PROJECT_ID, "name": "QA e2e world", "export_revision": revision, "revision_parent": revision - 1 if revision > 1 else None,
                    "exported_unix": 1795400000 + revision},
        "generator": {"name": "qa_make_packages.py", "version": "1"},
        "world": {"units": "studs", "origin": ORIGIN, "footprint": FOOT, "samples": [COLS, ROWS], "sample_spacing": SPACING,
                  "sample_convention": "cell-centre", "axes": {"columns": "+X", "rows": "+Z", "up": "+Y", "handedness": "right", "image_row_0": "min Z"},
                  "elevation_range": [float(h32.min()), float(h32.max())]},
        "roblox": {"voxel_size_studs": 4},
        "payloads": payloads,
        "capabilities": [{"type": t, "version": v, "count": n, "required": False} for (t, v), n in sorted(caps.items())],
        "components": comps,
        "report": {"native": [], "converted": [], "baked": [], "reference_only": [], "missing_assets": [], "unsupported": [], "warnings": []},
    }
    return manifest, [b[2] for b in blobs]


def container(manifest_bytes, payload_bytes, magic=b"WFGWORLD", mcrc=None, mlen=None):
    head = magic + struct.pack("<IIQII", 1, 32, len(manifest_bytes) if mlen is None else mlen,
                               crc(manifest_bytes) if mcrc is None else mcrc, 0)
    return head + manifest_bytes + b"".join(payload_bytes)


def encode(manifest, blobs, allow_nan=False):
    return container(json.dumps(manifest, ensure_ascii=False, allow_nan=allow_nan).encode("utf-8"), blobs)


# ------------------------------------------------------------------ e2e worlds
def r1_splines():
    def by(x, z, dy=0.0):  # control point elevation from the base terrain (relative), plus an offset
        return float(base_height_at(x, z)) + dy
    road = spline("road", "QA road", [point(x, z, by(x, z)) for x, z in [(-100, 160), (0, 140), (120, 180), (240, 150)]], 16, 12, material="Asphalt")
    path = spline("path", "QA path", [point(x, z, by(x, z)) for x, z in [(100, 20), (150, 50), (200, 30)]], 4, 6, material="Cobblestone")
    river_xz = [(20, 270), (40, 180), (10, 90), (60, 10), (80, -80)]
    river = spline("river", "QA river", [point(x, z, by(x, z, -2.0)) for x, z in river_xz], 20, 14, depth=5, material="Mud")
    ys = [p["y"] for p in river["points"]]
    assert all(a > b for a, b in zip(ys, ys[1:])), "river must run downhill"
    ridge = spline("ridge", "QA ridge", [point(x, z, by(x, z)) for x, z in [(-150, 230), (-60, 240), (30, 235)]], 20, 30, height=15)
    valley = spline("valley", "QA valley", [point(x, z, by(x, z)) for x, z in [(250, 60), (260, 130), (250, 200)]], 24, 20, depth=8)
    return [road, path, river, ridge, valley]


MESH_ID, MESH_ASSET = "mesh:qa-marker", "rbxassetid://0000000000"


def world(splines):
    base = base_height_at(XW, ZW)
    h, m = base.copy(), base_materials()
    for sp in splines:
        h, m = apply_spline(h, m, sp)
    return base.astype(np.float32), h.astype(np.float32), m


def e2e(revision):
    sps = r1_splines()
    mesh_pos = (100.0, float(base_height_at(100, 100)) + ORIGIN[1], 100.0)
    if revision == 2:
        sps[0]["points"][1] = point(0, 120, float(base_height_at(0, 120)))  # road updated (point moved)
        sps = [s for s in sps if s["kind"] != "valley"]  # valley removed
        sps.append(spline("custom", "QA flatten pad", [point(x, z, 60.0) for x, z in [(180, 240), (230, 240), (230, 270), (180, 270)]],
                          10, 8, mode="flatten", material="Ground", closed=True))  # custom added
        mesh_pos = (140.0, float(base_height_at(140, 90)) + ORIGIN[1], 90.0)  # object moved
    base, h, m = world(sps)
    comps = [water_component()] + [spline_component(s) for s in sps] + [mesh_component(MESH_ID, "QA marker", mesh_pos, (0, 30, 0), (2, 1, 1), MESH_ASSET)]
    manifest, blobs = build(h, base, m, comps, revision)
    return manifest, blobs, base, h, m, sps, mesh_pos


def sample_of(x, z):
    return int(math.floor((x - ORIGIN[0]) / SPACING)), int(math.floor((z - ORIGIN[2]) / SPACING))


def check_points(base, h, m, sps):
    pts = {"corner_minx_minz": (0, 0), "corner_maxx_minz": (COLS - 1, 0), "corner_minx_maxz": (0, ROWS - 1),
           "corner_maxx_maxz": (COLS - 1, ROWS - 1), "peak": sample_of(*PEAK), "lowland_under_water": sample_of(250, -80)}
    for sp in sps:
        poly = sample_spline(sp)
        x, z = poly[len(poly) // 2][:2]
        pts[sp["kind"] + "_mid"] = sample_of(x, z)
    out = {}
    for name, (i, j) in pts.items():
        out[name] = {"sample": [i, j], "world_x": ORIGIN[0] + (i + 0.5) * SPACING, "world_z": ORIGIN[2] + (j + 0.5) * SPACING,
                     "height_base_rel": round(float(base[j, i]), 4), "height_rel": round(float(h[j, i]), 4),
                     "world_y_baked": round(float(h[j, i]) + ORIGIN[1], 4), "world_y_editable": round(float(base[j, i]) + ORIGIN[1], 4),
                     "material": PALETTE[m[j, i]], "water_above": bool(h[j, i] < WATER)}
    return out


def e2e_expectation(manifest, base, h, m, sps, mesh_pos):
    lo, hi = float(min(base.min(), h.min())), float(max(base.max(), h.max()))
    return {
        "expect": "accept", "schema": "1.1", "project_id": PROJECT_ID, "revision": manifest["project"]["export_revision"],
        "world_bounds": {"x": [ORIGIN[0], ORIGIN[0] + FOOT[0]], "z": [ORIGIN[2], ORIGIN[2] + FOOT[1]],
                         "y_terrain": [round(lo + ORIGIN[1], 4), round(hi + ORIGIN[1], 4)], "water_world_y": WATER + ORIGIN[1]},
        "voxel_region": {"note": "X/Z exact (origin and spacing are multiples of 4, so no sub-voxel shift). Y must contain y_terrain and water_world_y; exact Y padding is implementation-defined.",
                         "min_xz": [ORIGIN[0], ORIGIN[2]], "max_xz": [ORIGIN[0] + FOOT[0], ORIGIN[2] + FOOT[1]],
                         "min_y_at_most": math.floor((lo + ORIGIN[1]) / 4) * 4, "max_y_at_least": math.ceil((max(hi, WATER) + ORIGIN[1]) / 4) * 4,
                         "voxel_columns": [int(FOOT[0] // 4), int(FOOT[1] // 4)]},
        "check_points": check_points(base, h, m, sps),
        "splines": {s["kind"]: {"uuid": s["uuid"], "component_id": "spline:" + s["uuid"], "points": len(s["points"])} for s in sps},
        "fingerprints": {c["id"]: c["fingerprint"] for c in manifest["components"]},
        "object": {"id": MESH_ID, "world_position": list(mesh_pos), "rotation_deg_yxz": [0, 30, 0], "scale": [2, 1, 1],
                   "note": "asset id is a placeholder: CreateMeshPartAsync is expected to fail, giving a placeholder Part. Rotation must be 30 deg about Y (field name rotation_deg)."},
        "tolerances": {"height_from_package_payload": 1e-4, "terrain_surface_raycast_studs": 1.0,
                       "note": "voxel surfaces are quantized by occupancy; compare raycast hits to world_y_* within 1 stud on gentle slopes"},
    }


# ------------------------------------------------------------------ negative fixtures
def negatives(manifest, blobs):
    """Each fixture is the r1 world with exactly one defect; returns [(name, bytes, expectation)]."""
    out = []
    def edit(fn, allow_nan=False):
        m = json.loads(json.dumps(manifest))
        fn(m)
        return encode(m, blobs, allow_nan=allow_nan)

    def recomputed(m):  # recompute fingerprints after an edit so only the intended defect remains
        m["components"] = [with_fingerprint(c) for c in m["components"]]

    def spline_edit(fn):
        def f(m):
            c = next(c for c in m["components"] if c["type"] == "path.road")
            fn(c)
            recomputed(m)
        return f

    def X(name, data, expect, reason, ref, notes=""):
        out.append((name, data, {"expect": expect, "reason_class": reason, "contract": ref, "notes": notes}))

    raw = encode(manifest, blobs)
    X("qa-neg-bad-magic", b"WFGWORLX" + raw[8:], "reject", "malformed.magic", "1")
    X("qa-neg-bad-manifest-crc", raw[:24] + struct.pack("<I", (crc(raw[32:32 + struct.unpack_from('<Q', raw, 16)[0]]) ^ 1)) + raw[28:], "reject", "checksum.manifest", "1")
    flipped = bytearray(raw)
    flipped[-10] ^= 0x01  # inside the last payload (terrain.height_base)
    X("qa-neg-bad-payload-crc", bytes(flipped), "reject", "checksum.payload", "1: every payload has a CRC-32")

    def overlap(m):
        p = m["payloads"]
        p[1]["offset"] = p[0]["offset"] + p[0]["length"] - 4  # materials start 4 bytes inside height
        data = b"".join(blobs)
        p[1]["crc32"] = crc(data[p[1]["offset"]:p[1]["offset"] + p[1]["length"]])
        p[2]["offset"] -= 4
        p[2]["crc32"] = crc(data[p[2]["offset"]:p[2]["offset"] + p[2]["length"]])
    m = json.loads(json.dumps(manifest)); overlap(m)
    X("qa-neg-overlapping-payloads", encode(m, [b"".join(blobs)[:-4]]), "reject", "malformed.overlap", "1: payloads may not overlap")
    X("qa-neg-payload-past-eof", raw[:-8], "reject", "malformed.bounds", "1: payloads may not extend past the file")
    X("qa-neg-trailing-bytes", raw + b"QA-TRAIL", "reject", "malformed.trailing", "1: file ends exactly at the last payload")

    def dims(c, r):
        def f(m):
            m["world"]["samples"] = [c, r]
            for p in m["payloads"]:
                p["dims"] = [c, r]
        return f
    X("qa-neg-dims-65536", edit(dims(65536, 65536)), "reject", "limit.samples", "1: terrain <= 4096 x 4096 samples",
      "payload lengths no longer match the claimed dims either; either reason is acceptable, but no allocation of 65536^2 cells may happen")
    # Per-axis limit with consistent payload sizes: 4097 x 2 samples (8194 cells, product far below 4096^2).
    hh = np.zeros((2, 4097), np.float32)
    mm = np.zeros((2, 4097), np.uint8)
    pay = [hh.tobytes(), mm.tobytes()]
    m = json.loads(json.dumps(manifest))
    m["world"].update(samples=[4097, 2], footprint=[4097 * 4.0, 8.0], elevation_range=[0.0, 0.0])
    m["payloads"] = [dict(m["payloads"][0], dims=[4097, 2], offset=0, length=len(pay[0]), crc32=crc(pay[0])),
                     dict(m["payloads"][1], dims=[4097, 2], offset=len(pay[0]), length=len(pay[1]), crc32=crc(pay[1]))]
    m["components"] = [c for c in m["components"] if c["type"] == "water.level"]
    m["capabilities"] = [{"type": "water.level", "version": 1, "count": 1, "required": False}]
    X("qa-neg-dims-4097x2", encode(m, pay), "reject", "limit.samples", "1: terrain <= 4096 x 4096 samples",
      "AMBIGUOUS: the contract writes the limit per axis (4096 x 4096); a reader that checks only the product accepts this")

    X("qa-neg-nan-coordinate", edit(spline_edit(lambda c: c["params"]["spline"]["points"][0].update(x=float("nan"))), allow_nan=True),
      "reject", "limit.coordinate", "1: coordinates finite", "JSON has a bare NaN token (not valid JSON); a spline-level reader may instead drop the spline with a warning")
    m = json.loads(json.dumps(manifest)); spline_edit(lambda c: c["params"]["spline"]["points"][0].update(x=1e999))(m)
    X("qa-neg-inf-coordinate", container(json.dumps(m).replace("Infinity", "1e400").encode("utf-8"), blobs), "reject", "limit.coordinate",
      "1: coordinates finite", "reject the package, or (schema 1.2 section 1 rule) mark the spline invalid. x is the valid JSON number 1e400, which overflows to +inf in a double. The fingerprint was computed over the token Infinity, so it will not match either; the coordinate must be rejected first")
    X("qa-neg-coordinate-over-limit", edit(spline_edit(lambda c: c["params"]["spline"]["points"][1].update(z=1000004.0))),
      "accept_component_invalid", "limit.coordinate", "1: |v| <= 1 000 000 studs; 1.2 section 1: per-component limit -> component invalid, reported, preserved",
      "1.1 text did not say package or component; Rust 0.4 rejects the package")
    X("qa-neg-huge-string", edit(lambda m: (m["components"][0].update(name="Q" * (1 << 20)), recomputed(m))),
      "accept", "resource.string", "1: manifest <= 16 MiB (no per-string limit)",
      "1 MiB component name: must parse; any UI or Instance name must be truncated (Instance names over 100 chars are cut by Roblox)")
    X("qa-neg-manifest-length-over-limit", container(b"{}", [], mlen=(16 << 20) + 1), "reject", "limit.manifest",
      "1: manifest <= 16 MiB", "header claims 16 MiB + 1 manifest bytes; the file is 34 bytes. Must be rejected before any allocation")
    X("qa-neg-too-many-points", edit(spline_edit(lambda c: c["params"]["spline"].update(
        points=[point(-100 + k * 0.08, 160, 40.0) for k in range(4097)]))), "accept_component_invalid", "limit.points",
      "1: <= 4096 points per spline; 1.2 section 1: per-component limit", "Rust 0.4 rejects the package")

    def many_splines(m):
        road = next(c for c in m["components"] if c["type"] == "path.road")
        for k in range(2049):
            c = json.loads(json.dumps(road))
            u = "%08x-0000-4000-8000-%012x" % (k, k)
            c["id"], c["params"]["spline"]["uuid"], c["name"] = "spline:" + u, u, "Road %d" % k
            m["components"].append(c)
        recomputed(m)
    X("qa-neg-too-many-splines", edit(many_splines), "reject", "limit.splines", "1: <= 2048 splines per package", "2054 spline components")

    def unknown(required):
        def f(m):
            m["components"].append({"id": "qa:future", "type": "qa.future_feature", "version": 7, "required": required, "name": "Future feature",
                                    "transform": None, "params": {"opaque": [1, 2, {"keep": "verbatim"}]}, "payloads": [], "assets": [],
                                    "dependencies": [], "import": "create", "ownership": "package", "status": "native"})
            recomputed(m)
        return f
    X("qa-neg-unknown-required", edit(unknown(True)), "reject", "blocked.unknown_required", "7: unknown required components block the import")
    X("qa-neg-unknown-optional", edit(unknown(False)), "accept", "preserved.unknown_optional", "7: preserved verbatim and reported",
      "the record's Preserved value must contain params.opaque exactly")

    def asset_name(name):
        def f(m):
            next(c for c in m["components"] if c["type"] == "geometry.mesh")["assets"][0]["file_name"] = name
            recomputed(m)
        return f
    X("qa-neg-asset-path-dotdot", edit(asset_name("..\\..\\x")), "accept", "safety.asset_path", "7: local paths are never written: file name only",
      "must never be used as a path (no file access, no directory walk); reporting it as an invalid file name is preferred")
    X("qa-neg-asset-path-absolute", edit(asset_name("C:\\Windows\\System32\\drivers\\etc\\hosts")), "accept", "safety.asset_path",
      "7: file name only", "same as dot-dot: opaque text, never opened")

    nest = '{"a":' * 5000 + "0" + "}" * 5000  # built as text: Python's json would hit its recursion limit
    m = json.loads(json.dumps(manifest))
    c = m["components"][0]
    c["params"]["qa_deep"] = "__DEEP__"
    c.pop("fingerprint")
    c["fingerprint"] = "%08x" % crc(canonical(c).replace('"__DEEP__"', nest).encode("utf-8"))
    js = json.dumps(m).encode("utf-8").replace(b'"__DEEP__"', nest.encode())
    X("qa-neg-deep-nesting", container(js, blobs), "reject", "malformed.nesting", "not stated in the contract",
      "5000 nested objects in a known component's params: readers must not crash or overflow the stack; rejecting is preferred (serde_json limits depth to 128)")

    def dup(m):
        c = next(c for c in m["components"] if c["type"] == "path.road")
        m["components"].append(json.loads(json.dumps(c)))
    X("qa-neg-duplicate-component-ids", edit(dup), "reject", "malformed.duplicate_id", "not stated in the contract (ids are reimport keys, section 6)",
      "two identical spline:<road uuid> components")
    X("qa-neg-spline-uuid-mismatch", edit(spline_edit(lambda c: c["params"]["spline"].update(uuid="99999999-9999-4999-8999-999999999999"))),
      "accept_component_invalid", "malformed.uuid_mismatch", "4: id = spline: + uuid; 1.2 section 1: per-component",
      "Rust 0.4 accepts it silently (finding); Luau marks the spline invalid")
    return out


# ------------------------------------------------------------------ schema 1.2 world (sections 4, 5, 8, 9, 10)
LAKE_C, LAKE_R, LAKE_DEPTH = (200.0, 220.0), 36.0, 25.0
PIT = (-100.0, 60.0)  # inland pit below sea level: must stay dry with ocean coverage "mask"
BUILDING = (120.0, 100.0, 160.0, 130.0)  # x0, z0, x1, z1 of the mask.buildings rectangle
TYPES12 = {"road": ("path.road", 3), "path": ("path.trail", 2), "river": ("water.river", 3), "stream": ("water.stream", 1),
           "ridge": ("terrain.ridge", 2), "valley": ("terrain.valley", 1), "custom": ("terrain.modifier", 2)}


def V(k):
    return "%08x-1200-4000-8000-%012x" % (k, k)


def base_v12(x, z):
    r = np.hypot(x - LAKE_C[0], z - LAKE_C[1])
    return (base_height_at(x, z) - LAKE_DEPTH * np.clip(1 - (r / LAKE_R) ** 2, 0, None)
            - 48.0 * np.exp(-((x - PIT[0]) ** 2 + (z - PIT[1]) ** 2) / (2 * 10.0 ** 2)))


def p12(x, z, y, mode="smooth", tangent="auto", **kw):
    p = point(x, z, y, depth=None, height=None, mode=mode, tangent=tangent)
    p.update(kw)
    return p


def spline12(kind, uuid, name, pts, width, falloff, **kw):
    sp = {"uuid": uuid, "kind": kind, "display_name": name, "closed": False, "enabled": True, "curve": "catmull-rom", "points": pts,
          "width": float(width), "falloff": float(falloff), "shoulder": 0.0, "bank": 0.0, "depth": 0.0, "height": 0.0, "profile": "smooth",
          "material": None, "edge_material": None, "seed": 0, "settings": {"max_grade_pct": 12.0, "min_radius": 40.0, "mode": "raise"},
          "ownership": {"owner": "package", "project_id": PROJECT_ID, "source_revision": 1}, "metadata": {"qa": name}}
    sp.update(kw)
    return sp


def spline_component12(sp, bumped):
    ctype, ver = TYPES12[sp["kind"]]
    if not bumped:
        ver = TYPES[sp["kind"]][1]  # minimum-version rule (section 3): no geometry-affecting 1.2 field
    return {"id": "spline:" + sp["uuid"], "type": ctype, "version": ver, "required": False, "name": sp["display_name"], "transform": None,
            "params": {"spline": sp}, "payloads": [], "assets": [], "dependencies": ["terrain.height"],
            "import": "bake_into_terrain", "ownership": "package", "status": "baked"}


def species(name, weight, scale, size, color):
    return {"name": name, "weight": weight, "category": None, "roblox_asset_id": None, "far_asset_id": None, "source_file": None,
            "scale": scale, "placeholder_size": size, "color": color}


def veg(uuid, name, seed, method, density, sp, priority=0, category="clump", min_spacing=0, rules=None, placement=None, **kw):
    r = {"elevation": [None, None], "slope_deg": [0, 90], "materials": {"allow": [], "deny": []}, "underwater": False,
         "masks": {"require": [], "exclude": [], "density": None}, "distance": [], "avoid_layers": []}
    r.update(rules or {})
    r["slope_tan"] = [math.tan(math.radians(v)) if v < 90 else None for v in r["slope_deg"]]
    pl = {"method": method, "density": density, "min_spacing": min_spacing, "jitter": 0.8, "clusters": {"radius": 6, "size": 8},
          "patches": {"size": 96, "coverage": 0.5, "softness": 0.2},
          "along_spline": {"kinds": ["road"], "splines": None, "offset": [2, 8], "sides": "both"}, "shoreline": {"band": 12, "max_above": 4}}
    pl.update(placement or {})
    params = {"uuid": uuid, "name": name, "enabled": True, "seed": seed, "cell_size": 64, "priority": priority, "category": category,
              "species": sp, "placement": pl, "transform": {"yaw": [0, 360], "lean_deg": [0, 6], "sink": 0.2}, "color": {"variation": 0.1},
              "rules": r, "tiers": {"LOW": 0.25, "MEDIUM": 0.5, "HIGH": 1.0}, "budget": 20000, "export": {"cast_shadow": "auto"},
              "locked_cells": [], "manual_instances": []}
    params.update(kw)
    masks = sorted({m["payload"] for k in ("require", "exclude") for m in r["masks"][k]} | ({r["masks"]["density"]} if r["masks"]["density"] else set()))
    return {"id": "vegetation:" + uuid, "type": "vegetation.scatter", "version": 1, "required": False, "name": name, "transform": None,
            "params": params, "payloads": masks, "assets": [], "dependencies": ["terrain.height", "terrain.materials"],
            "import": "generate", "ownership": "package", "status": "converted"}


def flood_ocean(h):
    """Ocean mask: 4-neighbour flood fill from the footprint edge over samples with h < surface (section 8.1)."""
    wet = h < WATER
    ocean = np.zeros_like(wet)
    stack = [(j, i) for j in range(ROWS) for i in range(COLS) if (i in (0, COLS - 1) or j in (0, ROWS - 1)) and wet[j, i]]
    while stack:
        j, i = stack.pop()
        if ocean[j, i]:
            continue
        ocean[j, i] = True
        for dj, di in ((1, 0), (-1, 0), (0, 1), (0, -1)):
            jj, ii = j + dj, i + di
            if 0 <= jj < ROWS and 0 <= ii < COLS and wet[jj, ii] and not ocean[jj, ii]:
                stack.append((jj, ii))
    return ocean


def e2e_v12():
    def by(x, z, dy=0.0):
        return float(base_v12(x, z)) + dy
    road = spline12("road", V(1), "QA road 1.2", [
        p12(-120, 150, by(-120, 150)), p12(-40, 140, by(-40, 140), mode="linear"), p12(40, 150, by(40, 150), mode="linear"),
        p12(110, 175, by(110, 175), mode="corner"), p12(180, 160, by(180, 160))], 14, 10, shoulder=3.0, material="Asphalt", edge_material="Ground")
    path = spline12("path", V(2), "QA trail manual", [
        p12(60, 20, by(60, 20), tangent="manual", handle_out={"x": 20.0, "y": 0.0, "z": 30.0}),
        p12(130, 40, by(130, 40), tangent="manual", handle_in={"x": -25.0, "y": 0.0, "z": 5.0}, handle_out={"x": 25.0, "y": 0.0, "z": -5.0}),
        p12(190, 10, by(190, 10))], 4, 6, shoulder=1.0, material="Cobblestone")
    river_xz = [(20, 270), (40, 180), (10, 100), (60, 10), (80, -80)]
    river = spline12("river", V(3), "QA river 1.2", [p12(x, z, by(x, z, -2.0), depth=d) for (x, z), d in zip(river_xz, (4.0, 5.0, 6.0, 7.0, 8.0))],
                     18, 12, bank=3.0, depth=5.0, material="Mud", edge_material="Sand")
    stream = spline12("stream", V(4), "QA stream", [p12(x, z, by(x, z, -0.5)) for x, z in [(250, 180), (262, 120), (280, 60), (296, -60)]],
                      6, 4, bank=2.0, depth=1.5, material="Mud")
    ridge = spline12("ridge", V(5), "QA ridge 1.2", [p12(x, z, by(x, z), height=hh) for (x, z), hh in zip([(-150, 230), (-60, 245), (30, 235)], (8.0, 20.0, 8.0))],
                     16, 24, height=10.0)
    valley = spline12("valley", V(6), "QA valley 1.1-compatible", [p12(x, z, by(x, z)) for x, z in [(-180, 200), (-170, 120)]], 16, 16, depth=6.0)
    for s in (river, stream):
        ys = [q["y"] for q in s["points"]]
        assert all(a > b for a, b in zip(ys, ys[1:])), s["kind"] + " must run downhill"
    sps = [road, path, river, stream, ridge, valley]
    base = base_v12(XW, ZW)
    h, m = base.copy(), base_materials()
    for sp in sps:
        h, m = apply_spline(h, m, sp)
    rim = min(by(LAKE_C[0] + LAKE_R * math.cos(a), LAKE_C[1] + LAKE_R * math.sin(a)) for a in np.linspace(0, 2 * math.pi, 360))
    lake_surface = round(rim - 2.0, 3)
    lake = (np.hypot(XW - LAKE_C[0], ZW - LAKE_C[1]) < LAKE_R) & (h < lake_surface)
    bodies = np.zeros((ROWS, COLS), np.uint8)
    bodies[flood_ocean(h)] = 255
    bodies[lake] = 1
    jj, ii = np.nonzero(lake)
    bx0, bz0, bx1, bz1 = BUILDING
    mask_b = (((XW >= bx0) & (XW < bx1) & (ZW >= bz0) & (ZW < bz1)) * 255).astype(np.uint8)
    water = water_component()
    water["params"]["coverage"] = "mask"
    water["payloads"] = ["water.bodies"]
    env = {"transform": None, "assets": [], "ownership": "package", "required": False}
    lake_c = dict(env, id="lake:" + V(20), type="water.lake", version=1, name="QA lake", payloads=["water.bodies"], dependencies=["terrain.height"],
                  status="native", params={"uuid": V(20), "index": 1, "surface_elevation": lake_surface, "kind": "lake",
                                           "bounds": [int(ii.min()), int(jj.min()), int(ii.max()), int(jj.max())],
                                           "shoreline": {"material": "Sand", "width": 8, "above": 3}, "appearance": None, "metadata": {}}, **{"import": "create"})
    fall = dict(env, id="waterfall:" + V(21), type="water.waterfall", version=1, name="QA waterfall", payloads=[], dependencies=[], status="reference_only",
                params={"uuid": V(21), "position": [250.0, by(250, 180), 180.0], "top": by(250, 180), "bottom": by(250, 180) - 6, "width": 6,
                        "spline": V(4), "metadata": {}}, **{"import": "metadata_only"})
    obj_pos = (-20.0, by(-20, 40) + ORIGIN[1], 40.0)
    obj = dict(env, id="object:" + V(30), type="object.placement", version=1, name="QA crate", payloads=[], dependencies=[], status="missing_asset",
               transform={"position": list(obj_pos), "rotation_deg": [0.0, 45.0, 0.0], "scale": [1.0, 2.0, 1.0]},
               assets=[{"kind": "mesh", "roblox_asset_id": None, "file_name": "crate.fbx"}],
               params={"uuid": V(30), "layer": "props", "tags": ["qa"], "pivot": "bottom", "anchored": True, "can_collide": True, "cast_shadow": True,
                       "placeholder": {"size": [4, 4, 4], "color": [1.0, 0.6, 0.2]}, "metadata": {}}, **{"import": "create"})
    legacy_mesh = mesh_component("mesh:7", "QA legacy rock", (-60.0, by(-60, 40) + ORIGIN[1], 40.0), (0, 90, 0), (1, 1, 1), None, "rock.obj")
    layers = [
        veg(V(40), "Meadow", 11, "material", 6.0, [species("Tuft", 1, [0.8, 1.2], [1, 1, 1], [0.4, 0.6, 0.3])], min_spacing=3,
            rules={"materials": {"allow": ["Grass"], "deny": []}, "slope_deg": [0, 30]}),
        veg(V(41), "Mixed flowers", 12, "clusters", 3.0, [species("Red", 5, [0.5, 0.8], [1, 1, 1], [0.9, 0.2, 0.2]),
            species("Yellow", 3, [0.5, 0.8], [1, 1, 1], [0.9, 0.8, 0.2]), species("Blue", 1, [0.5, 0.8], [1, 1, 1], [0.2, 0.3, 0.9])],
            priority=1, rules={"materials": {"allow": ["Grass", "LeafyGrass"], "deny": []}}),
        veg(V(42), "Riverbank reeds", 13, "riverbank", 10.0, [species("Reed", 1, [0.9, 1.4], [0.5, 3, 0.5], [0.5, 0.6, 0.3])], priority=2,
            placement={"along_spline": {"kinds": ["river", "stream"], "splines": None, "offset": [0, 7], "sides": "both"}}),
        veg(V(43), "Alpine sparse", 14, "uniform", 0.4, [species("Pine", 1, [0.8, 1.3], [2, 10, 2], [0.2, 0.4, 0.2])], priority=-1, category="hero",
            rules={"elevation": [100, None], "slope_deg": [0, 40]}),
        veg(V(44), "Forest ground cover", 15, "patches", 40.0, [species("Fern", 2, [0.6, 1.0], [1.5, 1, 1.5], [0.3, 0.5, 0.2]),
            species("Shrub", 1, [0.8, 1.2], [2, 2, 2], [0.3, 0.4, 0.2])], priority=3, min_spacing=1.5, budget=3000,
            locked_cells=["c2_1"], manual_instances=[{"cell": "c2_1", "x": -40.0, "z": -20.0, "species": 1, "yaw": 90, "scale": 1, "lean_deg": 0, "lean_dir": 0}]),
        veg(V(45), "Road and building exclusion", 16, "poisson", 5.0, [species("Bush", 1, [0.8, 1.2], [2, 2, 2], [0.3, 0.5, 0.25])], priority=5, min_spacing=4,
            rules={"distance": [{"target": "road", "splines": None, "measure": "edge", "min": 6, "max": None, "fade": 4}],
                   "masks": {"require": [], "exclude": [{"payload": "mask.buildings", "threshold": 0.5}], "density": None},
                   "avoid_layers": [{"layer": V(43), "distance": 4}]}),
    ]
    bumped = {"road": True, "path": True, "river": True, "stream": True, "ridge": True, "valley": False}
    comps = [water, lake_c, fall] + [spline_component12(s, bumped[s["kind"]]) for s in sps] + [obj, legacy_mesh] + layers
    extra = [("water.bodies", "water.bodies", bodies.tobytes(), False, {}), ("mask.buildings", "mask.u8", mask_b.tobytes(), False, {})]
    manifest, blobs = build(h, base, m, comps, 1, extra, schema=(1, 2))
    manifest["project"]["name"] = "QA e2e world 1.2"
    return manifest, blobs, base.astype(np.float32), h.astype(np.float32), m, sps, bodies, lake_surface, obj_pos, layers


def water_surface(i, j, h, bodies, lake_surface, sps):
    """Section 8.2 column water surface W (world Y) at sample (i, j), or None."""
    cand = []
    if bodies[j, i] == 255:
        cand.append(ORIGIN[1] + WATER)
    if bodies[j, i] == 1:
        cand.append(ORIGIN[1] + lake_surface)
    for sp in sps:
        if sp["kind"] in ("river", "stream") and sp["metadata"].get("fill_water", True):
            d, (y, wid, _, _) = nearest(sample_spline(sp), np.array([XW[j, i]]), np.array([ZW[j, i]]))
            if d[0] <= wid[0] / 2:
                cand.append(ORIGIN[1] + float(y[0]))
    if not cand or max(cand) <= ORIGIN[1] + float(h[j, i]) + 0.001:
        return None
    return round(max(cand), 4)


def e2e_v12_expectation(manifest, base, h, m, sps, bodies, lake_surface, obj_pos, layers):
    e = e2e_expectation(manifest, base, h, m, sps, obj_pos)
    pts = e["check_points"]
    for name, (x, z) in {"lake_centre": LAKE_C, "inland_pit": PIT, "building_centre": (140, 115)}.items():
        i, j = sample_of(x, z)
        pts[name] = {"sample": [i, j], "world_x": ORIGIN[0] + (i + 0.5) * SPACING, "world_z": ORIGIN[2] + (j + 0.5) * SPACING,
                     "height_base_rel": round(float(base[j, i]), 4), "height_rel": round(float(h[j, i]), 4),
                     "world_y_baked": round(float(h[j, i]) + ORIGIN[1], 4), "world_y_editable": round(float(base[j, i]) + ORIGIN[1], 4),
                     "material": PALETTE[m[j, i]]}
    for c in pts.values():
        i, j = c["sample"]
        c["water_surface_world_y"] = water_surface(i, j, h, bodies, lake_surface, sps)
        c["water_bodies_value"] = int(bodies[j, i])
        c.pop("water_above", None)
    e["schema"] = "1.2"
    e["splines"] = {s["kind"]: {"uuid": s["uuid"], "component": next("%s v%d" % (c["type"], c["version"]) for c in manifest["components"] if c["id"] == "spline:" + s["uuid"])}
                    for s in sps}
    e["water"] = {"ocean_coverage": "mask", "ocean_samples": int((bodies == 255).sum()), "lake_samples": int((bodies == 1).sum()),
                  "lake_surface_world_y": round(ORIGIN[1] + lake_surface, 4), "inland_pit_must_be_dry": True,
                  "waterfall": "metadata only: listed in the preview and the record, creates nothing",
                  "note": "water_surface_world_y per check point is section 8.2 W computed on the final (baked) heights; null = dry column"}
    e["object"] = {"id": "object:" + V(30), "layer": "props", "world_position": list(obj_pos), "rotation_deg_yxz": [0, 45, 0], "scale": [1, 2, 1],
                   "pivot": "bottom",
                   "expected": "placeholder Part Size (4, 8, 4), Transparency 0.5, SmoothPlastic, CanCollide false, Name 'QA crate (placeholder)', "
                               "AssetStatus 'missing', under Workspace/Astraeus World/<project-id>/Objects/props, bottom centre at world_position",
                   "legacy_mesh": {"id": "mesh:7", "migrates_to": "object placement in layer default, rotation 90 deg about Y, placeholder 4^3"}}
    e["vegetation"] = {
        "layers": {l["params"]["name"]: {"uuid": l["params"]["uuid"], "method": l["params"]["placement"]["method"]} for l in layers},
        "sort_order": [l["params"]["name"] for l in sorted(layers, key=lambda l: (l["params"]["priority"], l["params"]["uuid"]))],
        "invariants": [
            "every instance lies inside the footprint and inside its own 64-stud cell anchored at the package origin (cell ids c<cx>_<cz>)",
            "Meadow: every instance stands on Grass (nearest-sample material) with slope <= 30 deg; same-layer instances >= 3 studs apart",
            "Mixed flowers: only on Grass or LeafyGrass; species shares roughly 5:3:1 (Red:Yellow:Blue)",
            "Riverbank reeds: every instance within hw + 7 studs of the river or stream centreline and never under water",
            "Alpine sparse: every instance at relative terrain height >= 100; category hero",
            "Forest ground cover: at most 3000 instances (budget x tier); cell c2_1 holds only the one manual instance; CastShadow false (clump)",
            "Road and building exclusion: no instance with (distance to road centreline - hw) < 6; none inside mask.buildings (x 120..160, z 100..130); "
            "none within 4 studs of an Alpine sparse instance",
            "tiers: LOW subset of MEDIUM subset of HIGH (same seed)",
            "no instance below the section 8.2 water surface (underwater false for every layer)",
            "generated BaseParts: Anchored, CanCollide false, CanTouch false, CanQuery false, no attributes, tags or scripts",
        ],
        "note": "placement lists are not computed here (section 10 golden vectors come from the Rust vegetation_golden); "
                "these invariants are checked independently on the result",
    }
    e["hash_anchor_vectors"] = "section 10.2 table re-derived independently in Python on 2026-11-23: all 14 values match"
    return e


def negatives_v12(manifest, blobs):
    out = []

    def edit(fn):
        m = json.loads(json.dumps(manifest))
        fn(m)
        m["components"] = [with_fingerprint(c) for c in m["components"]]
        return encode(m, blobs)

    def comp(m, prefix):
        return next(c for c in m["components"] if c["id"].startswith(prefix))

    def X(name, data, expect, reason, ref, notes=""):
        out.append((name, data, {"expect": expect, "reason_class": reason, "contract": ref, "notes": notes, "schema": "1.2"}))

    X("qa-v12-neg-asset-id-format", edit(lambda m: comp(m, "object:")["assets"][0].update(roblox_asset_id="rbxassetid://123")),
      "accept_component_invalid", "limit.asset_id", "1: asset id matches ^[1-9][0-9]{0,15}$")
    X("qa-v12-neg-cell-size", edit(lambda m: comp(m, "vegetation:" + V(40))["params"].update(cell_size=32)),
      "accept_component_invalid", "limit.vegetation", "10.1: cell_size must be 64")
    X("qa-v12-neg-closed-stream", edit(lambda m: comp(m, "spline:" + V(4))["params"]["spline"].update(closed=True)),
      "accept_component_invalid", "malformed.closed_stream", "4: never closed for river or stream")
    X("qa-v12-neg-lake-index-255", edit(lambda m: comp(m, "lake:")["params"].update(index=255)),
      "accept_component_invalid", "limit.lake_index", "1 and 8.1: lake index 1-254")
    X("qa-v12-neg-long-name", edit(lambda m: comp(m, "object:").update(name="Crate\x07\t" + "N" * 200)),
      "accept", "string.truncate", "1: names <= 80 chars, control characters replaced by spaces",
      "expected name: 'Crate  ' followed by 73 N (80 chars)")

    def too_many_layers(m):
        src = comp(m, "vegetation:" + V(40))
        for k in range(64):
            c = json.loads(json.dumps(src))
            u = "%08x-6400-4000-8000-%012x" % (k, k)
            c["id"], c["params"]["uuid"], c["name"], c["params"]["name"] = "vegetation:" + u, u, "Layer %d" % k, "Layer %d" % k
            m["components"].append(c)
    X("qa-v12-neg-too-many-layers", edit(too_many_layers), "reject", "limit.vegetation_layers", "1: <= 64 vegetation layers per package (package-wide)", "70 layers")

    m = json.loads(json.dumps(manifest))
    next(p for p in m["payloads"] if p["id"] == "mask.buildings")["dims"] = [COLS // 2, ROWS * 2]  # same length, wrong dims
    X("qa-v12-neg-mask-dims", encode(m, blobs), "reject", "malformed.mask_dims", "1: mask payload dims must equal world.samples",
      "AMBIGUOUS: payload-level rule; package reject assumed (alternative: every layer referencing the mask is invalid)")
    return out


# ------------------------------------------------------------------ main
def self_check():
    # Straight two-point road over flat ground: centreline takes y, falloff edge is untouched.
    sp = spline("road", "t", [point(-50, 0, 5.0), point(50, 0, 5.0)], 10, 10)
    poly = sample_spline(sp)
    assert len(poly) == 51 and abs(poly[25][0]) < 1e-9 and np.allclose(poly[:, 1], 0), "catmull-rom on collinear points stays on the line"
    d, (y, w, _, _) = nearest(poly, np.array([0.0, 0.0, 0.0]), np.array([0.0, 7.0, 20.0]))
    wt = weight(d, w / 2, 10, "smooth")
    assert np.allclose(d, [0, 7, 20]) and np.allclose(wt, [1, 1 - (0.2 ** 2 * (3 - 0.4)), 0]), wt
    assert np.allclose(weight(np.array([10.0]), 5, 10, "linear"), [0.5])
    # Sample (0, 0) is at the cell centre of the min-X/min-Z corner.
    assert XW[0, 0] == ORIGIN[0] + 2 and ZW[0, 0] == ORIGIN[2] + 2 and XW[0, -1] > XW[0, 0] and ZW[-1, 0] > ZW[0, 0]
    print("self-check OK")


def main():
    args = [a for a in sys.argv[1:] if not a.startswith("--")]
    if "--self-check" in sys.argv:
        return self_check()
    out = Path(args[0] if args else Path(__file__).resolve().parent.parent / "tests/fixtures/packages/qa")
    out.mkdir(parents=True, exist_ok=True)
    expectations = {"generator": "tools/qa_make_packages.py", "contract": "docs/wfgworld-schema.md (schema 1.1)", "fixtures": {}}
    r1 = None
    for rev in (1, 2):
        manifest, blobs, base, h, m, sps, mesh_pos = e2e(rev)
        name = "qa-e2e-r%d" % rev
        (out / (name + ".wfgworld")).write_bytes(encode(manifest, blobs))
        e = e2e_expectation(manifest, base, h, m, sps, mesh_pos)
        e["file"] = name + ".wfgworld"
        if rev == 1:
            r1 = (manifest, blobs, e)
        else:
            f1, f2 = r1[2]["fingerprints"], e["fingerprints"]
            e["reimport_from_r1"] = {
                "expected_classification": {cid: ("new" if cid not in f1 else "unchanged" if f1[cid] == fp else "updated_remote") for cid, fp in f2.items()}
                | {cid: "removed" for cid in f1 if cid not in f2},
                "note": "with no local edits; 'removed' is a conflict (default preserve). Mesh moved: updated_remote.",
            }
        expectations["fixtures"][name] = e
    for name, data, e in negatives(r1[0], r1[1]):
        (out / (name + ".wfgworld")).write_bytes(data)
        e["file"] = name + ".wfgworld"
        e["bytes"] = len(data)
        expectations["fixtures"][name] = e
    manifest, blobs, base, h, m, sps, bodies, lake_surface, obj_pos, layers = e2e_v12()
    (out / "qa-e2e-v12.wfgworld").write_bytes(encode(manifest, blobs))
    e = e2e_v12_expectation(manifest, base, h, m, sps, bodies, lake_surface, obj_pos, layers)
    e["file"] = "qa-e2e-v12.wfgworld"
    expectations["fixtures"]["qa-e2e-v12"] = e
    for name, data, e in negatives_v12(manifest, blobs):
        (out / (name + ".wfgworld")).write_bytes(data)
        e["file"], e["bytes"] = name + ".wfgworld", len(data)
        expectations["fixtures"][name] = e
    expectations["contract"] = "docs/wfgworld-schema.md: qa-e2e-r1/r2 and qa-neg-* are schema 1.1; qa-e2e-v12 and qa-v12-neg-* are schema 1.2"
    if "--large" in sys.argv:
        m = json.loads(json.dumps(r1[0]))
        m["components"][0]["name"] = "Q" * (15 << 20)
        m["components"] = [with_fingerprint(c) for c in m["components"]]
        (out / "qa-neg-manifest-15mib-string.wfgworld").write_bytes(encode(m, r1[1]))
    (out / "expectations.json").write_text(json.dumps(expectations, indent=1, ensure_ascii=False) + "\n", encoding="utf-8")
    print("wrote %d fixtures to %s" % (len(expectations["fixtures"]), out))


if __name__ == "__main__":
    self_check()
    main()
