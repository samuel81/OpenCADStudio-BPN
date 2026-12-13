"""Shapefiles for the in-app test, written by GDAL's ogr2ogr (not by the plugin).

    python3 make_shp.py <folder>

Makes, in <folder>:
  src.geojson           the parcels in TM-3 48.2 (EPSG:23834), the reference
  p482.shp              the parcels as a shapefile in 48.2, UTF-8
  p491.shp              the same reprojected by PROJ to TM-3 49.1 (EPSG:23835)
  p4326.shp             ... to longitude/latitude (EPSG:4326)
  putm.shp              ... to UTM 48S (EPSG:32748)
  persil latin1.shp     48.2, Latin-1 attributes, a name with a space
  pnoprj.shp            48.2 with no .prj
  pts.shp               survey points with heights (PointZ), 48.2
  lines.shp             lines and a multi-line, 48.2
  blank.dxf             an empty drawing to import into
"""
import json
import os
import subprocess
import sys

import ezdxf

out = sys.argv[1]
os.makedirs(out, exist_ok=True)
X0, Y0 = 236000.0, 817000.0


def ring(pts):
    pts = [[X0 + x, Y0 + y] for x, y in pts]
    return pts + [pts[0]]


LONG = ("Sebelah utara berbatasan dengan jalan desa, sebelah timur dengan saluran irigasi, "
        "sebelah selatan dengan tanah milik Bapak Ahmad, sebelah barat dengan tanah wakaf masjid. ")[:240].rstrip()
# (.dbf text is padded with spaces, so no shapefile keeps trailing spaces)
parcels = [
    # A 40 x 30 m parcel with a 10 x 10 m courtyard
    ({"NIB": "31.71.01.01.00101", "PEMILIK": "Ñoño Sutrisno 林", "KET": LONG, "TAHUN": 1998, "HARGA": 1250000.5},
     {"type": "Polygon", "coordinates": [ring([(0, 0), (40, 0), (40, 30), (0, 30)]),
                                         ring([(10, 10), (10, 20), (20, 20), (20, 10)])]}),
    # one NIB in two pieces
    ({"NIB": "31.71.01.01.00102", "PEMILIK": "Hj. Siti Aminah", "KET": "dua bidang", "TAHUN": 2004, "HARGA": 0.0},
     {"type": "MultiPolygon", "coordinates": [[ring([(100, 0), (120, 0), (120, 20), (100, 20)])],
                                              [ring([(130, 0), (150, 0), (150, 20), (130, 20)])]]}),
    # an irregular parcel with an off-grid corner
    ({"NIB": "31.71.01.01.00103", "PEMILIK": "Bu Siti", "KET": "", "TAHUN": 2024, "HARGA": 987654.321},
     {"type": "Polygon", "coordinates": [ring([(200, 0), (231.257, 3.118), (236.4, 27.903), (214.77, 41.5), (198.2, 19.04)])]}),
    # no NIB yet
    ({"NIB": None, "PEMILIK": "Belum bersertipikat", "KET": "tanpa NIB", "TAHUN": 2020, "HARGA": 12.25},
     {"type": "Polygon", "coordinates": [ring([(0, 100), (25, 100), (25, 120), (0, 120)])]}),
]


def fc(features):
    return {"type": "FeatureCollection",
            "features": [{"type": "Feature", "properties": p, "geometry": g} for p, g in features]}


def dump(name, features):
    path = os.path.join(out, name)
    with open(path, "w", encoding="utf-8") as f:
        json.dump(fc(features), f, ensure_ascii=False)
    return path


def ogr(*args):
    subprocess.run(["ogr2ogr", "-q", *args], check=True)


src = dump("src.geojson", parcels)
lco = ["-lco", "ENCODING=UTF-8"]
ogr(*lco, "-a_srs", "EPSG:23834", "-nlt", "MULTIPOLYGON", os.path.join(out, "p482.shp"), src)
for name, epsg in (("p491", 23835), ("p4326", 4326), ("putm", 32748)):
    ogr(*lco, "-s_srs", "EPSG:23834", "-t_srs", f"EPSG:{epsg}", "-nlt", "MULTIPOLYGON",
        os.path.join(out, f"{name}.shp"), src)
ogr(*lco, "-a_srs", "EPSG:23834", "-nlt", "MULTIPOLYGON", os.path.join(out, "pnoprj.shp"), src)
os.remove(os.path.join(out, "pnoprj.prj"))

# Latin-1: the same parcels without the one character Latin-1 lacks.
latin = [(dict(p, PEMILIK=p["PEMILIK"].replace(" 林", "")), g) for p, g in parcels]
lsrc = dump("latin.geojson", latin)
ogr("-lco", "ENCODING=ISO-8859-1", "-a_srs", "EPSG:23834", "-nlt", "MULTIPOLYGON",
    os.path.join(out, "persil latin1.shp"), lsrc)

points = [({"NAMA": n, "KODE": "BT"}, {"type": "Point", "coordinates": [X0 + x, Y0 + y, z]})
          for n, x, y, z in (("BT1", 0.123, 0.456, 12.5), ("BT2", 40, 0, 12.75), ("BT3", 40, 30, 13.0))]
ogr(*lco, "-a_srs", "EPSG:23834", "-nlt", "POINTZ", os.path.join(out, "pts.shp"), dump("pts.geojson", points))

lines = [({"JENIS": "jalan"}, {"type": "LineString", "coordinates": [[X0, Y0 - 5], [X0 + 150, Y0 - 5]]}),
         ({"JENIS": "saluran"}, {"type": "MultiLineString",
                                 "coordinates": [[[X0 - 5, Y0], [X0 - 5, Y0 + 120]],
                                                 [[X0 + 155, Y0], [X0 + 155, Y0 + 20], [X0 + 160, Y0 + 30]]]})]
ogr(*lco, "-a_srs", "EPSG:23834", "-nlt", "MULTILINESTRING", os.path.join(out, "lines.shp"),
    dump("lines.geojson", lines))

doc = ezdxf.new("R2018")
doc.saveas(os.path.join(out, "blank.dxf"))
print("ok")
