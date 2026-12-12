//! OpenCAD Studio BPN plugin: land-parcel (bidang tanah) drafting for
//! ATR/BPN work, with a classic AutoCAD look.
//!
//! The geometry lives in the `bpn_core` crate (no host dependency, fully
//! unit-tested): TM-3 projection, topology checks, NIB numbering,
//! annotation layout, survey plotting, CSV and GeoTIFF readers. This crate
//! turns those into `BPN*` commands and a ribbon tab.

// `export_plugin!` (from ocs_plugin_api) takes the host's socket name as a
// raw C string; that is the plugin ABI, not code of ours.
#![allow(clippy::not_unsafe_ptr_arg_deref)]

pub mod commands;
pub mod doc;
pub mod interactive;
pub mod keys;
pub mod kkp;
pub mod settings;
pub mod shapefile;

use ocs_plugin_api::export_plugin;
use ocs_plugin_api::host::{BuiltinPlugin, HostApi};
use ocs_plugin_api::manifest::{ApiVersion, PluginManifest};
use ocs_plugin_api::ribbon::{CadModule, IconKind, ModuleEvent, RibbonGroup, RibbonItem, ToolDef};

static MANIFEST: PluginManifest = PluginManifest {
    id: "com.opencadstudio.bpn",
    name: "BPN Bidang Tanah",
    version: env!("CARGO_PKG_VERSION"),
    description: "Land-parcel drafting for ATR/BPN: TM-3 zones, topology checks, NIB, parcel annotation, survey plotting, shapefile import/export, GeoTIFF/ECW basemaps, classic AutoCAD look and keys.",
    api_version: ApiVersion::CURRENT,
    ribbon_order: 60,
    xdata_apps: &["BPN_SHP"],
    command_prefixes: &["BPN"],
};

pub struct BpnPlugin;

impl BuiltinPlugin for BpnPlugin {
    fn manifest(&self) -> &'static PluginManifest {
        &MANIFEST
    }

    fn ribbon(&self) -> Box<dyn CadModule> {
        Box::new(BpnModule)
    }

    fn dispatch(&self, host: &mut dyn HostApi, cmd: &str) -> bool {
        commands::run(host, cmd)
    }
}

struct BpnModule;

fn tool(id: &'static str, label: &'static str, glyph: &'static str) -> RibbonItem {
    RibbonItem::LargeTool(ToolDef {
        id,
        label,
        icon: IconKind::Glyph(glyph),
        event: ModuleEvent::Command(id.to_string()),
    })
}

fn small(id: &'static str, label: &'static str, glyph: &'static str) -> RibbonItem {
    RibbonItem::LabeledTool(ToolDef {
        id,
        label,
        icon: IconKind::Glyph(glyph),
        event: ModuleEvent::Command(id.to_string()),
    })
}

impl CadModule for BpnModule {
    fn id(&self) -> &'static str {
        MANIFEST.id
    }

    fn title(&self) -> &'static str {
        "BPN"
    }

    fn ribbon_groups(&self) -> &[RibbonGroup] {
        static GROUPS: std::sync::OnceLock<Vec<RibbonGroup>> = std::sync::OnceLock::new();
        GROUPS.get_or_init(|| {
            vec![
                RibbonGroup {
                    title: "Setup",
                    tools: vec![
                        tool("BPNCLASSIC", "Classic", "C"),
                        small("BPNZONE", "TM-3 zone", "Z"),
                        small("BPNLAYERS", "Layers", "L"),
                        small("BPNSET", "Settings", "S"),
                        small("BPNKEYS", "AutoCAD keys", "K"),
                    ],
                },
                RibbonGroup {
                    title: "Data",
                    tools: vec![
                        tool("BPNIMPORT", "Import CSV", "I"),
                        tool("BPNBASEMAP", "Basemap", "B"),
                        small("BPNSHPIN", "Import SHP", "S"),
                        small("BPNSHPOUT", "Export SHP", "S"),
                        small("BPNGEO", "Lat/Long", "G"),
                        small("BPNLABEL", "Label XY", "X"),
                        small("BPNREZONE", "Re-zone", "R"),
                        small("BPNKKP", "KKP Web", "W"),
                    ],
                },
                RibbonGroup {
                    title: "Survey",
                    tools: vec![
                        tool("BPNPOLAR", "Polar", "P"),
                        small("BPNORTHO", "Offset", "O"),
                        small("BPNTRI", "Trilaterate", "T"),
                    ],
                },
                RibbonGroup {
                    title: "Topology",
                    tools: vec![
                        tool("BPNCHECK", "Check", "V"),
                        small("BPNCLEAN", "Clean", "K"),
                        small("BPNCLEARERR", "Clear marks", "E"),
                        small("BPNCENTROID", "Centroid", "+"),
                    ],
                },
                RibbonGroup {
                    title: "Parcel",
                    tools: vec![
                        tool("BPNNIB", "NIB", "N"),
                        small("BPNAREA", "Area list", "A"),
                        small("BPNLUAS", "Area label", "L"),
                        small("BPNDIM", "Side lengths", "D"),
                        small("BPNNOTITIK", "Corner no.", "#"),
                        small("BPNTABEL", "Coord table", "T"),
                    ],
                },
                RibbonGroup {
                    title: "Help",
                    tools: vec![small("BPNHELP", "Commands", "?")],
                },
            ]
        })
    }
}

export_plugin!(BpnPlugin);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ribbon_buttons_are_commands() {
        let verbs: Vec<&str> = commands::verbs().collect();
        for g in BpnModule.ribbon_groups() {
            for item in &g.tools {
                if let RibbonItem::LargeTool(t) | RibbonItem::LabeledTool(t) = item {
                    assert!(verbs.contains(&t.id), "{} is on the ribbon but not a command", t.id);
                }
            }
        }
    }

    #[test]
    fn manifest_matches_plugin_toml() {
        let toml = include_str!("../plugin.toml");
        assert!(toml.contains(&format!("id = \"{}\"", MANIFEST.id)));
        assert!(toml.contains(&format!("api_version = {}", ApiVersion::CURRENT.major)));
        assert!(toml.contains("command_prefixes = [\"BPN\"]"));
    }
}
