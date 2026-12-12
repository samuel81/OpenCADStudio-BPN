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
    geo: Option<GeoLocation>,
    interactive: Option<Box<dyn InteractiveCommand>>,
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
    fn add_entity(&mut self, entity: EntityType) -> Handle {
        self.doc.add_entity(entity).expect("add entity")
    }
    fn bump_geometry(&mut self) {}
    fn read_record(&self, _handle: Handle, _app_name: &str) -> Option<&ExtendedDataRecord> {
        None
    }
    fn write_record(&mut self, _handle: Handle, _record: ExtendedDataRecord) -> bool {
        false
    }
    fn remove_record(&mut self, _handle: Handle, _app_name: &str) -> bool {
        false
    }
    fn push_undo(&mut self, _label: &str) {}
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
        self.layers.push(config.name);
        Some(Handle::from(1u64))
    }
    fn execute_command(&mut self, cmd: &str) -> bool {
        self.commands.push(cmd.to_string());
        true
    }
    fn system_variable(&self, _name: &str) -> Option<HostSettingValue> {
        None
    }
    fn set_system_variable(&mut self, _name: &str, value: HostSettingValue) -> Result<HostSettingValue, String> {
        Ok(value)
    }
    fn set_geo_location(&mut self, location: &GeoLocation) -> Result<Handle, String> {
        self.geo = Some(location.clone());
        Ok(Handle::from(2u64))
    }
    fn create_xrecord(&mut self, path: &[&str], name: &str, entries: Vec<XRecordEntry>) -> Result<Handle, String> {
        let key = format!("{}/{}", path.join("/"), name);
        if self.xrecords.contains_key(&key) {
            return Err("exists".into());
        }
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
    assert_eq!(dims.len(), 8);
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
    // A JPG with a world file: placed, CRS unknown.
    let img = dir.join("foto.jpg");
    std::fs::write(&img, b"not really a jpeg").unwrap();
    std::fs::write(dir.join("foto.jgw"), "0.1\n0\n0\n-0.1\n236000\n817100\n").unwrap();
    h.run(&format!("BPNBASEMAP {}", img.display()));
    assert!(h.said("assumed to match"), "{:?} {:?}", h.out, h.errors);
    assert!(
        h.commands.iter().any(|c| c.starts_with("IMAGEATTACH \"")),
        "{:?}",
        h.commands
    );
    assert!(h.layers.contains(&"BPN_PETA_DASAR".to_string()));
    // ECW without GDAL on PATH: explains the options, attaches nothing.
    let ecw = dir.join("citra.ecw");
    std::fs::write(&ecw, b"ecw").unwrap();
    let path = std::env::var_os("PATH");
    std::env::set_var("PATH", "");
    h.commands.clear();
    h.run(&format!("BPNBASEMAP {}", ecw.display()));
    if let Some(p) = path {
        std::env::set_var("PATH", p);
    }
    assert!(h.said("gdal_translate"), "{:?}", h.errors);
    assert!(h.commands.is_empty());
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn classic_profile_runs_host_commands() {
    let mut h = TestHost::default();
    h.run("BPNCLASSIC");
    assert_eq!(h.commands.first().map(String::as_str), Some("BACKGROUND CLASSIC"));
    assert!(h.commands.iter().any(|c| c == "WSCURRENT CLASSIC"));
    h.commands.clear();
    h.run("BPNCLASSIC black");
    assert_eq!(h.commands.first().map(String::as_str), Some("BACKGROUND BLACK"));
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
