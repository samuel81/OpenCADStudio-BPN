"""Check what the BPN commands wrote in the real app, with tools that share no
code with the plugin: ezdxf reads the saved drawings, shapely measures, PROJ
(pyproj) converts coordinates and gdalinfo says where each picture belongs.

    python3 check.py WORK_FOLDER

WORK_FOLDER is the folder run.sh filled. Prints every failure and exits 1 if
there is any.
"""
import json
import math
import os
import re
import subprocess
import sys

import ezdxf
from pyproj import CRS, Proj, Transformer
from shapely.geometry import Point, Polygon

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from ref import parcel_polygon, ring_points  # noqa: E402

W = sys.argv[1]
EXP = json.load(open(os.path.join(W, "bpn_test.dxf.json")))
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


def drawing(name):
    return ezdxf.readfile(os.path.join(W, "out", name + ".dxf"))


def where(e):
    """Where a text sits: its alignment point when it is aligned."""
    if e.dxftype() == "TEXT" and (e.dxf.halign or e.dxf.valign):
        p = e.dxf.align_point
    else:
        p = e.dxf.insert
    return Point(p.x, p.y)


def texts(msp, layer):
    return [(e.plain_text(), where(e)) for e in msp.query(f'TEXT MTEXT[layer=="{layer}"]')]


def number(t):
    """'1.234,56' or '934,99' -> float."""
    return float(t.replace(".", "").replace(",", "."))


def untouched_extras(d, what):
    blk = [(e.dxftype(), e.dxf.layer) for e in d.blocks.get("KAVLING")]
    if blk != [("LWPOLYLINE", "BPN_BIDANG"), ("TEXT", "BPN_NIB")]:
        bad(what, "block KAVLING changed:", blk)
    paper = [(e.dxftype(), [tuple(p) for p in e.get_points("xy")]) for e in d.paperspace()]
    if paper != [("LWPOLYLINE", [(0, 0), (100, 0), (100, 50), (0, 50)])]:
        bad(what, "paper space changed:", paper)


# ── 1. BPNCHECK on the untouched drawing ─────────────────────────────────
print("1. BPNCHECK finds exactly the problems planted in the drawing")
need("check", "Loaded plugin: BPN Bidang Tanah", "BPN layers: 13 in all, 11 added now:",
     "BPNCHECK: 14 parcel(s), 13 NIB label(s), 12 neighbour pair(s)")
tally = re.findall(r"^  (\S.*?/ .+?)  +(\d+)(.*)$", log("check").split("BPNCHECK:")[1], re.M)
tally = {name.strip(): (int(n), rest.strip()) for name, n, rest in tally}
want_tally = {
    "titik ganda / duplicate vertex": (1, ""),
    "tumpang tindih / overlap": (1, ""),
    "celah / gap or sliver": (4, "corner(s), between 1 pair(s) of parcels"),
    "tanpa NIB / no NIB label": (1, ""),
}
if tally != want_tally:
    bad("BPNCHECK tally", tally)
need("check", "BPNLUAS: working on the 6 selected parcel(s) only. Clear the selection (Esc) to work on every parcel.")

d = drawing("check")
marks = [(e.dxf.center.x, e.dxf.center.y) for e in d.modelspace().query('CIRCLE[layer=="BPN_ERROR"]')]
P = EXP["parcels"]
want_marks = {"duplicate vertex": [tuple(P["dupclose"]["pts"][0])]}
g1, g2 = P["gap1"]["pts"], P["gap2"]["pts"]
want_marks["gap"] = [tuple(g1[1]), tuple(g1[2]), tuple(g2[0]), tuple(g2[3])]
left = list(marks)
for kind, pts in want_marks.items():
    for p in pts:
        hit = [m for m in left if math.dist(m, p) < 1e-6]
        if not hit:
            bad("no", kind, "marker at", p)
        else:
            left.remove(hit[0])
overlap = parcel_polygon(P["ovl1"]).intersection(parcel_polygon(P["ovl2"]))
nonib = parcel_polygon(P["nonib"])
for poly, kind in [(overlap, "overlap"), (nonib, "no NIB")]:
    hit = [m for m in left if poly.buffer(1e-6).contains(Point(m))]
    if len(hit) != 1:
        bad(kind, "markers", hit)
    else:
        left.remove(hit[0])
if left:
    bad("markers where nothing is wrong:", left)
untouched_extras(d, "BPNCHECK")

