//! The plugin's layer standard.
//!
//! Each drawing role (parcel boundary, NIB text, boundary marks, …) maps to a
//! layer. The built-in names below are a neutral starting set, **not** the
//! official GeoKKP layer list, which is not published openly. An office that
//! has its own standard (for example from its GeoKKP `LayerDefinition`) loads
//! it from a CSV file with the columns
//!
//! ```text
//! role,name,color,linetype,description
//! parcel,BATAS_BIDANG,7,CONTINUOUS,Batas bidang tanah
//! ```
//!
//! `role` is one of [`LayerRole::key`]; `color` is an AutoCAD colour index.
//! Roles missing from the file keep their built-in layer.

/// What a layer is used for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum LayerRole {
    /// Parcel boundaries (closed polylines).
    Parcel,
    /// NIB text inside each parcel.
    Nib,
    /// Centroid points.
    Centroid,
    /// Boundary marks (points at parcel corners).
    BoundaryMark,
    /// Corner numbers.
    CornerNumber,
    /// Side-length labels.
    SideLength,
    /// Area labels.
    Area,
    /// Coordinate tables.
    CoordTable,
    /// Imported survey points.
    SurveyPoint,
    /// Survey point names.
    SurveyLabel,
    /// Coordinate labels.
    CoordLabel,
    /// Topology error markers.
    Error,
    /// Basemap imagery.
    Basemap,
}

impl LayerRole {
    pub const ALL: [LayerRole; 13] = [
        LayerRole::Parcel,
        LayerRole::Nib,
        LayerRole::Centroid,
        LayerRole::BoundaryMark,
        LayerRole::CornerNumber,
        LayerRole::SideLength,
        LayerRole::Area,
        LayerRole::CoordTable,
        LayerRole::SurveyPoint,
        LayerRole::SurveyLabel,
        LayerRole::CoordLabel,
        LayerRole::Error,
        LayerRole::Basemap,
    ];

    /// The key used in the layer CSV.
    pub fn key(&self) -> &'static str {
        match self {
            LayerRole::Parcel => "parcel",
            LayerRole::Nib => "nib",
            LayerRole::Centroid => "centroid",
            LayerRole::BoundaryMark => "boundary_mark",
            LayerRole::CornerNumber => "corner_number",
            LayerRole::SideLength => "side_length",
            LayerRole::Area => "area",
            LayerRole::CoordTable => "coord_table",
            LayerRole::SurveyPoint => "survey_point",
            LayerRole::SurveyLabel => "survey_label",
            LayerRole::CoordLabel => "coord_label",
            LayerRole::Error => "error",
            LayerRole::Basemap => "basemap",
        }
    }

    pub fn from_key(k: &str) -> Option<LayerRole> {
        let k = k.trim().to_ascii_lowercase();
        LayerRole::ALL.into_iter().find(|r| r.key() == k)
    }
}

/// One layer of the standard.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LayerDef {
    pub role: LayerRole,
    pub name: String,
    /// AutoCAD colour index 1–255.
    pub color: u8,
    pub linetype: String,
    pub description: String,
    pub plottable: bool,
}

/// The full mapping from role to layer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LayerStandard {
    pub layers: Vec<LayerDef>,
}

impl Default for LayerStandard {
    fn default() -> Self {
        let d = |role, name: &str, color, description: &str| LayerDef {
            role,
            name: name.to_string(),
            color,
            linetype: "Continuous".to_string(),
            description: description.to_string(),
            plottable: role != LayerRole::Error,
        };
        LayerStandard {
            layers: vec![
                d(LayerRole::Parcel, "BPN_BIDANG", 7, "Batas bidang tanah"),
                d(LayerRole::Nib, "BPN_NIB", 3, "Nomor Identifikasi Bidang"),
                d(LayerRole::Centroid, "BPN_CENTROID", 3, "Titik pusat bidang"),
                d(LayerRole::BoundaryMark, "BPN_TITIK_BATAS", 1, "Tanda batas"),
                d(LayerRole::CornerNumber, "BPN_NO_TITIK", 2, "Nomor titik batas"),
                d(LayerRole::SideLength, "BPN_JARAK", 4, "Jarak sisi bidang"),
                d(LayerRole::Area, "BPN_LUAS", 6, "Luas bidang"),
                d(LayerRole::CoordTable, "BPN_TABEL_KOORDINAT", 7, "Daftar koordinat"),
                d(LayerRole::SurveyPoint, "BPN_TITIK_UKUR", 1, "Titik hasil ukur"),
                d(LayerRole::SurveyLabel, "BPN_NAMA_TITIK", 2, "Nama titik ukur"),
                d(LayerRole::CoordLabel, "BPN_LABEL_KOORDINAT", 5, "Label koordinat"),
                d(
                    LayerRole::Error,
                    "BPN_ERROR",
                    1,
                    "Penanda kesalahan topologi (tidak dicetak)",
                ),
                d(LayerRole::Basemap, "BPN_PETA_DASAR", 8, "Peta dasar / citra"),
            ],
        }
    }
}

