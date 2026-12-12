#!/usr/bin/env bash
# Make the test pictures for BPNBASEMAP with the GDAL command-line tools.
#   bash make_images.sh <folder>
set -euo pipefail
cd "$1"
rm -f ./*.tif ./*.png ./*.wld ./*.pgw ./*.jp2 ./*.ecw ./*.aux.xml
q=(-q)
# TM-3 48.2 (EPSG:23834), 200 x 100 pixels of 1 m, top-left at 236000, 817100
gdal_create "${q[@]}" -of GTiff -outsize 200 100 -bands 1 -burn 128 -a_srs EPSG:23834 \
  -a_ullr 236000 817100 236200 817000 z482.tif
# the same numbers but in TM-3 49.1 (EPSG:23835): must be refused in a 48.2 drawing
gdal_create "${q[@]}" -of GTiff -outsize 200 100 -bands 1 -burn 128 -a_srs EPSG:23835 \
  -a_ullr 236000 817100 236200 817000 z491.tif
# latitude/longitude: must be refused
gdal_create "${q[@]}" -of GTiff -outsize 100 100 -bands 3 -burn 90 -a_srs EPSG:4326 \
  -a_ullr 106.8 -6.1 106.9 -6.2 wgs.tif
# no georeference at all: must be refused
gdal_create "${q[@]}" -of GTiff -outsize 50 50 -bands 1 -burn 1 noproj.tif
# PixelIsPoint: GDAL shifts it half a pixel, so must the plugin
gdal_translate "${q[@]}" -mo AREA_OR_POINT=Point z482.tif pip.tif
# JPEG 2000: only through GDAL
gdal_translate "${q[@]}" -of JP2OpenJPEG z482.tif z482.jp2
# PNG placed by its world file only
gdal_translate "${q[@]}" -of PNG -co WORLDFILE=YES z482.tif z482.png
rm -f z482.png.aux.xml
# PNG with a rotated world file (30 degrees, 0.5 m pixels)
gdal_create "${q[@]}" -of PNG -outsize 200 100 -bands 1 -burn 200 rot.png
rm -f rot.png.aux.xml
printf '%s\n' 0.43301270189221935 0.24999999999999997 0.24999999999999997 -0.43301270189221935 \
  236300.25 817200.0 > rot.pgw
# not an ECW at all: GDAL must fail and the plugin must say why
printf 'this is not an ECW file, only 64 bytes of text for the test....\n' > fake.ecw
# survey points for BPNIMPORT
printf '%s\n' 'Nama;X;Y;Z;Keterangan' 'BT1;236000,000;817000,000;12,50;patok beton' \
  'BT2;236020,000;817000,000;12,45;patok beton' 'BT3;236020,000;817010,000;12,60;patok beton' \
  'BT4;236000,000;817010,000;12,55;patok beton' > titik-contoh.csv
