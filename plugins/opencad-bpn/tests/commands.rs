//! Drive the BPN commands against an in-memory drawing.

use std::any::Any;
use std::collections::HashMap;

use bpn_core::geom::Pt;
use ocs_plugin_api::host::acadrust::entities::{LwPolyline, Text};
use ocs_plugin_api::host::acadrust::types::{Vector2, Vector3};
use ocs_plugin_api::host::{
    CadDocumentReader, Document, DocumentReader, EntityType, ExtendedDataRecord, GeoLocation, Handle, HostApi,
    HostSettingValue, InteractiveCommand, LayerConfig, XRecordEntry,
};
use opencad_bpn::commands::run;

#[derive(Default)]
struct TestHost {
    doc: Document,
    out: Vec<String>,
    errors: Vec<String>,
    selection: Vec<Handle>,
    xrecords: HashMap<String, Vec<XRecordEntry>>,
    layers: Vec<String>,
    commands: Vec<String>,
    /// Lines run through `run_command`'s quiet mode.
    quiet: Vec<String>,
    /// Behave like an older host without `run_command`.
    old_host: bool,
    /// The error a quiet run reports, as the host's command line would.
    quiet_error: Option<String>,
    /// Pixel sizes of the pictures this host "can read", by path: the real
    /// host reads them from the file when an image entity is added.
    pictures: HashMap<String, (f64, f64)>,
    geo: Option<GeoLocation>,
    interactive: Option<Box<dyn InteractiveCommand>>,
    /// Undo groups and the zone writes, in the order they happen.
    undo_log: Vec<String>,
    /// A layer whose new entities the host refuses, as a locked one.
    refuse_layer: Option<String>,
    /// The linetypes the drawing has; `None` takes any.
    known_linetypes: Option<Vec<String>>,
}

impl TestHost {
    fn texts_on(&self, layer: &str) -> Vec<String> {
        self.doc
            .entities()
            .filter(|e| e.common().layer == layer)
            .filter_map(|e| match e {
                EntityType::Text(t) => Some(t.value.clone()),
                _ => None,
            })
            .collect()
    }
    fn count_on(&self, layer: &str) -> usize {
        self.doc.entities().filter(|e| e.common().layer == layer).count()
    }
    fn add_parcel(&mut self, pts: &[(f64, f64)], closed: bool) -> Handle {
        let mut p = LwPolyline::from_points(pts.iter().map(|(x, y)| Vector2::new(*x, *y)).collect());
        p.is_closed = closed;
        p.common.layer = "BPN_BIDANG".into();
        self.add_entity(EntityType::LwPolyline(p))
    }
    fn add_nib(&mut self, at: (f64, f64), value: &str) -> Handle {
        let mut t = Text::with_value(value, Vector3::new(at.0, at.1, 0.0)).with_height(1.0);
        t.common.layer = "BPN_NIB".into();
        self.add_entity(EntityType::Text(t))
    }
    fn run(&mut self, cmd: &str) {
        self.out.clear();
        self.errors.clear();
        assert!(run(self, cmd), "{cmd} was not handled");
    }
    fn said(&self, needle: &str) -> bool {
        self.out.iter().chain(&self.errors).any(|l| l.contains(needle))
    }
}

impl HostApi for TestHost {
    fn tab_index(&self) -> usize {
        0
    }
    fn document(&self) -> &Document {
        &self.doc
    }
    fn document_mut(&mut self) -> &mut Document {
        &mut self.doc
    }
    fn add_entity(&mut self, mut entity: EntityType) -> Handle {
        if self
            .refuse_layer
            .as_ref()
            .is_some_and(|l| entity.common().layer.eq_ignore_ascii_case(l))
        {
            return Handle::NULL;
        }
        if let EntityType::RasterImage(r) = &mut entity {
            // As the host does: read the picture's size and make its definition.
            let Some(&(w, h)) = self.pictures.get(&r.file_path) else {
                return Handle::NULL;
            };
            r.size = Vector2::new(w, h);
            r.definition_handle = Some(Handle::from(0xDEFu64));
        }
        self.doc.add_entity(entity).expect("add entity")
    }
    fn bump_geometry(&mut self) {}
    fn read_record(&self, handle: Handle, app_name: &str) -> Option<&ExtendedDataRecord> {
        self.doc.get_entity(handle)?.common().extended_data.get_record(app_name)
    }
    fn write_record(&mut self, handle: Handle, record: ExtendedDataRecord) -> bool {
        match self.doc.get_entity_mut(handle) {
            Some(e) => {
                e.common_mut().extended_data.upsert_record(record);
                true
            }
            None => false,
        }
    }
    fn remove_record(&mut self, handle: Handle, app_name: &str) -> bool {
        self.doc
            .get_entity_mut(handle)
            .is_some_and(|e| e.common_mut().extended_data.remove_record(app_name).is_some())
    }
    fn push_undo(&mut self, _label: &str) {}
    fn begin_undo_group(&mut self, label: &str) {
        self.undo_log.push(format!("begin {label}"));
    }
    fn end_undo_group(&mut self) {
        self.undo_log.push("end".into());
    }
    fn set_dirty(&mut self) {}
    fn push_info(&mut self, msg: &str) {
        self.out.push(msg.to_string());
    }
    fn push_output(&mut self, msg: &str) {
        self.out.push(msg.to_string());
    }
    fn push_error(&mut self, msg: &str) {
        self.errors.push(msg.to_string());
    }
    fn start_interactive(&mut self, command: Box<dyn InteractiveCommand>) {
        self.interactive = Some(command);
    }
    fn plugin_state_any(&self, _plugin_id: &str) -> Option<&(dyn Any + Send + Sync)> {
        None
    }
    fn plugin_state_any_mut(&mut self, _plugin_id: &str) -> Option<&mut (dyn Any + Send + Sync)> {
        None
    }
    fn ensure_plugin_state_any(
        &mut self,
        _plugin_id: &'static str,
        _init: &mut dyn FnMut() -> Box<dyn Any + Send + Sync>,
    ) -> Option<&mut (dyn Any + Send + Sync)> {
        None
    }
    fn document_reader(&self) -> Box<dyn DocumentReader + '_> {
        Box::new(CadDocumentReader(&self.doc))
    }
    fn entities_batch(&self, handles: &[Handle]) -> Result<Vec<Option<EntityType>>, String> {
        Ok(handles.iter().map(|h| self.doc.get_entity(*h).cloned()).collect())
    }
    fn selection(&self) -> Vec<Handle> {
        self.selection.clone()
    }
    fn set_selection(&mut self, handles: &[Handle]) -> Result<(), String> {
        self.selection = handles.to_vec();
        Ok(())
    }
    fn add_layer(&mut self, config: LayerConfig) -> Option<Handle> {
        if self.layers.contains(&config.name) {
            return None;
        }
        if let (Some(known), Some(lt)) = (&self.known_linetypes, &config.linetype) {
            if !known.iter().any(|k| k.eq_ignore_ascii_case(lt)) {
                return None; // as the host: a layer may not point at no linetype
            }
        }
        self.layers.push(config.name);
        Some(Handle::from(1u64))
    }
    fn execute_command(&mut self, cmd: &str) -> bool {
        self.commands.push(cmd.to_string());
        true
    }
    fn run_command(
        &mut self,
        request: ocs_plugin_api::host::CommandRequest,
    ) -> Result<ocs_plugin_api::host::CommandOutcome, String> {
        match request {
            ocs_plugin_api::host::CommandRequest::RunQuiet { line } if !self.old_host => {
                self.quiet.push(line);
                Ok(ocs_plugin_api::host::CommandOutcome {
                    status: "completed".into(),
                    error: self.quiet_error.clone(),
                    ..Default::default()
                })
            }
            _ => Err("running commands is not supported by this host".into()),
        }
    }
    fn system_variable(&self, _name: &str) -> Option<HostSettingValue> {
        None
    }
    fn set_system_variable(&mut self, _name: &str, value: HostSettingValue) -> Result<HostSettingValue, String> {
        Ok(value)
    }
    fn set_geo_location(&mut self, location: &GeoLocation) -> Result<Handle, String> {
        self.undo_log.push("geolocation".into());
        self.geo = Some(location.clone());
        Ok(Handle::from(2u64))
    }
    fn create_xrecord(&mut self, path: &[&str], name: &str, entries: Vec<XRecordEntry>) -> Result<Handle, String> {
        let key = format!("{}/{}", path.join("/"), name);
        if self.xrecords.contains_key(&key) {
            return Err("exists".into());
        }
        self.undo_log.push("xrecord".into());
        self.xrecords.insert(key, entries);
        Ok(Handle::from(3u64))
    }
    fn read_xrecord(&self, path: &[&str], name: &str) -> Result<Vec<XRecordEntry>, String> {
        self.xrecords
            .get(&format!("{}/{}", path.join("/"), name))
            .cloned()
            .ok_or_else(|| "missing".into())
    }
    fn update_xrecord(&mut self, path: &[&str], name: &str, entries: Vec<XRecordEntry>) -> Result<Handle, String> {
        let key = format!("{}/{}", path.join("/"), name);
        match self.xrecords.get_mut(&key) {
            Some(slot) => {
                self.undo_log.push("xrecord".into());
                *slot = entries;
                Ok(Handle::from(3u64))
            }
            None => Err("missing".into()),
        }
    }
}

/// Two 20 × 10 m parcels side by side in Jakarta (TM-3 48.2 metres).
fn two_parcels(host: &mut TestHost) -> (Handle, Handle) {
    let a = host.add_parcel(
        &[
            (236000.0, 817000.0),
            (236020.0, 817000.0),
            (236020.0, 817010.0),
            (236000.0, 817010.0),
        ],
        true,
    );
    let b = host.add_parcel(
        &[
            (236020.0, 817000.0),
            (236040.0, 817000.0),
            (236040.0, 817010.0),
            (236020.0, 817010.0),
        ],
        true,
    );
    (a, b)
}

#[test]
fn not_our_command() {
    let mut h = TestHost::default();
    assert!(!run(&mut h, "LINE"));
    h.run("BPNNOPE");
    assert!(!h.errors.is_empty());
}

#[test]
fn zone_is_stored_in_the_drawing() {
    let mut h = TestHost::default();
    h.run("BPNZONE 48.2");
    assert!(h.said("EPSG:23834"), "{:?}", h.out);
    assert_eq!(h.geo.as_ref().unwrap().coordinate_system, "EPSG:23834");
    h.run("BPNSET");
    assert!(h.said("48.2"));
    h.run("BPNZONE 99");
    assert!(!h.errors.is_empty());
    h.run("BPNZONE");
    assert!(h.interactive.is_some());
}

