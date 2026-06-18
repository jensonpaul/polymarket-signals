use crate::book::{Price, Size};
use crate::error::{PolyError, Result};
use serde::Deserialize;

/// Raw wire-format message as Polymarket's CLOB websocket sends it.
///
/// Polymarket's market channel emits a few distinct `event_type` values;
/// the two that matter for book maintenance are `"book"` (full snapshot,
/// sent on subscribe and periodically) and `"price_change"` (incremental
/// level updates). Other event types (e.g. `"tick_size_change"`,
/// `"last_trade_price"`) are deserialized but deliberately not turned into
/// `PolyMarketEvent` variants yet — extend `parse_raw` below when you need
/// them, the rest of the pipeline doesn't need to change.
#[derive(Debug, Deserialize)]
#[serde(tag = "event_type", rename_all = "snake_case")]
enum RawMessage {
    Book {
        asset_id: String,
        // Present on the wire but not currently surfaced into
        // `PolyMarketEvent` - tokens already imply their market, so we
        // don't need it yet. Kept here (rather than dropped from the
        // struct) so a future event type that *does* need cross-token
        // market grouping can reuse this without touching the wire schema.
        #[allow(dead_code)]
        market: Option<String>,
        bids: Vec<RawLevel>,
        asks: Vec<RawLevel>,
        timestamp: String,
    },
    PriceChange {
        asset_id: String,
        #[allow(dead_code)]
        market: Option<String>,
        changes: Vec<RawChange>,
        timestamp: String,
    },
    #[serde(other)]
    Other,
}

#[derive(Debug, Deserialize)]
struct RawLevel {
    price: String,
    size: String,
}

#[derive(Debug, Deserialize)]
struct RawChange {
    price: String,
    side: String, // "BUY" (bid) or "SELL" (ask) in Polymarket's vocabulary
    size: String,
}

/// A validated, parsed price level (post string→typed conversion).
#[derive(Debug, Clone)]
pub struct BookLevel {
    pub price: Price,
    pub size: Size,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BookSideTag {
    Bid,
    Ask,
}

#[derive(Debug, Clone)]
pub struct PriceChange {
    pub side: BookSideTag,
    pub price: Price,
    pub size: Size,
}

/// Typed, validated event ready for `OrderBookTracker::apply_event`.
///
/// This is the boundary between "untrusted wire data" and "trusted
/// pipeline data" — once a `PolyMarketEvent` exists, every price and size
/// in it has already been range-checked.
#[derive(Debug, Clone)]
pub enum PolyMarketEvent {
    Book {
        asset_id: String,
        bids: Vec<BookLevel>,
        asks: Vec<BookLevel>,
        timestamp_ms: i64,
    },
    PriceChange {
        asset_id: String,
        changes: Vec<PriceChange>,
        timestamp_ms: i64,
    },
}

fn parse_timestamp(raw: &str) -> Result<i64> {
    raw.trim()
        .parse::<i64>()
        .map_err(|_| PolyError::Clock(format!("unparseable timestamp: {raw}")))
}

fn parse_levels(raw: Vec<RawLevel>) -> Result<Vec<BookLevel>> {
    raw.into_iter()
        .map(|l| {
            Ok(BookLevel {
                price: Price::parse(&l.price)?,
                size: Size::parse(&l.size)?,
            })
        })
        .collect()
}

fn parse_side(raw: &str) -> Result<BookSideTag> {
    match raw.to_ascii_uppercase().as_str() {
        "BUY" => Ok(BookSideTag::Bid),
        "SELL" => Ok(BookSideTag::Ask),
        other => Err(PolyError::Parse(serde_json::Error::io(
            std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!("unknown side tag: {other}"),
            ),
        ))),
    }
}

/// Parses one raw websocket text frame into zero-or-one events.
///
/// Returns `Ok(None)` for event types we deliberately don't act on yet
/// (this is not an error — it's a known, ignored message), and `Err` only
/// for genuinely malformed JSON or out-of-range values.
pub fn parse_raw(text: &str) -> Result<Option<PolyMarketEvent>> {
    let raw: RawMessage = serde_json::from_str(text)?;
    match raw {
        RawMessage::Book {
            asset_id,
            bids,
            asks,
            timestamp,
            ..
        } => Ok(Some(PolyMarketEvent::Book {
            asset_id,
            bids: parse_levels(bids)?,
            asks: parse_levels(asks)?,
            timestamp_ms: parse_timestamp(&timestamp)?,
        })),
        RawMessage::PriceChange {
            asset_id,
            changes,
            timestamp,
            ..
        } => {
            let mut parsed = Vec::with_capacity(changes.len());
            for c in changes {
                parsed.push(PriceChange {
                    side: parse_side(&c.side)?,
                    price: Price::parse(&c.price)?,
                    size: Size::parse(&c.size)?,
                });
            }
            Ok(Some(PolyMarketEvent::PriceChange {
                asset_id,
                changes: parsed,
                timestamp_ms: parse_timestamp(&timestamp)?,
            }))
        }
        RawMessage::Other => Ok(None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_book_snapshot() {
        let json = r#"{
            "event_type": "book",
            "asset_id": "tok-1",
            "market": "0xabc",
            "bids": [{"price": "0.40", "size": "100"}],
            "asks": [{"price": "0.60", "size": "50"}],
            "timestamp": "1700000000000"
        }"#;
        let event = parse_raw(json).unwrap().unwrap();
        match event {
            PolyMarketEvent::Book {
                asset_id,
                bids,
                asks,
                timestamp_ms,
            } => {
                assert_eq!(asset_id, "tok-1");
                assert_eq!(bids[0].price.cents(), 40);
                assert_eq!(asks[0].price.cents(), 60);
                assert_eq!(timestamp_ms, 1_700_000_000_000);
            }
            _ => panic!("expected Book event"),
        }
    }

    #[test]
    fn parses_price_change_with_buy_sell_sides() {
        let json = r#"{
            "event_type": "price_change",
            "asset_id": "tok-1",
            "changes": [
                {"price": "0.41", "side": "BUY", "size": "5"},
                {"price": "0.61", "side": "SELL", "size": "0"}
            ],
            "timestamp": "1700000001000"
        }"#;
        let event = parse_raw(json).unwrap().unwrap();
        match event {
            PolyMarketEvent::PriceChange { changes, .. } => {
                assert_eq!(changes[0].side, BookSideTag::Bid);
                assert_eq!(changes[1].side, BookSideTag::Ask);
                assert!(changes[1].size.is_zero());
            }
            _ => panic!("expected PriceChange event"),
        }
    }

    #[test]
    fn unknown_event_type_returns_none_not_error() {
        let json = r#"{"event_type": "tick_size_change", "foo": "bar"}"#;
        let result = parse_raw(json).unwrap();
        assert!(result.is_none());
    }

    #[test]
    fn malformed_json_is_an_error() {
        let result = parse_raw("not json");
        assert!(result.is_err());
    }

    #[test]
    fn out_of_range_price_is_rejected() {
        let json = r#"{
            "event_type": "book",
            "asset_id": "tok-1",
            "bids": [{"price": "1.50", "size": "100"}],
            "asks": [],
            "timestamp": "1700000000000"
        }"#;
        let result = parse_raw(json);
        assert!(result.is_err());
    }
}
