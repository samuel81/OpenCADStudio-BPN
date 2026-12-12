//! KKP Web connection point — a stub.
//!
//! This module defines what the plugin would ask of ATR/BPN's KKP Web, and
//! ships only an offline implementation that answers "not connected". It
//! makes no network calls and holds no addresses, credentials or tokens.
//!
//! A real connection needs an official, documented BPN API and the user's own
//! authorised access. When that exists, implement [`KkpService`] for it
//! (in a separate crate or behind a cargo feature) and return it from
//! [`service`]; the `BPNKKP` command and everything else stays as it is.
//! Do not scrape the KKP Web site or reuse GeoKKP's private endpoints.

use std::fmt;

use bpn_core::geom::{BBox, Ring};
use bpn_core::tm3::Tm3Zone;

/// One registered parcel as KKP Web would describe it.
#[derive(Debug, Clone, PartialEq)]
pub struct KkpParcel {
    /// NIB, digits only.
    pub nib: String,
    /// Boundary in the zone's TM-3 metres.
    pub ring: Ring,
    pub zone: Tm3Zone,
    /// Registered area (luas tertulis), which can differ from the drawn area.
    pub registered_area: Option<f64>,
    /// Kind of right (HM, HGB, HP, …) when the service reports it.
    pub right: Option<String>,
}

/// A basemap layer the service offers.
#[derive(Debug, Clone, PartialEq)]
pub struct KkpBasemap {
    pub name: String,
    pub epsg: u32,
}

#[derive(Debug, Clone, PartialEq)]
pub enum KkpStatus {
    /// No service is configured (the only state this build can be in).
    NotConfigured,
    /// Connected as the named user.
    Connected { user: String },
}

#[derive(Debug, Clone, PartialEq)]
pub enum KkpError {
    NotConfigured,
    Unauthorized,
    NotFound(String),
    Service(String),
}

impl fmt::Display for KkpError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            KkpError::NotConfigured => write!(f, "KKP Web is not connected in this build"),
            KkpError::Unauthorized => write!(f, "KKP Web refused the request (no access)"),
            KkpError::NotFound(what) => write!(f, "{what} was not found in KKP Web"),
            KkpError::Service(msg) => write!(f, "KKP Web error: {msg}"),
        }
    }
}

/// What the plugin needs from KKP Web. Every call is read-only except
/// [`KkpService::submit_parcels`], which no command calls: sending data to
/// BPN stays a step the user takes themselves.
pub trait KkpService {
    fn name(&self) -> &str;
    fn status(&self) -> KkpStatus;
    /// The registered parcel with this NIB.
    fn find_parcel(&self, nib: &str) -> Result<KkpParcel, KkpError>;
    /// Registered parcels inside a box of TM-3 metres.
    fn parcels_in(&self, zone: Tm3Zone, area: BBox) -> Result<Vec<KkpParcel>, KkpError>;
    /// Whether a NIB is already registered.
    fn nib_exists(&self, nib: &str) -> Result<bool, KkpError>;
    /// Basemap layers the service offers.
    fn basemaps(&self) -> Result<Vec<KkpBasemap>, KkpError>;
    /// Hand parcels to KKP Web. Not used by any command.
    fn submit_parcels(&self, parcels: &[KkpParcel]) -> Result<String, KkpError>;
}

/// The offline service: every call answers [`KkpError::NotConfigured`].
pub struct Offline;

impl KkpService for Offline {
    fn name(&self) -> &str {
        "offline"
    }
    fn status(&self) -> KkpStatus {
        KkpStatus::NotConfigured
    }
    fn find_parcel(&self, _nib: &str) -> Result<KkpParcel, KkpError> {
        Err(KkpError::NotConfigured)
    }
    fn parcels_in(&self, _zone: Tm3Zone, _area: BBox) -> Result<Vec<KkpParcel>, KkpError> {
        Err(KkpError::NotConfigured)
    }
    fn nib_exists(&self, _nib: &str) -> Result<bool, KkpError> {
        Err(KkpError::NotConfigured)
    }
    fn basemaps(&self) -> Result<Vec<KkpBasemap>, KkpError> {
        Err(KkpError::NotConfigured)
    }
    fn submit_parcels(&self, _parcels: &[KkpParcel]) -> Result<String, KkpError> {
        Err(KkpError::NotConfigured)
    }
}

/// The service the commands use. Swap this for a real implementation once
/// an official API and authorised access exist.
pub fn service() -> Box<dyn KkpService> {
    Box::new(Offline)
}

#[cfg(test)]
mod tests {
    use super::*;
    use bpn_core::geom::Pt;

    #[test]
    fn offline_answers_not_configured_everywhere() {
        let s = service();
        assert_eq!(s.name(), "offline");
        assert_eq!(s.status(), KkpStatus::NotConfigured);
        let z = Tm3Zone::parse("48.2").unwrap();
        assert_eq!(s.find_parcel("1").unwrap_err(), KkpError::NotConfigured);
        assert_eq!(s.parcels_in(z, BBox::empty()).unwrap_err(), KkpError::NotConfigured);
        assert_eq!(s.nib_exists("1").unwrap_err(), KkpError::NotConfigured);
        assert_eq!(s.basemaps().unwrap_err(), KkpError::NotConfigured);
        assert_eq!(s.submit_parcels(&[]).unwrap_err(), KkpError::NotConfigured);
    }

    #[test]
    fn errors_read_plainly() {
        assert_eq!(
            KkpError::NotConfigured.to_string(),
            "KKP Web is not connected in this build"
        );
        assert_eq!(
            KkpError::NotFound("NIB 5".into()).to_string(),
            "NIB 5 was not found in KKP Web"
        );
    }

    #[test]
    fn ring_type_is_usable_for_a_parcel() {
        let ring = Ring::from_points(
            &[
                Pt::new(0.0, 0.0),
                Pt::new(10.0, 0.0),
                Pt::new(10.0, 20.0),
                Pt::new(0.0, 20.0),
            ],
            true,
        );
        let p = KkpParcel {
            nib: "123".into(),
            ring,
            zone: Tm3Zone::parse("48.2").unwrap(),
            registered_area: Some(200.0),
            right: Some("HM".into()),
        };
        assert!((p.ring.area() - 200.0).abs() < 1e-9);
    }
}
