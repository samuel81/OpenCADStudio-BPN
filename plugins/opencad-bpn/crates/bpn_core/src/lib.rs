//! Land-parcel engine for the Open CAD Studio BPN plugin.
//!
//! Everything here is plain Rust with no dependencies and no host types, so it
//! is fast, testable without a drawing, and reusable from a CLI or a server.
//! The plugin crate (`opencad-bpn`) reads entities from the drawing, hands
//! plain coordinates to these modules, and writes the results back.
//!
//! - [`tm3`]: Transverse Mercator (Krüger 6th-order series) with the
//!   Indonesian TM-3° zones on DGN-95 (EPSG 23830–23845).
//! - [`geom`]: parcel rings with bulges, area, perimeter, centroid,
//!   point-in-polygon, interior point.
//! - [`topology`]: closure, self-intersection, overlap, gap/sliver, duplicate
//!   parcels, NIB label linking and duplicate NIBs.
//! - [`nib`]: NIB normalisation and sequence generation.
//! - [`annotate`]: side-length labels, vertex numbering, coordinate tables.
//! - [`survey`]: polar, orthogonal-offset and trilateration plotting, angle
//!   parsing.
//! - [`csv`]: coordinate file import (PENZD / PNEZD / ENZ / NEZ).
//! - [`layers`]: the layer standard, overridable from a CSV file.
//! - [`geotiff`]: GeoTIFF keys and world files, to check a basemap's CRS.
//! - [`shp`]: ESRI Shapefile reading and writing, and `.prj` files.

pub mod annotate;
pub mod csv;
pub mod geom;
pub mod geotiff;
pub mod index;
pub mod layers;
pub mod nib;
pub mod shp;
pub mod survey;
pub mod tm3;
pub mod topology;

pub use geom::{Pt, Ring, Vertex};
