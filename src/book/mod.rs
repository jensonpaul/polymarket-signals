//! Layer 1: orderbook maintenance.
//!
//! This module owns raw price/size levels and nothing else. It does not
//! know what a "signal" is, does not know about BTC, and does not know
//! about websockets. It exists purely to answer "what does the book look
//! like right now for token X" with correct, race-free apply semantics.

mod core;
mod tracker;
mod types;

pub use core::{BookSide, Side, TokenBook};
pub use tracker::OrderBookTracker;
pub use types::{Price, Size};
