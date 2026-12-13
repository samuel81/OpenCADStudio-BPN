# BPN Bidang Tanah — OpenCADStudio plugin

Land-parcel (bidang tanah) drafting for ATR/BPN work, written from scratch in
Rust, with a classic AutoCAD look for 2D drawing.

It covers the parts of a GeoKKP-style workflow that are pure geometry: TM-3
zones, topology checks and cleanup, NIB numbering, parcel annotation, survey
plotting, point import and basemaps. It does not contain, call or imitate any
GeoKKP code, menus, `.fas`/`.dll` files, or KKP Web services.

## Commands

Type `BPNHELP` for the list in the app. Commands work on the **selected**
polylines, or on every polyline on the parcel layer (`BPN_BIDANG`) when
nothing is selected. When a selection limits a command it says so
("working on the 4 selected parcel(s) only"); press Esc to clear it. This
matters after `BPNCHECK`, which leaves the faulty parcels selected. Arguments
can follow the command; without them you are prompted. Blocks and paper space
are never changed.

| Command | What it does |
|---|---|
| `BPNCLASSIC [BLACK]` | Classic AutoCAD look: menu bar and toolbars (no ribbon), dark model space, full-screen crosshair, no dynamic input, snaps END MID CEN NODE INT PERP, decimal metres to 3 places, angles in d°m's". `WSCURRENT RIBBON` brings the ribbon back. |
| `BPNKEYS [APPLY [ALL]\|REMOVE]` | AutoCAD's keyboard. `BPNKEYS` lists which AutoCAD Ctrl/F keys and command aliases are already set. `APPLY` sets the free Ctrl keys through OpenCADStudio's own shortcut table and adds the missing aliases to its `ocad.pgp`; keys bound to something else are kept unless you say `APPLY ALL`. `REMOVE` takes back exactly what it added, and nothing you set yourself. See [AutoCAD keys and aliases](#autocad-keys-and-aliases). |
| `BPNZONE [zone\|LIST]` | Sets the drawing's TM-3 zone (46.2 … 54.1), stores it in the drawing and sets its geolocation (EPSG 23830–23845). |
| `BPNSET [key value]` | Shows or changes settings: `TEXT_HEIGHT`, `DECIMALS`, `DECIMAL_COMMA`, `GAP_TOL`, `EPS`, `NIB_PREFIX`, `NIB_WIDTH`, `LABEL_LATLON`, `ZONE`. Settings are saved in the drawing. |
| `BPNLAYERS [file.csv]` | Creates the BPN layers. A CSV (`examples/layers-template.csv`) renames them to your office standard. |
| `BPNIMPORT [order] file` | Imports survey points from CSV/TXT: comma, semicolon, tab or space separated, decimal comma or point, optional header; orders `AUTO`, `PENZD`, `PNEZD`, `ENZ`, `NEZ`. The separator is read from the first lines of the file; in a comma-separated file decimals must be points, otherwise `12,50` and `12.50` both work. Warns about lat/long or out-of-range coordinates. |
| `BPNSHPIN file.shp [LAYER name]` | Imports a shapefile. Polygons become closed polylines on `BPN_BIDANG` with their NIB written inside (holes as their own closed polylines, each part of a multi-part polygon as its own parcel); points become survey points with their names; lines become polylines on `SHP_<name>`. The `.prj` is read and the shapes are converted into the drawing's zone from another TM-3 zone, UTM or another Transverse Mercator grid, or latitude/longitude (WGS84/DGN95/SRGI). With no zone set, the zone is taken from the file. Every attribute is kept on its shape (XDATA `BPN_SHP`). Text is read as the `.cpg` says (UTF-8 or Windows-1252). Other datums are refused with the `ogr2ogr` command that converts them. |
| `BPNSHPOUT [TITIK] [REPLACE] file` | Exports the parcels (selected, or all on the parcel layer) as polygons with `NIB`, `LUAS` (area, holes taken out), `KELILING` (perimeter) and every attribute they came in with, plus the `.shx`, `.dbf`, a `.cpg` (UTF-8) and a `.prj` for the drawing's TM-3 zone. Holes go back inside their parcel. Arcs are written as chords within 1 mm. `TITIK` exports the survey points instead (PointZ with `NAMA`, `X`, `Y`, `Z`). An existing file is not overwritten unless you add `REPLACE`. `TITIK` and `REPLACE` may come before or after the file name. |
| `BPNBASEMAP file` | Attaches a picture on `BPN_PETA_DASAR`, placed by its own coordinates, without changing the current layer. Placement comes from the GeoTIFF tags (including PixelIsPoint) or from a world file (`.tfw`, `.jgw`, `.pgw`, `.wld` …, rotation included). It refuses, and attaches nothing, when the picture is in another TM-3 zone, in latitude/longitude, or has no georeference; it prints the `gdalwarp` command that fixes it. ECW/JP2/SID are converted with your own GDAL (see below). |
| `BPNGEO lat lon [name]` | Places a point from latitude/longitude (decimal or DMS, `S`/`W` or minus for south/west) and reports grid scale and convergence. |
| `BPNLABEL` | Click points to label X/Y (and lat/long with `BPNSET LABEL_LATLON ON`). |
| `BPNREZONE zone` | With a selection: converts those entities **from** that zone into the drawing's zone (data from a neighbouring zone). With nothing selected: converts the whole drawing **to** that zone. |
| `BPNPOLAR` | Plots points from a station and backsight (or azimuths): `angle distance [name]`. |
| `BPNORTHO` | Plots points from a baseline: `chainage offset [name]`, offset positive to the right. |
| `BPNTRI` | Plots points from two known points: `distA distB [L\|R] [name]`. |
| `BPNCHECK` | Topology check: open boundaries, self-crossings, duplicate vertices and parcels, very short sides, overlaps, gaps/slivers (counted by corner and by pair of parcels), parcels with no or several NIBs, NIBs outside any parcel, duplicate NIBs. Problems are circled on `BPN_ERROR` (not plotted) and the faulty parcels are selected. |
| `BPNCLEAN` | Closes nearly closed parcels (gap ≤ `GAP_TOL`), removes duplicate vertices, duplicate parcels and empty texts. Overlaps and gaps are left for you to decide. |
| `BPNCLEARERR` | Removes the `BPNCHECK` markers. |
| `BPNCENTROID` | One centroid point inside each parcel (re-running replaces them). |
| `BPNNIB [prefix [width]]` | Gives a NIB to each parcel that has none, continuing after the highest number in use, north to south then west to east; reports duplicates. |
| `BPNAREA` | Lists area and perimeter per parcel, with totals in m² and ha. |
| `BPNLUAS` | Writes `L = 200,00 m²` inside each parcel. |
| `BPNDIM` | Writes side lengths (arc length for curved sides) along each boundary, upright. A side shared by two parcels is written once. |
| `BPNNOTITIK` | Numbers corners clockwise from the northernmost corner, each number just inside its own parcel, and marks each corner once. |
| `BPNTABEL` | Places the coordinate table (No, X, Y, side length) of the selected parcel. |
| `BPNKKP [STATUS\|NIB nib]` | Connection point for KKP Web. Offline in this build: it says so and makes no network calls. The code behind it (`src/kkp.rs`) is the one place a real, authorised connection would go. |

### Quick start

```
BPNCLASSIC
BPNZONE 48.2
BPNLAYERS
BPNIMPORT C:\Ukur\titik.csv
(draw the parcels with PLINE on BPN_BIDANG, snapping to the points)
BPNCHECK
BPNCLEAN
BPNNIB 3171010001 5
BPNLUAS
BPNDIM
BPNNOTITIK
```

## Speed

The geometry runs natively, uses a spatial grid so only neighbouring parcels
are compared, and spreads large checks over every core. `cargo bench` on a
4-core machine (release build) checks 2,500 parcels in about 11 ms, 10,000 in
about 45 ms and 40,000 in about 176 ms. Reading the parcels from the drawing
uses the host's zero-copy document view and batched entity reads.

## Build and install

Build with the **same Rust toolchain as your OpenCADStudio build**; the host
refuses plugins built with a different compiler or CAD codec.

```sh
# from the repository root
bash plugins/opencad-bpn/tools/stage.sh dist/plugins --install
```

That builds a release library, writes `plugin.toml` with your compiler and
codec versions, stages `dist/plugins/com.opencadstudio.bpn/`, and copies it
into the user plugins folder (`%APPDATA%\OpenCADStudio\plugins` on Windows,
`~/Library/Application Support/OpenCADStudio/plugins` on macOS,
`~/.config/OpenCADStudio/plugins` on Linux; `OCS_PLUGINS_DIR` overrides it).
On Windows run it from Git Bash. Restart OpenCADStudio and type `BPNHELP`.

Tests and benchmark:

```sh
cd plugins/opencad-bpn
cargo test --workspace     # geometry, settings and commands against an in-memory drawing
cargo bench -p bpn_core    # topology check timing
```

`crates/bpn_core` has no dependencies at all, so its tests build in seconds.

### Testing inside the real app

`tools/apptest/run.sh` runs the plugin inside a real OpenCADStudio with no
window and checks every result with tools that share no code with the plugin
(ezdxf, shapely, PROJ, GDAL):

```sh
pip install ezdxf shapely pyproj          # plus the GDAL command-line tools
bash plugins/opencad-bpn/tools/apptest/run.sh path/to/OpenCADStudio /tmp/bpn-apptest
```

It builds and stages the plugin into a private plugins folder (your own is
not touched), draws a test map with 14 parcels (a clean block, a repeated
closing vertex, shared arcs, an overlap, a 3 cm gap, an underlined MTEXT NIB,
a parcel with no NIB, a block and a paper-space polyline), makes test
pictures with GDAL, runs the command scripts and prints `PASS` or `FAIL`.
It checks that `BPNCHECK` finds exactly the planted problems; that areas,
perimeters, side lengths, centroids and corner numbers match shapely; that
survey points land exactly; that lat/long and `BPNREZONE` match PROJ to the
millimetre; that every picture sits where GDAL puts it and wrong ones are
refused; and that the coordinate label and table are right.

It then makes shapefiles with GDAL's `ogr2ogr` (TM-3 48.2 and 49.1,
latitude/longitude, UTM 48S, Latin-1, no `.prj`, points with heights, lines),
imports each with `BPNSHPIN`, exports it again with `BPNSHPOUT`, and checks
with GDAL, PROJ and shapely that every parcel, hole and attribute comes back
in place, that `LUAS` and `KELILING` are right and that the `.prj` is the
zone's. Last, it runs `BPNKEYS APPLY`, starts OpenCADStudio again and uses two
of the new aliases, then `BPNKEYS REMOVE`, and checks the shortcut and alias
files at each step.

