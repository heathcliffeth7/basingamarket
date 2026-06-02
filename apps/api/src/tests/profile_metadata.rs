use super::*;

fn account_history_snapshot(now: chrono::DateTime<chrono::Utc>) -> CashProjectionSnapshot {
    CashProjectionSnapshot {
        version: 1,
        cash_balances: vec![CashBalanceRow {
            wallet_address: TEST_SOLANA_PUBKEY.to_owned(),
            cash_balance: 8_490_000,
            updated_at: now,
        }],
        busdc_mints: vec![],
        cash_trade_reservations: vec![],
        cash_trades: vec![CashTradeRow {
            trade_id: "trade-1".to_owned(),
            wallet_address: TEST_SOLANA_PUBKEY.to_owned(),
            signature: "cash-buy-signature".to_owned(),
            mint: TEST_SOLANA_PUBKEY.to_owned(),
            vault_token_account: TEST_SOLANA_PUBKEY.to_owned(),
            market_id: 1,
            round_id: 5928462,
            position_lot: "lot-42".to_owned(),
            lot_id: 42,
            side: "UP".to_owned(),
            usdc_in: 1_000_000,
            fee_usdc: 5_000,
            net_usdc: 995_000,
            tickets_out: 1_900_000,
            created_at: now,
        }],
        cash_bids: vec![],
        cash_resales: vec![],
        payout_claims: vec![],
        profiles: vec![],
        cash_deposits: vec![],
        allowance_fundings: vec![],
        sol_deposit_quotes: vec![],
        sol_deposits: vec![],
        transfer_deposit_quotes: vec![],
        transfer_deposits: vec![],
        cash_withdrawal_quotes: vec![],
        cash_withdrawals: vec![],
    }
}

#[tokio::test]
async fn profile_username_update_preserves_disk_account_history_when_memory_is_empty() {
    let root = std::env::temp_dir().join(format!(
        "basingamarket-profile-update-projection-{}",
        uuid::Uuid::new_v4()
    ));
    let path = root.join("projection-store.json");
    tokio::fs::create_dir_all(&root).await.unwrap();
    let now = chrono::Utc::now();
    let snapshot = account_history_snapshot(now);
    tokio::fs::write(&path, serde_json::to_vec_pretty(&snapshot).unwrap())
        .await
        .unwrap();
    let state = app_state()
        .with_auth_config(Some(test_auth_config()))
        .with_projection_store_path(Some(path.clone()));
    let app = build_router(state);

    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::PATCH)
                .uri(format!("/profiles/{TEST_SOLANA_PUBKEY}"))
                .header(
                    header::AUTHORIZATION,
                    format!("Bearer {}", valid_privy_token()),
                )
                .header(
                    "x-bm-identity-token",
                    valid_privy_identity_token(TEST_SOLANA_PUBKEY),
                )
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    json!({ "username": "signal_runner" }).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::OK);
    let bytes = tokio::fs::read(&path).await.unwrap();
    let reloaded = serde_json::from_slice::<CashProjectionSnapshot>(&bytes).unwrap();
    assert_eq!(reloaded.cash_balances.len(), 1);
    assert_eq!(reloaded.cash_balances[0].cash_balance, 8_490_000);
    assert_eq!(reloaded.cash_trades.len(), 1);
    assert_eq!(reloaded.cash_trades[0].signature, "cash-buy-signature");
    assert_eq!(reloaded.profiles.len(), 1);
    assert_eq!(
        reloaded.profiles[0].username.as_deref(),
        Some("signal_runner")
    );

    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!("/profiles/{TEST_SOLANA_PUBKEY}/cash"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body = response.into_body().collect().await.unwrap().to_bytes();
    let json: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(json["cash_balance"], "8490000");
    assert_eq!(json["status"], "ready");

    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!("/profiles/{TEST_SOLANA_PUBKEY}/tickets"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body = response.into_body().collect().await.unwrap().to_bytes();
    let tickets: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(tickets.as_array().unwrap().len(), 1);
    assert_eq!(tickets[0]["ticket_id"], "42");
    assert_eq!(tickets[0]["current_owner"], TEST_SOLANA_PUBKEY);

    let response = app
        .oneshot(
            Request::builder()
                .uri(format!("/profiles/{TEST_SOLANA_PUBKEY}/activity"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body = response.into_body().collect().await.unwrap().to_bytes();
    let activity: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(activity["items"].as_array().unwrap().len(), 1);
    assert_eq!(activity["items"][0]["type"], "buy");
    assert_eq!(activity["items"][0]["ticket_id"], "42");

    let _ = tokio::fs::remove_dir_all(root).await;
}

#[tokio::test]
async fn profile_username_update_financial_persist_rejects_empty_memory_over_disk_account_history()
{
    let root = std::env::temp_dir().join(format!(
        "basingamarket-financial-persist-wipe-{}",
        uuid::Uuid::new_v4()
    ));
    let path = root.join("projection-store.json");
    tokio::fs::create_dir_all(&root).await.unwrap();
    let snapshot = account_history_snapshot(chrono::Utc::now());
    tokio::fs::write(&path, serde_json::to_vec_pretty(&snapshot).unwrap())
        .await
        .unwrap();
    let state = app_state().with_projection_store_path(Some(path.clone()));

    let _error = state.persist_cash_projection().await.unwrap_err();

    let bytes = tokio::fs::read(&path).await.unwrap();
    let reloaded = serde_json::from_slice::<CashProjectionSnapshot>(&bytes).unwrap();
    assert_eq!(reloaded.cash_balances, snapshot.cash_balances);
    assert_eq!(reloaded.cash_trades, snapshot.cash_trades);

    let _ = tokio::fs::remove_dir_all(root).await;
}

#[tokio::test]
async fn profile_username_update_keeps_seeded_cash_balance_available() {
    let state = app_state().with_auth_config(Some(test_auth_config()));
    state
        .store
        .upsert_cash_balance(CashBalanceRow {
            wallet_address: TEST_SOLANA_PUBKEY.to_owned(),
            cash_balance: 8_490_000,
            updated_at: chrono::Utc::now(),
        })
        .await;
    let app = build_router(state);

    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::PATCH)
                .uri(format!("/profiles/{TEST_SOLANA_PUBKEY}"))
                .header(
                    header::AUTHORIZATION,
                    format!("Bearer {}", valid_privy_token()),
                )
                .header(
                    "x-bm-identity-token",
                    valid_privy_identity_token(TEST_SOLANA_PUBKEY),
                )
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    json!({ "username": "signal_runner" }).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);

    let response = app
        .oneshot(
            Request::builder()
                .uri(format!("/profiles/{TEST_SOLANA_PUBKEY}/cash"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let body = response.into_body().collect().await.unwrap().to_bytes();
    let json: Value = serde_json::from_slice(&body).unwrap();

    assert_eq!(json["wallet_address"], TEST_SOLANA_PUBKEY);
    assert_eq!(json["cash_balance"], "8490000");
    assert_eq!(json["status"], "ready");
}
