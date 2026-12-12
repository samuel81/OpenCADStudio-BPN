"""Independent reference values for the test drawing (shapely + pyproj)."""
import json, math, sys
from shapely.geometry import Polygon
from ezdxf.math import bulge_to_arc, Vec2

def ring_points(pts, bulges, step=0.0005):
    out = []
    n = len(pts)
    for i in range(n):
        a, b = Vec2(pts[i]), Vec2(pts[(i + 1) % n])
        bg = float(bulges.get(str(i), bulges.get(i, 0.0)))
        out.append((a.x, a.y))
        if bg and (a - b).magnitude > 0:
            c, sa, ea, r = bulge_to_arc(a, b, bg)
            # ezdxf returns ccw from start to end angle
            span = (ea - sa) % (2 * math.pi)
            k = max(2, int(r * span / step))
            pts_arc = [Vec2(c.x + r * math.cos(sa + span * t / k), c.y + r * math.sin(sa + span * t / k)) for t in range(1, k)]
            if bg < 0:
                pts_arc = pts_arc[::-1]
            out += [(p.x, p.y) for p in pts_arc]
    return out

def parcel_polygon(p):
    pts = [tuple(x) for x in p["pts"]]
    # drop a repeated closing vertex
    if len(pts) > 1 and math.dist(pts[0], pts[-1]) < 1e-9:
        pts = pts[:-1]
    return Polygon(ring_points(pts, p["bulges"]))

if __name__ == "__main__":
    exp = json.load(open(sys.argv[1]))
    for tag, p in exp["parcels"].items():
        poly = parcel_polygon(p)
        print(f"{tag:10s} handle {p['handle']:>4s} area {poly.area:12.4f} perim {poly.length:10.4f} valid {poly.is_valid}")
