use super::*;
use base64::{engine::general_purpose::STANDARD as BASE64, Engine as _};

const PROGRAM_ID: &str = "3oAve8qsR5oVtqUcsXtSELBVz5CnJifj4UCvM6AiHa2r";
const MARKET_ID: u64 = 1;
const DURATION_SECONDS: u64 = 300;

#[tokio::test]
async fn buy_intent_missing_round_does_not_enqueue_bootstrap_request() {
    let round_id = current_round_id_for_test(DURATION_SECONDS).await;
    let state = seeded_state_with_missing_devnet_round().await;
    let app = build_router(state);

    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri(format!("/rounds/{round_id}/buy-intent"))
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({
                        "buyer_wallet": TEST_SOLANA_PUBKEY,
                        "side": "UP",
                        "usdc_in": "1000000",
                        "market_id": MARKET_ID
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::NOT_FOUND);
    assert!(devnet_bootstrap_requests(app).await.is_empty());
}

#[tokio::test]
async fn cash_buy_missing_round_enqueues_bootstrap_request() {
    let round_id = current_round_id_for_test(DURATION_SECONDS).await;
    let state = seeded_state_with_missing_devnet_round().await;
    let app = build_router(state);

    let response = authenticated_buy_request(app.clone(), round_id, "cash-buy").await;

    assert_eq!(response.status(), StatusCode::NOT_FOUND);
    assert_single_bootstrap_request(&devnet_bootstrap_requests(app).await, round_id);
}

#[tokio::test]
async fn market_buy_missing_round_enqueues_bootstrap_request() {
    let round_id = current_round_id_for_test(DURATION_SECONDS).await;
    let state = seeded_state_with_missing_devnet_round().await;
    state
        .store
        .upsert_cash_balance(CashBalanceRow {
            wallet_address: TEST_SOLANA_PUBKEY.to_owned(),
            cash_balance: 10_000_000,
            updated_at: chrono::Utc::now(),
        })
        .await;
    let app = build_router(state);

    let response = authenticated_buy_request(app.clone(), round_id, "market-buy").await;

    assert_eq!(response.status(), StatusCode::NOT_FOUND);
    assert_single_bootstrap_request(&devnet_bootstrap_requests(app).await, round_id);
}

async fn authenticated_buy_request(app: Router, round_id: u64, endpoint: &str) -> Response {
    app.oneshot(
        Request::builder()
            .method(Method::POST)
            .uri(format!("/rounds/{round_id}/{endpoint}"))
            .header(
                header::AUTHORIZATION,
                format!("Bearer {}", valid_privy_token()),
            )
            .header(
                "x-bm-identity-token",
                valid_privy_identity_token(TEST_SOLANA_PUBKEY),
            )
            .header("content-type", "application/json")
            .body(Body::from(
                json!({
                    "buyer_wallet": TEST_SOLANA_PUBKEY,
                    "side": "UP",
                    "usdc_in": "1000000",
                    "market_id": MARKET_ID
                })
                .to_string(),
            ))
            .unwrap(),
    )
    .await
    .unwrap()
}

async fn current_round_id_for_test(duration_seconds: u64) -> u64 {
    loop {
        let now = chrono::Utc::now().timestamp();
        let round_id = current_round_id(now, duration_seconds).unwrap();
        let (_, end_at) = round_window(round_id, duration_seconds).unwrap();
        if end_at - now > 5 {
            return round_id;
        }
        tokio::time::sleep(std::time::Duration::from_secs(2)).await;
    }
}

async fn seeded_state_with_missing_devnet_round() -> AppState {
    let rpc_url = missing_round_rpc_url().await;
    let chain_config = SolanaDevnetConfig::from_all_values(
        None,
        Some(rpc_url),
        None,
        Some(PROGRAM_ID.to_owned()),
        Some(1_000),
        Some(TEST_SOLANA_PUBKEY.to_owned()),
        Some(6),
        Some(TEST_SOLANA_PUBKEY.to_owned()),
        Some(TEST_SOLANA_PUBKEY.to_owned()),
        Some("confirmed".to_owned()),
        None,
        None,
        None,
        None,
    )
    .unwrap();
    seeded_state_with_auth()
        .await
        .with_chain_config(chain_config)
}

async fn missing_round_rpc_url() -> String {
    let global = derive_program_address(&[b"global"], PROGRAM_ID, "program_id").unwrap();
    let market_seed = MARKET_ID.to_le_bytes();
    let market =
        derive_program_address(&[b"market", &market_seed], PROGRAM_ID, "program_id").unwrap();
    let global_data = BASE64.encode(global_config_account_data(TEST_SOLANA_PUBKEY));
    let app = Router::new().route(
        "/",
        post(move |Json(payload): Json<Value>| {
            let global = global.clone();
            let market = market.clone();
            let global_data = global_data.clone();
            async move {
                let address = payload
                    .pointer("/params/0")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let value = if address == PROGRAM_ID || address == market {
                    json!({})
                } else if address == global {
                    json!({ "data": [global_data, "base64"] })
                } else {
                    Value::Null
                };
                Json(json!({
                    "jsonrpc": "2.0",
                    "id": payload.get("id").cloned().unwrap_or(Value::Null),
                    "result": { "value": value }
                }))
            }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    format!("http://{addr}")
}

fn global_config_account_data(cash_mint: &str) -> Vec<u8> {
    let mut data = vec![0u8; 160];
    data[72..104].copy_from_slice(&decode_solana_pubkey(cash_mint, "cash_mint").unwrap());
    data[136..138].copy_from_slice(&50u16.to_le_bytes());
    data
}

async fn devnet_bootstrap_requests(app: Router) -> Vec<Value> {
    let response = app
        .oneshot(
            Request::builder()
                .uri("/_devnet/round-bootstrap-requests")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let body = response.into_body().collect().await.unwrap().to_bytes();
    serde_json::from_slice(&body).unwrap()
}

fn assert_single_bootstrap_request(requests: &[Value], round_id: u64) {
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0]["asset"], "BTC");
    assert_eq!(requests[0]["duration_seconds"], DURATION_SECONDS);
    assert_eq!(requests[0]["market_id"], MARKET_ID.to_string());
    assert_eq!(requests[0]["round_id"], round_id.to_string());
}
