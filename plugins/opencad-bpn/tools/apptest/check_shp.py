"""Check the shapefile and AutoCAD-keys runs of run.sh with independent tools.

    python3 check_shp.py <work folder>

Shapefiles are read back by GDAL (ogrinfo, ogr2ogr) and compared with the
GDAL-made sources in shapely; coordinate systems by PROJ (pyproj); drawings
by ezdxf. Prints PASS or the failures, exit code 1 on FAIL.
"""
import json
import os
import re
import subprocess
import sys

import ezdxf
from pyproj import CRS, Transformer
from shapely.geometry import shape, Point
from shapely.ops import unary_union

W = sys.argv[1]
OUT = os.path.join(W, "out")
SHP = os.path.join(W, "shp")
failures = []


def bad(*a):
    failures.append(" ".join(str(x) for x in a))
    print("  FAIL", *a)


def log(name):
    return open(os.path.join(W, name + ".log"), encoding="utf-8").read()


def need(name, *texts):
    text = log(name)
    for t in texts:
        if t not in text:
            bad(f"{name}.log lacks: {t}")


def as_geojson(path, epsg=None):
    """Read a shapefile with GDAL, reprojected by PROJ from its own .prj."""
    tmp = os.path.join(W, "tmp.geojson")
    if os.path.exists(tmp):
        os.remove(tmp)
    args = ["ogr2ogr", "-q", "-f", "GeoJSON", "-lco", "COORDINATE_PRECISION=10"]
    if epsg:
        args += ["-t_srs", f"EPSG:{epsg}"]
    r = subprocess.run(args + [tmp, path], capture_output=True, text=True)
    if r.returncode or "ERROR" in r.stderr:
        bad(f"GDAL could not read {os.path.basename(path)}: {r.stderr.strip()}")
        return []
    return json.load(open(tmp, encoding="utf-8"))["features"]


def ogrinfo_clean(path):
    r = subprocess.run(["ogrinfo", "-ro", "-al", "-so", path], capture_output=True, text=True)
    if r.returncode or "ERROR" in r.stderr or "Warning" in r.stderr:
        bad(f"ogrinfo complains about {os.path.basename(path)}: {r.stderr.strip()}")
    return r.stdout


def prj_epsg(path):
    text = open(path[:-4] + ".prj", encoding="ascii").read()
    crs = CRS.from_wkt(text)
    # Same projection as the EPSG one, checked by transforming a point too.
    code = crs.to_epsg(min_confidence=25)
    return code, crs


# The reference: the parcels as made, in TM-3 48.2.
src = json.load(open(os.path.join(SHP, "src.geojson"), encoding="utf-8"))["features"]


def key(props):
    return props.get("NIB") or props.get("PEMILIK") or "(no NIB, no owner)"


SRC = {key(f["properties"]): (f["properties"], shape(f["geometry"])) for f in src}
TOL = 0.0001  # metres: two conversions by the plugin, checked by PROJ (measured: under 0.01 mm)


