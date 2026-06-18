use crate::error::{PolyError, Result};
use std::fmt;

/// Price expressed in integer cents, 0..=100 inclusive.
///
/// Polymarket prices are decimal strings like "0.37" in the wire protocol.
/// We convert to integer cents immediately on ingestion so that the entire
/// rest of the pipeline (BTreeMap keys, comparisons, tick math) is exact
/// integer arithmetic with no float drift. This is the same reasoning as
/// storing currency as cents rather than floating dollars.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Price(u8);

impl Price {
    pub const MIN: Price = Price(0);
    pub const MAX: Price = Price(100);

    pub fn new(cents: u8) -> Result<Self> {
        if cents > 100 {
            return Err(PolyError::InvalidPrice {
                raw: cents.to_string(),
            });
        }
        Ok(Price(cents))
    }

    /// Parses a decimal string price ("0.37", "0.5", "1") into cents.
    pub fn parse(raw: &str) -> Result<Self> {
        let f: f64 = raw.trim().parse().map_err(|_| PolyError::InvalidPrice {
            raw: raw.to_string(),
        })?;
        if !f.is_finite() || !(0.0..=1.0).contains(&f) {
            return Err(PolyError::InvalidPrice {
                raw: raw.to_string(),
            });
        }
        // Round to nearest cent rather than truncate; Polymarket ticks are
        // 0.01 (or 0.001 on some markets, but we clamp to cents here -
        // see TickSize if you need finer resolution).
        let cents = (f * 100.0).round();
        Price::new(cents as u8)
    }

    pub fn cents(self) -> u8 {
        self.0
    }

    pub fn as_f64(self) -> f64 {
        self.0 as f64 / 100.0
    }
}

impl fmt::Display for Price {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:.2}", self.as_f64())
    }
}

/// Order size / quantity. Validated non-negative finite f64 on construction.
///
/// We keep this as f64 (Polymarket sizes are fractional shares) but wrap it
/// so malformed feed data (NaN, negative, infinite) fails fast at the
/// parsing boundary instead of silently corrupting depth sums deep in the
/// pipeline.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Size(f64);

impl Size {
    pub const ZERO: Size = Size(0.0);

    pub fn new(qty: f64) -> Result<Self> {
        if !qty.is_finite() || qty < 0.0 {
            return Err(PolyError::InvalidSize {
                raw: qty.to_string(),
            });
        }
        Ok(Size(qty))
    }

    pub fn parse(raw: &str) -> Result<Self> {
        let f: f64 = raw.trim().parse().map_err(|_| PolyError::InvalidSize {
            raw: raw.to_string(),
        })?;
        Size::new(f)
    }

    pub fn value(self) -> f64 {
        self.0
    }

    pub fn is_zero(self) -> bool {
        self.0 == 0.0
    }
}

impl fmt::Display for Size {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:.4}", self.0)
    }
}
