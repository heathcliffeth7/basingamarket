use std::{path::PathBuf, process::Command};

use axum::{
    extract::{Path, State},
    http::HeaderMap,
    Json,
};
use basingamarket_chain::{
    derive_associated_token_address, is_valid_solana_signature, normalize_base58_pubkey,
};
use basingamarket_db::AllowanceFundingRow;
use chrono::Utc;
use serde::{Deserialize, Serialize};

use crate::{
    deposits::{self, ResolvedDepositConfig},
    trade_intent::{self, BuyIntentRequest, CashBuyResponse, IntentSide},
    wallet_sessions::require_wallet_owner,
    ApiError, AppState,
};

const DEFAULT_SUBSCRIPTIONS_PROGRAM_ID: &str = "De1egAFMkMWZSN5rYXRj9CAdheBamobVNubTsi9avR44";
const DEFAULT_ALLOWANCE_TRANSFER_KEYPAIR: &str =
    "~/.config/solana/basingamarket-devnet-vault-owner.json";
const DEFAULT_MARKET_ID: u64 = 1;

#[derive(Debug, Clone, Copy)]
pub(crate) enum AllowanceTransferBacker {
    Script,
    #[cfg(test)]
    MockSuccess,
}

#[derive(Debug, Deserialize)]
pub(crate) struct AllowanceBuyRequest {
    buyer_wallet: String,
    side: IntentSide,
    usdc_in: String,
    idempotency_key: String,
    delegation_nonce: String,
    market_id: Option<u64>,
    slippage_bps: Option<u16>,
}

#[derive(Debug, Serialize)]
pub(crate) struct AllowanceBuyResponse {
    status: &'static str,
    funding_signature: String,
    funding_explorer_url: String,
    trade_signature: Option<String>,
    trade_explorer_url: Option<String>,
    cash_buy: Option<CashBuyResponse>,
    cash_balance: String,
    amount: String,
    delegation_nonce: String,
    delegation_pda: String,
    source_token_account: String,
    vault_token_account: String,
    buy_error_code: Option<&'static str>,
}

struct AllowanceTransferResult {
    signature: String,
    source_token_account: String,
    vault_token_account: String,
    mint: String,
    amount: u64,
    delegation_pda: String,
}

struct ResolvedAllowanceTransferConfig {
    deposit: ResolvedDepositConfig,
    delegatee_keypair_path: String,
    subscriptions_program_id: String,
    rpc_url: String,
    ws_url: String,
    script_path: PathBuf,
    env_path: PathBuf,
}

pub(crate) async fn execute_allowance_buy(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(round_id): Path<u64>,
    Json(input): Json<AllowanceBuyRequest>,
) -> Result<Json<AllowanceBuyResponse>, ApiError> {
    let buyer_wallet = normalize_base58_pubkey(&input.buyer_wallet, "buyer_wallet")
        .map_err(|_| ApiError::bad_request("invalid_buyer_wallet", "Buyer wallet gecersiz."))?;
    require_wallet_owner(&state, &headers, &buyer_wallet).await?;

    let amount = parse_positive_u64(&input.usdc_in)?;
    let delegation_nonce = parse_delegation_nonce(&input.delegation_nonce)?;
    let idempotency_key = clean_idempotency_key(&input.idempotency_key)?;
    let market_id = input.market_id.unwrap_or(DEFAULT_MARKET_ID);

    if let Some(existing) = state
        .store
        .get_allowance_funding_by_idempotency_key(&idempotency_key)
        .await
    {
        ensure_existing_request_matches(
            &existing,
            &buyer_wallet,
            round_id,
            market_id,
            input.side,
            amount,
        )?;
        return allowance_response_from_existing(&state, existing, round_id, input, None).await;
    }

    let config = resolve_allowance_transfer_config(&state)?;
    let transfer =
        execute_allowance_transfer(&state, &config, &buyer_wallet, amount, delegation_nonce)
            .await?;
    let now = Utc::now();
    let row = AllowanceFundingRow {
        idempotency_key,
        wallet_address: buyer_wallet.clone(),
        funding_signature: transfer.signature.clone(),
        mint: transfer.mint.clone(),
        source_token_account: transfer.source_token_account.clone(),
        vault_token_account: transfer.vault_token_account.clone(),
        amount: u128::from(amount),
        market_id,
        round_id,
        side: input.side.as_str().to_owned(),
        delegation_nonce,
        delegation_pda: transfer.delegation_pda.clone(),
        trade_signature: None,
        status: "credited_pending_buy".to_owned(),
        created_at: now,
        updated_at: now,
    };
    let (balance, credited) = state
        .store
        .record_allowance_funding(row.clone())
        .await
        .map_err(|error| {
            let message = error.to_string();
            if message.contains("signature already exists") {
                ApiError::bad_request(
                    "allowance_funding_signature_used",
                    "Allowance funding signature daha once kullanilmis.",
                )
            } else {
                ApiError::internal(error)
            }
        })?;
    if credited {
        state.persist_cash_projection().await?;
    }

    continue_cash_buy_after_credit(&state, row, round_id, input, balance.cash_balance).await
}