impl LayerStandard {
    pub fn get(&self, role: LayerRole) -> &LayerDef {
        self.layers
            .iter()
            .find(|l| l.role == role)
            .expect("every role has a layer")
    }

    pub fn name(&self, role: LayerRole) -> &str {
        &self.get(role).name
    }

    /// Override roles from CSV text. Returns the warnings for lines it
    /// skipped. A file that would put two roles on one layer changes
    /// nothing, and its reason is the only warning (see [`try_apply_csv`]).
    ///
    /// [`try_apply_csv`]: LayerStandard::try_apply_csv
    pub fn apply_csv(&mut self, text: &str) -> Vec<String> {
        match self.try_apply_csv(text) {
            Ok(w) => w,
            Err(e) => vec![e],
        }
    }

    /// Override roles from CSV text, or refuse the whole file.
    ///
    /// Every role needs a layer of its own, because the commands replace
    /// what is on some of them: BPNCHECK and BPNCLEARERR delete everything
    /// on the error layer, BPNCENTROID replaces the points on the centroid
    /// layer. Two roles on one layer would let one command delete another's
    /// work, so such a file is refused as a whole and nothing changes. The
    /// error layer may not be `0` or `Defpoints` either.
    ///
    /// The separator is `,` or `;`, whichever comes first on the line, so a
    /// description may hold the other one.
    pub fn try_apply_csv(&mut self, text: &str) -> Result<Vec<String>, String> {
        let mut next = self.clone();
        let mut warnings = Vec::new();
        for (i, raw) in text.lines().enumerate() {
            let line = raw.trim().trim_start_matches('\u{feff}');
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let delim = match (line.find(','), line.find(';')) {
                (Some(c), Some(s)) if s < c => ';',
                (None, Some(_)) => ';',
                _ => ',',
            };
            let f: Vec<&str> = line.split(delim).map(|s| s.trim()).collect();
            // A header row (after any comments) names the columns.
            if f.first().is_some_and(|s| s.eq_ignore_ascii_case("role")) {
                continue;
            }
            let Some(role) = f.first().and_then(|k| LayerRole::from_key(k)) else {
                warnings.push(format!("line {}: unknown role \"{}\"", i + 1, f.first().unwrap_or(&"")));
                continue;
            };
            let Some(name) = f.get(1).filter(|n| valid_layer_name(n)) else {
                warnings.push(format!("line {}: missing or invalid layer name", i + 1));
                continue;
            };
            let slot = next
                .layers
                .iter_mut()
                .find(|l| l.role == role)
                .expect("every role has a layer");
            slot.name = name.to_string();
            if let Some(c) = f.get(2).and_then(|c| c.parse::<u8>().ok()).filter(|c| *c >= 1) {
                slot.color = c;
            }
            if let Some(lt) = f.get(3).filter(|s| !s.is_empty()) {
                slot.linetype = lt.to_string();
            }
            if f.len() > 4 {
                slot.description = f[4..].join(&format!("{delim} ")).trim().to_string();
            }
        }
        next.check()?;
        *self = next;
        Ok(warnings)
    }