# ── 2. The annotation pass ───────────────────────────────────────────────
print("2. Clean, centroid, NIB, area list, area labels, side lengths, corner numbers")
need("annotate", "removed 1 duplicate vertex(es)", "BPNCENTROID: 14 centroid(s)",
     "numbered 1 parcel(s): 317101000100021 … 317101000100021",
     "BPNDIM: 50 side length(s) on BPN_JARAK; 6 side(s) shared by two parcels are written once.",
     "43 new boundary mark(s)",
     "BPNAREA: working on the 4 selected parcel(s) only.")
d = drawing("annotate")
m = d.modelspace()
byh = {e.dxf.handle: e for e in m}
polys, verts = {}, {}
for tag, p in P.items():
    e = byh.get(p["handle"])
    if e is None:
        bad("parcel", tag, "is gone")
        continue
    v = list(e.get_points("xyb"))
    if len(v) > 1 and math.dist(v[0][:2], v[-1][:2]) < 1e-9:
        bad(tag, "still repeats its first vertex at the end")
    bulges = {i: x[2] for i, x in enumerate(v) if x[2]}
    if bulges != {int(k): b for k, b in p["bulges"].items()}:
        bad(tag, "arcs changed:", bulges)
    verts[tag] = v
    polys[tag] = Polygon(ring_points([x[:2] for x in v], {str(k): b for k, b in bulges.items()}))


def owners(pt):
    return [t for t, pl in polys.items() if pl.contains(pt)]


# NIB: every parcel has exactly one; the new one follows the highest (…00020,
# written as underlined MTEXT)
nib_of = {}
for t, pt in texts(m, "BPN_NIB"):
    for tag in owners(pt):
        nib_of.setdefault(tag, []).append(t)
for tag in polys:
    if len(nib_of.get(tag, [])) != 1:
        bad(tag, "NIB labels:", nib_of.get(tag))
if nib_of.get("nonib") != ["317101000100021"]:
    bad("the new NIB should be 317101000100021, got", nib_of.get("nonib"))
# area list (the first full BPNAREA) against shapely
listing = log("annotate").split("BPNNIB:")[1].split("BPNLUAS:")[0]
rows = {n: (number(a), number(k)) for n, a, k in re.findall(r"^(3171\d{11})\s+([\d.,]+)\s+([\d.,]+)$", listing, re.M)}
total = 0.0
for tag, pl in polys.items():
    nib = (nib_of.get(tag) or [""])[0]
    if nib not in rows:
        bad(tag, "missing from the area list")
        continue
    total += round(pl.area, 2)
    if abs(rows[nib][0] - round(pl.area, 2)) > 1e-9 or abs(rows[nib][1] - round(pl.length, 2)) > 1e-9:
        bad(tag, "area/perimeter listed", rows[nib], "shapely", round(pl.area, 4), round(pl.length, 4))
tot = re.search(r"Total 14 parcel\(s\): ([\d.,]+) m²", listing)
if not tot or abs(number(tot.group(1)) - round(total, 2)) > 0.011:
    bad("total area", tot and tot.group(1), "sum of shapely areas", round(total, 2))
# centroids: one point inside each parcel
count = {}
for e in m.query('POINT[layer=="BPN_CENTROID"]'):
    for tag in owners(Point(e.dxf.location.x, e.dxf.location.y)):
        count[tag] = count.get(tag, 0) + 1
for tag in polys:
    if count.get(tag, 0) < 1:
        bad(tag, "has no centroid inside it")
# area labels: inside the parcel, value = shapely area
labels = texts(m, "BPN_LUAS")
if len(labels) != 14:
    bad("area labels:", len(labels))
for t, pt in labels:
    o = [x for x in owners(pt) if x not in ("ovl1", "ovl2")] or owners(pt)
    v = number(re.sub(r"[^0-9.,]", "", t.split("m")[0]))
    if len(o) != 1 or abs(v - round(polys[o[0]].area, 2)) > 1e-9:
        bad("area label", t, "in", o)


# side lengths: every distinct side labelled once, with its arc or chord length
def side_key(a, b, bg):
    ka, kb = (round(a[0] * 1000), round(a[1] * 1000)), (round(b[0] * 1000), round(b[1] * 1000))
    return (ka, kb, round(bg * 1e6)) if ka <= kb else (kb, ka, round(-bg * 1e6))