async fn allowance_response_from_existing(
    state: &AppState,
    row: AllowanceFundingRow,
    round_id: u64,
    input: AllowanceBuyRequest,
    buy_error_code: Option<&'static str>,
) -> Result<Json<AllowanceBuyResponse>, ApiError> {
    if row.trade_signature.is_none() {
        let cash_balance = state
            .store
            .get_cash_balance(&row.wallet_address)
            .await
            .map(|balance| balance.cash_balance)
            .unwrap_or(0);
        return continue_cash_buy_after_credit(state, row, round_id, input, cash_balance).await;
    }

    let cash_balance = state
        .store
        .get_cash_balance(&row.wallet_address)
        .await
        .map(|balance| balance.cash_balance)
        .unwrap_or(0);
    Ok(Json(response_from_row(
        "already_confirmed",
        row,
        None,
        cash_balance,
        buy_error_code,
    )))
}

async fn continue_cash_buy_after_credit(
    state: &AppState,
    row: AllowanceFundingRow,
    round_id: u64,
    input: AllowanceBuyRequest,
    cash_balance: u128,
) -> Result<Json<AllowanceBuyResponse>, ApiError> {
    let cash_buy_input = BuyIntentRequest {
        buyer_wallet: row.wallet_address.clone(),
        side: input.side,
        usdc_in: input.usdc_in,
        market_id: input.market_id,
        slippage_bps: input.slippage_bps,
    };
    match trade_intent::execute_cash_buy_inner(state, round_id, cash_buy_input).await {
        Ok(cash_buy) => {
            let updated_row = state
                .store
                .mark_allowance_funding_trade(&row.idempotency_key, cash_buy.signature.clone())
                .await
                .map_err(ApiError::internal)?
                .unwrap_or(row);
            state.persist_cash_projection().await?;
            Ok(Json(response_from_row(
                "confirmed",
                updated_row,
                Some(cash_buy),
                0,
                None,
            )))
        }
        Err(error) => {
            let code = error.code;
            Ok(Json(response_from_row(
                "credited_pending_buy",
                row,
                None,
                cash_balance,
                Some(code),
            )))
        }
    }
}

fn response_from_row(
    status: &'static str,
    row: AllowanceFundingRow,
    cash_buy: Option<CashBuyResponse>,
    fallback_cash_balance: u128,
    buy_error_code: Option<&'static str>,
) -> AllowanceBuyResponse {
    let cash_balance = cash_buy
        .as_ref()
        .map(|buy| buy.cash_balance.clone())
        .unwrap_or_else(|| fallback_cash_balance.to_string());
    let trade_signature = cash_buy
        .as_ref()
        .map(|buy| buy.signature.clone())
        .or_else(|| row.trade_signature.clone());
    let trade_explorer_url = cash_buy
        .as_ref()
        .map(|buy| buy.explorer_url.clone())
        .or_else(|| {
            trade_signature
                .as_ref()
                .map(|signature| trade_intent::solana_explorer_tx_url(signature))
        });

    AllowanceBuyResponse {
        status,
        funding_signature: row.funding_signature.clone(),
        funding_explorer_url: trade_intent::solana_explorer_tx_url(&row.funding_signature),
        trade_signature,
        trade_explorer_url,
        cash_buy,
        cash_balance,
        amount: row.amount.to_string(),
        delegation_nonce: row.delegation_nonce.to_string(),
        delegation_pda: row.delegation_pda,
        source_token_account: row.source_token_account,
        vault_token_account: row.vault_token_account,
        buy_error_code,
    }
}