## Shapefiles

`BPNSHPIN` and `BPNSHPOUT` read and write the shapefile format themselves
(no GDAL needed); `crates/bpn_core/src/shp.rs` is written from ESRI's
published description. A shapefile that goes in and comes out again keeps its
fields and values, its holes, and its coordinates to well under 0.1 mm. Two
things to know:

- `BPNCHECK` sees an imported hole as a parcel inside a parcel and reports it.
  That is right for BPN parcels, which have no holes; keep or remove it as the
  case needs.
- Text fields hold at most 254 bytes and numbers at most 19 digits, as in
  every `.dbf`; trailing spaces are not kept. Binary and memo columns
  (FoxPro integer, double, memo) are left out with a note, and empty numbers
  that GDAL writes as `****` come in empty.
- `NIB`, `LUAS` and `KELILING` (and `NAMA`, `X`, `Y`, `Z` for points) are
  always taken from the drawing on export. Where the imported file had its
  own value and the drawing now gives another, the file's value is kept in a
  column of its own: `NIB_ASAL`, `LUAS_ASAL`, `KEL_ASAL` (`NAMA_ASAL`,
  `X_ASAL`, `Y_ASAL`, `Z_ASAL`).
- Column names that a `.dbf` cannot hold (not ASCII, longer than 10
  characters, the same name twice) are changed on export, and the change is
  shown. Heights of imported lines and polygons are not kept (points keep
  theirs).