sides = {}
for tag, v in verts.items():
    for i in range(len(v)):
        a, b = v[i], v[(i + 1) % len(v)]
        c = math.dist(a[:2], b[:2])
        if c == 0:
            continue
        bg = a[2]
        mid, length = ((a[0] + b[0]) / 2, (a[1] + b[1]) / 2), c
        if bg:
            th = 4 * math.atan(abs(bg))
            length = c / (2 * math.sin(th / 2)) * th
            s = bg * c / 2
            mid = (mid[0] + (b[1] - a[1]) / c * s, mid[1] - (b[0] - a[0]) / c * s)
        sides.setdefault(side_key(a, b, bg), (length, mid))
per_side = {}
for t, pt in texts(m, "BPN_JARAK"):
    k = min(sides, key=lambda k: math.dist(sides[k][1], (pt.x, pt.y)))
    per_side[k] = per_side.get(k, 0) + 1
    if math.dist(sides[k][1], (pt.x, pt.y)) > 3 or abs(number(t) - round(sides[k][0], 2)) > 1e-9:
        bad("side length", t, "nearest side", round(sides[k][0], 4))
if len(sides) != 50 or len(per_side) != 50 or max(per_side.values()) != 1:
    bad("sides", len(sides), "labelled", len(per_side), "most labels on one side", max(per_side.values()))
# corner numbers: 1..n clockwise from the northernmost corner, inside the parcel
nums = texts(m, "BPN_NO_TITIK")
for tag, v in verts.items():
    pts = [x[:2] for x in v]
    order = pts[::-1] if Polygon(pts).exterior.is_ccw else pts[:]
    top = max(range(len(order)), key=lambda i: (order[i][1], -order[i][0]))
    order = order[top:] + order[:top]
    got = []
    for c in order:
        inside = sorted((math.dist(c, (pt.x, pt.y)), t) for t, pt in nums if polys[tag].contains(pt))
        got.append(inside[0][1] if inside else None)
    if got != [str(i + 1) for i in range(len(order))]:
        bad(tag, "corner numbers read", got)
corners = {(round(x[0], 3), round(x[1], 3)) for v in verts.values() for x in v}
nmarks = len(m.query('POINT[layer=="BPN_TITIK_BATAS"]'))
if len(corners) != 43 or nmarks != 43:
    bad("boundary marks", nmarks, "distinct corners", len(corners))
untouched_extras(d, "annotation")

# ── 3. Survey points ─────────────────────────────────────────────────────
print("3. CSV import, lat/long, polar, azimuth, offset and two-distance points")
mx, my = Transformer.from_crs(4755, 23834, always_xy=True).transform(106.827153, -6.175392)
want = {
    "BT1": (236000, 817000, 12.5), "BT2": (236020, 817000, 12.45), "BT3": (236020, 817010, 12.6),
    "BT4": (236000, 817010, 12.55), "MONAS": (mx, my, 0), "P1": (236010, 817000, 0),
    "P2": (236010, 817010, 0), "P3": (236010, 817010, 0),
    "AZ1": (236000 + 100 * math.sin(math.radians(30)), 817000 + 100 * math.cos(math.radians(30)), 0),
    "O1": (236005, 816997, 0), "O2": (236005, 817003, 0),
    "T1": (236010, 817000 + math.sqrt(12.5**2 - 10**2), 0), "T2": (236010, 817000 - math.sqrt(12.5**2 - 10**2), 0),
}
m = drawing("points").modelspace()
pts = [e.dxf.location for e in m.query('POINT[layer=="BPN_TITIK_UKUR"]')]
names = [(e.dxf.text, e.dxf.insert) for e in m.query('TEXT[layer=="BPN_NAMA_TITIK"]')]
if len(pts) != len(want) or sorted(n for n, _ in names) != sorted(want):
    bad("points", len(pts), "names", sorted(n for n, _ in names))
for n, at in names:
    if n not in want:
        continue
    p = min(pts, key=lambda p: math.dist((p.x, p.y), (at.x, at.y)))
    x, y, z = want[n]
    # 0.6 mm: MONAS is compared with PROJ, the rest are exact
    if math.dist((p.x, p.y), (x, y)) > 0.0006 or abs(p.z - z) > 1e-9:
        bad(n, "is at", (p.x, p.y, p.z), "expected", (x, y, z))
need("points", "too many values in '270 5 7 TOO'", "the two circles do not meet")
conv = re.search(r"MONAS: .*convergence (-?)(\d+)°(\d+)'([\d.]+)\"", log("points"))
gamma = Proj(CRS(23834)).get_factors(106.827153, -6.175392).meridian_convergence
if not conv:
    bad("BPNGEO printed no convergence")