def check_parcels(name, epsg, latin=False, tol=TOL):
    path = os.path.join(OUT, f"{name}_back.shp")
    if not os.path.exists(path):
        bad(f"{name}: no {os.path.basename(path)}")
        return
    for ext in ("shx", "dbf", "prj", "cpg"):
        if not os.path.exists(path[:-3] + ext):
            bad(f"{name}: no .{ext}")
    info = ogrinfo_clean(path)
    if "Geometry: Polygon" not in info:
        bad(f"{name}: not a polygon layer")
    code, crs = prj_epsg(path)
    if code != epsg:
        bad(f"{name}: .prj is EPSG:{code}, expected {epsg}")
    t1 = Transformer.from_crs(crs, 4326, always_xy=True)
    t2 = Transformer.from_crs(epsg, 4326, always_xy=True)
    a, b = t1.transform(236000, 817000), t2.transform(236000, 817000)
    if max(abs(a[0] - b[0]), abs(a[1] - b[1])) > 1e-10:
        bad(f"{name}: .prj does not project like EPSG:{epsg}")
    # LUAS and KELILING are the drawing's own grid figures, so they are
    # checked on the file as written.
    for f in as_geojson(path):
        p, pg = f["properties"], shape(f["geometry"])
        if abs(float(p["LUAS"]) - pg.area) > 0.0006 + 1e-9 * pg.area:
            bad(f"{name}: {key(p)} LUAS {p['LUAS']} vs {pg.area:.4f}")
        if abs(float(p["KELILING"]) - pg.length) > 0.0006:
            bad(f"{name}: {key(p)} KELILING {p['KELILING']} vs {pg.length:.4f}")
    # Back into 48.2 by PROJ, from the .prj the plugin wrote.
    feats = as_geojson(path, 23834)
    got = {}
    for f in feats:
        p = f["properties"]
        got.setdefault(key(p), []).append((p, shape(f["geometry"])))
    if sorted(got) != sorted(SRC):
        bad(f"{name}: features {sorted(got)} vs {sorted(SRC)}")
        return
    if len(feats) != 5:
        bad(f"{name}: {len(feats)} features, expected 5 (the two-piece parcel as two)")
    for k, (sp, sg) in SRC.items():
        parts = got[k]
        g = unary_union([pg for _, pg in parts])
        diff = g.symmetric_difference(sg).area
        haus = g.hausdorff_distance(sg)
        if haus > tol or diff > tol * sg.length:
            bad(f"{name}: {k} moved: Hausdorff {haus:.4f} m, difference {diff:.5f} m²")
        if len(sg.geoms if sg.geom_type == "MultiPolygon" else [sg]) != len(parts):
            bad(f"{name}: {k} has {len(parts)} feature(s)")
        for p, pg in parts:
            if pg.geom_type != "Polygon" or len(pg.interiors) != len(sg.geoms[0].interiors if sg.geom_type == "MultiPolygon" else sg.interiors):
                bad(f"{name}: {k} lost or gained a hole")
            want_owner = sp["PEMILIK"].replace(" 林", "") if latin else sp["PEMILIK"]
            if p.get("PEMILIK") != want_owner:
                bad(f"{name}: {k} PEMILIK {p.get('PEMILIK')!r} vs {want_owner!r}")
            if (p.get("KET") or "") != sp["KET"]:
                bad(f"{name}: {k} KET {p.get('KET')!r} vs {sp['KET']!r}")
            if int(p["TAHUN"]) != sp["TAHUN"] or abs(float(p["HARGA"]) - sp["HARGA"]) > 1e-9:
                bad(f"{name}: {k} TAHUN/HARGA {p['TAHUN']} {p['HARGA']}")
            if (p.get("NIB") or None) != sp["NIB"]:
                bad(f"{name}: NIB {p.get('NIB')!r} vs {sp['NIB']!r}")


def check_drawing(name, zone_epsg=23834, epsg_src=23834):
    d = ezdxf.readfile(os.path.join(OUT, name + ".dxf"))
    msp = d.modelspace()
    polys = [e for e in msp.query("LWPOLYLINE") if e.dxf.layer == "BPN_BIDANG"]
    if len(polys) != 6:
        bad(f"{name}.dxf: {len(polys)} parcel polylines, expected 6 (5 boundaries and a hole)")
    for e in polys:
        if not e.closed or not e.has_xdata("BPN_SHP"):
            bad(f"{name}.dxf: parcel polyline {e.dxf.handle} not closed or without BPN_SHP XDATA")
    nibs = sorted(e.dxf.text for e in msp.query("TEXT MTEXT") if e.dxf.layer == "BPN_NIB")
    want = sorted(["31.71.01.01.00101", "31.71.01.01.00102", "31.71.01.01.00102", "31.71.01.01.00103"])
    if nibs != want:
        bad(f"{name}.dxf: NIB labels {nibs}")
    # Each label inside its parcel and out of the courtyard.
    shapes = [shape({"type": "Polygon", "coordinates": [[(p[0], p[1]) for p in e.get_points("xy")]]}) for e in polys]
    for t in msp.query("TEXT"):
        if t.dxf.layer != "BPN_NIB":
            continue
        at = Point(t.dxf.align_point[0], t.dxf.align_point[1]) if t.dxf.hasattr("align_point") else Point(t.dxf.insert[0], t.dxf.insert[1])
        inside = [s for s in shapes if s.contains(at)]
        if len(inside) != 1:
            bad(f"{name}.dxf: NIB {t.dxf.text} at {at} lies in {len(inside)} rings (courtyard?)")


print("Shapefiles:")
for name, epsg in (("p482", 23834), ("p491", 23834), ("p4326", 23834), ("putm", 23834), ("pnoprj", 23834), ("latin1", 23834)):
    check_parcels(name, epsg, latin=(name == "latin1"))
    check_drawing(name)
