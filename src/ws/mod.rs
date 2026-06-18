//! Layer 0: websocket transport + wire-format parsing.
//!
//! Splitting `messages` (pure parsing, no I/O, fully unit-testable with
//! string literals) from `transport` (the actual socket) means the parser
//! correctness tests never need a network connection, and the transport
//! can be swapped for a file-replay source in backtests without touching
//! parsing logic.

pub mod messages;
pub mod transport;

pub use messages::PolyMarketEvent;
pub use transport::PolymarketFeed;