#[test]
fn clean_drawing_checks_clean_and_gets_numbered() {
    let mut h = TestHost::default();
    two_parcels(&mut h);
    h.run("BPNCHECK");
    assert!(h.said("Clean"), "{:?} {:?}", h.out, h.errors);

    h.run("BPNNIB");
    assert!(h.said("set the area code"), "{:?}", h.errors);
    h.run("BPNNIB 3171010001 5");
    assert!(h.said("numbered 2"), "{:?} {:?}", h.out, h.errors);
    let mut nibs = h.texts_on("BPN_NIB");
    nibs.sort();
    assert_eq!(nibs, vec!["317101000100001", "317101000100002"]);
    // Running again adds nothing: every parcel has its NIB now.
    h.run("BPNNIB");
    assert!(h.said("0 without a NIB"));
    assert_eq!(h.texts_on("BPN_NIB").len(), 2);

    h.run("BPNCHECK");
    assert!(h.said("Clean"), "{:?}", h.out);
}

#[test]
fn overlap_gap_and_label_problems_are_marked_and_selected() {
    let mut h = TestHost::default();
    let (a, _) = two_parcels(&mut h);
    // Overlaps parcel B by 1 m.
    let c = h.add_parcel(
        &[
            (236039.0, 817000.0),
            (236060.0, 817000.0),
            (236060.0, 817010.0),
            (236039.0, 817010.0),
        ],
        true,
    );
    h.add_nib((236010.0, 817005.0), "1");
    h.add_nib((236011.0, 817006.0), "1");
    h.run("BPNCHECK");
    assert!(h.said("tumpang tindih"), "{:?}", h.out);
    assert!(h.said("NIB ganda"), "{:?}", h.out);
    assert!(h.count_on("BPN_ERROR") > 0);
    assert!(h.selection.contains(&c));
    assert!(h.selection.contains(&a));
    h.run("BPNCLEARERR");
    assert_eq!(h.count_on("BPN_ERROR"), 0);
}

#[test]
fn clean_closes_dedupes_and_drops_copies() {
    let mut h = TestHost::default();
    // Nearly closed (2 cm), with a doubled vertex.
    let p = h.add_parcel(
        &[
            (0.0, 0.0),
            (10.0, 0.0),
            (10.0, 0.0),
            (10.0, 10.0),
            (0.0, 10.0),
            (0.0, 0.02),
        ],
        false,
    );
    // An exact copy of a closed square.
    h.add_parcel(&[(20.0, 0.0), (30.0, 0.0), (30.0, 10.0), (20.0, 10.0)], true);
    h.add_parcel(&[(30.0, 10.0), (30.0, 0.0), (20.0, 0.0), (20.0, 10.0)], true);
    h.run("BPNCLEAN");
    assert!(h.said("closed 1"), "{:?}", h.out);
    assert!(h.said("1 duplicate parcel"), "{:?}", h.out);
    match h.doc.get_entity(p).unwrap() {
        EntityType::LwPolyline(l) => {
            assert!(l.is_closed);
            assert_eq!(l.vertices.len(), 4);
        }
        e => panic!("{e:?}"),
    }
    assert_eq!(h.count_on("BPN_BIDANG"), 2);
}

#[test]
fn annotations() {
    let mut h = TestHost::default();
    let (a, _) = two_parcels(&mut h);
    h.run("BPNDIM");
    let dims = h.texts_on("BPN_JARAK");
    // 8 sides, one of them shared: it is written once.
    assert_eq!(dims.len(), 7);
    assert!(
        h.said("1 side(s) shared by two parcels are written once"),
        "{:?}",
        h.out
    );
    assert!(
        dims.contains(&"20,00".to_string()) && dims.contains(&"10,00".to_string()),
        "{dims:?}"
    );
    h.run("BPNSET DECIMAL_COMMA OFF");
    h.run("BPNLUAS");
    assert!(
        h.texts_on("BPN_LUAS").contains(&"L = 200.00 m²".to_string()),
        "{:?}",
        h.texts_on("BPN_LUAS")
    );
    h.run("BPNNOTITIK");
    assert_eq!(h.texts_on("BPN_NO_TITIK").len(), 8);
    // 6 distinct corners: the two shared ones are marked once.
    assert_eq!(h.count_on("BPN_TITIK_BATAS"), 6);
    h.run("BPNCENTROID");
    h.run("BPNCENTROID");
    assert_eq!(h.count_on("BPN_CENTROID"), 2, "re-running replaces, it does not add");
    h.run("BPNAREA");
    assert!(h.said("400.00"), "{:?}", h.out);

    h.run("BPNTABEL");
    assert!(!h.errors.is_empty(), "needs a selection");
    h.selection = vec![a];
    h.run("BPNTABEL");
    assert!(h.interactive.is_some());
}

#[test]
fn geo_point_and_rezone_round_trip() {
    let mut h = TestHost::default();
    h.run("BPNGEO -6.175392 106.827153 MONAS");
    assert!(h.said("TM-3 48.2"), "{:?}", h.out);
    let pt = h
        .doc
        .entities()
        .find_map(|e| match e {
            EntityType::Point(p) => Some(Pt::new(p.location.x, p.location.y)),
            _ => None,
        })
        .unwrap();
    assert!(
        (pt.x - 236205.153257).abs() < 1e-3 && (pt.y - 817191.178061).abs() < 1e-3,
        "{pt:?}"
    );

    // Whole drawing to 49.1 and back.
    h.run("BPNREZONE 49.1");
    assert!(h.said("whole drawing"), "{:?}", h.out);
    assert_eq!(h.geo.as_ref().unwrap().coordinate_system, "EPSG:23835");
    h.run("BPNREZONE 48.2");
    let back = h
        .doc
        .entities()
        .find_map(|e| match e {
            EntityType::Point(p) => Some(Pt::new(p.location.x, p.location.y)),
            _ => None,
        })
        .unwrap();
    assert!(back.dist(pt) < 1e-6, "{back:?} vs {pt:?}");
}