else:
    v = int(conv.group(2)) + int(conv.group(3)) / 60 + float(conv.group(4)) / 3600
    v = -v if conv.group(1) else v
    if abs(v - gamma) > 0.051 / 3600:
        bad("convergence", v, "PROJ", gamma)

# ── 4. Basemaps ──────────────────────────────────────────────────────────
print("4. Basemaps placed where GDAL puts them; wrong ones refused")
need("images",
     "the image is in TM-3 49.1, but the drawing is in 48.2, so it would not line up. Nothing was attached.",
     "the image is in EPSG:4326 (latitude/longitude), not the drawing's TM-3 48.2 (EPSG:23834). Nothing was attached.",
     "noproj.tif has no georeference (no GeoTIFF tags and no world file)",
     "using the GeoTIFF converted earlier",
     "gdal_translate failed", "many GDAL builds have no ECW driver")
d = drawing("images")
placed = []
for e in d.modelspace().query("IMAGE"):
    f = e.image_def.dxf.filename
    placed.append(os.path.basename(f))
    w, h = e.dxf.image_size.x, e.dxf.image_size.y
    ins, u, v = e.dxf.insert, e.dxf.u_pixel, e.dxf.v_pixel
    # DXF: the insertion point is the bottom-left corner; row 0 is at the top
    ul = (ins.x + v.x * h, ins.y + v.y * h)
    lr = (ins.x + u.x * w, ins.y + u.y * w)
    info = json.loads(subprocess.check_output(["gdalinfo", "-json", f]))
    gt, (gw, gh) = info["geoTransform"], info["size"]
    gul = (gt[0], gt[3])
    glr = (gt[0] + gw * gt[1] + gh * gt[2], gt[3] + gw * gt[4] + gh * gt[5])
    if (gw, gh) != (w, h) or math.dist(ul, gul) > 1e-6 or math.dist(lr, glr) > 1e-6:
        bad(os.path.basename(f), "corners", ul, lr, "GDAL", gul, glr)
    if e.dxf.layer != "BPN_PETA_DASAR":
        bad(os.path.basename(f), "on layer", e.dxf.layer)
if sorted(placed) != sorted(["z482.tif", "z482_jp2_bpn.tif", "z482_jp2_bpn.tif", "z482.png", "rot.png", "pip.tif"]):
    bad("pictures placed:", placed)
# pip.tif is PixelIsPoint: without the half-pixel shift it would sit at 236000.5
raw = subprocess.check_output(["gdalinfo", os.path.join(W, "img", "pip.tif")],
                              env=dict(os.environ, GTIFF_POINT_GEO_IGNORE="YES"), text=True)
if "Origin = (236000.5" not in raw:
    bad("pip.tif is not really PixelIsPoint, so the shift was not tested")
if d.header.get("$CLAYER", "0") != "0":
    bad("BPNBASEMAP changed the current layer to", d.header.get("$CLAYER"))

# ── 5. Change of zone ────────────────────────────────────────────────────
print("5. BPNREZONE 48.2 -> 49.1 against PROJ")
need("rezone", "BPNREZONE: converted the whole drawing from 48.2 to 49.1",
     "not moved: 2 image(s). An image cannot be shifted into another zone: reproject it with gdalwarp -t_srs EPSG:23835",
     "ZONE          49.1 (EPSG:23835")
T = Transformer.from_crs(23834, 23835, always_xy=True)
a, b = drawing("before_rezone"), drawing("rezone")
A = {e.dxf.handle: e for e in a.modelspace()}
B = {e.dxf.handle: e for e in b.modelspace()}
worst, checked = 0.0, 0


def moved(p, q, what):
    global worst, checked
    x, y = T.transform(p[0], p[1])
    dd = math.hypot(x - q[0], y - q[1])
    worst, checked = max(worst, dd), checked + 1
    if dd > 0.001:
        bad(what, "is", round(dd, 4), "m from where PROJ puts it")


def turned(p, ang, ang2, what):
    x0, y0 = T.transform(p[0], p[1])
    x1, y1 = T.transform(p[0] + math.cos(ang), p[1] + math.sin(ang))
    if abs((ang2 - math.atan2(y1 - y0, x1 - x0) + math.pi) % (2 * math.pi) - math.pi) > 1e-6:
        bad(what, "is turned wrongly")


