use thiserror::Error;

/// Errors that can occur anywhere in the orderbook → state → signal pipeline.
///
/// Kept as a single flat enum (rather than per-module errors) because callers
/// at the top of the stack (e.g. a terminal UI or a strategy loop) usually
/// want to match on *what kind* of failure happened, not *which layer*
/// produced it.
#[derive(Debug, Error)]
pub enum PolyError {
    #[error("failed to parse websocket message: {0}")]
    Parse(#[from] serde_json::Error),

    #[error("websocket transport error: {0}")]
    Transport(String),

    #[error("received a price update for unknown token_id {0}")]
    UnknownToken(String),

    #[error("invalid price tick {raw}: must be an integer 0..=100 (cents)")]
    InvalidPrice { raw: String },

    #[error("invalid size {raw}: must be a non-negative finite number")]
    InvalidSize { raw: String },

    #[error("orderbook for token_id {0} has not been initialized (no snapshot received yet)")]
    BookNotInitialized(String),

    #[error("clock error: {0}")]
    Clock(String),
}

pub type Result<T> = std::result::Result<T, PolyError>;
