use axum::{
    body::Body,
    http::{Request, StatusCode},
};
use basingamarket_db::EventMeta;
use http_body_util::BodyExt;
use serde_json::Value;
use tower::ServiceExt;

use super::*;

async fn seed_listed_ticket(
    state: &AppState,
    wallet: &str,
    ticket_id: u64,
    round_id: u64,
    outcome_id: u8,
    listed_price: u128,
) {
    let side = if outcome_id == 0 { "UP" } else { "DOWN" };
    seed_cash_ticket(
        state, wallet, ticket_id, round_id, side, 1_000_000, 1_000_000,
    )
    .await;
    state
        .store
        .list_ticket(
            ticket_id,
            listed_price,
            &EventMeta::fixture(2_000 + ticket_id, 0),
        )
        .await
        .unwrap();
}

#[tokio::test]
async fn market_curve_update_websocket_event_includes_cash_curve_volume() {
    let round_id = 5_666_667;
    let state = seeded_state_with_price(price_header_fixture("live")).await;
    seed_cash_ticket(
        &state,
        TEST_SOLANA_PUBKEY,
        99,
        round_id,
        "UP",
        995_000,
        1_900_000,
    )
    .await;
    seed_listed_ticket(&state, TEST_SOLANA_PUBKEY, 101, round_id, 0, 400_000).await;
    let mut subscriber = state.bus.subscribe();

    websocket::publish_market_curve_updated(&state, 1, round_id)
        .await
        .unwrap();

    let event = subscriber.recv().await.unwrap();
    assert_eq!(
        event.topic,
        basingamarket_realtime::topics::MARKET_CURVE_UPDATED
    );
    let message = event.envelope.payload;
    assert_eq!(message["market_id"], "1");
    assert_eq!(message["type"], "market_curve_updated");
    assert_eq!(message["payload"]["round_id"], round_id.to_string());
    let sides = message["payload"]["curve"]["sides"].as_array().unwrap();
    let up = sides.iter().find(|side| side["side"] == "UP").unwrap();
    assert_eq!(up["volume"], "1995000");
    assert_eq!(up["listed_best_ask_price"], "400000");
    assert_eq!(up["best_entry_price"], "400000");
    assert_eq!(up["best_entry_source"], "listed_token");
    assert!(up["market_cap"].as_str().unwrap().parse::<u128>().unwrap() > 0);
}

#[tokio::test]
async fn market_curve_reports_real_best_entry_from_listed_asks() {
    let round_id = 5_666_667;
    let state = seeded_state_with_price(price_header_fixture("live")).await;
    seed_listed_ticket(&state, TEST_SOLANA_PUBKEY, 201, round_id, 0, 400_000).await;
    seed_listed_ticket(&state, TEST_SOLANA_PUBKEY, 202, round_id, 1, 700_000).await;
    let app = build_router(state);

    let response = app
        .oneshot(
            Request::builder()
                .uri("/markets/1/curve?start_at=1700000100")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body = response.into_body().collect().await.unwrap().to_bytes();
    let json: Value = serde_json::from_slice(&body).unwrap();
    let sides = json["sides"].as_array().unwrap();
    let up = sides.iter().find(|side| side["side"] == "UP").unwrap();
    let down = sides.iter().find(|side| side["side"] == "DOWN").unwrap();

    assert_eq!(up["listed_best_ask_price"], "400000");
    assert_eq!(up["best_entry_price"], "400000");
    assert_eq!(up["best_entry_source"], "listed_token");
    assert_eq!(down["listed_best_ask_price"], "700000");
    assert_eq!(down["best_entry_price"], down["fresh_mint_price"]);
    assert_eq!(down["best_entry_source"], "fresh_curve");
}