if len(A) != len(B):
    bad("entities before", len(A), "after", len(B))
for h, e in A.items():
    f, t = B.get(h), e.dxftype()
    if f is None:
        bad(t, h, "is gone")
    elif t == "LWPOLYLINE":
        for p, q in zip(e.get_points("xyb"), f.get_points("xyb")):
            moved(p, q, "polyline " + h)
            if p[2] != q[2]:
                bad("polyline", h, "arc changed")
    elif t == "POINT":
        moved(e.dxf.location, f.dxf.location, "point " + h)
    elif t == "LINE":
        moved(e.dxf.start, f.dxf.start, "line " + h)
        moved(e.dxf.end, f.dxf.end, "line " + h)
    elif t == "TEXT":
        moved(e.dxf.insert, f.dxf.insert, "text " + h)
        if e.dxf.hasattr("align_point"):
            moved(e.dxf.align_point, f.dxf.align_point, "text " + h)
        turned(e.dxf.insert, math.radians(e.dxf.rotation), math.radians(f.dxf.rotation), "text " + h)
    elif t == "MTEXT":
        moved(e.dxf.insert, f.dxf.insert, "mtext " + h)
    elif t == "INSERT":
        moved(e.dxf.insert, f.dxf.insert, "block " + h)
        turned(e.dxf.insert, math.radians(e.dxf.rotation), math.radians(f.dxf.rotation), "block " + h)
    elif t == "IMAGE":
        if tuple(e.dxf.insert) != tuple(f.dxf.insert):
            bad("an image was shifted")
    else:
        bad("no check for", t)
untouched_extras(b, "rezone")
print(f"   {checked} positions, worst difference from PROJ {worst * 1000:.4f} mm")

# ── 6. Coordinate label, coordinate table, classic look, KKP stub ────────
print("6. Coordinate label with lat/long, coordinate table, classic look, KKP")
d = drawing("table")
m = d.modelspace()
lab = [t for t, _ in texts(m, "BPN_LABEL_KOORDINAT")]
lon, lat = Transformer.from_crs(23834, 4755, always_xy=True).transform(236000, 817000)


def dms(v):
    s = round(abs(v) * 3600, 3)
    dd, rest = divmod(s, 3600)
    mm, ss = divmod(rest, 60)
    return f"{int(dd)}°{int(mm):02d}'{ss:06.3f}\""


want_lab = ["X = 236000,000", "Y = 817000,000", dms(lat) + (" S" if lat < 0 else " N"), dms(lon) + " E"]
if lab != want_lab:
    bad("coordinate label", lab, "expected", want_lab)
cells = sorted((-round(pt.y, 3), round(pt.x, 3), t) for t, pt in texts(m, "BPN_TABEL_KOORDINAT"))
g = P["grid00"]["pts"]  # (0,0) (20,0) (20,15) (0,15) from 236000, 817000
order = [g[3], g[2], g[1], g[0]]  # clockwise from the northernmost (north-west) corner
want_cells = ["No", "X (Timur)", "Y (Utara)", "Jarak (m)"]
for i, c in enumerate(order):
    nxt = order[(i + 1) % 4]
    want_cells += [str(i + 1), f"{c[0]:.3f}".replace(".", ","), f"{c[1]:.3f}".replace(".", ","),
                   f"{math.dist(c, nxt):.2f}".replace(".", ",")]
if [c[2] for c in cells] != want_cells:
    bad("coordinate table", [c[2] for c in cells])
if abs(cells[0][1] - 236300) > 1e-6:
    bad("table not at the picked corner")
need("table", "BPNTABEL: select one parcel polyline first.",
     "Classic look on: menu bar and toolbars, dark model space",
     "Classic look on: menu bar and toolbars, black model space",
     "KKP Web is not connected in this build", "BPNKKP: give a NIB of digits")
if "SETVAR" in log("table") or "did not take" in log("table"):
    bad("BPNCLASSIC echoed or failed a setting")
h = d.header
for var, val in {"$LUNITS": 2, "$LUPREC": 3, "$AUNITS": 1, "$AUPREC": 4, "$OSMODE": 175, "$INSUNITS": 6,
                 "$PDMODE": 34}.items():
    if h.get(var) != val:
        bad("BPNCLASSIC: header", var, "is", h.get(var), "not", val)

print()
if failures:
    print(f"FAIL: {len(failures)} problem(s)")
    sys.exit(1)
print("PASS: every check passed")