async fn execute_allowance_transfer(
    state: &AppState,
    config: &ResolvedAllowanceTransferConfig,
    buyer_wallet: &str,
    amount: u64,
    delegation_nonce: u64,
) -> Result<AllowanceTransferResult, ApiError> {
    match state.allowance_transfer_backer {
        AllowanceTransferBacker::Script => {
            let client = deposits::rpc_client(state)?;
            let before = deposits::fetch_spl_token_balance(
                &client,
                &state.chain_config,
                &config.deposit.vault_token_account,
            )
            .await?;
            let result = submit_allowance_transfer(config, buyer_wallet, amount, delegation_nonce)?;
            validate_allowance_transfer_result(config, buyer_wallet, amount, &result)?;
            let after = deposits::fetch_spl_token_balance(
                &client,
                &state.chain_config,
                &config.deposit.vault_token_account,
            )
            .await?;
            let expected = before
                .checked_add(u128::from(amount))
                .ok_or_else(|| ApiError::bad_request("invalid_amount", "Amount gecersiz."))?;
            if after < expected {
                return Err(ApiError::service_unavailable(
                    "allowance_transfer_not_confirmed",
                    "Allowance transfer beklenen BUSDC hareketini dogrulamadi.",
                ));
            }
            Ok(result)
        }
        #[cfg(test)]
        AllowanceTransferBacker::MockSuccess => {
            let source_token_account =
                derive_associated_token_address(buyer_wallet, &config.deposit.mint)
                    .map_err(ApiError::internal)?;
            Ok(AllowanceTransferResult {
                signature: format!("allowance-funding-{buyer_wallet}-{delegation_nonce}-{amount}"),
                source_token_account,
                vault_token_account: config.deposit.vault_token_account.clone(),
                mint: config.deposit.mint.clone(),
                amount,
                delegation_pda: format!("mock-delegation-{delegation_nonce}"),
            })
        }
    }
}

fn submit_allowance_transfer(
    config: &ResolvedAllowanceTransferConfig,
    buyer_wallet: &str,
    amount: u64,
    delegation_nonce: u64,
) -> Result<AllowanceTransferResult, ApiError> {
    let output = Command::new("node")
        .arg(&config.script_path)
        .arg("--delegator")
        .arg(buyer_wallet)
        .arg("--cash-mint")
        .arg(&config.deposit.mint)
        .arg("--receiver-token-account")
        .arg(&config.deposit.vault_token_account)
        .arg("--delegatee-keypair")
        .arg(&config.delegatee_keypair_path)
        .arg("--subscriptions-program-id")
        .arg(&config.subscriptions_program_id)
        .arg("--delegation-nonce")
        .arg(delegation_nonce.to_string())
        .arg("--amount")
        .arg(amount.to_string())
        .arg("--env")
        .arg(&config.env_path)
        .arg("--rpc-url")
        .arg(&config.rpc_url)
        .arg("--ws-url")
        .arg(&config.ws_url)
        .output()
        .map_err(ApiError::internal)?;
    if !output.status.success() {
        tracing::warn!(
            stderr = %String::from_utf8_lossy(&output.stderr),
            "allowance transfer script failed"
        );
        return Err(ApiError::service_unavailable(
            "allowance_transfer_failed",
            "Allowance transfer tamamlanamadi.",
        ));
    }
    parse_allowance_transfer_output(&String::from_utf8_lossy(&output.stdout)).ok_or_else(|| {
        ApiError::service_unavailable(
            "allowance_transfer_failed",
            "Allowance transfer sonucu okunamadi.",
        )
    })
}

