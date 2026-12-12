#!/usr/bin/env bash
# Run the BPN plugin inside a real OpenCADStudio, with no window, and check
# every result with independent tools (ezdxf, shapely, PROJ, GDAL).
#
#   bash plugins/opencad-bpn/tools/apptest/run.sh <OpenCADStudio binary> <work folder>
#
# Needs: python3 with ezdxf, shapely and pyproj; the GDAL command-line tools
# (gdal_create, gdal_translate, gdalinfo). The work folder is emptied first.
# It builds and stages the plugin (debug), trusts it in a private plugins
# folder, runs six scripts and prints PASS or FAIL. Exit code 1 on FAIL.
set -euo pipefail
if [[ $# -lt 2 ]]; then
  echo "usage: $0 <OpenCADStudio binary> <work folder>" >&2
  exit 2
fi
bin=$(cd "$(dirname "$1")" && pwd)/$(basename "$1")
here=$(cd "$(dirname "$0")" && pwd)
mkdir -p "$2"
W=$(cd "$2" && pwd)

case "$W" in /|"$HOME") echo "refusing to empty $W" >&2; exit 2 ;; esac
find "$W" -mindepth 1 -delete
mkdir -p "$W/plugins" "$W/cfg" "$W/img" "$W/out"

bash "$here/../stage.sh" "$W/plugins" --debug >"$W/stage.log" 2>&1 || { tail -30 "$W/stage.log"; exit 1; }
lib=""
for f in libopencad_bpn.so libopencad_bpn.dylib opencad_bpn.dll; do
  [[ -f "$W/plugins/com.opencadstudio.bpn/$f" ]] && lib=$f
done
[[ -n $lib ]] || { echo "the staged plugin has no library" >&2; exit 1; }
sha=$(sha256sum "$W/plugins/com.opencadstudio.bpn/$lib" | cut -d' ' -f1)
printf '{"version":1,"plugins":{"com.opencadstudio.bpn":{"sha256":"%s","library":"%s","version":"0.1.0"}}}\n' \
  "$sha" "$lib" >"$W/plugins/plugin.lock.json"

python3 "$here/make_dxf.py" "$W/bpn_test.dxf" >/dev/null
bash "$here/make_images.sh" "$W/img"

save() { printf 'SAVEAS\nDXF\n%s\n' "$W/out/$1.dxf"; }

# 1. topology check alone
#    (BPNCHECK leaves its problem parcels selected, so the BPNLUAS after it
#    must say that it works on those only)
{ echo "BPNZONE 48.2"; echo "BPNLAYERS"; echo "BPNCHECK"; save check; echo "BPNLUAS"; } >"$W/check.scr"

# 2. the whole annotation pass
{
  echo "BPNZONE 48.2"
  printf '%s\n' "BPNCLEAN" "BPNCENTROID" "BPNNIB 3171010001" "BPNAREA" "BPNLUAS" "BPNDIM" "BPNNOTITIK" "BPNCHECK" "BPNAREA"
  save annotate
} >"$W/annotate.scr"

# 3. survey points
cat >"$W/points.scr" <<SCR
BPNZONE 48.2
BPNIMPORT $W/img/titik-contoh.csv
BPNGEO -6.175392 106.827153 MONAS
BPNPOLAR
236000,817000
236000,817100
90 10 P1
45 14.142136 P2
45 0 0 14.142136 P3
270 5 7 TOO

BPNPOLAR
236000,817000

30 100 AZ1

BPNORTHO
236000,817000
236020,817000
5 3 O1
5 -3 O2

BPNTRI
236000,817000
236020,817000
12.5 12.5 L T1
12.5 12.5 R T2
5 5 T3

$(save points)
SCR

# 4. basemaps (the JPEG 2000 twice: the second time reuses the converted copy)
{
  echo "BPNZONE 48.2"
  for f in z482.tif z491.tif wgs.tif noproj.tif z482.jp2 z482.jp2 fake.ecw z482.png rot.png pip.tif; do
    echo "BPNBASEMAP $W/img/$f"
  done
  save images
} >"$W/images.scr"

# 5. change zone 48.2 -> 49.1 on the drawing with points and images
{ echo "BPNZONE 48.2"; for f in z482.tif z482.png; do echo "BPNBASEMAP $W/img/$f"; done; save before_rezone; } >"$W/before_rezone.scr"
{ echo "BPNREZONE 49.1"; echo "BPNSET"; save rezone; } >"$W/rezone.scr"

# 6. coordinate label, coordinate table, classic look, KKP stub
cat >"$W/table.scr" <<SCR
BPNZONE 48.2
BPNSET LABEL_LATLON ON
BPNLABEL
236000,817000

BPNTABEL
SELECT
236010,817000

BPNTABEL
236300,817050
BPNCLASSIC
BPNCLASSIC BLACK
BPNKKP
BPNKKP NIB 12AB
$(save table)
SCR

export OCS_PLUGINS_DIR="$W/plugins" XDG_CONFIG_HOME="$W/cfg"
# --each exits 1 when any row reported an error. Several scripts make the
# plugin refuse things on purpose, so success is judged by the saved drawing
# and by check.py, not by the exit code.
run() { # script drawing
  "$bin" --each "$W/$1.scr" "$2" >"$W/$1.log" 2>&1 || true
  grep -q "^Saved: .*/out/$1.dxf" "$W/$1.log" || { echo "FAIL: $1 did not finish:"; tail -20 "$W/$1.log"; exit 1; }
}
run check "$W/bpn_test.dxf"
run annotate "$W/bpn_test.dxf"
run points "$W/bpn_test.dxf"
run images "$W/bpn_test.dxf"
run before_rezone "$W/out/points.dxf"
run rezone "$W/out/before_rezone.dxf"
run table "$W/bpn_test.dxf"
grep -q "Loaded plugin: BPN" "$W/check.log" || { echo "FAIL: the plugin did not load"; exit 1; }


# 7. Shapefiles made by GDAL: in, out again, refusals, points, lines
mkdir -p "$W/shp"
python3 "$here/make_shp.py" "$W/shp" >/dev/null
shp_round() { # name source [first line]
  {
    echo "${3:-BPNZONE 48.2}"
    echo "BPNSHPIN $2"
    echo "BPNSHPOUT $W/out/$1_back.shp"
    save "$1"
  } >"$W/$1.scr"
  run "$1" "$W/shp/blank.dxf"
}
for v in p482 p491 p4326 putm pnoprj; do shp_round "$v" "$W/shp/$v.shp"; done
shp_round latin1 "\"$W/shp/persil latin1.shp\""
shp_round auto "$W/shp/p491.shp" "BPNSET"
{
  echo "BPNZONE 48.2"
  echo "BPNSHPIN $W/shp/p482.shp"
  echo "BPNSHPOUT $W/out/again.shp"
  echo "BPNSHPOUT $W/out/again.shp"
  echo "BPNSHPOUT REPLACE $W/out/again.shp"
  echo "BPNSHPIN $W/shp/pts.shp"
  echo "BPNSHPOUT TITIK $W/out/pts_back.shp"
  echo "BPNSHPIN $W/shp/lines.shp"
  echo "BPNSHPIN $W/shp/missing.shp"
  echo "BPNSHPIN $W/shp/src.geojson"
  save shpmix
} >"$W/shpmix.scr"
run shpmix "$W/shp/blank.dxf"

# 8. AutoCAD keys and aliases: list, apply, then a fresh start that uses them
cfgdir="$W/cfg/OpenCADStudio"
[[ -f $cfgdir/ocad.pgp && -f $cfgdir/settings.json ]] || { echo "FAIL: the host wrote no ocad.pgp/settings.json"; exit 1; }
# The user's own keys first: Ctrl+B bound to snap by hand, and the host's own
# Ctrl+Q cleared. BPNKEYS must leave both as they are.
{ echo "SHORTCUTS SET CTRL+B SNAP"; echo "SHORTCUTS CLEAR CTRL+Q"; save userkeys; } >"$W/userkeys.scr"
run userkeys "$W/shp/blank.dxf"
cp "$cfgdir/ocad.pgp" "$W/ocad.pgp.before"
cp "$cfgdir/settings.json" "$W/settings.json.before"
{ echo "BPNKEYS"; echo "BPNKEYS APPLY"; echo "BPNKEYS"; save keys; } >"$W/keys.scr"
run keys "$W/shp/blank.dxf"
cp "$cfgdir/ocad.pgp" "$W/ocad.pgp.applied"
cp "$cfgdir/settings.json" "$W/settings.json.applied"
# -LA and 3P are aliases only BPNKEYS adds; they work after the restart.
cat >"$W/aliases.scr" <<SCR
-LA
M
ALIASTEST

3P
236000,817000,0
236010,817000,1
236010,817010,2

$(save aliases)
SCR
run aliases "$W/shp/blank.dxf"
cp "$cfgdir/ocad.pgp" "$W/ocad.pgp.restarted"
cp "$cfgdir/bpnkeys.json" "$W/bpnkeys.json.applied"
{ echo "BPNKEYS REMOVE"; save keys_removed; } >"$W/keys_removed.scr"
run keys_removed "$W/shp/blank.dxf"
cp "$cfgdir/ocad.pgp" "$W/ocad.pgp.removed"
cp "$cfgdir/settings.json" "$W/settings.json.removed"
cp "$cfgdir/bpnkeys.json" "$W/bpnkeys.json.removed"
cp "$cfgdir/ocad.pgp.bpnkeys-bak" "$W/ocad.pgp.bpnkeys-bak"

python3 "$here/check.py" "$W"
python3 "$here/check_shp.py" "$W"