#[test]
fn csv_import_and_layers() {
    let dir = std::env::temp_dir().join(format!("bpn-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("titik ukur.csv");
    std::fs::write(
        &file,
        "Nama;X;Y;Z\nBT1;236000,123;817000,456;12,5\nBT2;236010;817000;12\n",
    )
    .unwrap();
    let mut h = TestHost::default();
    h.run(&format!("BPNIMPORT \"{}\"", file.display()));
    assert!(h.said("2 point(s)"), "{:?} {:?}", h.out, h.errors);
    assert_eq!(h.count_on("BPN_TITIK_UKUR"), 2);
    assert_eq!(h.texts_on("BPN_NAMA_TITIK"), vec!["BT1", "BT2"]);
    assert!(h.commands.iter().any(|c| c == "ZOOM E"));

    let lay = dir.join("layers.csv");
    std::fs::write(
        &lay,
        "role,name,color,linetype,description\nparcel,PERSIL,3,Continuous,Batas persil\n",
    )
    .unwrap();
    h.run(&format!("BPNLAYERS {}", lay.display()));
    assert!(h.layers.contains(&"PERSIL".to_string()), "{:?}", h.layers);
    h.add_parcel(&[(0.0, 0.0), (1.0, 0.0), (1.0, 1.0)], true); // on BPN_BIDANG: no longer the parcel layer
    h.run("BPNAREA");
    assert!(h.said("no parcels"), "{:?}", h.errors);
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn basemap_checks_zone_and_attaches() {
    let dir = std::env::temp_dir().join(format!("bpn-map-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut h = TestHost::default();
    h.run("BPNZONE 48.2");
    // A JPG with a world file: placed by its world file, CRS unknown.
    let img = dir.join("foto.jpg");
    std::fs::write(&img, b"a picture").unwrap();
    std::fs::write(dir.join("foto.jgw"), "0.1\n0\n0\n-0.1\n236000\n817100\n").unwrap();
    let real = std::fs::canonicalize(&img).unwrap().to_string_lossy().into_owned();
    h.pictures.insert(real.clone(), (40.0, 30.0));
    h.run(&format!("BPNBASEMAP {}", img.display()));
    assert!(h.said("taken as TM-3 48.2"), "{:?} {:?}", h.out, h.errors);
    assert!(h.errors.is_empty(), "{:?}", h.errors);
    assert!(h.commands.is_empty(), "no host command, no prompt: {:?}", h.commands);
    let images: Vec<_> = h
        .doc
        .entities()
        .filter_map(|e| match e {
            EntityType::RasterImage(r) => Some(r.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(images.len(), 1);
    let r = &images[0];
    assert_eq!(r.common.layer, "BPN_PETA_DASAR");
    assert_eq!(r.file_path, real);
    assert_eq!(
        r.definition_handle,
        Some(Handle::from(0xDEFu64)),
        "the host's definition is kept"
    );
    // The world file names the centre of the top-left pixel; the image's
    // insertion point is its bottom-left corner, 30 rows of 0.1 m lower.
    assert!(
        (r.insertion_point.x - 235999.95).abs() < 1e-9,
        "{:?}",
        r.insertion_point
    );
    assert!(
        (r.insertion_point.y - (817100.05 - 3.0)).abs() < 1e-9,
        "{:?}",
        r.insertion_point
    );
    assert!((r.u_vector.x - 0.1).abs() < 1e-12 && r.u_vector.y.abs() < 1e-12);
    assert!((r.v_vector.y - 0.1).abs() < 1e-12 && r.v_vector.x.abs() < 1e-12);
    assert!(h.layers.contains(&"BPN_PETA_DASAR".to_string()));
    assert!(h.said("40 × 30 pixels of 0.1 m"), "{:?}", h.out);

    // A picture the host cannot read: refused, nothing left behind.
    let bad = dir.join("rusak.png");
    std::fs::write(&bad, b"broken").unwrap();
    std::fs::write(dir.join("rusak.pgw"), "1 0 0 -1 0 0").unwrap();
    h.errors.clear();
    h.run(&format!("BPNBASEMAP {}", bad.display()));
    assert!(h.errors.iter().any(|e| e.contains("could not open")), "{:?}", h.errors);
    let n_images = h
        .doc
        .entities()
        .filter(|e| matches!(e, EntityType::RasterImage(_)))
        .count();
    assert_eq!(n_images, 1);

    // No georeference at all: refused, with the way out.
    let plain = dir.join("polos.png");
    std::fs::write(&plain, b"png").unwrap();
    h.errors.clear();
    h.run(&format!("BPNBASEMAP {}", plain.display()));
    assert!(h.errors.iter().any(|e| e.contains("no georeference")), "{:?}", h.errors);
    assert!(h.said("IMAGEATTACH"), "{:?}", h.out);

    // A broken world file is named, not guessed at.
    let half = dir.join("setengah.png");
    std::fs::write(&half, b"png").unwrap();
    std::fs::write(dir.join("setengah.pgw"), "1 0 0").unwrap();
    h.errors.clear();
    h.run(&format!("BPNBASEMAP {}", half.display()));
    assert!(
        h.errors.iter().any(|e| e.contains("is not a world file")),
        "{:?}",
        h.errors
    );

    // ECW without GDAL on PATH: explains the options, attaches nothing.
    // (Given no converter directly: changing PATH here would race the other
    // tests, which run at the same time.)
    let ecw = dir.join("citra.ecw");
    std::fs::write(&ecw, b"ecw").unwrap();
    h.commands.clear();
    h.out.clear();
    h.errors.clear();
    assert_eq!(opencad_bpn::commands::convert_image(&mut h, None, &ecw), None);
    assert!(h.said("gdal_translate"), "{:?}", h.errors);
    assert!(h.commands.is_empty());
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn classic_profile_runs_host_commands() {
    let mut h = TestHost::default();
    h.run("BPNCLASSIC");
    // Run quietly, so the settings do not flood the command line.
    assert!(h.commands.is_empty(), "{:?}", h.commands);
    assert_eq!(h.quiet.first().map(String::as_str), Some("BACKGROUND CLASSIC"));
    assert!(h.quiet.iter().any(|c| c == "WSCURRENT CLASSIC"));
    assert!(h.errors.is_empty(), "{:?}", h.errors);
    h.quiet.clear();
    h.run("BPNCLASSIC black");
    assert_eq!(h.quiet.first().map(String::as_str), Some("BACKGROUND BLACK"));
    // An older host without quiet runs gets the plain commands.
    let mut old = TestHost {
        old_host: true,
        ..Default::default()
    };
    old.run("BPNCLASSIC");
    assert_eq!(old.commands.first().map(String::as_str), Some("BACKGROUND CLASSIC"));
    assert_eq!(old.commands.len(), 1 + opencad_bpn::commands::CLASSIC_PROFILE.len());
    assert!(old.errors.is_empty(), "{:?}", old.errors);
}

#[test]
fn shipped_examples_load_cleanly() {
    let root = env!("CARGO_MANIFEST_DIR");
    let mut h = TestHost::default();
    h.run(&format!("BPNLAYERS \"{root}/examples/layers-template.csv\""));
    assert!(!h.said("skipped"), "{:?}", h.out);
    assert_eq!(h.layers.len(), 13);
    h.run(&format!("BPNIMPORT \"{root}/examples/titik-contoh.csv\""));
    assert!(h.said("4 point(s)"), "{:?} {:?}", h.out, h.errors);
}

/// A fake connected service, to show the command works once a real one exists.
struct FakeKkp;

impl opencad_bpn::kkp::KkpService for FakeKkp {
    fn name(&self) -> &str {
        "fake"
    }
    fn status(&self) -> opencad_bpn::kkp::KkpStatus {
        opencad_bpn::kkp::KkpStatus::Connected {
            user: "surveyor".into(),
        }
    }
    fn find_parcel(&self, nib: &str) -> Result<opencad_bpn::kkp::KkpParcel, opencad_bpn::kkp::KkpError> {
        if nib != "10050101000123" {
            return Err(opencad_bpn::kkp::KkpError::NotFound(format!("NIB {nib}")));
        }
        Ok(opencad_bpn::kkp::KkpParcel {
            nib: nib.into(),
            ring: bpn_core::geom::Ring::from_points(
                &[
                    Pt::new(0.0, 0.0),
                    Pt::new(20.0, 0.0),
                    Pt::new(20.0, 15.0),
                    Pt::new(0.0, 15.0),
                ],
                true,
            ),
            zone: bpn_core::tm3::Tm3Zone::parse("48.2").unwrap(),
            registered_area: Some(301.0),
            right: Some("HM".into()),
        })
    }
    fn parcels_in(
        &self,
        _: bpn_core::tm3::Tm3Zone,
        _: bpn_core::geom::BBox,
    ) -> Result<Vec<opencad_bpn::kkp::KkpParcel>, opencad_bpn::kkp::KkpError> {
        Ok(vec![])
    }
    fn nib_exists(&self, _: &str) -> Result<bool, opencad_bpn::kkp::KkpError> {
        Ok(false)
    }
    fn basemaps(&self) -> Result<Vec<opencad_bpn::kkp::KkpBasemap>, opencad_bpn::kkp::KkpError> {
        Ok(vec![])
    }
    fn submit_parcels(&self, _: &[opencad_bpn::kkp::KkpParcel]) -> Result<String, opencad_bpn::kkp::KkpError> {
        Ok(String::new())
    }
}

#[test]
fn kkp_stub_is_offline_and_changes_nothing() {
    let mut host = TestHost::default();
    two_parcels(&mut host);
    let before = host.doc.entities().count();
    for cmd in ["BPNKKP", "BPNKKP STATUS", "bpnkkp status", "BPNKKP NIB 10050101000123"] {
        host.run(cmd);
        assert!(host.said("not connected in this build"), "{cmd}: {:?}", host.out);
        assert!(host.errors.is_empty(), "{cmd}: {:?}", host.errors);
    }
    host.run("BPNKKP NIB 12A");
    assert!(host.said("give a NIB of digits"));
    host.run("BPNKKP NIB");
    assert!(host.said("give a NIB of digits"));
    host.run("BPNKKP UPLOAD");
    assert!(host.said("unknown option UPLOAD"));
    assert_eq!(host.doc.entities().count(), before, "BPNKKP must not touch the drawing");
    assert!(host.commands.is_empty());
}

#[test]
fn kkp_command_reports_a_connected_service() {
    let mut host = TestHost::default();
    opencad_bpn::commands::kkp_cmd(&mut host, &FakeKkp, "STATUS");
    assert!(host.said("connected to fake as surveyor"), "{:?}", host.out);
    host.out.clear();
    opencad_bpn::commands::kkp_cmd(&mut host, &FakeKkp, "NIB 10050101000123");
    assert!(
        host.said("NIB 10050101000123 in zone 48.2: 4 corners, drawn area 300.00 m², registered 301 m², HM."),
        "{:?}",
        host.out
    );
    host.out.clear();
    opencad_bpn::commands::kkp_cmd(&mut host, &FakeKkp, "NIB 999");
    assert!(host.said("NIB 999 was not found in KKP Web"), "{:?}", host.errors);
}

// ── Shapefiles ──────────────────────────────────────────────────────────

fn temp_dir(tag: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("bpn-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn read_shp(path: &std::path::Path) -> bpn_core::shp::Layer {
    let shp = std::fs::read(path).unwrap();
    let dbf = std::fs::read(path.with_extension("dbf")).unwrap();
    bpn_core::shp::read(&shp, Some(&dbf), Some("UTF-8")).unwrap().layer
}

fn value(layer: &bpn_core::shp::Layer, row: usize, field: &str) -> String {
    let i = layer
        .fields
        .iter()
        .position(|f| f.name == field)
        .unwrap_or_else(|| panic!("no field {field}"));
    layer.features[row].values[i].clone()
}

fn closed_polylines_on(h: &TestHost, layer: &str) -> Vec<(Handle, Vec<Pt>)> {
    h.doc
        .entities()
        .filter(|e| e.common().layer == layer)
        .filter_map(|e| match e {
            EntityType::LwPolyline(p) if p.is_closed => Some((
                p.common.handle,
                p.vertices.iter().map(|v| Pt::new(v.location.x, v.location.y)).collect(),
            )),
            _ => None,
        })
        .collect()
}

fn ring_area(pts: &[Pt]) -> f64 {
    let n = pts.len();
    (0..n)
        .map(|i| pts[i].x * pts[(i + 1) % n].y - pts[(i + 1) % n].x * pts[i].y)
        .sum::<f64>()
        .abs()
        / 2.0
}

#[test]
fn shapefile_export_writes_parcels_with_nib_area_perimeter_and_prj() {
    let dir = temp_dir("shpout");
    let out = dir.join("bidang.shp");
    let mut h = TestHost::default();
    h.run("BPNZONE 48.2");
    two_parcels(&mut h);
    h.add_nib((236010.0, 817005.0), "31.71.01.01.00001");
    h.add_nib((236030.0, 817005.0), "31.71.01.01.00002");

    h.run(&format!("BPNSHPOUT {}", out.display()));
    assert!(h.errors.is_empty(), "{:?}", h.errors);
    assert!(h.said("2 parcel"), "{:?}", h.out);
    for ext in ["shp", "shx", "dbf", "prj", "cpg"] {
        assert!(out.with_extension(ext).exists(), "{ext} missing");
    }
    let prj = std::fs::read_to_string(out.with_extension("prj")).unwrap();
    assert_eq!(
        prj,
        bpn_core::shp::prj::tm3(bpn_core::tm3::Tm3Zone::parse("48.2").unwrap())
    );
    let layer = read_shp(&out);
    assert_eq!(layer.kind, bpn_core::shp::Kind::Polygon);
    assert_eq!(layer.features.len(), 2);
    let names: Vec<&str> = layer.fields.iter().map(|f| f.name.as_str()).collect();
    assert_eq!(&names[..3], ["NIB", "LUAS", "KELILING"]);
    let mut nibs: Vec<String> = (0..2).map(|r| value(&layer, r, "NIB")).collect();
    nibs.sort();
    assert_eq!(nibs, ["31.71.01.01.00001", "31.71.01.01.00002"]);
    for r in 0..2 {
        assert_eq!(value(&layer, r, "LUAS").parse::<f64>().unwrap(), 200.0);
        assert_eq!(value(&layer, r, "KELILING").parse::<f64>().unwrap(), 60.0);
    }

    // An existing set is not overwritten without REPLACE.
    let before = std::fs::read(&out).unwrap();
    h.run(&format!("BPNSHPOUT {}", dir.join("bidang").display()));
    assert!(h.said("already exist"), "{:?} {:?}", h.out, h.errors);
    assert_eq!(std::fs::read(&out).unwrap(), before);
    h.run(&format!("BPNSHPOUT REPLACE {}", out.display()));
    assert!(h.errors.is_empty(), "{:?}", h.errors);
    assert!(h.said("Replaced"), "{:?}", h.out);

    // No zone, no export; a folder that is not there is refused.
    let mut bare = TestHost::default();
    two_parcels(&mut bare);
    bare.run(&format!("BPNSHPOUT {}", dir.join("x.shp").display()));
    assert!(!bare.errors.is_empty());
    assert!(!dir.join("x.shp").exists());
    h.run(&format!("BPNSHPOUT {}", dir.join("nope").join("x.shp").display()));
    assert!(h.said("not found"), "{:?}", h.errors);
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn shapefile_round_trip_keeps_holes_attributes_and_converts_zones() {
    use bpn_core::shp::{self, Feature, Field, Geometry, Kind, Layer, P3};
    use bpn_core::tm3::{rezone, Tm3Zone};
    let dir = temp_dir("shpin");
    let z49 = Tm3Zone::parse("49.1").unwrap();
    let z48 = Tm3Zone::parse("48.2").unwrap();
    // A 40 × 30 m parcel in zone 49.1 with a 10 × 10 m hole, and a plain one.
    let (ox, oy) = rezone(z48, z49, 236000.0, 817000.0);
    let p = |x: f64, y: f64| P3 {
        x: ox + x,
        y: oy + y,
        z: 0.0,
    };
    let outer = vec![p(0.0, 0.0), p(0.0, 30.0), p(40.0, 30.0), p(40.0, 0.0), p(0.0, 0.0)];
    let hole = vec![
        p(10.0, 10.0),
        p(20.0, 10.0),
        p(20.0, 20.0),
        p(10.0, 20.0),
        p(10.0, 10.0),
    ];
    let second = vec![p(40.0, 0.0), p(40.0, 30.0), p(60.0, 30.0), p(60.0, 0.0), p(40.0, 0.0)];
    let long = "Jl. Merdeka Utara ".repeat(13); // 234 characters
    let src = Layer {
        kind: Kind::Polygon,
        has_z: false,
        fields: vec![
            Field::text("NIB", 20),
            Field::text("PEMILIK", 254),
            Field::number("TAHUN", 4, 0),
        ],
        features: vec![
            Feature {
                geometry: Geometry::Parts(vec![outer, hole]),
                values: vec!["00001".into(), "Ñoño Sutrisno 林".into(), "1998".into()],
            },
            Feature {
                geometry: Geometry::Parts(vec![second]),
                values: vec!["00002".into(), long.trim_end().into(), "2024".into()],
            },
        ],
    };
    let files = shp::write(&src, (2026, 12, 12)).unwrap();
    let input = dir.join("Persil 49.shp");
    std::fs::write(&input, &files.shp).unwrap();
    std::fs::write(input.with_extension("shx"), &files.shx).unwrap();
    std::fs::write(input.with_extension("dbf"), &files.dbf).unwrap();
    std::fs::write(input.with_extension("cpg"), "UTF-8").unwrap();
    std::fs::write(input.with_extension("prj"), shp::prj::tm3(z49)).unwrap();

    let mut h = TestHost::default();
    h.run("BPNZONE 48.2");
    h.run(&format!("BPNSHPIN \"{}\"", input.display()));
    assert!(h.errors.is_empty(), "{:?}", h.errors);
    assert!(h.said("converted to TM-3 48.2"), "{:?}", h.out);
    let rings = closed_polylines_on(&h, "BPN_BIDANG");
    assert_eq!(rings.len(), 3, "two outers and a hole");
    // The outer lands where PROJ-equivalent rezoning puts it, at mm level.
    let (wx, wy) = (236000.0, 817000.0);
    assert!(
        rings
            .iter()
            .any(|(_, r)| r.iter().any(|q| (q.x - wx).abs() < 1e-3 && (q.y - wy).abs() < 1e-3)),
        "{rings:?}"
    );
    // Grid areas change between zones (the scale differs), so compare with
    // the source rings converted point by point.
    let in48 = |ring: &[P3]| -> Vec<Pt> {
        ring[..ring.len() - 1]
            .iter()
            .map(|q| {
                let (x, y) = rezone(z49, z48, q.x, q.y);
                Pt::new(x, y)
            })
            .collect()
    };
    let src_parts = |i: usize| match &src.features[i].geometry {
        Geometry::Parts(p) => p.clone(),
        _ => unreachable!(),
    };
    let (outer48, hole48, second48) = (in48(&src_parts(0)[0]), in48(&src_parts(0)[1]), in48(&src_parts(1)[0]));
    let mut want: Vec<f64> = [&hole48, &second48, &outer48].iter().map(|r| ring_area(r)).collect();
    want.sort_by(f64::total_cmp);
    let mut areas: Vec<f64> = rings.iter().map(|(_, r)| ring_area(r)).collect();
    areas.sort_by(f64::total_cmp);
    for (got, w) in areas.iter().zip(&want) {
        assert!((got - w).abs() < 1e-6, "{areas:?} vs {want:?}");
    }
    assert!((want[0] - 100.0).abs() < 0.5, "the hole is about 10 × 10 m, {want:?}");
    let mut nibs = h.texts_on("BPN_NIB");
    nibs.sort();
    assert_eq!(nibs, ["00001", "00002"]);
    // Every ring carries its feature's attributes.
    for (handle, _) in &rings {
        assert!(h.read_record(*handle, "BPN_SHP").is_some(), "no XDATA on {handle:?}");
    }

    // Out again: one feature with its hole, the original fields kept.
    let back = dir.join("back.shp");
    h.run(&format!("BPNSHPOUT {}", back.display()));
    assert!(h.errors.is_empty(), "{:?}", h.errors);
    let layer = read_shp(&back);
    assert_eq!(layer.features.len(), 2, "{:?}", h.out);
    let names: Vec<&str> = layer.fields.iter().map(|f| f.name.as_str()).collect();
    assert_eq!(names, ["NIB", "LUAS", "KELILING", "PEMILIK", "TAHUN"]);
    let row = |nib: &str| (0..2).find(|&r| value(&layer, r, "NIB") == nib).unwrap();
    let a = row("00001");
    let b = row("00002");
    assert_eq!(value(&layer, a, "PEMILIK"), "Ñoño Sutrisno 林");
    assert_eq!(value(&layer, b, "PEMILIK"), long.trim_end());
    assert_eq!(value(&layer, a, "TAHUN"), "1998");
    let perimeter = |r: &[Pt]| (0..r.len()).map(|i| r[i].dist(r[(i + 1) % r.len()])).sum::<f64>();
    let luas: f64 = value(&layer, a, "LUAS").parse().unwrap();
    assert!(
        (luas - (ring_area(&outer48) - ring_area(&hole48))).abs() < 0.0006,
        "outer minus hole, {luas}"
    );
    let kel: f64 = value(&layer, a, "KELILING").parse().unwrap();
    assert!(
        (kel - (perimeter(&outer48) + perimeter(&hole48))).abs() < 0.0006,
        "outer and hole, {kel}"
    );
    match &layer.features[a].geometry {
        Geometry::Parts(parts) => assert_eq!(parts.len(), 2),
        g => panic!("{g:?}"),
    }

    // A .prj this plugin cannot convert is refused before anything is drawn.
    let bad = dir.join("bad.shp");
    std::fs::write(&bad, &files.shp).unwrap();
    std::fs::write(bad.with_extension("dbf"), &files.dbf).unwrap();
    std::fs::write(
        bad.with_extension("prj"),
        r#"PROJCS["x",GEOGCS["x",DATUM["x",SPHEROID["Bessel 1841",6377397.155,299.1528128]],PRIMEM["Greenwich",0],UNIT["Degree",0.0174532925199433]],PROJECTION["Mercator"],UNIT["Meter",1]]"#,
    )
    .unwrap();
    let count = h.doc.entities().count();
    h.run(&format!("BPNSHPIN {} LAYER OTHER", bad.display()));
    assert!(!h.errors.is_empty(), "{:?}", h.out);
    assert_eq!(h.doc.entities().count(), count);
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn shapefile_points_round_trip_with_names_and_heights() {
    let dir = temp_dir("shppt");
    let csv = dir.join("titik.csv");
    std::fs::write(
        &csv,
        "Nama;X;Y;Z\nBT1;236000,123;817000,456;12,5\nBT2;236010;817000;12\n",
    )
    .unwrap();
    let mut h = TestHost::default();
    h.run("BPNZONE 48.2");
    h.run(&format!("BPNIMPORT \"{}\"", csv.display()));
    let out = dir.join("titik.shp");
    h.run(&format!("BPNSHPOUT TITIK {}", out.display()));
    assert!(h.errors.is_empty(), "{:?}", h.errors);
    let layer = read_shp(&out);
    assert_eq!(layer.kind, bpn_core::shp::Kind::Point);
    assert!(layer.has_z);
    assert_eq!(layer.features.len(), 2);
    let row = (0..2).find(|&r| value(&layer, r, "NAMA") == "BT1").expect("BT1 named");
    assert_eq!(value(&layer, row, "X").parse::<f64>().unwrap(), 236000.123);
    assert_eq!(value(&layer, row, "Z").parse::<f64>().unwrap(), 12.5);

    let mut g = TestHost::default();
    g.run("BPNZONE 48.2");
    g.run(&format!("BPNSHPIN {}", out.display()));
    assert!(g.errors.is_empty(), "{:?}", g.errors);
    assert_eq!(g.count_on("BPN_TITIK_UKUR"), 2);
    let mut names = g.texts_on("BPN_NAMA_TITIK");
    names.sort();
    assert_eq!(names, ["BT1", "BT2"]);
    std::fs::remove_dir_all(&dir).ok();
}

// ── AutoCAD keys ────────────────────────────────────────────────────────

#[cfg(target_os = "linux")]
#[test]
fn keys_fill_only_free_keys_and_missing_aliases_and_come_out_again() {
    let dir = temp_dir("keys");
    let cfg = dir.join("OpenCADStudio");
    std::fs::create_dir_all(&cfg).unwrap();
    // Only this test reads the config folder.
    std::env::set_var("XDG_CONFIG_HOME", &dir);
    let settings = |rows: &str| {
        std::fs::write(
            cfg.join("settings.json"),
            format!(r#"{{"shortcuts":{{"bindings":{{{rows}}}}}}}"#),
        )
        .unwrap()
    };
    // The user's own: Ctrl+B already snap, Ctrl+D distance.
    settings(r#""CTRL+F":"FIND","CTRL+1":"PROPERTIES","CTRL+D":"DIST","CTRL+B":"SNAP","F3":"TOGGLEOSNAP""#);
    let pgp = "; OpenCADStudio command aliases.\nL,        *LINE\nLS,       *LAYERSTATE\n";
    std::fs::write(cfg.join("ocad.pgp"), pgp).unwrap();

    let mut h = TestHost::default();
    h.run("BPNKEYS");
    assert!(h.errors.is_empty(), "{:?}", h.errors);
    assert!(h.said("Kept: Ctrl+F is FIND"), "{:?}", h.out);
    assert!(h.said("Kept your alias LS = LAYERSTATE"), "{:?}", h.out);
    assert!(h.quiet.is_empty(), "listing changes nothing");

    h.run("BPNKEYS APPLY");
    assert!(h.errors.is_empty(), "{:?}", h.errors);
    assert!(
        h.quiet.contains(&"SHORTCUTS SET CTRL+2 ADCENTER".to_string()),
        "{:?}",
        h.quiet
    );
    assert!(
        h.quiet
            .contains(&"SHORTCUTS SET CTRL+SHIFT+P QUICKPROPERTIES".to_string()),
        "{:?}",
        h.quiet
    );
    assert!(!h.quiet.contains(&"SHORTCUTS SET CTRL+1 PROPERTIES".to_string()));
    assert!(!h.quiet.iter().any(|l| l.starts_with("SHORTCUTS SET CTRL+F ")
        || l.starts_with("SHORTCUTS SET CTRL+D ")
        || l.starts_with("SHORTCUTS SET CTRL+B ")));
    assert!(h.said("11 AutoCAD key(s) set"), "{:?}", h.out);
    let written = std::fs::read_to_string(cfg.join("ocad.pgp")).unwrap();
    assert!(written.starts_with(pgp));
    assert!(written.contains("DTEXT,") && written.contains("-H,"));
    assert_eq!(std::fs::read_to_string(cfg.join("ocad.pgp.bpnkeys-bak")).unwrap(), pgp);
    assert!(h.said("starts again"), "{:?}", h.out);
    assert!(cfg.join("bpnkeys.json").exists());

    // A second APPLY adds no alias twice and keeps the first backup.
    std::fs::write(cfg.join("ocad.pgp"), format!("{written}ZZ,*ZOOM\n")).unwrap();
    h.run("BPNKEYS APPLY");
    assert_eq!(
        std::fs::read_to_string(cfg.join("ocad.pgp")).unwrap(),
        format!("{written}ZZ,*ZOOM\n")
    );
    assert_eq!(std::fs::read_to_string(cfg.join("ocad.pgp.bpnkeys-bak")).unwrap(), pgp);
    std::fs::write(cfg.join("ocad.pgp"), &written).unwrap();

    h.run("BPNKEYS APPLY ALL");
    assert!(
        h.quiet.contains(&"SHORTCUTS SET CTRL+F TOGGLEOSNAP".to_string()),
        "{:?}",
        h.quiet
    );
    assert!(h.said("Ctrl+F TOGGLEOSNAP (was FIND)"), "{:?}", h.out);

    // REMOVE: as the host would have saved it after APPLY ALL. The user then
    // set Ctrl+G themselves.
    settings(
        r#""CTRL+F":"TOGGLEOSNAP","CTRL+1":"PROPERTIES","CTRL+2":"ADCENTER","CTRL+D":"TOGGLEDUCS","CTRL+B":"SNAP","CTRL+G":"LINE""#,
    );
    h.quiet.clear();
    h.run("BPNKEYS REMOVE");
    assert!(h.errors.is_empty(), "{:?}", h.errors);
    assert!(
        h.quiet.contains(&"SHORTCUTS SET CTRL+F FIND".to_string()),
        "{:?}",
        h.quiet
    );
    assert!(h.quiet.contains(&"SHORTCUTS CLEAR CTRL+2".to_string()), "{:?}", h.quiet);
    // The user's Ctrl+D comes back; their own Ctrl+B and Ctrl+G stay.
    assert!(
        h.quiet.contains(&"SHORTCUTS SET CTRL+D DIST".to_string()),
        "{:?}",
        h.quiet
    );
    assert!(
        !h.quiet
            .iter()
            .any(|l| l.contains("CTRL+1") || l.contains("CTRL+B") || l.contains("CTRL+G")),
        "{:?}",
        h.quiet
    );
    assert!(
        h.said("Left alone, since they changed after BPNKEYS APPLY"),
        "{:?}",
        h.out
    );
    assert_eq!(std::fs::read_to_string(cfg.join("ocad.pgp")).unwrap(), pgp);
    // A second REMOVE changes no key.
    h.quiet.clear();
    h.run("BPNKEYS REMOVE");
    assert!(h.quiet.is_empty(), "{:?}", h.quiet);

    // The host saved the aliases again (sorted, no comments) before a restart:
    // REMOVE still finds them by name.
    std::fs::write(cfg.join("ocad.pgp"), "3P,*3DPOLY\nL,*LINE\nLS,*LAYERSTATE\nXB,*XBIND\n").unwrap();
    h.run("BPNKEYS REMOVE");
    assert_eq!(
        std::fs::read_to_string(cfg.join("ocad.pgp")).unwrap(),
        "L,*LINE\nLS,*LAYERSTATE\n"
    );

    // A host that refuses the line: its own reason is shown.
    settings(r#""CTRL+F":"FIND""#);
    h.quiet_error = Some("SCRIPTCOMMANDS is 0".into());
    h.errors.clear();
    h.run("BPNKEYS APPLY");
    assert!(
        h.errors
            .iter()
            .any(|e| e.contains("Not set") && e.contains("SCRIPTCOMMANDS is 0")),
        "{:?}",
        h.errors
    );
    h.quiet_error = None;

    // A default key the user cleared stays cleared.
    std::fs::write(
        cfg.join("settings.json"),
        r#"{"shortcuts":{"bindings":{"CTRL+F":"FIND"},"known_defaults":["CTRL+Q","CTRL+S"]}}"#,
    )
    .unwrap();
    h.quiet.clear();
    h.run("BPNKEYS APPLY");
    assert!(
        !h.quiet.iter().any(|l| l.contains("CTRL+Q ") || l.contains("CTRL+S ")),
        "{:?}",
        h.quiet
    );
    assert!(h.said("Ctrl+Q (cleared by you)"), "{:?}", h.out);

    h.run("BPNKEYS NONSENSE");
    assert!(!h.errors.is_empty());
    std::fs::remove_dir_all(&dir).ok();
}

// ── Shapefiles: review fixes ────────────────────────────────────────────

/// Write `layer` as `path` (.shp) with its .shx, .dbf and, if given, a .prj.
fn put_shapefile(path: &std::path::Path, layer: &bpn_core::shp::Layer, prj: Option<&str>) {
    let files = bpn_core::shp::write(layer, (2026, 12, 12)).unwrap();
    std::fs::write(path, &files.shp).unwrap();
    std::fs::write(path.with_extension("shx"), &files.shx).unwrap();
    std::fs::write(path.with_extension("dbf"), &files.dbf).unwrap();
    if let Some(p) = prj {
        std::fs::write(path.with_extension("prj"), p).unwrap();
    }
}

fn square_ring(x: f64, y: f64, w: f64, clockwise: bool) -> Vec<bpn_core::shp::P3> {
    use bpn_core::shp::P3;
    let mut r = vec![
        P3::new(x, y, 0.0),
        P3::new(x, y + w, 0.0),
        P3::new(x + w, y + w, 0.0),
        P3::new(x + w, y, 0.0),
    ];
    if !clockwise {
        r.reverse();
    }
    r.push(r[0]);
    r
}

/// One 40 × 40 m parcel with a 10 × 10 m hole, in TM-3 48.2.
fn holed_parcel(fields: Vec<bpn_core::shp::Field>, values: Vec<String>) -> bpn_core::shp::Layer {
    use bpn_core::shp::{Feature, Geometry, Kind, Layer};
    Layer {
        kind: Kind::Polygon,
        has_z: false,
        fields,
        features: vec![Feature {
            geometry: Geometry::Parts(vec![
                square_ring(236000.0, 817000.0, 40.0, true),
                square_ring(236010.0, 817010.0, 10.0, false),
            ]),
            values,
        }],
    }
}

fn tm3_48_2() -> String {
    bpn_core::shp::prj::tm3(bpn_core::tm3::Tm3Zone::parse("48.2").unwrap())
}

#[test]
fn shapefile_with_a_dotted_name_reads_its_own_dbf() {
    use bpn_core::shp::Field;
    let dir = temp_dir("shpdot");
    let main = dir.join("bidang.v2.shp");
    put_shapefile(
        &main,
        &holed_parcel(vec![Field::text("PEMILIK", 10)], vec!["Siti".into()]),
        Some(&tm3_48_2()),
    );
    // bidang.v2.shp writes bidang.v2.dbf; a different bidang.dbf sits beside it.
    let decoy = dir.join("bidang.shp");
    put_shapefile(
        &decoy,
        &holed_parcel(vec![Field::text("SALAH", 10)], vec!["x".into()]),
        None,
    );
    let mut h = TestHost::default();
    h.run("BPNZONE 48.2");
    h.run(&format!("BPNSHPIN {}", main.display()));
    assert!(h.errors.is_empty(), "{:?}", h.errors);
    assert!(h.said("(PEMILIK)"), "{:?}", h.out);
    assert!(!h.said("SALAH"), "{:?}", h.out);
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn shapefile_odd_names_nulls_and_reserved_columns() {
    use bpn_core::shp::Field;
    let dir = temp_dir("shpodd");
    let input = dir.join("persil.shp");
    // A non-ASCII column name (GDAL writes UTF-8 names), a null NIB written as
    // asterisks, and a LUAS that is not what the drawing measures.
    put_shapefile(
        &input,
        &holed_parcel(
            vec![
                Field::number("NIB", 14, 0),
                Field::number("LUAS", 16, 3),
                Field::text("PEMILIK_E", 10),
            ],
            vec![String::new(), "999.000".into(), "Siti".into()],
        ),
        Some(&tm3_48_2()),
    );
    let mut dbf = std::fs::read(input.with_extension("dbf")).unwrap();
    // Third column's name at 32 + 2 * 32 = 96: PEMILIK_É in UTF-8 (10 bytes).
    dbf[96..107].copy_from_slice(b"PEMILIK_\xC3\x89\0");
    let hlen = u16::from_le_bytes([dbf[8], dbf[9]]) as usize;
    dbf[hlen + 1..hlen + 15].copy_from_slice(b"**************");
    std::fs::write(input.with_extension("dbf"), &dbf).unwrap();
    std::fs::write(input.with_extension("cpg"), "UTF-8").unwrap();

    let mut h = TestHost::default();
    h.run("BPNZONE 48.2");
    h.run(&format!("BPNSHPIN {}", input.display()));
    assert!(h.errors.is_empty(), "{:?}", h.errors);
    assert!(
        h.texts_on("BPN_NIB").is_empty(),
        "no asterisk label: {:?}",
        h.texts_on("BPN_NIB")
    );
    assert!(h.said("PEMILIK_É"), "{:?}", h.out);
    assert!(
        h.said("LUAS_ASAL"),
        "the import says where the file's LUAS goes: {:?}",
        h.out
    );

    let out = dir.join("keluar.shp");
    h.run(&format!("BPNSHPOUT {}", out.display()));
    assert!(h.errors.is_empty(), "{:?}", h.errors);
    assert!(h.said("PEMILIK_É → PEMILIK__"), "{:?}", h.out);
    let layer = read_shp(&out);
    let names: Vec<&str> = layer.fields.iter().map(|f| f.name.as_str()).collect();
    assert_eq!(names, ["NIB", "LUAS", "KELILING", "LUAS_ASAL", "PEMILIK__"]);
    assert_eq!(value(&layer, 0, "LUAS").parse::<f64>().unwrap(), 1500.0);
    assert_eq!(value(&layer, 0, "LUAS_ASAL"), "999.000");
    assert_eq!(value(&layer, 0, "PEMILIK__"), "Siti");
    assert_eq!(value(&layer, 0, "NIB"), "");
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn shapefile_selected_parcel_takes_its_hole_and_imports_never_mix() {
    use bpn_core::shp::{Field, Geometry};
    let dir = temp_dir("shpsel");
    let input = dir.join("persil.shp");
    put_shapefile(
        &input,
        &holed_parcel(vec![Field::text("NIB", 14)], vec!["00001".into()]),
        Some(&tm3_48_2()),
    );
    let mut h = TestHost::default();
    h.run("BPNZONE 48.2");
    // The same file twice: two outers on top of each other, two holes.
    h.run(&format!("BPNSHPIN {}", input.display()));
    h.run(&format!("BPNSHPIN {}", input.display()));
    assert!(h.errors.is_empty(), "{:?}", h.errors);
    let rings = closed_polylines_on(&h, "BPN_BIDANG");
    assert_eq!(rings.len(), 4);
    let features: Vec<String> = rings
        .iter()
        .map(|(hd, _)| {
            opencad_bpn::shapefile::decode(h.read_record(*hd, "BPN_SHP").unwrap())
                .unwrap()
                .feature
        })
        .collect();
    let mut distinct = features.clone();
    distinct.sort();
    distinct.dedup();
    assert_eq!(distinct.len(), 2, "two imports, two feature ids: {features:?}");

    let all = dir.join("all.shp");
    h.run(&format!("BPNSHPOUT {}", all.display()));
    assert!(h.errors.is_empty(), "{:?}", h.errors);
    let layer = read_shp(&all);
    assert_eq!(layer.features.len(), 2);
    for r in 0..2 {
        assert_eq!(
            value(&layer, r, "LUAS").parse::<f64>().unwrap(),
            1500.0,
            "each keeps one hole"
        );
        assert!(matches!(&layer.features[r].geometry, Geometry::Parts(p) if p.len() == 2));
    }

    // Select only the first outer ring: its hole comes along.
    let outer = rings
        .iter()
        .find(|(_, r)| ring_area(r) > 1000.0)
        .map(|(hd, _)| *hd)
        .unwrap();
    h.selection = vec![outer];
    let one = dir.join("one.shp");
    h.run(&format!("BPNSHPOUT {}", one.display()));
    assert!(h.errors.is_empty(), "{:?}", h.errors);
    assert!(h.said("Took 1 hole"), "{:?}", h.out);
    let layer = read_shp(&one);
    assert_eq!(layer.features.len(), 1);
    assert_eq!(value(&layer, 0, "LUAS").parse::<f64>().unwrap(), 1500.0);
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn shapefile_feature_ids_stay_short_with_long_file_names() {
    use bpn_core::shp::Field;
    use ocs_plugin_api::host::XDataValue;
    let dir = temp_dir("shplong");
    // 250 characters: the longest name most disks allow with ".shp".
    let input = dir.join(format!("{}.shp", "p".repeat(250)));
    put_shapefile(
        &input,
        &holed_parcel(vec![Field::text("NIB", 14)], vec!["00001".into()]),
        Some(&tm3_48_2()),
    );
    let mut h = TestHost::default();
    h.run("BPNZONE 48.2");
    h.run(&format!("BPNSHPIN {}", input.display()));
    assert!(h.errors.is_empty(), "{:?}", h.errors);
    for (hd, _) in closed_polylines_on(&h, "BPN_BIDANG") {
        for v in &h.read_record(hd, "BPN_SHP").unwrap().values {
            if let XDataValue::String(s) = v {
                assert!(s.len() <= 255, "{} bytes", s.len());
            }
        }
    }
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn shapefile_with_nothing_to_draw_changes_nothing() {
    use bpn_core::shp::{Feature, Field, Geometry, Kind, Layer, P3};
    let dir = temp_dir("shpnull");
    let input = dir.join("kosong.shp");
    // Coordinates, but only a ring with no area: nothing to draw.
    let flat = vec![
        P3::new(236000.0, 817000.0, 0.0),
        P3::new(236010.0, 817000.0, 0.0),
        P3::new(236020.0, 817000.0, 0.0),
        P3::new(236000.0, 817000.0, 0.0),
    ];
    let layer = Layer {
        kind: Kind::Polygon,
        has_z: false,
        fields: vec![Field::text("NIB", 4)],
        features: vec![
            Feature {
                geometry: Geometry::Null,
                values: vec!["1".into()],
            },
            Feature {
                geometry: Geometry::Parts(vec![flat]),
                values: vec!["2".into()],
            },
        ],
    };
    put_shapefile(&input, &layer, Some(&tm3_48_2()));
    let mut h = TestHost::default();
    h.run(&format!("BPNSHPIN {}", input.display()));
    assert!(h.said("no shapes"), "{:?} {:?}", h.out, h.errors);
    assert!(h.geo.is_none(), "no zone set");
    assert!(h.xrecords.is_empty(), "no settings stored");
    assert!(h.layers.is_empty(), "no layers made: {:?}", h.layers);
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn shapefile_z_of_polygons_is_reported_as_dropped() {
    // A PolygonZ file (type 15) made byte by byte, with heights.
    let dir = temp_dir("shpz");
    let input = dir.join("z.shp");
    let pts = [
        (236000.0, 817000.0),
        (236000.0, 817010.0),
        (236010.0, 817010.0),
        (236000.0, 817000.0),
    ];
    let mut c = Vec::new();
    c.extend_from_slice(&15i32.to_le_bytes());
    for v in [236000.0f64, 817000.0, 236010.0, 817010.0] {
        c.extend_from_slice(&v.to_le_bytes());
    }
    c.extend_from_slice(&1i32.to_le_bytes());
    c.extend_from_slice(&4i32.to_le_bytes());
    c.extend_from_slice(&0i32.to_le_bytes());
    for (x, y) in pts {
        c.extend_from_slice(&f64::to_le_bytes(x));
        c.extend_from_slice(&f64::to_le_bytes(y));
    }
    for v in [5.0f64, 8.0, 5.0, 6.0, 8.0, 5.0] {
        c.extend_from_slice(&v.to_le_bytes());
    }
    let mut shp = Vec::new();
    shp.extend_from_slice(&9994i32.to_be_bytes());
    shp.extend_from_slice(&[0u8; 20]);
    shp.extend_from_slice(&(((100 + 8 + c.len()) / 2) as i32).to_be_bytes());
    shp.extend_from_slice(&1000i32.to_le_bytes());
    shp.extend_from_slice(&15i32.to_le_bytes());
    shp.extend_from_slice(&[0u8; 64]);
    shp.extend_from_slice(&1i32.to_be_bytes());
    shp.extend_from_slice(&((c.len() / 2) as i32).to_be_bytes());
    shp.extend_from_slice(&c);
    std::fs::write(&input, &shp).unwrap();
    let mut h = TestHost::default();
    h.run("BPNZONE 48.2");
    h.run(&format!("BPNSHPIN {}", input.display()));
    assert!(h.errors.is_empty(), "{:?}", h.errors);
    assert_eq!(closed_polylines_on(&h, "BPN_BIDANG").len(), 1);
    assert!(h.said("heights (Z) of lines and polygons were not kept"), "{:?}", h.out);
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn shapefile_export_options_case_and_safe_replace() {
    let dir = temp_dir("shpopt");
    let mut h = TestHost::default();
    h.run("BPNZONE 48.2");
    two_parcels(&mut h);
    // Options after the name, and an upper-case extension kept.
    let up = dir.join("OUT.SHP");
    h.run(&format!("BPNSHPOUT {} REPLACE", up.display()));
    assert!(h.errors.is_empty(), "{:?}", h.errors);
    for ext in ["SHP", "SHX", "DBF", "PRJ", "CPG"] {
        assert!(
            dir.join(format!("OUT.{ext}")).exists(),
            "OUT.{ext}: {:?}",
            std::fs::read_dir(&dir).unwrap().collect::<Vec<_>>()
        );
    }
    assert!(!dir.join("OUT SHP REPLACE.shp").exists());
    // The same set named in lower case is the same set, and keeps its names.
    h.run(&format!("BPNSHPOUT {}", dir.join("out.shp").display()));
    assert!(h.said("already exist"), "{:?} {:?}", h.out, h.errors);
    h.run(&format!("BPNSHPOUT REPLACE {}", dir.join("out.shp").display()));
    assert!(h.errors.is_empty(), "{:?}", h.errors);
    assert!(h.said("to OUT.SHP"), "{:?}", h.out);
    assert!(!dir.join("out.shp").exists() || dir.join("OUT.SHP").exists());
    let names: Vec<String> = std::fs::read_dir(&dir)
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.to_lowercase().starts_with("out."))
        .collect();
    assert_eq!(names.len(), 5, "one set: {names:?}");

    // An old file that cannot be replaced leaves the whole old set as it was.
    let out = dir.join("bidang.shp");
    h.run(&format!("BPNSHPOUT {}", out.display()));
    assert!(h.errors.is_empty(), "{:?}", h.errors);
    std::fs::write(dir.join("bidang.qix"), b"old index").unwrap();
    let before = std::fs::read(&out).unwrap();
    std::fs::remove_file(out.with_extension("dbf")).unwrap();
    std::fs::create_dir(out.with_extension("dbf")).unwrap();
    h.add_parcel(
        &[
            (236040.0, 817000.0),
            (236060.0, 817000.0),
            (236060.0, 817010.0),
            (236040.0, 817010.0),
        ],
        true,
    );
    h.run(&format!("BPNSHPOUT REPLACE {}", out.display()));
    assert!(h.said("nothing was changed") || h.said("cannot"), "{:?}", h.errors);
    assert_eq!(std::fs::read(&out).unwrap(), before, "the old .shp is untouched");
    let leftovers: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().contains("bpn-tmp"))
        .collect();
    assert!(leftovers.is_empty(), "{leftovers:?}");
    // Once it can be replaced, the stale index goes with the old shapes.
    std::fs::remove_dir(out.with_extension("dbf")).unwrap();
    h.run(&format!("BPNSHPOUT REPLACE {}", out.display()));
    assert!(h.errors.is_empty(), "{:?}", h.errors);
    assert!(h.said("bidang.qix"), "{:?}", h.out);
    assert!(!dir.join("bidang.qix").exists());
    assert_eq!(read_shp(&out).features.len(), 3);
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn an_open_polyline_drawn_back_to_its_start_is_numbered_once_per_corner() {
    let mut h = TestHost::default();
    h.add_parcel(
        &[
            (236000.0, 817000.0),
            (236020.0, 817000.0),
            (236020.0, 817010.0),
            (236000.0, 817010.0),
            (236000.0, 817000.0),
        ],
        false,
    );
    h.run("BPNNOTITIK");
    let mut numbers = h.texts_on("BPN_NO_TITIK");
    numbers.sort();
    assert_eq!(numbers, vec!["1", "2", "3", "4"]);
    assert_eq!(h.count_on("BPN_TITIK_BATAS"), 4);
}

/// A closed polyline on the parcel layer drawn with a -Z extrusion, as
/// mirrored drawings have it: its object x runs west, so the plan's corners
/// are stored with x negated.
fn add_mirrored_parcel(h: &mut TestHost, plan: &[(f64, f64)]) -> Handle {
    let mut p = LwPolyline::from_points(plan.iter().map(|(x, y)| Vector2::new(-*x, *y)).collect());
    p.is_closed = true;
    p.normal = Vector3::new(0.0, 0.0, -1.0);
    p.common.layer = "BPN_BIDANG".into();
    h.add_entity(EntityType::LwPolyline(p))
}

#[test]
fn a_mirrored_polyline_is_checked_where_it_is_drawn() {
    let mut h = TestHost::default();
    h.add_parcel(
        &[
            (236000.0, 817000.0),
            (236020.0, 817000.0),
            (236020.0, 817010.0),
            (236000.0, 817010.0),
        ],
        true,
    );
    add_mirrored_parcel(
        &mut h,
        &[
            (236020.0, 817000.0),
            (236040.0, 817000.0),
            (236040.0, 817010.0),
            (236020.0, 817010.0),
        ],
    );
    h.add_nib((236008.0, 817004.0), "317101000100001");
    h.add_nib((236028.0, 817004.0), "317101000100002");
    h.run("BPNCHECK");
    assert!(h.said("Clean"), "{:?} {:?}", h.out, h.errors);
    // Overlapping its neighbour by a metre is found.
    let mut h2 = TestHost::default();
    h2.add_parcel(
        &[
            (236000.0, 817000.0),
            (236020.0, 817000.0),
            (236020.0, 817010.0),
            (236000.0, 817010.0),
        ],
        true,
    );
    add_mirrored_parcel(
        &mut h2,
        &[
            (236019.0, 817000.0),
            (236040.0, 817000.0),
            (236040.0, 817010.0),
            (236019.0, 817010.0),
        ],
    );
    h2.run("BPNCHECK");
    assert!(!h2.said("Clean"), "{:?}", h2.out);
}

#[test]
fn rezone_moves_mirrored_polylines_and_keeps_arcs_on_their_corners() {
    use bpn_core::tm3::{rezone, Tm3Zone};
    use ocs_plugin_api::host::acadrust::entities::Arc;
    let mut h = TestHost::default();
    h.run("BPNZONE 48.2");
    // On 48.2's central meridian, where 49.1's grid is about 1.4 mm in a
    // metre larger: a 30 m arc would miss its corners by 4 cm if its radius
    // stayed.
    let (cx, cy) = (200_000.0, 817_000.0);
    let mut arc = Arc::new();
    arc.center = Vector3::new(cx, cy, 0.0);
    arc.radius = 30.0;
    arc.start_angle = 0.0;
    arc.end_angle = std::f64::consts::FRAC_PI_2;
    h.add_entity(EntityType::Arc(arc));
    h.add_parcel(&[(cx + 30.0, cy), (cx + 40.0, cy + 40.0), (cx, cy + 30.0)], false);
    let plan = [
        (236020.0, 817000.0),
        (236040.0, 817000.0),
        (236040.0, 817010.0),
        (236020.0, 817010.0),
    ];
    add_mirrored_parcel(&mut h, &plan);

    h.run("BPNREZONE 49.1");
    assert!(h.said("whole drawing"), "{:?} {:?}", h.out, h.errors);
    let (from, to) = (Tm3Zone::new(48, 2).unwrap(), Tm3Zone::new(49, 1).unwrap());
    let arc = h
        .doc
        .entities()
        .find_map(|e| match e {
            EntityType::Arc(a) => Some(a.clone()),
            _ => None,
        })
        .unwrap();
    let rings: Vec<_> = h.doc.entities().filter_map(opencad_bpn::doc::ring_of).collect();
    let open = rings.iter().find(|r| !r.closed).unwrap();
    let ends = [
        Pt::new(
            arc.center.x + arc.radius * arc.start_angle.cos(),
            arc.center.y + arc.radius * arc.start_angle.sin(),
        ),
        Pt::new(
            arc.center.x + arc.radius * arc.end_angle.cos(),
            arc.center.y + arc.radius * arc.end_angle.sin(),
        ),
    ];
    assert!(
        ends[0].dist(open.vertices[0].p) < 0.0005,
        "{:?} {:?}",
        ends[0],
        open.vertices[0].p
    );
    assert!(
        ends[1].dist(open.vertices[2].p) < 0.0005,
        "{:?} {:?}",
        ends[1],
        open.vertices[2].p
    );
    assert!(arc.radius > 30.03, "{}", arc.radius);

    let mirrored = rings.iter().find(|r| r.closed).unwrap();
    for (v, (x, y)) in mirrored.vertices.iter().zip(plan) {
        let (e, n) = rezone(from, to, x, y);
        assert!(v.p.dist(Pt::new(e, n)) < 1e-6, "{:?} vs {e} {n}", v.p);
    }
}

// ── Review fixes: basemaps, CSV, layers, model space ────────────────────

fn gdal_tool(name: &str) -> Option<std::path::PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .filter(|d| !d.as_os_str().is_empty())
        .map(|d| d.join(name))
        .find(|p| p.is_file())
}

/// A small GeoTIFF made by GDAL, in `srs`, with its top-left corner at (x, y).
fn gdal_tiff(path: &std::path::Path, srs: &str, x: f64, y: f64, size: u32) -> bool {
    let Some(create) = gdal_tool("gdal_create") else {
        return false;
    };
    std::process::Command::new(create)
        .args([
            "-q",
            "-of",
            "GTiff",
            "-outsize",
            &size.to_string(),
            &size.to_string(),
            "-bands",
            "1",
        ])
        .args(["-a_srs", srs, "-a_ullr"])
        .args([x, y, x + size as f64, y - size as f64].map(|v| v.to_string()))
        .arg(path)
        .status()
        .is_ok_and(|s| s.success())
}

fn origin_of(path: &std::path::Path) -> (f64, f64) {
    let info = bpn_core::geotiff::read(std::io::BufReader::new(std::fs::File::open(path).unwrap())).unwrap();
    info.affine().unwrap().at(0.0, 0.0)
}

fn images(h: &TestHost) -> Vec<ocs_plugin_api::host::acadrust::entities::RasterImage> {
    h.doc
        .entities()
        .filter_map(|e| match e {
            EntityType::RasterImage(r) => Some(r.clone()),
            _ => None,
        })
        .collect()
}

/// A GeoTIFF in a Transverse Mercator of its own (no EPSG code) carries the
/// WGS84 geographic code it is based on; that does not make it lat/long.
#[test]
fn basemap_in_a_projection_of_its_own_is_attached() {
    let dir = temp_dir("ownproj");
    let tif = dir.join("custom.tif");
    let srs = "+proj=tmerc +lat_0=0 +lon_0=106.5 +k=0.9999 +x_0=200000 +y_0=1500000 +datum=WGS84 +units=m";
    if !gdal_tiff(&tif, srs, 236000.0, 818000.0, 10) {
        eprintln!("gdal_create not found; skipped");
        return;
    }
    let real = std::fs::canonicalize(&tif).unwrap().to_string_lossy().into_owned();
    for zone in [false, true] {
        let mut h = TestHost::default();
        h.pictures.insert(real.clone(), (10.0, 10.0));
        if zone {
            h.run("BPNZONE 48.2");
        }
        h.run(&format!("BPNBASEMAP {}", tif.display()));
        assert!(h.errors.is_empty(), "zone {zone}: {:?} {:?}", h.errors, h.out);
        assert!(!h.said("latitude/longitude"), "{:?}", h.out);
        assert_eq!(images(&h).len(), 1, "{:?}", h.out);
        if zone {
            assert!(h.said("projection of its own"), "{:?}", h.out);
        }
    }
    std::fs::remove_dir_all(&dir).ok();
}

/// ECW/JP2/SID conversions: each source has its own GeoTIFF, an earlier one
/// is reused only for the very same file, and a failed rename keeps the
/// finished conversion.
#[test]
fn conversions_keep_apart_and_notice_a_changed_source() {
    let Some(gdal) = gdal_tool("gdal_translate") else {
        eprintln!("gdal_translate not found; skipped");
        return;
    };
    let dir = temp_dir("convert");
    let srs = "EPSG:23834";
    // GDAL opens a file by its content, so GeoTIFFs stand in for JP2 here.
    let (jp2, j2k) = (dir.join("peta.jp2"), dir.join("peta.j2k"));
    if !gdal_tiff(&jp2, srs, 236000.0, 818000.0, 10) || !gdal_tiff(&j2k, srs, 300000.0, 900000.0, 10) {
        eprintln!("gdal_create not found; skipped");
        return;
    }
    let mut h = TestHost::default();
    h.run("BPNZONE 48.2");
    // Through the command, with gdal_translate found on PATH.
    let out_jp2 = opencad_bpn::commands::converted_name(&jp2);
    h.run(&format!("BPNBASEMAP {}", jp2.display()));
    assert!(out_jp2.is_file(), "{:?} {:?}", h.out, h.errors);
    assert!(h.said("cannot be stopped"), "{:?}", h.out);
    assert_eq!(origin_of(&out_jp2), (236000.0, 818000.0));

    let out_j2k = opencad_bpn::commands::convert_image(&mut h, Some(&gdal), &j2k).unwrap();
    assert_ne!(out_j2k, out_jp2);
    assert_eq!(origin_of(&out_j2k), (300000.0, 900000.0), "{:?}", h.out);

    // The same file again: reused.
    h.out.clear();
    assert_eq!(
        opencad_bpn::commands::convert_image(&mut h, Some(&gdal), &jp2),
        Some(out_jp2.clone())
    );
    assert!(h.said("converted earlier"), "{:?}", h.out);

    // A new copy of the source with an older modification time (as a
    // Windows copy keeps it): converted again.
    let t_old = std::fs::metadata(&jp2).unwrap().modified().unwrap() - std::time::Duration::from_secs(3600);
    assert!(gdal_tiff(&jp2, srs, 240000.0, 820000.0, 12));
    std::fs::File::options()
        .write(true)
        .open(&jp2)
        .unwrap()
        .set_modified(t_old)
        .unwrap();
    h.out.clear();
    assert_eq!(
        opencad_bpn::commands::convert_image(&mut h, Some(&gdal), &jp2),
        Some(out_jp2.clone())
    );
    assert!(!h.said("converted earlier"), "{:?}", h.out);
    assert_eq!(origin_of(&out_jp2), (240000.0, 820000.0));

    // The old GeoTIFF cannot be replaced (here a folder of that name; on
    // Windows, a file in use): the new one is kept and named.
    let sid = dir.join("peta.sid");
    std::fs::copy(&j2k, &sid).unwrap();
    std::fs::create_dir_all(opencad_bpn::commands::converted_name(&sid)).unwrap();
    h.out.clear();
    h.errors.clear();
    assert_eq!(opencad_bpn::commands::convert_image(&mut h, Some(&gdal), &sid), None);
    assert!(
        h.errors.iter().any(|e| e.contains("conversion worked")),
        "{:?}",
        h.errors
    );
    assert!(
        !h.errors.iter().any(|e| e.contains("gdal_translate failed")),
        "{:?}",
        h.errors
    );
    let kept: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .filter_map(|e| e.ok())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.starts_with("peta_sid_bpn.") && n.ends_with(".part.tif"))
        .collect();
    assert_eq!(kept.len(), 1, "{kept:?}");
    assert!(h.said(&kept[0]), "{:?}", h.out);
    std::fs::remove_dir_all(&dir).ok();
}

/// A source named like an option ("-q.jp2", typed relative to the working
/// folder) is still read as a file.
#[test]
fn conversion_source_that_looks_like_an_option() {
    let Some(gdal) = gdal_tool("gdal_translate") else {
        return;
    };
    struct Gone(Vec<std::path::PathBuf>);
    impl Drop for Gone {
        fn drop(&mut self) {
            for p in &self.0 {
                std::fs::remove_file(p).ok();
            }
        }
    }
    let name = format!("-q{}.jp2", std::process::id());
    let src = std::path::PathBuf::from(&name);
    let out = opencad_bpn::commands::converted_name(&std::env::current_dir().unwrap().join(&name));
    let mut stamp = out.clone().into_os_string();
    stamp.push(".src");
    let _gone = Gone(vec![src.clone(), out.clone(), stamp.into()]);
    if !gdal_tiff(
        &std::env::current_dir().unwrap().join(&name),
        "EPSG:23834",
        236000.0,
        818000.0,
        4,
    ) {
        return;
    }
    let mut h = TestHost::default();
    let got = opencad_bpn::commands::convert_image(&mut h, Some(&gdal), &src);
    assert_eq!(got.as_deref(), Some(out.as_path()), "{:?} {:?}", h.out, h.errors);
    assert_eq!(origin_of(&out), (236000.0, 818000.0));
}

/// Nothing in a layout or inside a block is a parcel or a marker, even when
/// it is the only thing on the layer.
#[test]
fn paper_space_is_left_alone() {
    let mut h = TestHost::default();
    let mut p = LwPolyline::from_points(
        [(0.0, 0.0), (10.0, 0.0), (10.0, 10.0), (0.0, 10.0), (0.0, 0.0001)]
            .iter()
            .map(|(x, y)| Vector2::new(*x, *y))
            .collect(),
    );
    p.common.layer = "BPN_BIDANG".into();
    let ps = h.doc.add_paper_space_entity(EntityType::LwPolyline(p)).unwrap();
    let mut mark = Text::with_value("X", Vector3::new(1.0, 1.0, 0.0)).with_height(1.0);
    mark.common.layer = "BPN_ERROR".into();
    let ps_mark = h.doc.add_paper_space_entity(EntityType::Text(mark)).unwrap();
    h.run("BPNCLEAN");
    match h.doc.get_entity(ps) {
        Some(EntityType::LwPolyline(p)) => assert!(!p.is_closed, "the layout's polyline was changed"),
        other => panic!("{other:?}"),
    }
    h.run("BPNCLEARERR");
    assert!(h.said("removed 0"), "{:?}", h.out);
    assert!(h.doc.get_entity(ps_mark).is_some());
    // With parcels in model space too, BPNCHECK replaces only model-space markers.
    two_parcels(&mut h);
    h.run("BPNCHECK");
    assert!(h.doc.get_entity(ps_mark).is_some());
}

/// A layer file that gives the parcels' layer to the error markers would
/// let BPNCLEARERR delete the parcels: it is refused and nothing changes.
#[test]
fn layer_file_that_shares_a_layer_is_refused() {
    let dir = temp_dir("sharedlayer");
    let lay = dir.join("layers.csv");
    std::fs::write(&lay, "role,name\nerror,BPN_BIDANG\n").unwrap();
    let mut h = TestHost::default();
    let (a, b) = two_parcels(&mut h);
    h.run(&format!("BPNLAYERS {}", lay.display()));
    assert!(
        h.errors
            .iter()
            .any(|e| e.contains("each role needs a layer of its own")),
        "{:?}",
        h.errors
    );
    h.run("BPNCLEARERR");
    assert!(h.doc.get_entity(a).is_some() && h.doc.get_entity(b).is_some());
    assert!(h.said("removed 0"), "{:?}", h.out);
    std::fs::remove_dir_all(&dir).ok();
}

/// A layer whose linetype the drawing lacks is made with Continuous and
/// named.
#[test]
fn layer_with_a_missing_linetype_is_made_and_named() {
    let dir = temp_dir("linetype");
    let lay = dir.join("layers.csv");
    std::fs::write(&lay, "role,name,color,linetype\nparcel,PERSIL,3,BATAS_PERSIL\n").unwrap();
    let mut h = TestHost {
        known_linetypes: Some(vec!["Continuous".into()]),
        ..Default::default()
    };
    h.run(&format!("BPNLAYERS {}", lay.display()));
    assert!(h.layers.contains(&"PERSIL".to_string()), "{:?}", h.layers);
    assert!(
        h.said("Layer PERSIL was made with linetype Continuous") && h.said("BATAS_PERSIL"),
        "{:?}",
        h.out
    );
    std::fs::remove_dir_all(&dir).ok();
}

/// Points the drawing refuses are counted, and latitude-first files named.
#[test]
fn import_counts_refused_points_and_spots_latitude_first() {
    let dir = temp_dir("import");
    let file = dir.join("titik.csv");
    std::fs::write(&file, "P,E,N\nA,236000,817000\nB,236010,817000\n").unwrap();
    let mut h = TestHost {
        refuse_layer: Some("BPN_TITIK_UKUR".into()),
        ..Default::default()
    };
    h.run(&format!("BPNIMPORT {}", file.display()));
    assert!(h.errors.iter().any(|e| e.contains("2 of the 4")), "{:?}", h.errors);
    let geo = dir.join("latlon.csv");
    std::fs::write(&geo, "P1,-6.175,106.827\nP2,-6.176,106.828\n").unwrap();
    let mut h = TestHost::default();
    h.run(&format!("BPNIMPORT PENZD {}", geo.display()));
    assert!(h.errors.iter().any(|e| e.contains("latitude first")), "{:?}", h.errors);
    std::fs::remove_dir_all(&dir).ok();
}

/// One U undoes a whole-drawing BPNREZONE, its stored zone included; with no
/// zone typed it asks for one.
#[test]
fn rezone_and_zone_are_one_undo_step() {
    let mut h = TestHost::default();
    h.run("BPNZONE 48.2");
    let begin = h
        .undo_log
        .iter()
        .position(|l| l == "begin BPNZONE")
        .expect("BPNZONE undo group");
    let end = h.undo_log.iter().rposition(|l| l == "end").unwrap();
    for w in ["xrecord", "geolocation"] {
        let at = h.undo_log.iter().rposition(|l| l == w).unwrap();
        assert!(begin < at && at < end, "{w}: {:?}", h.undo_log);
    }
    two_parcels(&mut h);
    h.undo_log.clear();
    h.run("BPNREZONE 49.1");
    assert!(h.said("converted the whole drawing"), "{:?} {:?}", h.out, h.errors);
    assert_eq!(h.undo_log.first().map(String::as_str), Some("begin BPNREZONE"));
    assert_eq!(h.undo_log.last().map(String::as_str), Some("end"));
    assert_eq!(
        h.undo_log.iter().filter(|l| l.starts_with("begin")).count(),
        1,
        "{:?}",
        h.undo_log
    );
    assert!(h.undo_log.iter().any(|l| l == "xrecord") && h.undo_log.iter().any(|l| l == "geolocation"));
    h.interactive = None;
    h.run("BPNREZONE");
    assert!(h.errors.is_empty(), "{:?}", h.errors);
    assert!(h.interactive.is_some(), "BPNREZONE with no zone prompts for one");
    h.interactive = None;
    h.undo_log.clear();
    h.run("BPNSET ZONE 50.1");
    assert!(h.errors.is_empty(), "{:?}", h.errors);
    assert_eq!(
        h.undo_log,
        vec!["begin BPNSET", "xrecord", "geolocation", "end"],
        "BPNSET ZONE is one undo step"
    );
}
