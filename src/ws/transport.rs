use crate::error::{PolyError, Result};
use crate::ws::messages::{parse_raw, PolyMarketEvent};
use futures_util::{SinkExt, StreamExt};
use serde::Serialize;
use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::{connect_async, MaybeTlsStream, WebSocketStream};

pub const POLYMARKET_WS_URL: &str = "wss://ws-subscriptions-clob.polymarket.com/ws/market";

#[derive(Debug, Serialize)]
struct SubscribeRequest<'a> {
    #[serde(rename = "type")]
    msg_type: &'static str,
    assets_ids: &'a [String],
}

/// Thin wrapper around the raw websocket connection.
///
/// Deliberately does almost nothing: connect, subscribe, and hand back
/// parsed events one at a time. All stateful book logic lives in
/// `OrderBookTracker`, not here — this struct could be deleted and replaced
/// with a recorded-message replay source without changing anything
/// downstream, which is the point of keeping it this thin.
pub struct PolymarketFeed {
    stream: WebSocketStream<MaybeTlsStream<TcpStream>>,
}

impl PolymarketFeed {
    /// Connects and subscribes to the given list of token (asset) ids.
    pub async fn connect(asset_ids: &[String]) -> Result<Self> {
        let (mut stream, _response) = connect_async(POLYMARKET_WS_URL)
            .await
            .map_err(|e| PolyError::Transport(e.to_string()))?;

        let sub = SubscribeRequest {
            msg_type: "market",
            assets_ids: asset_ids,
        };
        let payload = serde_json::to_string(&sub)?;
        stream
            .send(Message::Text(payload))
            .await
            .map_err(|e| PolyError::Transport(e.to_string()))?;

        Ok(PolymarketFeed { stream })
    }

    /// Awaits and returns the next parsed event from the feed.
    ///
    /// Returns `Ok(None)` when the message was a known-but-ignored event
    /// type (see `parse_raw`) or a non-text frame (ping/pong/close), so
    /// callers should loop calling this rather than treating `None` as
    /// end-of-stream. Returns `Err` for genuine parse or transport failures;
    /// callers decide whether to reconnect.
    pub async fn next_event(&mut self) -> Result<Option<PolyMarketEvent>> {
        loop {
            let msg = self
                .stream
                .next()
                .await
                .ok_or_else(|| PolyError::Transport("connection closed".into()))?
                .map_err(|e| PolyError::Transport(e.to_string()))?;

            match msg {
                Message::Text(text) => return parse_raw(&text),
                Message::Ping(_) | Message::Pong(_) => continue,
                Message::Close(_) => {
                    return Err(PolyError::Transport("server closed connection".into()))
                }
                _ => continue,
            }
        }
    }
}