need("p491", "TM-3 zone 49.1 converted to TM-3 48.2")
need("p4326", "converted to TM-3 48.2")
need("putm", "converted to TM-3 48.2")
need("pnoprj", "no .prj")
need("p482", "1 hole", "multi-part", "1 hole(s) written inside their parcels", "have no NIB label inside")

# Zone taken from the file: the drawing becomes 49.1 and the export matches
# the 49.1 source point for point, without any conversion.
check_parcels("auto", 23835)
need("auto", "Drawing zone set to TM-3 49.1")
a = {key(f["properties"]): shape(f["geometry"]) for f in as_geojson(os.path.join(SHP, "p491.shp"))}
back = {}
for f in as_geojson(os.path.join(OUT, "auto_back.shp")):
    back.setdefault(key(f["properties"]), []).append(shape(f["geometry"]))
for k, s in a.items():
    g = unary_union(back.get(k, []))
    if g.is_empty or g.hausdorff_distance(s) > 1e-6:
        bad("auto: geometry changed", k)

# Refusals and the other kinds.
need("shpmix", "already exist", "Replaced", "missing.shp", "src.geojson")
again = as_geojson(os.path.join(OUT, "again.shp"))
if len(again) != 5:
    bad("again.shp after REPLACE:", len(again), "features")
pts = as_geojson(os.path.join(OUT, "pts_back.shp"))
info = ogrinfo_clean(os.path.join(OUT, "pts_back.shp"))
if "Geometry: 3D Point" not in info:
    bad("pts_back.shp is not PointZ")
want_pts = {"BT1": (236000.123, 817000.456, 12.5), "BT2": (236040, 817000, 12.75), "BT3": (236040, 817030, 13.0)}
got_pts = {f["properties"]["NAMA"]: (f["geometry"]["coordinates"], f["properties"]) for f in pts}
if sorted(got_pts) != sorted(want_pts):
    bad("points", sorted(got_pts))
for n, (x, y, z) in want_pts.items():
    if n not in got_pts:
        continue
    c, p = got_pts[n]
    if max(abs(c[0] - x), abs(c[1] - y), abs(c[2] - z)) > 1e-9:
        bad("point", n, c)
    if abs(p["X"] - x) > 0.0005 or abs(p["Y"] - y) > 0.0005 or abs(p["Z"] - z) > 0.0005 or p.get("KODE") != "BT":
        bad("point attributes", n, p)
d = ezdxf.readfile(os.path.join(OUT, "shpmix.dxf"))
msp = d.modelspace()
lines = [e for e in msp.query("LWPOLYLINE") if e.dxf.layer == "SHP_LINES"]
if len(lines) != 3 or any(e.closed or not e.has_xdata("BPN_SHP") for e in lines):
    bad("lines:", len(lines), "open polylines with XDATA expected 3")
if sorted(len(e) for e in lines) != [2, 2, 3]:
    bad("line vertices", sorted(len(e) for e in lines))

# ── AutoCAD keys and aliases ─────────────────────────────────────────────
print("AutoCAD keys:")
accel = "CTRL"


def bindings(tag):
    return {k.upper(): v.upper() for k, v in json.load(open(os.path.join(W, "settings.json." + tag)))["shortcuts"]["bindings"].items()}


def aliases(tag):
    out = {}
    for line in open(os.path.join(W, "ocad.pgp." + tag), encoding="utf-8").read().splitlines():
        line = line.split(";")[0].strip()
        if "," in line:
            a, t = line.split(",", 1)
            out[a.strip().upper()] = t.strip().lstrip("*").strip().upper()
    return out


before, applied, removed = bindings("before"), bindings("applied"), bindings("removed")
# The user bound Ctrl+B to snap themselves and cleared the host's Ctrl+Q.
if before.get(f"{accel}+B") != "SNAP" or f"{accel}+Q" in before:
    bad("the user's own keys were not set up:", before.get(f"{accel}+B"), before.get(f"{accel}+Q"))
for tag, b in (("APPLY", applied), ("REMOVE", removed)):
    if b.get(f"{accel}+B") != "SNAP":
        bad(f"after {tag} the user's Ctrl+B is {b.get(f'{accel}+B')}")
    if f"{accel}+Q" in b:
        bad(f"{tag} brought back Ctrl+Q, which the user cleared")
added = {"2": "ADCENTER", "3": "TOOLPALETTES", "4": "SHEETSET", "8": "QUICKCALC", "D": "TOGGLEDUCS",
         "E": "ISOPLANE", "G": "GRID", "J": "FINALIZE", "L": "ORTHO", "M": "FINALIZE", "U": "POLAR",
         "SHIFT+P": "QUICKPROPERTIES"}
