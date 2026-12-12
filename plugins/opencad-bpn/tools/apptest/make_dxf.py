"""Build the in-app test drawing with ezdxf (independent of the plugin)."""
import json, math, sys
import ezdxf

X0, Y0 = 236000.0, 817000.0
doc = ezdxf.new("R2018", setup=True)
msp = doc.modelspace()
for name in ["BPN_BIDANG", "BPN_NIB"]:
    doc.layers.add(name)

expect = {"parcels": {}, "issues": {}}

def parcel(tag, pts, closed=True, bulges=None, nib=None, nib_at=None, mtext=False):
    pts3 = [(x, y, 0, 0, (bulges or {}).get(i, 0.0)) for i, (x, y) in enumerate(pts)]
    pl = msp.add_lwpolyline(pts3, format="xyseb", close=closed, dxfattribs={"layer": "BPN_BIDANG"})
    if nib is not None:
        at = nib_at or (sum(p[0] for p in pts) / len(pts), sum(p[1] for p in pts) / len(pts))
        if mtext:
            msp.add_mtext(nib, dxfattribs={"layer": "BPN_NIB", "insert": (at[0], at[1]), "char_height": 1.0})
        else:
            msp.add_text(nib, dxfattribs={"layer": "BPN_NIB", "insert": (at[0], at[1]), "height": 1.0})
    expect["parcels"][tag] = {"handle": pl.dxf.handle, "pts": pts, "bulges": bulges or {}, "closed": closed}
    return pl

# A: four clean neighbours (2x2 block, 20 x 15 m each).
nib = 0
for i in range(2):
    for j in range(2):
        nib += 1
        x, y = X0 + 20 * i, Y0 + 15 * j
        parcel(f"grid{i}{j}", [(x, y), (x + 20, y), (x + 20, y + 15), (x, y + 15)], nib=f"317101000100{nib:03d}")
# B: same as grid but drawn with the closing vertex repeated (common in imports).
x, y = X0 + 60, Y0
parcel("dupclose", [(x, y), (x + 12, y), (x + 12, y + 9), (x, y + 9), (x, y)], nib="317101000100005")
# C: an arc boundary (bulge 0.25 on the north side going west) shared by two neighbours above.
x, y = X0 + 100, Y0
b = 0.25
L = 40.0
parcel("arcA", [(x, y - 20), (x + L, y - 20), (x + L, y), (x, y)], bulges={2: b}, nib="317101000100006")
theta = 4 * math.atan(b)
r = (L / 2) / math.sin(theta / 2)
cx, cy = x + L / 2, y - (L / 2) / math.tan(theta / 2)
start = math.atan2(y - cy, x + L - cx)
def at(k):
    a = start + theta * k
    return (cx + r * math.cos(a), cy + r * math.sin(a))
w, m, e = at(1.0), at(0.5), at(0.0)
half = -math.tan(theta / 8)
parcel("arcB", [w, m, (m[0], y + 30), (w[0], y + 30)], bulges={0: half}, nib="317101000100007")
parcel("arcC", [m, e, (e[0], y + 30), (m[0], y + 30)], bulges={0: half}, nib="317101000100008")
# D: overlap pair (the second pushed 0.5 m into the first).
x, y = X0, Y0 + 60
parcel("ovl1", [(x, y), (x + 20, y), (x + 20, y + 15), (x, y + 15)], nib="317101000100009")
parcel("ovl2", [(x + 19.5, y), (x + 40, y), (x + 40, y + 15), (x + 19.5, y + 15)], nib="317101000100010")
# E: gap pair (3 cm apart).
x, y = X0 + 60, Y0 + 60
parcel("gap1", [(x, y), (x + 20, y), (x + 20, y + 15), (x, y + 15)], nib="317101000100011")
parcel("gap2", [(x + 20.03, y), (x + 40, y), (x + 40, y + 15), (x + 20.03, y + 15)], nib="317101000100012")
# F: underlined MTEXT NIB with the highest number, and a parcel with no NIB.
x, y = X0 + 120, Y0 + 60
parcel("mtextnib", [(x, y), (x + 20, y), (x + 20, y + 15), (x, y + 15)], nib="\\L317101000100020\\l", mtext=True)
parcel("nonib", [(x + 20, y), (x + 40, y), (x + 40, y + 15), (x + 20, y + 15)])
# G: a block definition holding a polyline on the parcel layer (block units), inserted once.
blk = doc.blocks.new(name="KAVLING")
blk.add_lwpolyline([(0, 0), (10, 0), (10, 8), (0, 8)], close=True, dxfattribs={"layer": "BPN_BIDANG"})
blk.add_text("999", dxfattribs={"layer": "BPN_NIB", "insert": (5, 4), "height": 1})
ins = msp.add_blockref("KAVLING", (X0 + 200, Y0 + 100), dxfattribs={"layer": "0", "rotation": 0})
expect["insert"] = {"handle": ins.dxf.handle, "at": [X0 + 200, Y0 + 100]}
# H: a paper-space polyline on the parcel layer.
psp = doc.paperspace()
psp.add_lwpolyline([(0, 0), (100, 0), (100, 50), (0, 50)], close=True, dxfattribs={"layer": "BPN_BIDANG"})

out = sys.argv[1]
doc.saveas(out)
json.dump(expect, open(out + ".json", "w"), indent=1)
print("wrote", out, len(expect["parcels"]), "parcels")