    /// Every role on a layer of its own, and the error layer not `0` or
    /// `Defpoints`.
    pub fn check(&self) -> Result<(), String> {
        let err = self.name(LayerRole::Error);
        if err == "0" || err.eq_ignore_ascii_case("defpoints") {
            return Err(format!(
                "the error layer cannot be {err}: BPNCHECK and BPNCLEARERR delete everything on the error layer. Nothing was changed."
            ));
        }
        for (i, a) in self.layers.iter().enumerate() {
            if let Some(b) = self.layers[i + 1..]
                .iter()
                .find(|b| b.name.eq_ignore_ascii_case(&a.name))
            {
                return Err(format!(
                    "layer {} is given to both {} and {}; each role needs a layer of its own. Nothing was changed.",
                    a.name,
                    a.role.key(),
                    b.role.key()
                ));
            }
        }
        Ok(())
    }
}

/// Layer names may not hold the characters DWG reserves.
pub fn valid_layer_name(name: &str) -> bool {
    !name.is_empty() && name.len() <= 255 && !name.chars().any(|c| "<>/\\\":;?*|,=`".contains(c))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_cover_every_role_once() {
        let s = LayerStandard::default();
        for r in LayerRole::ALL {
            assert_eq!(s.layers.iter().filter(|l| l.role == r).count(), 1, "{r:?}");
            assert!(valid_layer_name(s.name(r)));
            assert_eq!(LayerRole::from_key(r.key()), Some(r));
        }
        assert!(!s.get(LayerRole::Error).plottable);
    }

    #[test]
    fn csv_overrides() {
        let mut s = LayerStandard::default();
        let w = s.apply_csv("role,name,color,linetype,description\nparcel,BATAS_BIDANG,1,DASHED,Batas, persil\nnib;NIB_TEXT;3\nwhatever,X\narea,bad/name\n");
        assert_eq!(w.len(), 2, "{w:?}");
        assert_eq!(s.name(LayerRole::Parcel), "BATAS_BIDANG");
        assert_eq!(s.get(LayerRole::Parcel).color, 1);
        assert_eq!(s.get(LayerRole::Parcel).linetype, "DASHED");
        assert_eq!(s.get(LayerRole::Parcel).description, "Batas, persil");
        assert_eq!(s.name(LayerRole::Nib), "NIB_TEXT");
        assert_eq!(s.name(LayerRole::Area), "BPN_LUAS");
    }

    /// Two roles on one layer would let BPNCHECK delete the parcels: such a
    /// file changes nothing.
    #[test]
    fn shared_layers_are_refused_whole() {
        let mut s = LayerStandard::default();
        let before = s.clone();
        let e = s.try_apply_csv("role,name\nnib,TEKS\nerror,BPN_BIDANG\n").unwrap_err();
        assert!(
            e.contains("BPN_BIDANG") && e.contains("error") && e.contains("parcel"),
            "{e}"
        );
        assert_eq!(s, before);
        assert!(s.try_apply_csv("error,0\n").unwrap_err().contains("cannot be 0"));
        assert!(s.try_apply_csv("error;DEFPOINTS\n").is_err());
        assert!(s.try_apply_csv("area,TEKS\nside_length,teks\n").is_err());
        assert_eq!(s, before);
        // apply_csv (used for saved settings) leaves the standard as it was.
        assert_eq!(s.apply_csv("centroid,BPN_TITIK_UKUR\n").len(), 1);
        assert_eq!(s, before);
        // Swapping two names is fine: the check is on the result.
        s.try_apply_csv("parcel,BPN_NIB\nnib,BPN_BIDANG\n").unwrap();
        assert_eq!(s.name(LayerRole::Parcel), "BPN_NIB");
        assert_eq!(s.name(LayerRole::Nib), "BPN_BIDANG");
    }

    /// The first separator on a line is the separator, so the description
    /// may hold the other one.
    #[test]
    fn separator_is_the_first_one_on_the_line() {
        let mut s = LayerStandard::default();
        let w = s
            .try_apply_csv("parcel,BATAS,7,Continuous,Batas; persil\nnib;NIB_T;3;Continuous;Nomor, bidang\n")
            .unwrap();
        assert!(w.is_empty(), "{w:?}");
        assert_eq!(s.get(LayerRole::Parcel).description, "Batas; persil");
        assert_eq!(s.name(LayerRole::Nib), "NIB_T");
        assert_eq!(s.get(LayerRole::Nib).description, "Nomor, bidang");
    }
}