for k, c in added.items():
    if f"{accel}+{k}" in before:
        bad("the host already binds", k)
    if applied.get(f"{accel}+{k}") != c:
        bad(f"after APPLY {accel}+{k} is {applied.get(f'{accel}+{k}')}, not {c}")
    if f"{accel}+{k}" in removed:
        bad(f"after REMOVE {accel}+{k} is still bound")
changed = {k: (before.get(k), v) for k, v in applied.items() if before.get(k) != v and k.split("+", 1)[-1] not in added}
changed = {k: v for k, v in changed.items() if k[len(accel) + 1:] not in added}
if changed:
    bad("APPLY changed keys it should keep:", changed)
if applied.get(f"{accel}+F") != "FIND":
    bad("APPLY took Ctrl+F from FIND")
if removed != before:
    bad("REMOVE did not restore the bindings:", {k: (before.get(k), removed.get(k)) for k in set(before) | set(removed) if before.get(k) != removed.get(k)})
need("keys", "Kept: Ctrl+F is FIND", "Ctrl+2 ADCENTER", "12 AutoCAD key(s) set", "Ctrl+Q (cleared by you)", "AutoCAD alias(es) added", "No AutoCAD key is missing", "starts again")
a0, a1 = aliases("before"), aliases("applied")
new = {k: v for k, v in a1.items() if a0.get(k) != v}
missing_before = [a for a in ("DTEXT", "-LA", "3P", "LS", "-H", "-T", "DC", "MREDO") if a not in a0]
if missing_before != ["DTEXT", "-LA", "3P", "LS", "-H", "-T", "DC", "MREDO"]:
    bad("the host already had some of the aliases:", [a for a in ("DTEXT", "-LA", "3P") if a in a0])
if any(k in a0 for k in new):
    bad("APPLY changed an existing alias:", [k for k in new if k in a0])
if len(new) != 45 or new.get("DTEXT") != "TEXT" or new.get("-LA") != "-LAYER" or new.get("3P") != "3DPOLY":
    bad("APPLY added", len(new), "aliases:", new)
if not open(os.path.join(W, "ocad.pgp.applied"), encoding="utf-8").read().startswith(
        open(os.path.join(W, "ocad.pgp.before"), encoding="utf-8").read()):
    bad("APPLY did not keep the alias file as it was")
if aliases("restarted") != a1:
    bad("the host changed the aliases on restart")
if "; BPNKEYS" not in open(os.path.join(W, "ocad.pgp.restarted"), encoding="utf-8").read():
    bad("the host dropped the BPNKEYS lines on restart")
if open(os.path.join(W, "ocad.pgp.removed"), encoding="utf-8").read() != open(os.path.join(W, "ocad.pgp.before"), encoding="utf-8").read():
    bad("REMOVE did not restore the alias file")
if open(os.path.join(W, "ocad.pgp.bpnkeys-bak"), encoding="utf-8").read() != open(os.path.join(W, "ocad.pgp.before"), encoding="utf-8").read():
    bad("the alias backup is not the file as it was")
rec_a, rec_r = (json.load(open(os.path.join(W, "bpnkeys.json." + t))) for t in ("applied", "removed"))
if sorted(k["key"] for k in rec_a["keys"]) != sorted(f"{accel}+{k}" for k in added) or any(k["before"] for k in rec_a["keys"]):
    bad("bpnkeys.json after APPLY:", rec_a["keys"])
if rec_r["keys"] or len(rec_a["aliases"]) != 45 or len(rec_r["aliases"]) != 45:
    bad("bpnkeys.json after REMOVE:", rec_r)
d = ezdxf.readfile(os.path.join(OUT, "aliases.dxf"))
if "ALIASTEST" not in d.layers or d.header.get("$CLAYER") != "ALIASTEST":
    bad("-LA did not make and set layer ALIASTEST")
p3 = [e for e in d.modelspace().query("POLYLINE") if e.is_3d_polyline]
if len(p3) != 1 or [tuple(v.dxf.location) for v in p3[0].vertices] != [(236000, 817000, 0), (236010, 817000, 1), (236010, 817010, 2)]:
    bad("3P did not draw the 3D polyline:", [[tuple(v.dxf.location) for v in p.vertices] for p in p3])

if failures:
    print(f"FAIL: {len(failures)} check(s) failed")
    sys.exit(1)
print("PASS: shapefiles and AutoCAD keys")