- Exporting a selected parcel takes its holes along even when they are not
  selected. `REPLACE` writes the whole set first and only then puts it in
  place, so an old file that another program holds open leaves the old set
  as it was; an old `.qix`/`.sbn`/`.sbx` index is removed.

## AutoCAD keys and aliases

OpenCADStudio already has most of AutoCAD's keyboard: F1 to F12, Ctrl+0, 1,
9, A, C, H, K, N, O, P, Q, R, S, V, W, X, Y, Z and Ctrl+Shift+C, S, V, plus
183 AutoCAD-style command aliases (L, PL, TR, EX, O, CO, M, RO …), the
`SHORTCUTS` panel to change any key, `CUIIMPORT` to load a key list from a
file, and `ALIASEDIT` to change aliases or import an AutoCAD `.pgp`.

`BPNKEYS APPLY` fills in the rest of AutoCAD's defaults that OpenCADStudio
has commands for:

- **Keys:** Ctrl+2 DesignCenter, Ctrl+3 tool palettes, Ctrl+4 Sheet Set
  Manager, Ctrl+8 QuickCalc, Ctrl+B snap, Ctrl+D dynamic UCS, Ctrl+E isoplane,
  Ctrl+G grid, Ctrl+J and Ctrl+M Enter, Ctrl+L ortho, Ctrl+U polar,
  Ctrl+Shift+P Quick Properties. They are saved with OpenCADStudio's own
  settings (the same as `SHORTCUTS SET`) and work straight away. Only keys
  with nothing on them are set: a key you bound yourself, and one of
  OpenCADStudio's own keys you cleared, are kept. Ctrl+F stays Find, as
  OpenCADStudio has it; `BPNKEYS APPLY ALL` makes it object snap as in
  AutoCAD, and gives the kept keys AutoCAD's meaning too.
