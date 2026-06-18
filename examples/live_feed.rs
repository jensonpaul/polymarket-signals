//! Connects to Polymarket's live market websocket for a given token, feeds
//! every event into a `Pipeline`, and prints the full `ExhaustionReport`
//! after each update.
//!
//! Run with:
//!   cargo run --example live_feed -- <token_id> <yes|no>
//!
//! NOTE: BTC state is faked here with a placeholder that holds price at
//! the strike — wire in your actual BTC price feed where
//! `fetch_btc_state` is called. This example exists to demonstrate the
//! WS -> Pipeline -> SignalEngine wiring, not to be a complete trading
//! system.
//!
//! Also demonstrates `run_with_orderbook_stream`, which degrades
//! gracefully (logs a warning and returns) if the orderbook stream can't
//! be established, rather than aborting the process.

use polymarket_signals::signals::{BtcState, TokenSide};
use polymarket_signals::ws::PolymarketFeed;
use polymarket_signals::Pipeline;

fn fetch_btc_state() -> BtcState {
    // Placeholder. In a real deployment this reads from your BTC price/vol
    // feed (e.g. a separate websocket to an exchange, or a shared atomic
    // updated by another task) rather than being hardcoded.
    BtcState {
        strike_price: 100_000.0,
        current_price: 100_000.0,
        vol_15s: 25.0,
        vol_30s: 30.0,
        seconds_remaining: 120.0,
    }
}

fn parse_side(raw: &str) -> TokenSide {
    match raw.to_ascii_lowercase().as_str() {
        "yes" => TokenSide::Yes,
        "no" => TokenSide::No,
        other => panic!("expected 'yes' or 'no', got '{other}'"),
    }
}

#[tokio::main]
async fn main() -> polymarket_signals::Result<()> {
    let mut args = std::env::args().skip(1);
    let token_id = args.next().expect("usage: live_feed <token_id> <yes|no>");
    let side = parse_side(&args.next().expect("usage: live_feed <token_id> <yes|no>"));

    let mut pipeline = Pipeline::new();
    pipeline.watch(token_id.clone(), side);

    // Manual loop, reconnecting on transport errors:
    let mut feed = PolymarketFeed::connect(&[token_id.clone()]).await?;
    loop {
        match feed.next_event().await {
            Ok(Some(event)) => {
                let affected = pipeline.on_event(event)?;
                let btc = fetch_btc_state();
                if let Some(report) = pipeline.analyze(&affected, &btc) {
                    println!(
                        "[{}] signal={:?} decision={:?} imbalance={:.3} ask_depth={:.1} ask_depletion={:?} recovery={:.4} aggregate={:.3}",
                        report.token,
                        report.market_signal,
                        report.decision,
                        report.raw_signals.imbalance,
                        report.raw_signals.ask_depth,
                        report.raw_signals.ask_depletion_rate,
                        report.raw_signals.recovery_probability,
                        report.layer_scores.aggregate(),
                    );
                    for warning in &report.warnings {
                        println!("  warning: {warning:?}");
                    }
                }
            }
            Ok(None) => continue, // known-but-ignored event type, keep looping
            Err(e) => {
                eprintln!("feed error: {e}, reconnecting in 1s...");
                tokio::time::sleep(std::time::Duration::from_secs(1)).await;
                feed = PolymarketFeed::connect(&[token_id.clone()]).await?;
            }
        }
    }

    // Alternative: the graceful-degradation driver. Uncomment to use this
    // instead of the manual loop above -- it logs a warning and returns
    // (rather than erroring out the whole process) if the stream can't be
    // established at all:
    //
    // run_with_orderbook_stream(
    //     &mut pipeline,
    //     &[token_id.clone()],
    //     |token_id, report| {
    //         println!("[{token_id}] {:?}", report.market_signal);
    //     },
    //     fetch_btc_state,
    // ).await;
    // Ok(())
}