fn resolve_allowance_transfer_config(
    state: &AppState,
) -> Result<ResolvedAllowanceTransferConfig, ApiError> {
    let deposit = ResolvedDepositConfig::from_chain_config(&state.chain_config)?;
    let delegatee_keypair_path = std::env::var("SOLANA_ALLOWANCE_DELEGATEE_KEYPAIR")
        .or_else(|_| std::env::var("SOLANA_TRADE_CASHIER_KEYPAIR"))
        .or_else(|_| std::env::var("SOLANA_WITHDRAW_VAULT_OWNER_KEYPAIR"))
        .unwrap_or_else(|_| DEFAULT_ALLOWANCE_TRANSFER_KEYPAIR.to_owned());
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let workspace_root = manifest_dir
        .parent()
        .and_then(|path| path.parent())
        .unwrap_or(manifest_dir.as_path())
        .to_path_buf();
    Ok(ResolvedAllowanceTransferConfig {
        deposit,
        delegatee_keypair_path,
        subscriptions_program_id: std::env::var("SOLANA_SUBSCRIPTIONS_PROGRAM_ID")
            .unwrap_or_else(|_| DEFAULT_SUBSCRIPTIONS_PROGRAM_ID.to_owned()),
        rpc_url: state.chain_config.rpc_url.clone(),
        ws_url: state
            .chain_config
            .ws_url
            .clone()
            .unwrap_or_else(|| "wss://api.devnet.solana.com".to_owned()),
        script_path: std::env::var("SOLANA_ALLOWANCE_TRANSFER_SCRIPT")
            .map(PathBuf::from)
            .unwrap_or_else(|_| {
                workspace_root.join("apps/web/scripts/allowance-transfer-devnet.mjs")
            }),
        env_path: std::env::var("SOLANA_ALLOWANCE_TRANSFER_ENV_PATH")
            .map(PathBuf::from)
            .unwrap_or_else(|_| workspace_root.join(".env")),
    })
}

fn validate_allowance_transfer_result(
    config: &ResolvedAllowanceTransferConfig,
    buyer_wallet: &str,
    amount: u64,
    result: &AllowanceTransferResult,
) -> Result<(), ApiError> {
    let expected_source = derive_associated_token_address(buyer_wallet, &config.deposit.mint)
        .map_err(ApiError::internal)?;
    if !is_valid_solana_signature(&result.signature) {
        return Err(ApiError::service_unavailable(
            "allowance_transfer_invalid_signature",
            "Allowance transfer signature gecersiz.",
        ));
    }
    if result.mint != config.deposit.mint
        || result.vault_token_account != config.deposit.vault_token_account
        || result.source_token_account != expected_source
        || result.amount != amount
    {
        return Err(ApiError::service_unavailable(
            "allowance_transfer_mismatch",
            "Allowance transfer beklenen hesaplarla eslesmedi.",
        ));
    }
    Ok(())
}

fn parse_allowance_transfer_output(output: &str) -> Option<AllowanceTransferResult> {
    Some(AllowanceTransferResult {
        signature: output_value(output, "Transaction: ")?,
        source_token_account: output_value(output, "Source token account: ")?,
        vault_token_account: output_value(output, "Receiver token account: ")?,
        mint: output_value(output, "Mint: ")?,
        amount: output_value(output, "Transferred base units: ")?
            .parse()
            .ok()?,
        delegation_pda: output_value(output, "Delegation PDA: ")?,
    })
}

fn output_value(output: &str, prefix: &str) -> Option<String> {
    output.lines().find_map(|line| {
        line.strip_prefix(prefix)
            .map(str::trim)
            .map(ToOwned::to_owned)
    })
}

fn ensure_existing_request_matches(
    row: &AllowanceFundingRow,
    buyer_wallet: &str,
    round_id: u64,
    market_id: u64,
    side: IntentSide,
    amount: u64,
) -> Result<(), ApiError> {
    if row.wallet_address != buyer_wallet
        || row.round_id != round_id
        || row.market_id != market_id
        || row.side != side.as_str()
        || row.amount != u128::from(amount)
    {
        return Err(ApiError::conflict(
            "allowance_idempotency_mismatch",
            "Idempotency key farkli bir allowance buy istegi icin kullanilmis.",
        ));
    }
    Ok(())
}

fn clean_idempotency_key(value: &str) -> Result<String, ApiError> {
    let value = value.trim();
    if value.is_empty() || value.len() > 128 {
        return Err(ApiError::bad_request(
            "invalid_idempotency_key",
            "Idempotency key gecersiz.",
        ));
    }
    Ok(value.to_owned())
}

fn parse_delegation_nonce(value: &str) -> Result<u64, ApiError> {
    value.trim().parse::<u64>().map_err(|_| {
        ApiError::bad_request("invalid_delegation_nonce", "Delegation nonce gecersiz.")
    })
}

fn parse_positive_u64(value: &str) -> Result<u64, ApiError> {
    let parsed = value
        .trim()
        .parse::<u64>()
        .map_err(|_| ApiError::bad_request("invalid_amount", "Amount gecersiz."))?;
    if parsed == 0 {
        return Err(ApiError::bad_request(
            "invalid_amount",
            "Amount sifir olamaz.",
        ));
    }
    Ok(parsed)
}