- **Aliases:** 45 AutoCAD aliases OpenCADStudio lacks, among them `DTEXT`,
  `-LA`, `-H`, `-T`, `-I`, `3P`, `LS`, `DC`, `MREDO`, `SE` and `XB`. They are
  added to the end of your `ocad.pgp`, each line marked `; BPNKEYS`. The
  first time, the file as it was is copied to `ocad.pgp.bpnkeys-bak`; a later
  APPLY keeps that copy. They work the next time OpenCADStudio starts.
  Aliases you already have are never changed.

What APPLY changed is written to `bpnkeys.json` in the same folder.
`BPNKEYS REMOVE` uses it to put each key back as it was before APPLY (Ctrl+F
back to Find, your own key back if APPLY ALL replaced it), skips any key you
changed since, and takes the added aliases out of `ocad.pgp`, also after
OpenCADStudio has saved the file again without the marks.

Not covered, because OpenCADStudio has no such command yet: Ctrl+6
(dbConnect), Ctrl+7 (Markup Set Manager), Ctrl+T (tablet), Ctrl+Shift+H
(hide palettes), Ctrl+Shift+I (infer constraints), and the commands CHANGE,
MATCHCELL, RECOVER, REINIT, CUSTOMIZE, TIME, STATUS, DDVPOINT,
DDGRIPS and UCSMAN, with their aliases.

## ECW, JPEG 2000 and MrSID basemaps

OpenCADStudio reads GeoTIFF but not ECW. The ECW decoder (Hexagon's ECW SDK)
has licence terms that do not fit a GPL-3.0 project, so nothing ECW-related
ships with this plugin. Two ways to use ECW imagery:

1. Install GDAL with its ECW driver yourself (QGIS and OSGeo4W builds include
   it). `BPNBASEMAP file.ecw` then finds `gdal_translate` on your `PATH`,
   converts the file once to a tiled, compressed GeoTIFF next to it
   (`file_ecw_bpn.tif`, with a small `.src` note of the file it came from)
   and attaches that. The next run reuses it only while the ECW is the same
   file (same size and time); a changed ECW is converted again. A large
   image takes a while to convert, and the conversion cannot be stopped
   from inside OpenCADStudio.
2. Convert it yourself and attach the result:
   `gdal_translate -of GTiff -co TILED=YES -co COMPRESS=DEFLATE in.ecw out.tif`
   (or Export → Raster in QGIS or Global Mapper), then `BPNBASEMAP out.tif`.

If an image is in another TM-3 zone or another CRS, `BPNBASEMAP` says so and
prints the `gdalwarp` command that reprojects it.

## Assumptions to confirm

These are reasonable defaults, not official BPN rules. Each can be changed
without code where noted.

- **Layer names** (`BPN_BIDANG`, `BPN_NIB`, …) are placeholders, not the
  GeoKKP standard. Rename them with `BPNLAYERS your.csv`.
- **NIB layout**: an area-code prefix followed by a zero-padded running number
  (default 5 digits), continuing after the highest number in use, numbered
  north to south then west to east. Set with `BPNNIB prefix width`.
- **Corner numbering**: clockwise from the northernmost (then westernmost)
  corner, starting at 1 for each parcel.
- **Tolerances**: points within 2 mm are the same point, and a corner within
  2 mm of a neighbour's side is on it (survey coordinates rounded to the
  millimetre put a corner up to about 1.4 mm off a slanted side); a corner within
  5 cm of a neighbour's boundary but not on it is a gap/sliver; parcels under
  0.01 m² are degenerate. Change with `BPNSET EPS` / `BPNSET GAP_TOL`.
- **Number format**: decimal comma and 2 decimals for lengths and areas,
  3 decimals for coordinates (`BPNSET DECIMAL_COMMA OFF`, `BPNSET DECIMALS`).
- **TM-3 parameters**: WGS84 ellipsoid, k0 0.9999, false easting 200,000 m,
  false northing 1,500,000 m, zones 46.2–54.1 (EPSG 23830–23845), checked
  against PROJ to 0.1 mm.

## Not in this version

- Surat Ukur / PBT sheet layouts and title blocks at 1:250 – 1:10,000.
- BPN linetypes (`bpn.lin`), boundary-mark blocks and title blocks: these
  should come from your office's own files.
- Any working link to KKP Web or the BPN basemap services. `BPNKKP` is only
  the connection point; a real link needs an official API and your own
  authorised access. The plugin does not log in to or call BPN servers.
- A GeoKKP-style menu; commands are on the BPN ribbon tab and the command line.
