use super::*;

#[tokio::test]
async fn allowance_buy_credits_balance_when_cash_buy_fails_and_is_idempotent() {
    let mut state = seeded_state_with_auth()
        .await
        .with_chain_config(ready_cash_chain_config());
    state.allowance_transfer_backer = crate::allowance_buy::AllowanceTransferBacker::MockSuccess;
    let app = build_router(state.clone());

    let response = authenticated_allowance_buy(app.clone(), "allowance-idem-1").await;
    assert_eq!(response.status(), StatusCode::OK);
    let body = response.into_body().collect().await.unwrap().to_bytes();
    let json: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(json["status"], "credited_pending_buy");
    assert_eq!(json["buy_error_code"], "program_not_configured");
    assert_eq!(json["cash_balance"], "1000000");
    assert_eq!(json["amount"], "1000000");

    let balance = state
        .store
        .get_cash_balance(TEST_SOLANA_PUBKEY)
        .await
        .unwrap();
    assert_eq!(balance.cash_balance, 1_000_000);
    let funding = state
        .store
        .get_allowance_funding_by_idempotency_key("allowance-idem-1")
        .await
        .unwrap();
    assert_eq!(funding.status, "credited_pending_buy");
    assert!(funding.trade_signature.is_none());

    let response = authenticated_allowance_buy(app, "allowance-idem-1").await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        state
            .store
            .get_cash_balance(TEST_SOLANA_PUBKEY)
            .await
            .unwrap()
            .cash_balance,
        1_000_000
    );
}

#[tokio::test]
async fn allowance_buy_requires_auth_with_json_body() {
    let app = build_router(seeded_state_with_auth().await);
    let response = app
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/rounds/1/allowance-buy")
                .header("content-type", "application/json")
                .body(Body::from(allowance_buy_body("allowance-idem-unauth")))
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
}

async fn authenticated_allowance_buy(app: Router, idempotency_key: &str) -> Response {
    app.oneshot(
        Request::builder()
            .method("POST")
            .uri("/rounds/1/allowance-buy")
            .header(
                header::AUTHORIZATION,
                format!("Bearer {}", valid_privy_token()),
            )
            .header(
                "x-bm-identity-token",
                valid_privy_identity_token(TEST_SOLANA_PUBKEY),
            )
            .header("content-type", "application/json")
            .body(Body::from(allowance_buy_body(idempotency_key)))
            .unwrap(),
    )
    .await
    .unwrap()
}

fn allowance_buy_body(idempotency_key: &str) -> String {
    json!({
        "buyer_wallet": TEST_SOLANA_PUBKEY,
        "side": "UP",
        "usdc_in": "1000000",
        "market_id": 1,
        "idempotency_key": idempotency_key,
        "delegation_nonce": "7"
    })
    .to_string()
}
